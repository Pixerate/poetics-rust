//! Reads one batch of Rust files as one program and reports its units (Poetics ADR 0055).
mod declarations;
mod index;
mod interface;
pub mod protocol;
mod source;
mod tests;
mod tree;
mod uses;

use declarations::{Declaration, FileDeclarations, Node, scan};
use index::{Def, Index, Ty};
use interface::sorted;
use protocol::{Identity, Request, Response, ResponseFile, Unit};
use source::{Source, documentation, is_doc, range};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use tree::{Tree, normalise, slice};

pub const PROTOCOL: u32 = 1;
pub const NAME: &str = "rust";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Raise whenever a change alters the hashes of unchanged code. `tests/hashes.rs` fails when one does.
pub const RULES: u32 = 1;

pub fn respond(request: &Request) -> Response {
    let mut files: Vec<ResponseFile> = Vec::new();
    let mut sources = Vec::new();
    let mut places = Vec::new();
    for file in &request.files {
        let text = match &file.text {
            Some(text) => Ok(text.clone()),
            None => std::fs::read_to_string(std::path::Path::new(&request.root).join(&file.path)).map_err(|error| format!("the file could not be read: {error}")),
        };
        let (units, error) = match text.and_then(|text| Source::new(&file.path, &text)) {
            Ok(source) => {
                places.push(files.len());
                sources.push(source);
                (Some(Vec::new()), None)
            }
            Err(error) => (None, Some(error)),
        };
        files.push(ResponseFile { path: file.path.clone(), units, error, test_uses: None });
    }
    for (place, units) in places.iter().zip(units(&request.root, &sources)) {
        files[*place].units = Some(units);
    }
    if request.tests {
        let known: HashSet<String> = files.iter().flat_map(|file| file.units.iter().flatten()).map(|unit| unit.key.clone()).collect();
        for (place, uses) in places.iter().zip(tests::uses(&request.root, &sources, &known)) {
            files[*place].test_uses = Some(uses);
        }
    }
    Response { protocol: PROTOCOL, adapter: Identity { name: NAME, version: VERSION, rules: RULES }, files }
}

/// The declarations that make one unit: one, or one for each `#[cfg]` that declares it.
struct Draft {
    file: usize,
    name: String,
    declarations: Vec<usize>,
}

/// The units of a batch, and for each file which unit each declaration belongs to.
fn drafts(found: &[FileDeclarations]) -> (Vec<Draft>, Vec<Vec<usize>>) {
    let mut drafts: Vec<Draft> = Vec::new();
    let mut unit_of: Vec<Vec<usize>> = Vec::new();
    for (file, declared) in found.iter().enumerate() {
        let mut named: HashMap<&str, usize> = HashMap::new();
        let mut of_file = Vec::new();
        for (i, declaration) in declared.declarations.iter().enumerate() {
            let name = &declaration.unit;
            let at = *named.entry(name).or_insert_with(|| {
                drafts.push(Draft { file, name: name.clone(), declarations: Vec::new() });
                drafts.len() - 1
            });
            drafts[at].declarations.push(i);
            of_file.push(at);
        }
        unit_of.push(of_file);
    }
    (drafts, unit_of)
}

fn keys(sources: &[Source], drafts: &[Draft]) -> Vec<String> {
    drafts.iter().map(|draft| format!("{}#{}", sources[draft.file].path, draft.name)).collect()
}

