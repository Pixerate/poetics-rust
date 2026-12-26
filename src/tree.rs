//! Normalised code: what hashes and fingerprints are taken over.
//!
//! It is built from tokens, not from the parser's syntax tree, so a new version of the parser cannot change the hashes
//! stored in people's repositories. Comments and formatting never reach it.
use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};
use std::collections::BTreeMap;
use std::ops::Range;

/// A token, or a bracketed group of them, with its place in the file.
pub enum Token {
    Leaf { text: String, range: Range<usize> },
    Group { delimiter: Delimiter, children: Vec<Token>, range: Range<usize> },
}

impl Token {
    fn range(&self) -> &Range<usize> {
        match self {
            Token::Leaf { range, .. } | Token::Group { range, .. } => range,
        }
    }

    fn is(&self, expected: &str) -> bool {
        matches!(self, Token::Leaf { text, .. } if text == expected)
    }
}

/// Operators written with several characters. `>>` is left out, as it also ends nested generics.
const OPERATORS: [&str; 22] = ["<<=", "...", "..=", "&&", "||", "==", "!=", "<=", ">=", "->", "=>", "::", "..", "<<", "+=", "-=", "*=", "/=", "%=", "^=", "&=", "|="];

pub fn tokens(stream: TokenStream) -> Vec<Token> {
    let all: Vec<TokenTree> = stream.into_iter().collect();
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    while i < all.len() {
        let range = all[i].span().byte_range();
        match &all[i] {
            TokenTree::Group(group) => {
                let children = tokens(group.stream());
                // A doc comment is lexed as `#[doc = "…"]`.
                if group.delimiter() == Delimiter::Bracket && children.len() > 1 && children[0].is("doc") && children[1].is("=") {
                    if out.last().is_some_and(|token| token.is("!")) {
                        out.pop();
                    }
                    out.pop();
                } else {
                    out.push(Token::Group { delimiter: group.delimiter(), children, range });
                }
            }
            TokenTree::Ident(name) => out.push(Token::Leaf { text: bare(name), range }),
            TokenTree::Literal(literal) => {
                let text = literal.to_string();
                let number = text.starts_with(|first: char| first.is_ascii_digit());
                out.push(Token::Leaf { text: if number { text.replace('_', "") } else { text }, range });
            }
            TokenTree::Punct(first) => {
                let mut text = String::from(first.as_char());
                let mut joined = first.spacing() == Spacing::Joint;
                let mut next = i + 1;
                // `'a` is a quote and a name.
                if first.as_char() == '\''
                    && joined
                    && let Some(TokenTree::Ident(name)) = all.get(next)
                {
                    out.push(Token::Leaf { text: format!("'{name}"), range: range.start..name.span().byte_range().end });
                    i += 2;
                    continue;
                }
                let mut length = 1;
                while joined
                    && let Some(TokenTree::Punct(more)) = all.get(next)
                    && next - i < 3
                {
                    text.push(more.as_char());
                    joined = more.spacing() == Spacing::Joint;
                    next += 1;
                    if OPERATORS.contains(&text.as_str()) {
                        length = text.len();
                    }
                }
                text.truncate(length);
                out.push(Token::Leaf { text, range: range.start..all[i + length - 1].span().byte_range().end });
                i += length;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// A name without the `r#` that lets a keyword be one.
pub fn bare(name: &proc_macro2::Ident) -> String {
    let text = name.to_string();
    text.strip_prefix("r#").map(str::to_owned).unwrap_or(text)
}

/// The tokens within `range`, which is some syntax node's.
pub fn slice<'a>(tokens: &'a [Token], range: &Range<usize>) -> &'a [Token] {
    let start = tokens.partition_point(|token| token.range().start < range.start);
    let end = tokens.partition_point(|token| token.range().end <= range.end);
    if start < end {
        return &tokens[start..end];
    }
    match start.checked_sub(1).map(|before| &tokens[before]) {
        Some(Token::Group { children, range: outer, .. }) if outer.end >= range.end => slice(children, range),
        _ => &[],
    }
}

/// Code as text on one line, without lifetimes, for names such as `From<&str>`.
pub fn compact(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        match token {
            Token::Leaf { text, .. } if text.starts_with('\'') && text.len() > 1 && !text.ends_with('\'') => {}
            Token::Leaf { text, .. } if text == "," => {
                if !out.ends_with(['<', '(', '[']) {
                    out.push_str(", ");
                }
            }
            Token::Leaf { text, .. } => {
                if text.starts_with('>') {
                    out.truncate(out.trim_end_matches(", ").len());
                }
                let word = |c: char| c.is_alphanumeric() || c == '_';
                if out.ends_with(word) && text.starts_with(word) || ["+", "->", "="].contains(&text.as_str()) || out.ends_with(['+', '=']) || out.ends_with("->") {
                    out.push(' ');
                }
                out.push_str(text);
            }
            Token::Group { delimiter, children, .. } => {
                let (open, close) = match delimiter {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Bracket => ("[", "]"),
                    _ => ("{", "}"),
                };
                if out.ends_with("->") {
                    out.push(' ');
                }
                out.push_str(open);
                out.push_str(compact(children).trim_end_matches(", "));
                out.push_str(close);
            }
        }
    }
    out.replace("<>", "")
}

pub struct Tree {
    kind: &'static str,
    /// The text of a token; none for inner nodes.
    text: Option<String>,
    children: Vec<Tree>,
}

impl Tree {
    pub fn node(kind: &'static str, children: Vec<Tree>) -> Tree {
        Tree { kind, text: None, children }
    }

    pub fn leaf(kind: &'static str, text: impl Into<String>) -> Tree {
        Tree { kind, text: Some(text.into()), children: Vec::new() }
    }

    /// The BLAKE3 hash of the tree. Texts carry their length, so no two trees are written alike.
    pub fn hash(&self) -> String {
        format!("b3:{}", blake3::hash(&self.bytes(usize::MAX)).to_hex())
    }

    pub fn bytes(&self, depth: usize) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out, depth);
        out
    }

    fn write(&self, out: &mut Vec<u8>, depth: usize) {
        out.extend(self.kind.as_bytes());
        if let Some(text) = &self.text {
            out.extend(format!(":{}:{text}", text.len()).as_bytes());
        } else if depth > 0 {
            out.push(b'(');
            for child in &self.children {
                child.write(out, depth.saturating_sub(1));
                out.push(b',');
            }
            out.push(b')');
        }
    }

    /// What identity matching compares when a unit was edited as well as renamed or moved: a hash for each inner node
    /// over it and the two levels below, sorted, with repeats numbered, as Poetics' other adapters do.
    pub fn fingerprint(&self) -> Vec<String> {
        fn walk(node: &Tree, counts: &mut BTreeMap<String, usize>) {
            if node.children.is_empty() {
                return;
            }
            let hash = blake3::hash(&node.bytes(2)).to_hex();
            *counts.entry(hash[..16].to_owned()).or_default() += 1;
            node.children.iter().for_each(|child| walk(child, counts));
        }
        let mut counts = BTreeMap::new();
        walk(self, &mut counts);
        let mut out: Vec<String> = counts.into_iter().flat_map(|(hash, count)| (1..=count).map(move |n| if n == 1 { hash.clone() } else { format!("{hash}#{n}") })).collect();
        out.sort();
        out
    }
}

