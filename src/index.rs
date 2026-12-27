//! The batch's names: its crates, modules, types and functions, looked up as Rust does. Nothing here reaches a hash of
//! a unit's content, so what cannot be known (a crate's real name, a `#[path]`) costs only links.
use crate::declarations::{FileDeclarations, Node, concrete, type_parameters, type_path};
use crate::source::Source;
use crate::tree::bare;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path as FilePath;
use syn::{GenericArgument, GenericParam, Generics, PathArguments, Type, TypeParamBound, UseTree};

pub type ModuleId = usize;
pub type TypeId = usize;
pub type FunctionId = usize;

/// A name in a module or a path to one: what it stands for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Def {
    Module(ModuleId),
    Type(TypeId),
    /// An enum's variant, or another member that is part of its type.
    Part(TypeId),
    Function(FunctionId),
    /// Something that is known and is not a unit, such as a constant.
    Other,
}

#[derive(Clone, Copy)]
pub enum Found {
    None,
    One(Def),
    Several,
}

#[derive(Default)]
pub struct Module {
    parent: Option<ModuleId>,
    root: ModuleId,
    children: HashMap<String, ModuleId>,
    names: HashMap<String, Vec<Def>>,
    uses: HashMap<String, Vec<UsePath>>,
    globs: Vec<UsePath>,
}

#[derive(Clone)]
pub struct UsePath {
    pub path: Vec<String>,
    /// Written with a leading `::`, so it starts at a crate.
    pub global: bool,
}

pub struct TypeInfo<'a> {
    pub node: Node<'a>,
    pub unit: usize,
    pub module: ModuleId,
    pub file: usize,
    pub traits: Vec<TypeId>,
    /// Its own methods, then its traits'.
    methods: HashMap<String, (Vec<FunctionId>, Vec<FunctionId>)>,
}

pub struct FunctionInfo<'a> {
    pub node: Node<'a>,
    pub unit: usize,
    pub module: ModuleId,
    pub file: usize,
    pub own: Option<Ty>,
}

/// A type as far as the source says, seen through references and smart pointers.
#[derive(Clone, PartialEq, Debug)]
pub enum Ty {
    Is(TypeId),
    /// Some type with these traits: a parameter, `impl Trait` or `dyn Trait`.
    Bound(Vec<TypeId>),
    /// `Option` and `Result`, by what they hold.
    Holds(Box<Ty>),
    /// A list or an iterator, by its elements.
    Many(Box<Ty>),
    /// `Mutex`, `RefCell` and the like, by what they guard.
    Guards(Box<Ty>),
}

pub enum Member {
    Function(Vec<FunctionId>),
    /// A method of a trait such as `From<Size>`, which a type can have many times, some of them written by macros.
    OneOfMany,
    /// A trait's method on a value whose type could have its own.
    Dynamic(TypeId),
    None,
}

pub struct Index<'a> {
    pub modules: Vec<Module>,
    pub types: Vec<TypeInfo<'a>>,
    pub functions: Vec<FunctionInfo<'a>>,
    crates: HashMap<String, Vec<ModuleId>>,
    /// What a crate calls others in its manifest, as in `tui = { package = "helix-tui" }`, by the root of that crate.
    renamed: HashMap<ModuleId, HashMap<String, String>>,
    /// Units' methods by name, for telling an unknown call from one that cannot be to a unit.
    methods: HashMap<String, Vec<FunctionId>>,
    /// The module each file is.
    tops: Vec<ModuleId>,
    lookups: RefCell<Lookups>,
}

/// Which name is looked up: in which module, from which file, and whether a function is preferred.
type Query = (ModuleId, usize, String, bool);

/// Modules that take everything from each other (`use super::*`) reach a name by very many ways, so no lookup is made
/// twice. What is found inside a cycle can be incomplete, so only the outermost answers outlive their lookup.
#[derive(Default)]
struct Lookups {
    known: HashMap<Query, Found>,
    /// None while the answer is being worked out.
    current: HashMap<Query, Option<Found>>,
}