fn units(root: &str, sources: &[Source]) -> Vec<Vec<Unit>> {
    let found: Vec<FileDeclarations> = sources.iter().map(scan).collect();
    let (drafts, unit_of) = drafts(&found);
    let keys = keys(sources, &drafts);
    let (index, defs, implemented) = Index::new(root, sources, &found, &unit_of);

    // What other blocks in the batch say of each type: the traits it has.
    let mut added: HashMap<usize, Vec<Tree>> = HashMap::new();
    for (file, declared) in found.iter().enumerate() {
        for (block, (own, _)) in declared.implementations.iter().zip(&implemented[file]) {
            if let Some(unit) = own.map(|own| index.types[own].unit)
                && let Some(tree) = interface::implementation(&sources[file], block)
            {
                added.entry(unit).or_default().push(tree);
            }
        }
    }

    let mut out: Vec<Vec<Unit>> = sources.iter().map(|_| Vec::new()).collect();
    for (at, draft) in drafts.iter().enumerate() {
        let source = &sources[draft.file];
        let declarations: Vec<&Declaration> = draft.declarations.iter().map(|i| &found[draft.file].declarations[*i]).collect();
        let mut contents: Vec<Tree> = declarations.iter().map(|declaration| content(source, declaration)).collect();
        let content = if contents.len() == 1 { contents.remove(0) } else { Tree::node("branches", contents) };

        let mut interfaces = sorted(declarations.iter().map(|declaration| interface::of(source, declaration)).collect());
        if let Some(traits) = added.remove(&at) {
            interfaces.push(Tree::node("implements", sorted(traits)));
        }
        let interface = if interfaces.len() == 1 { interfaces.remove(0) } else { Tree::node("union", interfaces) };

        let mut finder = uses::UseFinder::new(&index, &keys, at);
        let mut owner = None;
        for i in &draft.declarations {
            let Some(def) = defs[draft.file][*i] else { continue };
            finder.read(def, found[draft.file].declarations[*i].node);
            match def {
                Def::Type(id) => finder.conforms(&index.types[id].traits),
                Def::Function(id) => {
                    owner = owner.or_else(|| match &index.functions[id].own {
                        Some(Ty::Is(own)) => Some(index.types[*own].unit),
                        Some(Ty::Bound(own)) => own.first().map(|own| index.types[*own].unit),
                        _ => None,
                    });
                }
                _ => {}
            }
        }
        let nodes: Vec<Node> = declarations.iter().map(|declaration| declaration.node).collect();
        let lines = |of: &Range<usize>| (line(&source.text, next_code(&source.text, of.start)), line(&source.text, of.end));
        let mut signatures: Vec<String> = Vec::new();
        for node in &nodes {
            let text = interface::signature_text(source, *node);
            if !signatures.contains(&text) {
                signatures.push(text);
            }
        }
        out[draft.file].push(Unit {
            key: keys[at].clone(),
            name: draft.name.clone(),
            owner: owner.filter(|owner| *owner != at).map(|owner| keys[owner].clone()),
            kind: if nodes[0].is_type() { "type" } else { "function" },
            framework: "none",
            start_line: nodes.iter().map(|node| lines(&code_range(*node)).0).min().unwrap_or(1),
            end_line: nodes.iter().map(|node| lines(&code_range(*node)).1).max().unwrap_or(1),
            docs: nodes.iter().find_map(|node| documentation(node.attributes())),
            content_hash: content.hash(),
            interface_hash: interface.hash(),
            fingerprint: content.fingerprint(),
            signature_text: signatures.join("\n"),
            edges: finder.edges,
            unresolved: finder.unresolved,
        });
    }
    out
}

/// A declaration's code without its own name, and for a trait without the bodies that are units themselves.
fn content(source: &Source, declaration: &Declaration) -> Tree {
    let mut omit = vec![range(declaration.node.name())];
    if let Node::Trait(node) = declaration.node {
        omit.extend(node.items.iter().filter_map(|item| if let syn::TraitItem::Fn(method) = item { method.default.as_ref().map(range) } else { None }));
    }
    Tree::node("unit", normalise(slice(&source.tokens, &declaration.node.range()), &omit))
}

/// Where a declaration is, from its first attribute that is not a doc comment.
fn code_range(node: Node) -> Range<usize> {
    let whole = node.range();
    let docs = node.attributes().iter().take_while(|attribute| is_doc(attribute)).last().map(|last| range(last).end);
    docs.unwrap_or(whole.start)..whole.end
}

fn line(text: &str, at: usize) -> usize {
    text.as_bytes()[..at].iter().filter(|byte| **byte == b'\n').count() + 1
}

/// Past the line break that ends a doc comment.
fn next_code(text: &str, at: usize) -> usize {
    at + text[at..].find(|c: char| !c.is_whitespace()).unwrap_or(0)
}