/// The trees of `tokens`, leaving out the ranges in `omit`, such as a unit's own name.
pub fn normalise(tokens: &[Token], omit: &[Range<usize>]) -> Vec<Tree> {
    let mut out = Vec::new();
    let mut previous: Option<&Token> = None;
    for token in tokens {
        if !omit.iter().any(|range| range.start <= token.range().start && token.range().end <= range.end) {
            out.push(match token {
                Token::Leaf { text, .. } => Tree::leaf("t", text.clone()),
                Token::Group { delimiter, children, .. } => group(*delimiter, children, omit, previous),
            });
        }
        previous = Some(token);
    }
    out
}

/// A group as its statements or its elements, so that an edit to one leaves the others' fingerprints alone.
fn group(delimiter: Delimiter, tokens: &[Token], omit: &[Range<usize>], before: Option<&Token>) -> Tree {
    let commas = tokens.iter().filter(|token| token.is(",")).count();
    let trailing = tokens.last().is_some_and(|token| token.is(","));
    let kind = match delimiter {
        // `(a,)` is a tuple and `(a)` is not, but in a call or a parameter list they are the same.
        Delimiter::Parenthesis if commas == 1 && trailing && !takes_arguments(before) => "tuple",
        Delimiter::Parenthesis => "paren",
        Delimiter::Bracket => "bracket",
        _ => "brace",
    };
    let mut parts = Vec::new();
    let mut start = 0;
    let mut push = |kind: &'static str, part: &[Token]| {
        let children = normalise(part, omit);
        if !children.is_empty() || kind == "end" {
            parts.push(Tree::node(kind, children));
        }
    };
    for (i, token) in tokens.iter().enumerate() {
        let next = tokens.get(i + 1);
        if token.is(";") {
            push("end", &tokens[start..i]);
            start = i + 1;
        } else if token.is(",") {
            // A comma before a closing `>` is formatting too.
            push("part", &tokens[start..i]);
            start = i + 1;
        } else if delimiter == Delimiter::Brace && matches!(token, Token::Group { delimiter: Delimiter::Brace, .. }) && next.is_some_and(starts_statement) {
            push("part", &tokens[start..=i]);
            start = i + 1;
        }
    }
    push("part", &tokens[start..]);
    Tree::node(kind, parts)
}

fn takes_arguments(before: Option<&Token>) -> bool {
    const KEYWORDS: [&str; 12] = ["return", "in", "match", "if", "while", "else", "break", "as", "mut", "ref", "move", "yield"];
    match before {
        Some(Token::Leaf { text, .. }) => text == ">" || text == "!" || (text.starts_with(|c: char| c.is_alphabetic() || c == '_') && !KEYWORDS.contains(&text.as_str())),
        Some(Token::Group { .. }) => true,
        None => false,
    }
}

/// Whether the token after a `}` begins something new, rather than going on with the same expression.
fn starts_statement(token: &Token) -> bool {
    match token {
        Token::Leaf { text, .. } => text == "#" || (text != "else" && text != "as" && text.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '"' || c == '\'')),
        Token::Group { .. } => true,
    }
}
