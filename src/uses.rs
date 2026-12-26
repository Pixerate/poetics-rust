//! Finds what one unit uses, by walking its code with the names in scope. A use is a link only when one unit can be
//! meant; anything less certain is recorded with its reason instead.
use crate::declarations::{Node, type_path};
use crate::index::{Def, Found, FunctionId, Index, Member, ModuleId, Parameters, Ty, TypeId, UsePath, segments, use_paths};
use crate::protocol::{Edge, EdgeKind, Unresolved};
use crate::tree::bare;
use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use std::collections::{HashMap, HashSet};
use syn::parse::{Parse, ParseStream, Parser};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, FnArg, Item, Member as FieldName, Pat, Stmt, Token};

const MANY: &str = "more than one implementation could be meant";

#[derive(Default)]
struct Scope {
    /// Local variables, with their types where known.
    variables: HashMap<String, Option<Ty>>,
    /// Functions, types and the like declared inside the code.
    items: HashSet<String>,
    uses: Vec<(String, UsePath)>,
    globs: Vec<UsePath>,
}

pub struct UseFinder<'a, 'i> {
    index: &'i Index<'a>,
    keys: &'i [String],
    unit: usize,
    module: ModuleId,
    file: usize,
    own: Option<Ty>,
    parameters: Parameters,
    scopes: Vec<Scope>,
    pub edges: Vec<Edge>,
    pub unresolved: Vec<Unresolved>,
}

impl<'a, 'i> UseFinder<'a, 'i> {
    pub fn new(index: &'i Index<'a>, keys: &'i [String], unit: usize) -> Self {
        UseFinder { index, keys, unit, module: 0, file: 0, own: None, parameters: Parameters::new(), scopes: Vec::new(), edges: Vec::new(), unresolved: Vec::new() }
    }

    /// Reads one of the unit's declarations.
    pub fn read(&mut self, def: Def, node: Node<'a>) {
        (self.module, self.file, self.own) = match def {
            Def::Function(id) => (self.index.functions[id].module, self.index.functions[id].file, self.index.functions[id].own.clone()),
            Def::Type(id) => (self.index.types[id].module, self.index.types[id].file, Some(Ty::Is(id))),
            _ => return,
        };
        self.parameters = self.index.parameters_of(node, self.module, self.file);
        self.scopes = vec![Scope::default()];
        match node {
            Node::Function(node) => self.visit_item_fn(node),
            Node::Method(node, _) => self.visit_impl_item_fn(node),
            Node::Provided(node, _) => self.visit_trait_item_fn(node),
            Node::Struct(node) => self.visit_item_struct(node),
            Node::Enum(node) => self.visit_item_enum(node),
            Node::Union(node) => self.visit_item_union(node),
            Node::Alias(node) => self.visit_item_type(node),
            Node::Trait(node) => {
                self.visit_generics(&node.generics);
                for item in &node.items {
                    match item {
                        // Methods with a body are units of their own.
                        syn::TraitItem::Fn(method) => self.visit_signature(&method.sig),
                        item => self.visit_trait_item(item),
                    }
                }
            }
        }
    }

