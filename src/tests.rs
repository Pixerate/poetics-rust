//! What each file's test code uses, for linking units to their tests (Poetics ADR 0058). The batch is read a second
//! time with its test code, so that nothing in a test can reach a unit's hashes or links.
use crate::declarations::{Declaration, FileDeclarations, scan_tests};
use crate::index::{Def, Index};
use crate::source::{Source, is_test, runs_as_test};
use crate::tree::bare;
use crate::uses::UseFinder;
use crate::{drafts, keys};
use std::collections::{BTreeSet, HashSet};
use syn::{Item, Meta};

/// The units among `known` that the test code of each file uses, sorted. Units in test code are left out.
pub fn uses(root: &str, sources: &[Source], known: &HashSet<String>) -> Vec<Vec<String>> {
    let outside = test_modules(sources);
    let all = |path: &str| is_integration_test(path) || outside.iter().any(|at| path == format!("{at}.rs") || path.starts_with(&format!("{at}/")) || path == at);
    let found: Vec<FileDeclarations> = sources.iter().map(|source| scan_tests(source, all(&source.path))).collect();
    let (drafts, unit_of) = drafts(&found);
    let keys = keys(sources, &drafts);
    // A unit in test code, such as an integration test's helper, is not one that is tested.
    let real: HashSet<&String> = drafts
        .iter()
        .zip(&keys)
        .filter(|(draft, key)| known.contains(*key) && draft.declarations.iter().any(|i| !found[draft.file].declarations[*i].test))
        .map(|(_, key)| key)
        .collect();
    let (index, defs, _) = Index::new(root, sources, &found, &unit_of);
    let mut out = Vec::new();
    for (file, declared) in found.iter().enumerate() {
        let mut used = BTreeSet::new();
        // Helpers in a file with no tests of its own are used by tests elsewhere, and benchmarks are not tests.
        let runs = declared.declarations.iter().any(|declaration| declaration.test && runs_as_test(declaration.node.attributes()));
        if !(runs || declared.test_macros || sources[file].opened) || sources[file].path.split('/').any(|folder| folder == "benches") {
            out.push(Vec::new());
            continue;
        }
        let tests = declared.declarations.iter().enumerate().filter(|(_, declaration): &(usize, &Declaration)| declaration.test);
        for (i, declaration) in tests {
            let Some(def) = defs[file][i] else { continue };
            let mut finder = UseFinder::new(&index, &keys, unit_of[file][i]);
            finder.read(def, declaration.node);
            if let Def::Type(id) = def {
                finder.conforms(&index.types[id].traits);
            }
            used.extend(finder.edges.into_iter().map(|edge| edge.to).filter(|key| real.contains(key)));
        }
        for (module, rules) in &declared.test_rules {
            let Some(module) = index.module_in(file, module) else { continue };
            // A macro is no unit, so no use in it is of itself.
            let mut finder = UseFinder::new(&index, &keys, usize::MAX);
            finder.read_rules(module, file, rules.tokens.clone());
            used.extend(finder.edges.into_iter().map(|edge| edge.to).filter(|key| real.contains(key)));
        }
        out.push(used.into_iter().collect());
    }
    out
}

/// Whether Cargo builds a file as part of a test of its own: one in a `tests` folder beside `src`.
fn is_integration_test(path: &str) -> bool {
    path.rsplit_once('/').is_some_and(|(folders, _)| folders.split('/').take_while(|folder| *folder != "src").any(|folder| folder == "tests"))
}

/// Where the modules that are declared as tests in one file and written in another are: a path without its `.rs`, or
/// the file a `#[path]` names.
fn test_modules(sources: &[Source]) -> HashSet<String> {
    let mut out = HashSet::new();
    for source in sources {
        let (folder, name) = source.path.rsplit_once('/').unwrap_or(("", &source.path));
        let stem = name.trim_end_matches(".rs");
        let join = |folder: &str, name: &str| if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") };
        let inner = if ["lib", "main", "mod"].contains(&stem) { folder.to_owned() } else { join(folder, stem) };
        for item in &source.file.items {
            let Item::Mod(module) = item else { continue };
            if module.content.is_some() || !is_test(&module.attrs) {
                continue;
            }
            let written = module.attrs.iter().find_map(|attribute| match &attribute.meta {
                Meta::NameValue(pair) if pair.path.is_ident("path") => match &pair.value {
                    syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. }) => Some(text.value()),
                    _ => None,
                },
                _ => None,
            });
            out.insert(written.map_or_else(|| join(&inner, &bare(&module.ident)), |path| join(folder, path.trim_start_matches("./"))));
        }
    }
    out
}
