//! Finds what one file declares. Every function, method, type and trait outside test code is a unit, private ones too.
//! Which they are depends on this file alone: Poetics
//! also reads files by themselves, as they were at a commit.
use crate::source::{Source, is_test, range};
use crate::tree::bare;
use std::collections::HashSet;
use std::ops::Range;
use syn::{Attribute, Block, Ident, ImplItem, Item, ItemImpl, Signature, TraitItem, Type, Visibility};

/// The syntax of one declaration.
#[derive(Clone, Copy)]
pub enum Node<'a> {
    Function(&'a syn::ItemFn),
    Method(&'a syn::ImplItemFn, &'a ItemImpl),
    /// A trait's method with a body, which implementations may replace.
    Provided(&'a syn::TraitItemFn, &'a syn::ItemTrait),
    Struct(&'a syn::ItemStruct),
    Enum(&'a syn::ItemEnum),
    Union(&'a syn::ItemUnion),
    Trait(&'a syn::ItemTrait),
    Alias(&'a syn::ItemType),
}

impl<'a> Node<'a> {
    pub fn is_type(&self) -> bool {
        self.signature().is_none()
    }

    pub fn signature(&self) -> Option<&'a Signature> {
        match self {
            Node::Function(node) => Some(&node.sig),
            Node::Method(node, _) => Some(&node.sig),
            Node::Provided(node, _) => Some(&node.sig),
            _ => None,
        }
    }

    pub fn body(&self) -> Option<&'a Block> {
        match self {
            Node::Function(node) => Some(&node.block),
            Node::Method(node, _) => Some(&node.block),
            Node::Provided(node, _) => node.default.as_ref(),
            _ => None,
        }
    }

    pub fn attributes(&self) -> &'a [Attribute] {
        match self {
            Node::Function(node) => &node.attrs,
            Node::Method(node, _) => &node.attrs,
            Node::Provided(node, _) => &node.attrs,
            Node::Struct(node) => &node.attrs,
            Node::Enum(node) => &node.attrs,
            Node::Union(node) => &node.attrs,
            Node::Trait(node) => &node.attrs,
            Node::Alias(node) => &node.attrs,
        }
    }

    pub fn visibility(&self) -> Option<&'a Visibility> {
        match self {
            Node::Function(node) => Some(&node.vis),
            Node::Method(node, _) => Some(&node.vis),
            Node::Provided(..) => None,
            Node::Struct(node) => Some(&node.vis),
            Node::Enum(node) => Some(&node.vis),
            Node::Union(node) => Some(&node.vis),
            Node::Trait(node) => Some(&node.vis),
            Node::Alias(node) => Some(&node.vis),
        }
    }

    pub fn name(&self) -> &'a Ident {
        match self {
            Node::Function(node) => &node.sig.ident,
            Node::Method(node, _) => &node.sig.ident,
            Node::Provided(node, _) => &node.sig.ident,
            Node::Struct(node) => &node.ident,
            Node::Enum(node) => &node.ident,
            Node::Union(node) => &node.ident,
            Node::Trait(node) => &node.ident,
            Node::Alias(node) => &node.ident,
        }
    }

    pub fn range(&self) -> Range<usize> {
        match self {
            Node::Function(node) => range(node),
            Node::Method(node, _) => range(node),
            Node::Provided(node, _) => range(node),
            Node::Struct(node) => range(node),
            Node::Enum(node) => range(node),
            Node::Union(node) => range(node),
            Node::Trait(node) => range(node),
            Node::Alias(node) => range(node),
        }
    }
}

pub struct Declaration<'a> {
    pub node: Node<'a>,
    /// The inline modules it is in, such as `["imp"]`.
    pub module: Vec<String>,
    /// The name of its unit, such as `Canvas::draw`.
    pub unit: String,
    pub test: bool,
}

/// An `impl` block, for what it adds to its type.
pub struct Implementation<'a> {
    pub node: &'a ItemImpl,
    pub module: Vec<String>,
}

