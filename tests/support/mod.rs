#![allow(dead_code)]
use poetics_rust::protocol::{EdgeKind, Request, RequestFile, Response, Unit};
use poetics_rust::respond;

pub fn respond_to(files: &[(&str, &str)]) -> Response {
    let files = files.iter().map(|(path, text)| RequestFile { path: (*path).to_owned(), text: Some((*text).to_owned()) }).collect();
    respond(&Request { protocol: 1, root: "/nowhere".to_owned(), files, tests: false })
}

pub fn units(files: &[(&str, &str)]) -> Vec<Unit> {
    respond_to(files).files.into_iter().flat_map(|file| file.units.unwrap_or_else(|| panic!("{}: {:?}", file.path, file.error))).collect()
}

/// The names of one file's units.
pub fn names(text: &str) -> Vec<String> {
    units(&[("src/lib.rs", text)]).into_iter().map(|unit| unit.name).collect()
}

/// The one unit called `name`.
pub fn unit(text: &str, name: &str) -> Unit {
    units(&[("src/lib.rs", text)]).into_iter().find(|unit| unit.name == name).unwrap_or_else(|| panic!("no unit {name}"))
}

/// A unit's links, as `calls src/a.rs#b`.
pub fn edges(files: &[(&str, &str)], key: &str) -> Vec<String> {
    let unit = units(files).into_iter().find(|unit| unit.key == key).unwrap_or_else(|| panic!("no unit {key}"));
    unit.edges.iter().map(|edge| format!("{} {}", label(edge.kind), edge.to)).collect()
}

/// What a unit uses that could not be resolved, as `draw: the reason`.
pub fn unresolved(files: &[(&str, &str)], key: &str) -> Vec<String> {
    let unit = units(files).into_iter().find(|unit| unit.key == key).unwrap_or_else(|| panic!("no unit {key}"));
    unit.unresolved.iter().map(|used| format!("{}: {}", used.name, used.reason)).collect()
}

fn label(kind: EdgeKind) -> &'static str {
    match kind {
        EdgeKind::Calls => "calls",
        EdgeKind::ReferencesType => "references",
        EdgeKind::ConformsTo => "conforms",
    }
}

/// What the tests of each file that was read use, by path.
pub fn test_uses(files: &[(&str, &str)]) -> Vec<(String, Vec<String>)> {
    let files = files.iter().map(|(path, text)| RequestFile { path: (*path).to_owned(), text: Some((*text).to_owned()) }).collect();
    let response = respond(&Request { protocol: 1, root: "/nowhere".to_owned(), files, tests: true });
    response.files.into_iter().filter_map(|file| Some((file.path, file.test_uses?))).collect()
}