    /// Reads the calls in the body of a macro's definition. It is not Rust until it is called, so only names that are
    /// called as they stand, such as `area(` or `Pen::new(`, are read.
    pub fn read_rules(&mut self, module: ModuleId, file: usize, tokens: TokenStream) {
        (self.module, self.file, self.scopes) = (module, file, vec![Scope::default()]);
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let is = |at: usize, of: char| matches!(tokens.get(at), Some(TokenTree::Punct(found)) if found.as_char() == of);
        let mut i = 0;
        while i < tokens.len() {
            match &tokens[i] {
                TokenTree::Group(group) => self.read_rules(module, file, group.stream()),
                TokenTree::Ident(first) => {
                    let before = i.checked_sub(1);
                    let mut names = vec![first.clone()];
                    while is(i + 1, ':')
                        && is(i + 2, ':')
                        && let Some(TokenTree::Ident(next)) = tokens.get(i + 3)
                    {
                        names.push(next.clone());
                        i += 3;
                    }
                    let called = matches!(tokens.get(i + 1), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis);
                    let whole = !before.is_some_and(|at| is(at, '.') || is(at, '$') || is(at, ':') || matches!(&tokens[at], TokenTree::Ident(word) if word == "fn"));
                    if called && whole {
                        let segments = names.into_iter().map(syn::PathSegment::from).collect();
                        self.path(&syn::Path { leading_colon: None, segments }, true);
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    pub fn conforms(&mut self, traits: &[TypeId]) {
        for id in traits {
            self.link(self.index.types[*id].unit, EdgeKind::ConformsTo);
        }
    }

    fn link(&mut self, unit: usize, kind: EdgeKind) {
        if unit == self.unit {
            return;
        }
        let edge = Edge { to: self.keys[unit].clone(), kind, resolution: "name" };
        if !self.edges.contains(&edge) {
            self.edges.push(edge);
        }
    }

    fn miss(&mut self, kind: EdgeKind, name: &str, reason: String, at: Span) {
        let use_ = Unresolved { kind, line: at.start().line, name: name.to_owned(), reason };
        if !self.unresolved.contains(&use_) {
            self.unresolved.push(use_);
        }
    }

    fn scoped(&mut self, body: impl FnOnce(&mut Self)) {
        self.scopes.push(Scope::default());
        body(self);
        self.scopes.pop();
    }

    fn declare(&mut self, name: String, ty: Option<Ty>) {
        self.scopes.last_mut().expect("a scope is open").variables.insert(name, ty);
    }

    fn local(&self, name: &str) -> Option<&Option<Ty>> {
        self.scopes.iter().rev().find_map(|scope| scope.variables.get(name))
    }

    fn resolve(&self, path: &UsePath, value: bool) -> Found {
        let Some(first) = path.path.first() else { return Found::None };
        if !path.global {
            if first == "Self" {
                return match (&self.own, path.path.len()) {
                    (Some(Ty::Is(id)), 1) => Found::One(Def::Type(*id)),
                    (Some(own), 2) => self.on(own, &path.path[1]),
                    _ => Found::One(Def::Other),
                };
            }
            if self.parameters.contains_key(first) {
                return match (self.parameters[first].as_ref(), path.path.get(1)) {
                    (Some(bound), Some(name)) => self.on(bound, name),
                    _ => Found::One(Def::Other),
                };
            }
            for scope in self.scopes.iter().rev() {
                if scope.items.contains(first) {
                    return Found::One(Def::Other);
                }
                if let Some((_, to)) = scope.uses.iter().find(|(name, to)| name == first && to.path != [name.clone()]) {
                    let full = UsePath { path: to.path.iter().chain(&path.path[1..]).cloned().collect(), global: to.global };
                    return self.index.resolve(self.module, self.file, &full, value);
                }
            }
            let found = self.index.resolve(self.module, self.file, path, value);
            if !matches!(found, Found::None) {
                return found;
            }
            for to in self.scopes.iter().rev().flat_map(|scope| &scope.globs) {
                let full = UsePath { path: to.path.iter().chain(&path.path).cloned().collect(), global: to.global };
                match self.index.resolve(self.module, self.file, &full, value) {
                    Found::None | Found::One(Def::Part(_) | Def::Other) => {}
                    found => return found,
                }
            }
            return Found::None;
        }
        self.index.resolve(self.module, self.file, path, value)
    }

    /// `Self::name` or `T::name`.
    fn on(&self, ty: &Ty, name: &str) -> Found {
        match (self.index.member(ty, name), ty) {
            (Member::Function(functions), _) if functions.len() == 1 => Found::One(Def::Function(functions[0])),
            (Member::Function(_) | Member::OneOfMany, _) => Found::Several,
            (_, Ty::Is(id)) => Found::One(Def::Part(*id)),
            _ => Found::One(Def::Other),
        }
    }

    /// Records what a path names, and the types on the way to it.
    fn path(&mut self, path: &syn::Path, value: bool) -> Option<Def> {
        let full = segments(path);
        if full.path.len() == 1 && !full.global && value && self.local(&full.path[0]).is_some() {
            return None;
        }
        for length in 1..=full.path.len() {
            let last = length == full.path.len();
            let part = UsePath { path: full.path[..length].to_vec(), global: full.global };
            let name = &full.path[length - 1];
            let at = path.segments[length - 1].ident.span();
            match self.resolve(&part, last && value) {
                Found::One(Def::Type(id)) => {
                    // A method's owner already says what `Self` is.
                    if name != "Self" {
                        self.link(self.index.types[id].unit, EdgeKind::ReferencesType);
                    }
                    if last {
                        return Some(Def::Type(id));
                    }
                    if let Node::Trait(node) = self.index.types[id].node
                        && node.items.iter().any(|item| matches!(item, syn::TraitItem::Fn(method) if method.sig.ident == full.path[length]))
                    {
                        self.dynamic(id, &full.path[length], at);
                        return None;
                    }
                }
                Found::One(def @ Def::Part(id)) => {
                    if full.path[0] != "Self" {
                        self.link(self.index.types[id].unit, EdgeKind::ReferencesType);
                    }
                    return Some(def);
                }
                Found::One(def @ Def::Function(id)) => {
                    self.link(self.index.functions[id].unit, EdgeKind::Calls);
                    return last.then_some(def);
                }
                Found::Several => {
                    self.miss(
                        if value { EdgeKind::Calls } else { EdgeKind::ReferencesType },
                        name,
                        if value && length > 1 { MANY.to_owned() } else { format!("more than one unit is named {name}") },
                        at,
                    );
                    return None;
                }
                Found::One(Def::Module(_)) => {}
                Found::One(Def::Other) | Found::None => {
                    // `T::draw`, where T is a type parameter or a trait's own Self.
                    let bound = if full.path[0] == "Self" { self.own.clone() } else { self.parameters.get(&full.path[0]).cloned().flatten() };
                    if let (Some(bound @ Ty::Bound(_)), Some(method)) = (bound, full.path.get(1))
                        && let Member::Dynamic(of) = self.index.member(&bound, method)
                    {
                        self.dynamic(of, method, at);
                    }
                    return None;
                }
            }
        }
        None
    }

    fn dynamic(&mut self, of: TypeId, name: &str, at: Span) {
        let owner = bare(self.index.types[of].node.name());
        self.miss(EdgeKind::Calls, name, format!("{owner} declares it, and any type with that trait can have its own"), at);
    }

    /// Records a method call, and says what it calls when that is known.
    fn method(&mut self, receiver: Option<Ty>, name: &str, arguments: usize, at: Span) {
        if let Some(ty) = &receiver {
            match self.index.member(ty, name) {
                Member::Function(functions) if functions.len() == 1 => return self.link(self.index.functions[functions[0]].unit, EdgeKind::Calls),
                Member::Function(_) => return self.miss(EdgeKind::Calls, name, format!("more than one unit is named {name}"), at),
                Member::OneOfMany => return self.miss(EdgeKind::Calls, name, MANY.to_owned(), at),
                Member::Dynamic(of) => return self.dynamic(of, name, at),
                Member::None => {}
            }
            // The library's own types have only its methods, unless a trait here adds to them.
            if !matches!(ty, Ty::Is(_) | Ty::Bound(_)) {
                return;
            }
        }
        if let Some(reason) = self.index.unknown_method(name, arguments) {
            self.miss(EdgeKind::Calls, name, reason, at);
        }
    }

    fn written(&self, of: &syn::Type) -> Option<Ty> {
        if let Some(name) = type_path(of).and_then(|path| path.segments.first()).map(|first| bare(&first.ident))
            && self.scopes.iter().any(|scope| scope.items.contains(&name) || scope.uses.iter().any(|(used, _)| *used == name))
        {
            return type_path(of).and_then(|path| match self.resolve(&segments(path), false) {
                Found::One(Def::Type(id)) => Some(Ty::Is(id)),
                _ => None,
            });
        }
        self.index.ty(of, self.module, self.file, self.own.as_ref(), &self.parameters)
    }

    fn value_of(&self, def: Def) -> Option<Ty> {
        match def {
            Def::Type(id) | Def::Part(id) => Some(Ty::Is(id)),
            _ => None,
        }
    }

    /// What the source says about an expression's type.
    fn ty(&self, expression: &Expr) -> Option<Ty> {
        match expression {
            Expr::Paren(inner) => self.ty(&inner.expr),
            Expr::Group(inner) => self.ty(&inner.expr),
            Expr::Reference(inner) => self.ty(&inner.expr),
            Expr::Unary(inner) if matches!(inner.op, syn::UnOp::Deref(_)) => self.ty(&inner.expr),
            Expr::Await(inner) => self.ty(&inner.base),
            Expr::Try(inner) => match self.ty(&inner.expr)? {
                Ty::Holds(held) => Some(*held),
                _ => None,
            },
            Expr::Cast(cast) => self.written(&cast.ty),
            Expr::Path(path) if path.qself.is_none() => {
                if let Some(name) = path.path.get_ident().map(bare) {
                    if name == "self" {
                        return self.own.clone();
                    }
                    if let Some(ty) = self.local(&name) {
                        return ty.clone();
                    }
                }
                match self.resolve(&segments(&path.path), true) {
                    Found::One(def) => self.value_of(def),
                    _ => None,
                }
            }
            Expr::Struct(made) => match self.resolve(&segments(&made.path), false) {
                Found::One(def) => self.value_of(def),
                _ => None,
            },
            Expr::Field(field) => {
                let name = match &field.member {
                    FieldName::Named(name) => bare(name),
                    FieldName::Unnamed(place) => place.index.to_string(),
                };
                self.index.field(&self.ty(&field.base)?, &name)
            }
            Expr::Index(index) => match self.ty(&index.expr)? {
                // A range of a list is a list.
                Ty::Many(each) if !matches!(*index.index, Expr::Range(_)) => Some(*each),
                many @ Ty::Many(_) => Some(many),
                _ => None,
            },
            Expr::Call(call) => {
                let Expr::Path(path) = &*call.func else { return None };
                let name = path.path.segments.last().map(|last| bare(&last.ident))?;
                if path.path.get_ident().is_some() && (name == "Some" || name == "Ok") {
                    return self.ty(call.args.first()?).map(|ty| Ty::Holds(ty.into()));
                }
                if path.qself.is_some() || path.path.get_ident().is_some_and(|name| self.local(&bare(name)).is_some()) {
                    return None;
                }
                match self.resolve(&segments(&path.path), true) {
                    Found::One(Def::Function(id)) => self.returned(id, None),
                    Found::One(def @ Def::Type(_)) => self.value_of(def),
                    Found::One(Def::Part(id)) => {
                        matches!(self.index.types[id].node, Node::Enum(node) if node.variants.iter().any(|variant| variant.ident == name)).then_some(Ty::Is(id))
                    }
                    // `Arc::new(value)` is as good as the value.
                    Found::None | Found::One(Def::Other) if name == "new" && path.path.segments.len() > 1 => {
                        let ty = self.ty(call.args.first()?)?;
                        match path.path.segments[path.path.segments.len() - 2].ident.to_string().as_str() {
                            "Box" | "Rc" | "Arc" => Some(ty),
                            "Mutex" | "RwLock" | "RefCell" => Some(Ty::Guards(ty.into())),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            Expr::MethodCall(call) => {
                let receiver = self.ty(&call.receiver)?;
                let name = bare(&call.method);
                match (&receiver, name.as_str()) {
                    (_, "clone" | "as_ref" | "as_mut" | "to_owned" | "borrow" | "borrow_mut" | "by_ref" | "into_inner" | "as_deref" | "as_deref_mut")
                        if !matches!(self.index.member(&receiver, &name), Member::Function(_)) =>
                    {
                        match receiver {
                            Ty::Guards(held) => Some(*held),
                            other => Some(other),
                        }
                    }
                    (Ty::Holds(held), "unwrap" | "expect" | "unwrap_or_default" | "unwrap_or" | "unwrap_or_else") => Some((**held).clone()),
                    (Ty::Holds(_), "ok" | "ok_or" | "ok_or_else" | "map_err" | "take" | "or_else" | "context" | "with_context" | "filter" | "cloned" | "copied") => Some(receiver),
                    (Ty::Guards(held), "lock" | "read" | "write") => Some(Ty::Holds(held.clone())),
                    (Ty::Many(_), "iter" | "iter_mut" | "into_iter" | "rev" | "filter" | "skip" | "take" | "cloned" | "copied" | "drain" | "chain" | "peekable") => Some(receiver),
                    (Ty::Many(each), "first" | "last" | "get" | "get_mut" | "next" | "pop" | "find" | "first_mut" | "last_mut" | "peek" | "pop_front" | "pop_back" | "nth") => {
                        Some(Ty::Holds(each.clone()))
                    }
                    _ => match self.index.member(&receiver, &name) {
                        Member::Function(functions) if functions.len() == 1 => self.returned(functions[0], Some(&receiver)),
                        _ => None,
                    },
                }
            }
            _ => None,
        }
    }

    /// What a function returns. A method a trait provides returns `Self` as the type it is called on.
    fn returned(&self, id: FunctionId, receiver: Option<&Ty>) -> Option<Ty> {
        let ty = self.index.returned(id)?;
        let provided = matches!(self.index.functions[id].node, Node::Provided(..)) && Some(&ty) == self.index.functions[id].own.as_ref();
        if provided { receiver.cloned() } else { Some(ty) }
    }

    /// Declares the names a pattern binds, giving them types where the pattern's own is known.
    fn bind(&mut self, pattern: &Pat, ty: Option<Ty>) {
        match pattern {
            Pat::Ident(name) => {
                let text = bare(&name.ident);
                // `None` and constants are written like names, but by convention names are not capitalised.
                if name.subpat.is_none() && name.by_ref.is_none() && text.starts_with(char::is_uppercase) {
                    self.path(&syn::Path::from(name.ident.clone()), true);
                    return;
                }
                if let Some((_, inner)) = &name.subpat {
                    self.bind(inner, ty.clone());
                }
                self.declare(text, ty);
            }
            Pat::Type(typed) => {
                self.visit_type(&typed.ty);
                let ty = self.written(&typed.ty);
                self.bind(&typed.pat, ty);
            }
            Pat::Reference(inner) => self.bind(&inner.pat, ty),
            Pat::Paren(inner) => self.bind(&inner.pat, ty),
            Pat::Or(cases) => cases.cases.iter().for_each(|case| self.bind(case, ty.clone())),
            Pat::Tuple(parts) => parts.elems.iter().for_each(|part| self.bind(part, None)),
            Pat::Slice(parts) => {
                let each = if let Some(Ty::Many(each)) = ty { Some(*each) } else { None };
                parts.elems.iter().for_each(|part| self.bind(part, if matches!(part, Pat::Ident(name) if name.subpat.is_some()) { None } else { each.clone() }));
            }
            Pat::TupleStruct(parts) => {
                let def = self.path(&parts.path, true);
                let held = match (&ty, parts.path.segments.last().map(|last| bare(&last.ident)).as_deref()) {
                    (Some(Ty::Holds(held)), Some("Some" | "Ok")) => Some((**held).clone()),
                    _ => None,
                };
                for (i, part) in parts.elems.iter().enumerate() {
                    let ty = held.clone().or_else(|| self.field_of(def, &parts.path, &i.to_string()));
                    self.bind(part, ty);
                }
            }
            Pat::Struct(parts) => {
                let def = self.path(&parts.path, false);
                for field in &parts.fields {
                    let name = match &field.member {
                        FieldName::Named(name) => bare(name),
                        FieldName::Unnamed(place) => place.index.to_string(),
                    };
                    let ty = self.field_of(def, &parts.path, &name);
                    self.bind(&field.pat, ty);
                }
            }
            Pat::Path(path) => {
                self.path(&path.path, true);
            }
            Pat::Macro(inner) => self.visit_macro(&inner.mac),
            _ => {}
        }
    }

    /// The type of a field of the struct or the variant a pattern names.
    fn field_of(&self, def: Option<Def>, path: &syn::Path, name: &str) -> Option<Ty> {
        match def? {
            Def::Type(id) => self.index.field(&Ty::Is(id), name),
            Def::Part(id) => {
                let info = &self.index.types[id];
                let Node::Enum(node) = info.node else { return None };
                let last = &path.segments.last()?.ident;
                let variant = node.variants.iter().find(|variant| variant.ident == *last)?;
                let field = variant.fields.iter().enumerate().find(|(i, field)| field.ident.as_ref().map_or_else(|| i.to_string(), bare) == name)?.1;
                self.index.ty(&field.ty, info.module, info.file, Some(&Ty::Is(id)), &self.index.parameters_of(info.node, info.module, info.file))
            }
            _ => None,
        }
    }

    fn inputs<'b>(&mut self, inputs: impl IntoIterator<Item = &'b FnArg>) {
        for input in inputs {
            if let FnArg::Typed(typed) = input {
                let ty = self.written(&typed.ty);
                self.bind(&typed.pat, ty);
            }
        }
    }

    fn function(&mut self, signature: &syn::Signature, body: Option<&syn::Block>) {
        let before = self.parameters.clone();
        self.index.parameters(&signature.generics, self.module, self.file, &mut self.parameters);
        self.visit_signature(signature);
        self.scoped(|finder| {
            finder.inputs(&signature.inputs);
            if let Some(body) = body {
                finder.visit_block(body);
            }
        });
        self.parameters = before;
    }

    /// Names for what a block declares, which its code can use from the start.
    fn hoist(&mut self, item: &Item) {
        let scope = self.scopes.last_mut().expect("a scope is open");
        let name = match item {
            Item::Fn(node) => &node.sig.ident,
            Item::Struct(node) => &node.ident,
            Item::Enum(node) => &node.ident,
            Item::Trait(node) => &node.ident,
            Item::Type(node) => &node.ident,
            Item::Const(node) => &node.ident,
            Item::Static(node) => &node.ident,
            Item::Use(node) => {
                let (names, globs) = use_paths(node);
                scope.uses.extend(names);
                scope.globs.extend(globs);
                return;
            }
            _ => return,
        };
        scope.items.insert(bare(name));
    }
}

/// The arguments of a macro that takes expressions, such as `format!`. Others are not read.
struct Arguments(Vec<Expr>);

impl Parse for Arguments {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut out = Vec::new();
        while !input.is_empty() {
            // `name = value` in a format string's arguments: the name is not a variable.
            if input.peek(syn::Ident) && input.peek2(Token![=]) && !input.peek2(Token![==]) {
                input.parse::<syn::Ident>()?;
                input.parse::<Token![=]>()?;
            }
            out.push(input.parse()?);
            if !input.is_empty() && input.parse::<Option<Token![,]>>()?.is_none() {
                input.parse::<Token![;]>()?;
            }
        }
        Ok(Arguments(out))
    }
}

impl<'ast> Visit<'ast> for UseFinder<'_, '_> {
    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}
    fn visit_visibility(&mut self, _: &'ast syn::Visibility) {}
    fn visit_item_use(&mut self, _: &'ast syn::ItemUse) {}

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.function(&node.sig, Some(&node.block));
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.function(&node.sig, Some(&node.block));
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        self.function(&node.sig, node.default.as_ref());
    }

    // An implementation written inside a function is of a type whose members are not looked up.
    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        let own = self.own.take();
        visit::visit_item_impl(self, node);
        self.own = own;
    }

    fn visit_signature(&mut self, node: &'ast syn::Signature) {
        self.visit_generics(&node.generics);
        for input in &node.inputs {
            if let FnArg::Typed(typed) = input {
                self.visit_type(&typed.ty);
            }
        }
        self.visit_return_type(&node.output);
    }

    fn visit_block(&mut self, node: &'ast syn::Block) {
        self.scoped(|finder| {
            for statement in &node.stmts {
                if let Stmt::Item(item) = statement {
                    finder.hoist(item);
                }
            }
            visit::visit_block(finder, node);
        });
    }

    fn visit_local(&mut self, node: &'ast syn::Local) {
        let mut ty = None;
        if let Some(value) = &node.init {
            self.visit_expr(&value.expr);
            if let Some((_, other)) = &value.diverge {
                self.visit_expr(other);
            }
            ty = self.ty(&value.expr);
        }
        self.bind(&node.pat, ty);
    }

    fn visit_expr_let(&mut self, node: &'ast syn::ExprLet) {
        self.visit_expr(&node.expr);
        let ty = self.ty(&node.expr);
        self.bind(&node.pat, ty);
    }

    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        self.scoped(|finder| {
            finder.visit_expr(&node.cond);
            finder.visit_block(&node.then_branch);
        });
        if let Some((_, other)) = &node.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.scoped(|finder| visit::visit_expr_while(finder, node));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.visit_expr(&node.expr);
        let each = if let Some(Ty::Many(each)) = self.ty(&node.expr) { Some(*each) } else { None };
        self.scoped(|finder| {
            finder.bind(&node.pat, each);
            finder.visit_block(&node.body);
        });
    }

    fn visit_expr_match(&mut self, node: &'ast syn::ExprMatch) {
        self.visit_expr(&node.expr);
        let ty = self.ty(&node.expr);
        for arm in &node.arms {
            self.scoped(|finder| {
                finder.bind(&arm.pat, ty.clone());
                if let Some((_, guard)) = &arm.guard {
                    finder.visit_expr(guard);
                }
                finder.visit_expr(&arm.body);
            });
        }
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        self.scoped(|finder| {
            node.inputs.iter().for_each(|input| finder.bind(input, None));
            finder.visit_return_type(&node.output);
            finder.visit_expr(&node.body);
        });
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        self.visit_expr(&node.receiver);
        let receiver = self.ty(&node.receiver);
        self.method(receiver, &bare(&node.method), node.args.len(), node.method.span());
        if let Some(generics) = &node.turbofish {
            self.visit_angle_bracketed_generic_arguments(generics);
        }
        node.args.iter().for_each(|argument| self.visit_expr(argument));
    }

    fn visit_expr_path(&mut self, node: &'ast syn::ExprPath) {
        if let Some(own) = &node.qself {
            self.visit_type(&own.ty);
            // `<Canvas as Shape>::draw` names one implementation.
            let ty = self.written(&own.ty);
            if let Some(name) = node.path.segments.last().map(|last| bare(&last.ident)) {
                match ty.map(|ty| self.index.member(&ty, &name)) {
                    Some(Member::Function(functions)) if functions.len() == 1 => self.link(self.index.functions[functions[0]].unit, EdgeKind::Calls),
                    Some(Member::Dynamic(of)) => self.dynamic(of, &name, node.path.span()),
                    _ => {}
                }
            }
        } else {
            self.path(&node.path, true);
        }
        node.path.segments.iter().for_each(|segment| self.visit_path_arguments(&segment.arguments));
    }

    fn visit_expr_struct(&mut self, node: &'ast syn::ExprStruct) {
        self.visit_path(&node.path);
        node.fields.iter().for_each(|field| self.visit_expr(&field.expr));
        if let Some(rest) = &node.rest {
            self.visit_expr(rest);
        }
    }

    /// Paths of types, of traits in bounds and of struct literals.
    fn visit_path(&mut self, node: &'ast syn::Path) {
        self.path(node, false);
        node.segments.iter().for_each(|segment| self.visit_path_arguments(&segment.arguments));
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        if let Ok(Arguments(arguments)) = syn::parse2(node.tokens.clone()) {
            arguments.iter().for_each(|argument| self.visit_expr(argument));
        } else if node.path.segments.last().is_some_and(|last| last.ident == "matches") {
            let parts = |input: ParseStream| {
                let value: Expr = input.parse()?;
                input.parse::<Token![,]>()?;
                let pattern = Pat::parse_multi_with_leading_vert(input)?;
                let guard = if input.parse::<Option<Token![if]>>()?.is_some() { Some(input.parse::<Expr>()?) } else { None };
                input.parse::<Option<Token![,]>>()?;
                Ok((value, pattern, guard))
            };
            if let Ok((value, pattern, guard)) = Parser::parse2(parts, node.tokens.clone()) {
                self.visit_expr(&value);
                let ty = self.ty(&value);
                self.scoped(|finder| {
                    finder.bind(&pattern, ty);
                    if let Some(guard) = &guard {
                        finder.visit_expr(guard);
                    }
                });
            }
        }
    }
}
