//! The adapter protocol, version 1: one request on stdin, one response on stdout (Poetics ADR 0025).
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct Request {
    pub protocol: u32,
    pub root: String,
    pub files: Vec<RequestFile>,
    /// Whether to say what each file's tests use as well (Poetics ADR 0058).
    #[serde(default)]
    pub tests: bool,
}

#[derive(Deserialize)]
pub struct RequestFile {
    pub path: String,
    /// The file as it was at a commit; without it the file is read from disk.
    pub text: Option<String>,
}

#[derive(Serialize)]
pub struct Response {
    pub protocol: u32,
    pub adapter: Identity,
    pub files: Vec<ResponseFile>,
}

#[derive(Serialize)]
pub struct Identity {
    pub name: &'static str,
    pub version: &'static str,
    pub rules: u32,
}

/// Either `units` or `error`, never both.
#[derive(Serialize)]
pub struct ResponseFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<Vec<Unit>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The units this file's test code uses, sorted. Only when the request asks, and then on every file that was read.
    #[serde(rename = "testUses", skip_serializing_if = "Option::is_none")]
    pub test_uses: Option<Vec<String>>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    pub key: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub kind: &'static str,
    pub framework: &'static str,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
    pub content_hash: String,
    pub interface_hash: String,
    pub fingerprint: Vec<String>,
    pub signature_text: String,
    pub edges: Vec<Edge>,
    pub unresolved: Vec<Unresolved>,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum EdgeKind {
    Calls,
    ReferencesType,
    ConformsTo,
}

#[derive(Serialize, Clone, PartialEq, Eq, Hash, Debug)]
pub struct Edge {
    pub to: String,
    pub kind: EdgeKind,
    pub resolution: &'static str,
}

#[derive(Serialize, Clone, PartialEq, Eq, Hash, Debug)]
pub struct Unresolved {
    pub kind: EdgeKind,
    pub line: usize,
    pub name: String,
    pub reason: String,
}