/// The type an implementation is of, and its trait, where they are in the batch.
type Implemented = (Option<TypeId>, Option<TypeId>);

/// The index, and for each file what its declarations and its implementations are in it.
type Built<'a> = (Index<'a>, Vec<Vec<Option<Def>>>, Vec<Vec<Implemented>>);

/// The type parameters in scope, by name.
pub type Parameters = HashMap<String, Option<Ty>>;

const DEPTH: usize = 12;

impl<'a> Index<'a> {
    /// `unit_of` gives the unit of each file's declarations. Also returns the function each declaration is, and the type
    /// and trait of each implementation.
    pub fn new(root: &str, sources: &[Source], found: &[FileDeclarations<'a>], unit_of: &[Vec<usize>]) -> Built<'a> {
        let mut index = Index {
            modules: Vec::new(),
            types: Vec::new(),
            functions: Vec::new(),
            crates: HashMap::new(),
            renamed: HashMap::new(),
            methods: HashMap::new(),
            tops: Vec::new(),
            lookups: RefCell::default(),
        };
        let tops = index.place(root, sources);
        for (file, declared) in found.iter().enumerate() {
            for module in &declared.modules {
                index.child(tops[file], module);
            }
            for (module, name) in &declared.values {
                let at = index.child(tops[file], module);
                index.modules[at].names.entry(name.clone()).or_default().push(Def::Other);
            }
            for (module, new, name) in &declared.crates {
                let at = index.child(tops[file], module);
                index.modules[at].uses.entry(new.clone()).or_default().push(UsePath { path: vec![name.clone()], global: true });
            }
            for (module, node) in &declared.uses {
                let at = index.child(tops[file], module);
                let (names, globs) = use_paths(node);
                for (name, path) in names {
                    index.modules[at].uses.entry(name).or_default().push(path);
                }
                index.modules[at].globs.extend(globs);
            }
        }
        let mut defs: Vec<Vec<Option<Def>>> = found.iter().map(|declared| vec![None; declared.declarations.len()]).collect();
        // Types first, as methods belong to them.
        for (file, declared) in found.iter().enumerate() {
            for (i, declaration) in declared.declarations.iter().enumerate().filter(|(_, declaration)| declaration.node.is_type()) {
                let module = index.child(tops[file], &declaration.module);
                let name = bare(declaration.node.name());
                let unit = unit_of[file][i];
                // Branches of `#[cfg]` that declare one type are one type here too.
                let same = index.modules[module].names.get(&name).into_iter().flatten().find_map(|def| match def {
                    Def::Type(id) if index.types[*id].file == file => Some(*id),
                    _ => None,
                });
                let id = same.unwrap_or(index.types.len());
                if same.is_none() {
                    index.types.push(TypeInfo { node: declaration.node, unit, module, file, traits: Vec::new(), methods: HashMap::new() });
                    index.modules[module].names.entry(name).or_default().push(Def::Type(id));
                }
                defs[file][i] = Some(Def::Type(id));
            }
        }
        let mut implemented = Vec::new();
        for (file, declared) in found.iter().enumerate() {
            let mut of_file = Vec::new();
            for block in &declared.implementations {
                let module = index.child(tops[file], &block.module);
                let own = type_path(&block.node.self_ty).and_then(|path| index.type_at(module, file, path));
                let of_trait = block.node.trait_.as_ref().and_then(|(_, path, _)| index.type_at(module, file, path));
                if let (Some(own), Some(of_trait)) = (own, of_trait)
                    && !index.types[own].traits.contains(&of_trait)
                {
                    index.types[own].traits.push(of_trait);
                }
                of_file.push((own, of_trait));
            }
            implemented.push(of_file);
        }
        for id in 0..index.types.len() {
            if let Node::Trait(node) = index.types[id].node {
                let supers = index.bounds(node.supertraits.iter(), index.types[id].module, index.types[id].file);
                index.types[id].traits.extend(supers);
            }
        }
        for (file, declared) in found.iter().enumerate() {
            for (i, declaration) in declared.declarations.iter().enumerate().filter(|(_, declaration)| !declaration.node.is_type()) {
                let module = index.child(tops[file], &declaration.module);
                let name = bare(declaration.node.name());
                let id = index.functions.len();
                let mut own = None;
                let mut of_known_trait = false;
                match declaration.node {
                    Node::Method(_, block) => {
                        let position = declared.implementations.iter().position(|found| std::ptr::eq(found.node, block)).expect("a method's block was found");
                        own = implemented[file][position].0.map(Ty::Is);
                        of_known_trait = implemented[file][position].1.is_some();
                        if let Some(Ty::Is(own)) = own {
                            let methods = index.types[own].methods.entry(name.clone()).or_default();
                            if block.trait_.is_some() { methods.1.push(id) } else { methods.0.push(id) }
                        }
                    }
                    Node::Provided(_, node) => {
                        if let Some(Def::Type(owner)) =
                            index.modules[module].names.get(&bare(&node.ident)).into_iter().flatten().find(|def| matches!(def, Def::Type(id) if index.types[*id].file == file))
                        {
                            own = Some(Ty::Bound(vec![*owner]));
                            index.types[*owner].methods.entry(name.clone()).or_default().0.push(id);
                        }
                    }
                    _ => index.modules[module].names.entry(name.clone()).or_default().push(Def::Function(id)),
                }
                let unit = unit_of[file][i];
                // `clone` or `next` on an unknown value is nearly always some other crate's, so it is not worth reporting.
                let foreign = matches!(declaration.node, Node::Method(_, block) if block.trait_.is_some() && !of_known_trait);
                if !foreign && declaration.node.signature().is_some_and(|signature| signature.receiver().is_some()) {
                    index.methods.entry(name).or_default().push(id);
                }
                index.functions.push(FunctionInfo { node: declaration.node, unit, module, file, own });
                defs[file][i] = Some(Def::Function(id));
            }
        }
        // Some of these were made before every name was known.
        index.lookups.take();
        index.tops = tops;
        (index, defs, implemented)
    }

    /// Gives each file its module. A crate starts at a `lib.rs` or `main.rs`, and `src/bin/` holds a crate in each file.
    fn place(&mut self, root: &str, sources: &[Source]) -> Vec<ModuleId> {
        let split = |path: &str| path.rsplit_once('/').map_or((String::new(), path.to_owned()), |(folder, name)| (folder.to_owned(), name.to_owned()));
        let starts: HashSet<String> =
            sources.iter().map(|source| split(&source.path)).filter(|(_, name)| name == "lib.rs" || name == "main.rs").map(|(folder, _)| folder).collect();
        let mut roots: HashMap<String, ModuleId> = HashMap::new();
        let mut out = Vec::new();
        for source in sources {
            let (folder, name) = split(&source.path);
            let stem = name.trim_end_matches(".rs").to_owned();
            let mut at = Some(folder.as_str());
            while let Some(here) = at
                && !starts.contains(here)
            {
                at = if here.is_empty() { None } else { Some(here.rsplit_once('/').map_or("", |(outer, _)| outer)) };
            }
            let is_binary = folder == "src/bin" || folder.ends_with("/src/bin");
            let (start, mut path) = match at {
                Some(start) if !is_binary => {
                    let inner = folder[start.len()..].trim_start_matches('/');
                    (start.to_owned(), inner.split('/').filter(|part| !part.is_empty()).map(str::to_owned).collect::<Vec<_>>())
                }
                // A file with no crate around it, such as an integration test, is one.
                _ => (source.path.clone(), Vec::new()),
            };
            if start != source.path && !["lib", "main", "mod"].contains(&stem.as_str()) {
                path.push(stem);
            }
            let crate_root = *roots.entry(start.clone()).or_insert_with(|| {
                let id = self.modules.len();
                self.modules.push(Module { root: id, ..Module::default() });
                if start != source.path {
                    let (name, renamed) = manifest(root, &start);
                    self.renamed.insert(id, renamed);
                    if let Some(name) = name {
                        self.crates.entry(name).or_default().push(id);
                    }
                }
                id
            });
            out.push(self.child(crate_root, &path));
        }
        out
    }

    fn child(&mut self, from: ModuleId, path: &[String]) -> ModuleId {
        path.iter().fold(from, |at, name| {
            if let Some(child) = self.modules[at].children.get(name) {
                return *child;
            }
            let id = self.modules.len();
            self.modules.push(Module { parent: Some(at), root: self.modules[at].root, ..Module::default() });
            self.modules[at].children.insert(name.clone(), id);
            id
        })
    }

    /// An inline module of a file.
    pub fn module_in(&self, file: usize, path: &[String]) -> Option<ModuleId> {
        path.iter().try_fold(self.tops[file], |at, name| self.modules[at].children.get(name).copied())
    }

    /// What `path` stands for in `module`. `value` prefers a function to a type of the same name, as a call does.
    pub fn resolve(&self, module: ModuleId, file: usize, path: &UsePath, value: bool) -> Found {
        self.resolve_at(module, file, path, value, 0)
    }

    fn resolve_at(&self, module: ModuleId, file: usize, path: &UsePath, value: bool, depth: usize) -> Found {
        if depth > DEPTH {
            return Found::None;
        }
        let Some((first, mut rest)) = path.path.split_first() else { return Found::None };
        let single = rest.is_empty();
        let mut at = match first.as_str() {
            _ if path.global => self.external(module, first),
            "crate" => Found::One(Def::Module(self.modules[module].root)),
            "self" => Found::One(Def::Module(module)),
            "super" => self.modules[module].parent.map_or(Found::None, |parent| Found::One(Def::Module(parent))),
            _ => match self.lookup(module, file, first, single && value, depth) {
                Found::None => self.external(module, first),
                found => found,
            },
        };
        while let Some((name, more)) = rest.split_first() {
            let last = more.is_empty();
            at = match at {
                Found::One(Def::Module(id)) if name == "super" => self.modules[id].parent.map_or(Found::None, |parent| Found::One(Def::Module(parent))),
                Found::One(Def::Module(id)) if name == "self" => Found::One(Def::Module(id)),
                Found::One(Def::Module(id)) => self.lookup(id, file, name, last && value, depth),
                Found::One(Def::Type(id)) => self.associated(id, name),
                Found::One(_) => Found::One(Def::Other),
                other => return other,
            };
            rest = more;
        }
        at
    }

    fn external(&self, module: ModuleId, name: &str) -> Found {
        let name = self.renamed.get(&self.modules[module].root).and_then(|renamed| renamed.get(name)).map_or(name, String::as_str);
        match self.crates.get(name).map(Vec::as_slice) {
            Some([one]) => Found::One(Def::Module(*one)),
            Some(_) => Found::Several,
            None => Found::None,
        }
    }

    fn lookup(&self, module: ModuleId, file: usize, name: &str, value: bool, depth: usize) -> Found {
        let query = (module, file, name.to_owned(), value);
        let outermost = {
            let mut lookups = self.lookups.borrow_mut();
            if let Some(found) = lookups.known.get(&query) {
                return *found;
            }
            if let Some(found) = lookups.current.get(&query) {
                return found.unwrap_or(Found::None);
            }
            let outermost = lookups.current.is_empty();
            lookups.current.insert(query.clone(), None);
            outermost
        };
        let found = self.look(module, file, name, value, depth);
        let mut lookups = self.lookups.borrow_mut();
        if outermost {
            lookups.current.clear();
            lookups.known.insert(query, found);
        } else {
            lookups.current.insert(query, Some(found));
        }
        found
    }

    fn look(&self, module: ModuleId, file: usize, name: &str, value: bool, depth: usize) -> Found {
        let here = &self.modules[module];
        if let Some(defs) = here.names.get(name) {
            let is_value = |def: &&Def| matches!(def, Def::Function(_) | Def::Other);
            let wanted: Vec<Def> = defs.iter().filter(|def| is_value(def) == value).copied().collect();
            // A type can be called, to make a value, but a function never stands for a type: `u64::MAX` is not `fn u64`.
            let wanted = if wanted.is_empty() && value { defs.clone() } else { wanted };
            if !wanted.is_empty() {
                return self.pick(wanted, file);
            }
        }
        // A function can be brought in beside a module of its name.
        let child = here.children.get(name).map(|child| Found::One(Def::Module(*child)));
        if let Some(child) = child
            && (!value || !here.uses.contains_key(name))
        {
            return child;
        }
        if let Some(paths) = here.uses.get(name) {
            // A name in the `use` that brings it in means a crate or an outer name, not itself.
            let found: Vec<Found> =
                paths.iter().map(|path| if path.path == [name] { self.external(module, name) } else { self.resolve_at(module, file, path, value, depth + 1) }).collect();
            return match self.join(found) {
                // Known to come from outside the batch, so nothing here with the name is meant.
                Found::None => Found::One(Def::Other),
                found => found,
            };
        }
        self.join(
            here.globs
                .iter()
                .map(|path| match self.resolve_at(module, file, path, false, depth + 1) {
                    Found::One(Def::Module(id)) if id != module && depth < DEPTH => self.lookup(id, file, name, value, depth + 1),
                    Found::One(Def::Type(id)) => match self.types[id].node {
                        Node::Enum(node) if node.variants.iter().any(|variant| variant.ident == name) => Found::One(Def::Part(id)),
                        _ => Found::None,
                    },
                    _ => Found::None,
                })
                .collect(),
        )
    }

    fn join(&self, found: Vec<Found>) -> Found {
        let mut defs: Vec<Def> = Vec::new();
        for one in found {
            match one {
                Found::One(def) if !defs.contains(&def) => defs.push(def),
                Found::Several => return Found::Several,
                _ => {}
            }
        }
        // Branches of `#[cfg]` can bring in one name from this batch and from outside it.
        if defs.len() > 1 {
            defs.retain(|def| *def != Def::Other);
        }
        match defs[..] {
            [] => Found::None,
            [one] => Found::One(one),
            _ => Found::Several,
        }
    }

    /// The one definition meant: a file's own comes first, as a binary and its library can share a folder.
    fn pick(&self, defs: Vec<Def>, file: usize) -> Found {
        let place = |def: &Def| match def {
            Def::Type(id) => Some((self.types[*id].file, self.types[*id].unit)),
            Def::Function(id) => Some((self.functions[*id].file, self.functions[*id].unit)),
            _ => None,
        };
        let units: HashSet<_> = defs.iter().map(place).collect();
        if units.len() == 1 {
            return Found::One(defs[0]);
        }
        let local: Vec<Def> = defs.into_iter().filter(|def| place(def).is_some_and(|(at, _)| at == file)).collect();
        let units: HashSet<_> = local.iter().map(place).collect();
        if units.len() == 1 { Found::One(local[0]) } else { Found::Several }
    }

    fn associated(&self, id: TypeId, name: &str) -> Found {
        if let Node::Enum(node) = self.types[id].node
            && node.variants.iter().any(|variant| variant.ident == name)
        {
            return Found::One(Def::Part(id));
        }
        match self.member(&Ty::Is(id), name) {
            Member::Function(functions) => match functions[..] {
                [one] => Found::One(Def::Function(one)),
                _ => Found::Several,
            },
            Member::OneOfMany => Found::Several,
            // Called through the trait or an alias, or derived: the type is still used.
            _ => Found::One(Def::Part(id)),
        }
    }

    /// The method a value of a type has: its own, then its traits', then one a trait provides.
    pub fn member(&self, ty: &Ty, name: &str) -> Member {
        match ty {
            Ty::Is(id) => {
                let info = &self.types[*id];
                if let Node::Trait(_) = info.node {
                    return self.requirement(&[*id], name);
                }
                if let Node::Alias(node) = info.node
                    && let Some(to) = type_path(&node.ty).and_then(|path| self.type_at(info.module, info.file, path))
                    && to != *id
                {
                    return self.member(&Ty::Is(to), name);
                }
                if let Some((own, of_traits)) = info.methods.get(name) {
                    if own.is_empty() && of_traits.iter().any(|id| self.is_one_of_many(*id)) {
                        return Member::OneOfMany;
                    }
                    return Member::Function(self.distinct(if own.is_empty() { of_traits } else { own }));
                }
                let provided: Vec<FunctionId> =
                    self.ancestry(&info.traits).into_iter().filter_map(|of| self.types[of].methods.get(name)).flat_map(|(own, _)| own.iter().copied()).collect();
                if provided.is_empty() { Member::None } else { Member::Function(self.distinct(&provided)) }
            }
            Ty::Bound(traits) => self.requirement(traits, name),
            _ => Member::None,
        }
    }

    fn is_one_of_many(&self, id: FunctionId) -> bool {
        matches!(self.functions[id].node, Node::Method(_, block) if block.trait_.as_ref().is_some_and(|(_, path, _)| concrete(path, &type_parameters(&block.generics))))
    }

    /// Declarations that make one unit count once.
    fn distinct(&self, functions: &[FunctionId]) -> Vec<FunctionId> {
        let mut seen = HashSet::new();
        functions.iter().copied().filter(|id| seen.insert(self.functions[*id].unit)).collect()
    }

    fn requirement(&self, traits: &[TypeId], name: &str) -> Member {
        self.ancestry(traits)
            .into_iter()
            .find(|id| matches!(self.types[*id].node, Node::Trait(node) if node.items.iter().any(|item| matches!(item, syn::TraitItem::Fn(method) if method.sig.ident == name))))
            .map_or(Member::None, Member::Dynamic)
    }

    /// Traits and the traits they build on, nearest first.
    fn ancestry(&self, traits: &[TypeId]) -> Vec<TypeId> {
        let mut out: Vec<TypeId> = Vec::new();
        let mut next: std::collections::VecDeque<TypeId> = traits.iter().copied().collect();
        while let Some(id) = next.pop_front() {
            if !out.contains(&id) {
                out.push(id);
                next.extend(&self.types[id].traits);
            }
        }
        out
    }

    /// Why a method call on a value of unknown type is not resolved, or none when it cannot be to a unit.
    pub fn unknown_method(&self, name: &str, arguments: usize) -> Option<String> {
        let fits = |id: &&FunctionId| self.functions[**id].node.signature().is_some_and(|signature| signature.inputs.len() == arguments + 1);
        let units: HashSet<_> = self.methods.get(name)?.iter().filter(fits).map(|id| self.functions[*id].unit).collect();
        match units.len() {
            0 => None,
            1 => Some("called on a value whose type is not known".to_owned()),
            _ => Some(format!("more than one unit is named {name}")),
        }
    }

    pub fn type_at(&self, module: ModuleId, file: usize, path: &syn::Path) -> Option<TypeId> {
        match self.resolve(module, file, &segments(path), false) {
            Found::One(Def::Type(id)) => Some(id),
            _ => None,
        }
    }

    fn bounds<'b>(&self, bounds: impl Iterator<Item = &'b TypeParamBound>, module: ModuleId, file: usize) -> Vec<TypeId> {
        bounds.filter_map(|bound| if let TypeParamBound::Trait(bound) = bound { self.type_at(module, file, &bound.path) } else { None }).collect()
    }

    pub fn parameters(&self, generics: &Generics, module: ModuleId, file: usize, out: &mut Parameters) {
        for parameter in &generics.params {
            match parameter {
                GenericParam::Type(parameter) => {
                    let bounds = self.bounds(parameter.bounds.iter(), module, file);
                    out.insert(bare(&parameter.ident), (!bounds.is_empty()).then_some(Ty::Bound(bounds)));
                }
                GenericParam::Const(parameter) => {
                    out.insert(bare(&parameter.ident), None);
                }
                GenericParam::Lifetime(_) => {}
            }
        }
        for predicate in generics.where_clause.iter().flat_map(|clause| &clause.predicates) {
            if let syn::WherePredicate::Type(predicate) = predicate
                && let Some(name) = type_path(&predicate.bounded_ty).and_then(syn::Path::get_ident).map(bare)
                && let Some(slot) = out.get_mut(&name)
            {
                let mut bounds = self.bounds(predicate.bounds.iter(), module, file);
                if let Some(Ty::Bound(more)) = slot {
                    bounds.append(more);
                }
                *slot = (!bounds.is_empty()).then_some(Ty::Bound(bounds));
            }
        }
    }

    /// The type written as `of` in `module`, where `own` is `Self`.
    pub fn ty(&self, of: &Type, module: ModuleId, file: usize, own: Option<&Ty>, parameters: &Parameters) -> Option<Ty> {
        let inner = |of: &Type| self.ty(of, module, file, own, parameters);
        match of {
            Type::Reference(of) => inner(&of.elem),
            Type::Paren(of) => inner(&of.elem),
            Type::Group(of) => inner(&of.elem),
            Type::Slice(of) => inner(&of.elem).map(|ty| Ty::Many(ty.into())),
            Type::Array(of) => inner(&of.elem).map(|ty| Ty::Many(ty.into())),
            Type::ImplTrait(of) => self.bound_type(&of.bounds, module, file),
            Type::TraitObject(of) => self.bound_type(&of.bounds, module, file),
            Type::Path(of) if of.qself.is_none() => {
                let last = of.path.segments.last()?;
                if let Some(name) = of.path.get_ident().map(bare) {
                    if name == "Self" {
                        return own.cloned();
                    }
                    if let Some(parameter) = parameters.get(&name) {
                        return parameter.clone();
                    }
                }
                if let Some(id) = self.type_at(module, file, &of.path) {
                    // `type Result<T> = std::result::Result<T, Error>` is still a `Result`.
                    if !matches!(self.types[id].node, Node::Alias(_)) || last.arguments.is_none() {
                        return Some(Ty::Is(id));
                    }
                }
                let first = || match &last.arguments {
                    PathArguments::AngleBracketed(arguments) => arguments.args.iter().find_map(|argument| if let GenericArgument::Type(of) = argument { inner(of) } else { None }),
                    _ => None,
                };
                match last.ident.to_string().as_str() {
                    "Box" | "Rc" | "Arc" | "Pin" | "Cow" | "Ref" | "RefMut" | "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard" => first(),
                    "Option" | "Result" => first().map(|ty| Ty::Holds(ty.into())),
                    "Vec" | "VecDeque" | "HashSet" | "BTreeSet" | "SmallVec" => first().map(|ty| Ty::Many(ty.into())),
                    "Mutex" | "RwLock" | "RefCell" => first().map(|ty| Ty::Guards(ty.into())),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn bound_type<'b>(&self, bounds: impl IntoIterator<Item = &'b TypeParamBound>, module: ModuleId, file: usize) -> Option<Ty> {
        let traits = self.bounds(bounds.into_iter(), module, file);
        (!traits.is_empty()).then_some(Ty::Bound(traits))
    }

    pub fn field(&self, ty: &Ty, name: &str) -> Option<Ty> {
        let Ty::Is(id) = ty else { return None };
        let info = &self.types[*id];
        let Node::Struct(node) = info.node else { return None };
        let field = node.fields.iter().enumerate().find(|(i, field)| field.ident.as_ref().map_or_else(|| i.to_string(), bare) == name)?.1;
        let mut parameters = Parameters::new();
        self.parameters(&node.generics, info.module, info.file, &mut parameters);
        self.ty(&field.ty, info.module, info.file, Some(ty), &parameters)
    }

    /// What a function returns, when its declaration says.
    pub fn returned(&self, id: FunctionId) -> Option<Ty> {
        let info = &self.functions[id];
        let syn::ReturnType::Type(_, of) = &info.node.signature()?.output else { return None };
        self.ty(of, info.module, info.file, info.own.as_ref(), &self.parameters_of(info.node, info.module, info.file))
    }

    /// The type parameters a declaration's code can name.
    pub fn parameters_of(&self, node: Node, module: ModuleId, file: usize) -> Parameters {
        let mut out = Parameters::new();
        let mut add = |generics: &Generics| self.parameters(generics, module, file, &mut out);
        match node {
            Node::Method(_, block) => add(&block.generics),
            Node::Provided(_, of) => add(&of.generics),
            Node::Struct(of) => add(&of.generics),
            Node::Enum(of) => add(&of.generics),
            Node::Union(of) => add(&of.generics),
            Node::Trait(of) => add(&of.generics),
            Node::Alias(of) => add(&of.generics),
            Node::Function(_) => {}
        }
        if let Some(signature) = node.signature() {
            add(&signature.generics);
        }
        out
    }
}

pub fn segments(path: &syn::Path) -> UsePath {
    UsePath { path: path.segments.iter().map(|segment| bare(&segment.ident)).collect(), global: path.leading_colon.is_some() }
}

/// The names a `use` brings in, and the paths it takes everything from.
pub fn use_paths(node: &syn::ItemUse) -> (Vec<(String, UsePath)>, Vec<UsePath>) {
    fn walk(tree: &UseTree, path: &mut Vec<String>, global: bool, names: &mut Vec<(String, UsePath)>, globs: &mut Vec<UsePath>) {
        let full = |path: &[String], name: &str| {
            let mut path = path.to_vec();
            // `a::{self}` is `a`.
            if name != "self" || path.is_empty() {
                path.push(name.to_owned());
            }
            UsePath { path, global }
        };
        match tree {
            UseTree::Path(inner) => {
                path.push(bare(&inner.ident));
                walk(&inner.tree, path, global, names, globs);
                path.pop();
            }
            UseTree::Name(inner) => {
                let target = full(path, &bare(&inner.ident));
                names.push((target.path.last().cloned().unwrap_or_default(), target));
            }
            UseTree::Rename(inner) => names.push((bare(&inner.rename), full(path, &bare(&inner.ident)))),
            UseTree::Glob(_) => globs.push(UsePath { path: path.clone(), global }),
            UseTree::Group(inner) => inner.items.iter().for_each(|item| walk(item, path, global, names, globs)),
        }
    }
    let (mut names, mut globs) = (Vec::new(), Vec::new());
    walk(&node.tree, &mut Vec::new(), node.leading_colon.is_some(), &mut names, &mut globs);
    (names, globs)
}

/// The name other crates use for the one whose first file is in `folder`, its manifest's or its folder's, and the names
/// it gives other crates.
fn manifest(root: &str, folder: &str) -> (Option<String>, HashMap<String, String>) {
    let package = folder.strip_suffix("src").map_or(folder, |outer| outer.trim_end_matches('/'));
    let text = std::fs::read_to_string(FilePath::new(root).join(package).join("Cargo.toml")).unwrap_or_default();
    let quoted = |value: &str| value.trim().trim_start_matches(['"', '\'']).split(['"', '\'']).next().unwrap_or_default().replace('-', "_");
    let mut names: HashMap<&str, String> = HashMap::new();
    let mut renamed = HashMap::new();
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.split(']').next().unwrap_or_default().trim_start_matches('[');
        } else if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            if key == "name" {
                names.entry(section).or_insert_with(|| quoted(value));
            } else if section.ends_with("dependencies")
                && let Some((_, of)) = value.split_once("package")
                && let Some(of) = of.trim_start().strip_prefix('=')
            {
                renamed.insert(key.replace('-', "_"), quoted(of));
            } else if key == "package"
                && let Some((_, dependency)) = section.split_once("dependencies.")
            {
                renamed.insert(dependency.replace('-', "_"), quoted(value));
            }
        }
    }
    let name = names.remove("lib").or_else(|| names.remove("package")).or_else(|| package.rsplit('/').next().map(|folder| folder.replace('-', "_")));
    (name.filter(|name| !name.is_empty()), renamed)
}