#[derive(Default)]
pub struct FileDeclarations<'a> {
    pub declarations: Vec<Declaration<'a>>,
    pub implementations: Vec<Implementation<'a>>,
    /// Every `use`, with the inline modules it is in.
    pub uses: Vec<(Vec<String>, &'a syn::ItemUse)>,
    /// `extern crate a as b`, which is a `use` of a crate: the new name and the old.
    pub crates: Vec<(Vec<String>, String, String)>,
    pub modules: Vec<Vec<String>>,
    /// Constants and statics, which are not units but hide other files' items of the same name.
    pub values: Vec<(Vec<String>, String)>,
    /// Whether test code calls a macro among its items, which may make tests.
    pub test_macros: bool,
    /// Macros defined in test code, whose bodies are the tests where they are called.
    pub test_rules: Vec<(Vec<String>, &'a syn::Macro)>,
}

/// The declarations outside test code.
pub fn scan(source: &Source) -> FileDeclarations<'_> {
    let mut found = FileDeclarations::default();
    if !is_test(&source.file.attrs) {
        Scanner { source, found: &mut found, tests: false, in_test: false }.items(&source.file.items, &mut Vec::new());
    }
    found
}

/// Every declaration, each marked with whether it is test code. `all` says that the whole file is.
pub fn scan_tests(source: &Source, all: bool) -> FileDeclarations<'_> {
    let mut found = FileDeclarations::default();
    Scanner { source, found: &mut found, tests: true, in_test: all || is_test(&source.file.attrs) }.items(&source.file.items, &mut Vec::new());
    found
}

struct Scanner<'a, 'b> {
    source: &'a Source,
    found: &'b mut FileDeclarations<'a>,
    /// Whether test code is read too.
    tests: bool,
    in_test: bool,
}

