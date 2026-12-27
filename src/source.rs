//! One parsed file, and what its attributes say.
use crate::tree::{self, Token, Tree, compact, normalise, slice};
use proc_macro2::TokenStream;
use std::ops::Range;
use std::str::FromStr;
use syn::spanned::Spanned;
use syn::{Attribute, Item, Meta, Token as Tok, Visibility, punctuated::Punctuated};

pub struct Source {
    pub path: String,
    pub text: String,
    pub tokens: Vec<Token>,
    pub file: syn::File,
    /// Whether items inside a macro were put in its place.
    pub opened: bool,
}

impl Source {
    pub fn new(path: &str, text: &str) -> Result<Source, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        // A script's first line is not Rust. Its line break stays, so lines keep their numbers.
        let text = if text.starts_with("#!") && !text[2..].trim_start().starts_with('[') { &text[text.find('\n').unwrap_or(text.len())..] } else { text };
        // A half-read file would make the units past the error look deleted, so it is reported as not read.
        let stream = TokenStream::from_str(text).map_err(|error| format!("syntax error at line {}", error.span().start().line))?;
        let mut file: syn::File = syn::parse2(stream.clone()).map_err(|error| format!("syntax error at line {}: {error}", error.span().start().line))?;
        let opened = open_macros(&mut file.items);
        Ok(Source { path: path.to_owned(), text: text.to_owned(), tokens: tree::tokens(stream), file, opened })
    }

    pub fn trees(&self, node: &impl Spanned, omit: &[Range<usize>]) -> Vec<Tree> {
        normalise(slice(&self.tokens, &range(node)), omit)
    }

    pub fn tree(&self, kind: &'static str, node: &impl Spanned) -> Tree {
        Tree::node(kind, self.trees(node, &[]))
    }

    pub fn compact(&self, node: &impl Spanned) -> String {
        compact(slice(&self.tokens, &range(node)))
    }
}

/// Puts the items written inside a macro such as `pin_project!` in its place. A macro that takes anything else is left.
/// Returns whether there was one.
fn open_macros(items: &mut Vec<Item>) -> bool {
    let mut opened = false;
    for mut item in std::mem::take(items) {
        match &mut item {
            Item::Macro(call) if call.ident.is_none() => {
                if let Ok(inner) = syn::parse2::<syn::File>(call.mac.tokens.clone()) {
                    let mut inner = inner.items;
                    open_macros(&mut inner);
                    items.extend(inner);
                    opened = true;
                    continue;
                }
            }
            Item::Mod(module) => {
                if let Some((_, inner)) = &mut module.content {
                    opened |= open_macros(inner);
                }
            }
            _ => {}
        }
        items.push(item);
    }
    opened
}

/// Where a node is in its file. Empty for a node with no tokens, such as absent generics.
pub fn range(node: &impl Spanned) -> Range<usize> {
    node.span().byte_range()
}

/// Whether a declaration is only compiled for tests.
pub fn is_test(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        let path = attribute.path();
        // `#[tokio::test]` and the like as well as `#[test]`.
        if path.segments.last().is_some_and(|last| last.ident == "test" || last.ident == "bench") {
            return true;
        }
        path.is_ident("cfg") && attribute.parse_args::<Meta>().is_ok_and(|condition| needs_test(&condition))
    })
}

/// Whether a function is a test to run, as `#[test]`, `#[tokio::test]` and `#[rstest]` make it.
pub fn runs_as_test(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| !attribute.path().is_ident("cfg") && attribute.path().segments.last().is_some_and(|last| last.ident.to_string().contains("test")))
}

fn needs_test(condition: &Meta) -> bool {
    match condition {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) => {
            let parts = list.parse_args_with(Punctuated::<Meta, Tok![,]>::parse_terminated).unwrap_or_default();
            if list.path.is_ident("all") { parts.iter().any(needs_test) } else { list.path.is_ident("any") && !parts.is_empty() && parts.iter().all(needs_test) }
        }
        Meta::NameValue(_) => false,
    }
}

/// Whether other modules can use a declaration. `pub(self)` is a longer way to write private.
pub fn is_visible(visibility: &Visibility) -> bool {
    match visibility {
        Visibility::Public(_) => true,
        Visibility::Restricted(to) => !to.path.is_ident("self"),
        Visibility::Inherited => false,
    }
}

pub fn is_doc(attribute: &Attribute) -> bool {
    attribute.path().is_ident("doc") && matches!(attribute.meta, Meta::NameValue(_))
}

/// The text of a declaration's doc comments.
pub fn documentation(attributes: &[Attribute]) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for attribute in attributes.iter().filter(|attribute| is_doc(attribute)) {
        let Meta::NameValue(pair) = &attribute.meta else { continue };
        let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. }) = &pair.value else { continue };
        let text = text.value();
        let block = text.contains('\n');
        lines.extend(text.lines().map(|line| {
            let line = line.trim();
            if block { line.strip_prefix('*').unwrap_or(line).trim() } else { line }.to_owned()
        }));
        if text.is_empty() {
            lines.push(String::new());
        }
    }
    let text = lines.join("\n").trim().to_owned();
    (!text.is_empty()).then_some(text)
}
