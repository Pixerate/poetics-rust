//! What callers of a declaration depend on. Names of parameters and bodies are left out.
use crate::declarations::{Declaration, Implementation, Node};
use crate::source::{Source, is_visible, range};
use crate::tree::{Tree, bare};
use syn::spanned::Spanned;
use syn::{Attribute, Fields, FnArg, Generics, ImplItem, Signature, TraitItem, Visibility};

/// Attributes that change how code is compiled or checked, not how it is called.
const IGNORED: [&str; 9] = ["inline", "cold", "allow", "warn", "deny", "forbid", "expect", "track_caller", "rustfmt"];

pub fn of(source: &Source, declaration: &Declaration) -> Tree {
    let node = declaration.node;
    let mut out = attributes(source, node.attributes());
    if let Some(visibility) = node.visibility() {
        out.push(source.tree("visibility", visibility));
    }
    match node {
        Node::Function(_) | Node::Method(..) | Node::Provided(..) => out.push(signature(source, node.signature().expect("a function has a signature"))),
        Node::Struct(node) => {
            out.push(Tree::leaf("introducer", "struct"));
            out.extend(generics(source, &node.generics));
            out.extend(fields(source, &node.fields));
        }
        Node::Union(node) => {
            out.push(Tree::leaf("introducer", "union"));
            out.extend(generics(source, &node.generics));
            out.extend(fields(source, &Fields::Named(node.fields.clone())));
        }
        Node::Enum(node) => {
            out.push(Tree::leaf("introducer", "enum"));
            out.extend(generics(source, &node.generics));
            // Their order gives them their numbers, and a derived order.
            out.extend(node.variants.iter().map(|variant| source.tree("variant", variant)));
        }
        Node::Trait(node) => {
            out.push(Tree::leaf("introducer", if node.unsafety.is_some() { "unsafe trait" } else { "trait" }));
            out.extend(generics(source, &node.generics));
            out.extend(node.supertraits.iter().map(|bound| source.tree("supertrait", bound)));
            out.extend(sorted(node.items.iter().map(|item| requirement(source, item)).collect()));
        }
        Node::Alias(node) => {
            out.extend(generics(source, &node.generics));
            out.push(source.tree("type", &node.ty));
        }
    }
    Tree::node("interface", out)
}

/// What an `impl` of a trait says of its type: the trait, and its types and constants. Its methods are units.
pub fn implementation(source: &Source, block: &Implementation) -> Option<Tree> {
    let (not, path, _) = block.node.trait_.as_ref()?;
    let mut out = generics(source, &block.node.generics);
    out.push(source.tree(if not.is_some() { "not" } else { "trait" }, path));
    out.push(source.tree("for", &*block.node.self_ty));
    out.extend(sorted(block.node.items.iter().filter(|item| !matches!(item, ImplItem::Fn(_))).map(|item| source.tree("item", item)).collect()));
    Some(Tree::node("impl", out))
}

fn requirement(source: &Source, item: &TraitItem) -> Tree {
    let TraitItem::Fn(method) = item else { return source.tree("item", item) };
    let mut out = attributes(source, &method.attrs);
    out.push(Tree::leaf("name", bare(&method.sig.ident)));
    out.push(signature(source, &method.sig));
    if method.default.is_some() {
        out.push(Tree::leaf("default", ""));
    }
    Tree::node("requirement", out)
}

fn signature(source: &Source, signature: &Signature) -> Tree {
    let mut out = Vec::new();
    for (word, present) in [("const", signature.constness.is_some()), ("async", signature.asyncness.is_some()), ("unsafe", signature.unsafety.is_some())] {
        if present {
            out.push(Tree::leaf("modifier", word));
        }
    }
    if let Some(abi) = &signature.abi {
        out.push(source.tree("abi", abi));
    }
    out.extend(generics(source, &signature.generics));
    for input in &signature.inputs {
        out.push(match input {
            FnArg::Receiver(receiver) => source.tree("receiver", receiver),
            FnArg::Typed(typed) => source.tree("parameter", &*typed.ty),
        });
    }
    if signature.variadic.is_some() {
        out.push(Tree::leaf("variadic", ""));
    }
    out.push(source.tree("returns", &signature.output));
    Tree::node("signature", out)
}

/// The fields callers can use, and whether there are others, which stop them making or matching the whole value.
fn fields(source: &Source, fields: &Fields) -> Vec<Tree> {
    let mut out: Vec<Tree> = Vec::new();
    let mut private = false;
    for (i, field) in fields.iter().enumerate() {
        if !is_visible(&field.vis) {
            private = true;
            continue;
        }
        let name = field.ident.as_ref().map_or_else(|| i.to_string(), bare);
        let mut parts = attributes(source, &field.attrs);
        parts.extend([Tree::leaf("name", name), source.tree("visibility", &field.vis), source.tree("type", &field.ty)]);
        out.push(Tree::node("field", parts));
    }
    out = sorted(out);
    if private {
        out.push(Tree::leaf("private", ""));
    }
    out.push(Tree::leaf(
        "shape",
        match fields {
            Fields::Named(_) => "named",
            Fields::Unnamed(_) => "tuple",
            Fields::Unit => "unit",
        },
    ));
    out
}

fn generics(source: &Source, generics: &Generics) -> Vec<Tree> {
    let mut out: Vec<Tree> = generics.params.iter().map(|parameter| source.tree("generic", parameter)).collect();
    if let Some(clause) = &generics.where_clause {
        out.extend(clause.predicates.iter().map(|predicate| source.tree("where", predicate)));
    }
    out
}

fn attributes(source: &Source, attributes: &[Attribute]) -> Vec<Tree> {
    let kept = attributes
        .iter()
        .filter(|attribute| !crate::source::is_doc(attribute) && !attribute.path().segments.first().is_some_and(|first| IGNORED.iter().any(|name| first.ident == name)));
    kept.map(|attribute| source.tree("attribute", attribute)).collect()
}

/// The trees in an order of their own, without repeats, for sets whose written order means nothing.
pub fn sorted(trees: Vec<Tree>) -> Vec<Tree> {
    let mut keyed: Vec<(Vec<u8>, Tree)> = trees.into_iter().map(|tree| (tree.bytes(usize::MAX), tree)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    keyed.dedup_by(|a, b| a.0 == b.0);
    keyed.into_iter().map(|(_, tree)| tree).collect()
}

/// A declaration up to its body, as written, without its attributes.
pub fn signature_text(source: &Source, node: Node) -> String {
    let start = match node.visibility() {
        Some(visibility) if !matches!(visibility, Visibility::Inherited) => range(visibility).start,
        _ => match node.attributes().iter().rfind(|attribute| matches!(attribute.style, syn::AttrStyle::Outer)) {
            Some(last) => range(last).end.max(node.range().start),
            None => node.range().start,
        },
    };
    let braces = |fields: &Fields| if let Fields::Named(named) = fields { Some(named.brace_token.span.open().byte_range().start) } else { None };
    let end = match node {
        Node::Struct(node) => braces(&node.fields),
        Node::Union(node) => Some(node.fields.brace_token.span.open().byte_range().start),
        Node::Enum(node) => Some(node.brace_token.span.open().byte_range().start),
        Node::Trait(node) => Some(node.brace_token.span.open().byte_range().start),
        Node::Alias(_) => None,
        _ => node.body().map(|body| body.span().byte_range().start),
    };
    source.text[start..end.unwrap_or(node.range().end)].trim().to_owned()
}