impl<'a> Scanner<'a, '_> {
    fn wants(&self, attributes: &[Attribute]) -> bool {
        self.tests || !is_test(attributes)
    }

    /// Reads the inside of something with these attributes.
    fn inside(&mut self, attributes: &[Attribute], read: impl FnOnce(&mut Self)) {
        let before = self.in_test;
        self.in_test |= is_test(attributes);
        read(self);
        self.in_test = before;
    }

    fn items(&mut self, items: &'a [Item], module: &mut Vec<String>) {
        for item in items {
            match item {
                Item::Fn(node) if self.wants(&node.attrs) => self.add(Node::Function(node), module),
                Item::Struct(node) if self.wants(&node.attrs) => self.add(Node::Struct(node), module),
                Item::Enum(node) if self.wants(&node.attrs) => self.add(Node::Enum(node), module),
                Item::Union(node) if self.wants(&node.attrs) => self.add(Node::Union(node), module),
                Item::Type(node) if self.wants(&node.attrs) => self.add(Node::Alias(node), module),
                Item::Trait(node) if self.wants(&node.attrs) => {
                    self.add(Node::Trait(node), module);
                    self.inside(&node.attrs, |scanner| {
                        for member in &node.items {
                            if let TraitItem::Fn(method) = member
                                && method.default.is_some()
                            {
                                let name = format!("{}::{}", bare(&node.ident), bare(&method.sig.ident));
                                scanner.declare(Node::Provided(method, node), module, name);
                            }
                        }
                    });
                }
                Item::Impl(node) if self.wants(&node.attrs) => self.inside(&node.attrs, |scanner| scanner.implementation(node, module)),
                Item::Mod(node) if self.wants(&node.attrs) => {
                    if let Some((_, items)) = &node.content {
                        module.push(bare(&node.ident));
                        self.found.modules.push(module.clone());
                        self.inside(&node.attrs, |scanner| scanner.items(items, module));
                        module.pop();
                    }
                }
                Item::Use(node) if self.wants(&node.attrs) => self.found.uses.push((module.clone(), node)),
                Item::ExternCrate(node) if self.wants(&node.attrs) => {
                    let name = bare(&node.ident);
                    let new = node.rename.as_ref().map_or_else(|| name.clone(), |(_, new)| bare(new));
                    self.found.crates.push((module.clone(), new, name));
                }
                Item::Const(node) => self.found.values.push((module.clone(), bare(&node.ident))),
                Item::Static(node) => self.found.values.push((module.clone(), bare(&node.ident))),
                Item::Macro(node) if node.ident.is_none() => self.found.test_macros |= self.in_test,
                Item::Macro(node) if node.ident.is_some() && (self.in_test || is_test(&node.attrs)) => self.found.test_rules.push((module.clone(), &node.mac)),
                _ => {}
            }
        }
    }

    fn add(&mut self, node: Node<'a>, module: &[String]) {
        self.declare(node, module, bare(node.name()));
    }

    fn declare(&mut self, node: Node<'a>, module: &[String], name: String) {
        let unit = module.iter().cloned().chain([name]).collect::<Vec<_>>().join("::");
        self.found.declarations.push(Declaration { node, module: module.to_vec(), unit, test: self.in_test || is_test(node.attributes()) });
    }

    fn implementation(&mut self, node: &'a ItemImpl, module: &[String]) {
        let prefix = self.prefix(node);
        for member in &node.items {
            if let ImplItem::Fn(method) = member
                && self.wants(&method.attrs)
            {
                self.declare(Node::Method(method, node), module, format!("{prefix}::{}", bare(&method.sig.ident)));
            }
        }
        self.found.implementations.push(Implementation { node, module: module.to_vec() });
    }

    /// `Canvas` for its own methods and `<Canvas as From<Size>>` for a trait's, as Rust itself writes them.
    fn prefix(&self, node: &ItemImpl) -> String {
        let named = |path: &syn::Path, arguments: bool| {
            let last = path.segments.last().expect("a path has a segment");
            let arguments = if arguments { self.source.compact(&last.arguments) } else { String::new() };
            format!("{}{arguments}", bare(&last.ident))
        };
        let parameters = type_parameters(&node.generics);
        let Some((not, path, _)) = &node.trait_ else {
            return type_path(&node.self_ty).map_or_else(|| self.source.compact(&*node.self_ty), |path| named(path, false));
        };
        let own = match type_path(&node.self_ty) {
            // `Vec<T>` is every `Vec`, but `Vec<Rect>` can have an implementation of its own.
            Some(path) => named(path, concrete(path, &parameters)),
            None => self.source.compact(&*node.self_ty),
        };
        format!("<{own} as {}{}>", if not.is_some() { "!" } else { "" }, named(path, true))
    }
}

pub fn type_parameters(generics: &syn::Generics) -> HashSet<String> {
    generics.type_params().map(|parameter| bare(&parameter.ident)).collect()
}

/// Whether a type has arguments other than the block's own parameters and lifetimes.
pub fn concrete(path: &syn::Path, parameters: &HashSet<String>) -> bool {
    let Some(syn::PathArguments::AngleBracketed(arguments)) = path.segments.last().map(|last| &last.arguments) else { return false };
    arguments.args.iter().any(|argument| match argument {
        syn::GenericArgument::Lifetime(_) => false,
        syn::GenericArgument::Type(Type::Path(only)) => !only.path.get_ident().is_some_and(|name| parameters.contains(&bare(name))),
        // `N` of `Matrix<N>` is parsed as a type, so a constant here is a value.
        _ => true,
    })
}

/// The path a type names, through parentheses.
pub fn type_path(of: &Type) -> Option<&syn::Path> {
    match of {
        Type::Path(path) if path.qself.is_none() => Some(&path.path),
        Type::Paren(inner) => type_path(&inner.elem),
        Type::Group(inner) => type_path(&inner.elem),
        _ => None,
    }
}
