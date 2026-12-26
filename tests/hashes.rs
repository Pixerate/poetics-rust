mod support;
use support::{unit, units};

fn content(text: &str, name: &str) -> String {
    unit(text, name).content_hash
}

fn interface(text: &str, name: &str) -> String {
    unit(text, name).interface_hash
}

/// Hashes are stored in people's repositories. If this fails for code that has not changed, raise `RULES`.
#[test]
fn hashes_stay_the_same_between_versions() {
    let text = "/// Doc.\n#[derive(Clone)]\npub struct A<'a, T: Copy> { pub b: &'a T, c: u8 }\nimpl<'a, T: Copy> A<'a, T> {\n    pub fn d(&mut self, x: Vec<Vec<T>>) -> Option<u8> {\n        if x.len() >= 1_000 && true { return None; }\n        let y = (1,); // Note.\n        Some(y.0 as u8 + b'a')\n    }\n}\n";
    assert_eq!(poetics_rust::RULES, 1);
    let hashes: Vec<String> = units(&[("src/lib.rs", text)]).iter().flat_map(|unit| [unit.content_hash[..15].to_owned(), unit.interface_hash[..15].to_owned()]).collect();
    assert_eq!(hashes, ["b3:95093aa01f42", "b3:cd6f5ff0113b", "b3:585bbd08a67a", "b3:6d25dbbfd97e"]);
}

#[test]
fn formatting_and_comments_do_not_change_content() {
    let same = [
        ("pub fn a(b: u8, c: u8) { d(b, c) }", "/// Doc.\npub fn a(\n    b: u8,\n    c: u8,\n) {\n    // Note.\n    d(\n        b,\n        c,\n    )\n}"),
        ("pub fn a() { b(1) }", "pub fn a() { b(1,) }"),
        ("pub fn a(b: Vec<Vec<u8>>) {}", "pub fn a(b: Vec<Vec<u8> >) {}"),
        ("pub fn a() { match b { 1 => {} 2 => {} } }", "pub fn a() { match b { 1 => {}, 2 => {}, } }"),
        ("pub fn a() { 1000 }", "pub fn a() { 1_000 }"),
        ("pub struct a { b: u8 }", "pub struct a {\n    /// Doc.\n    b: u8,\n}"),
    ];
    for (one, other) in same {
        assert_eq!(content(one, "a"), content(other, "a"), "{one} and {other}");
    }
}

#[test]
fn a_change_of_meaning_changes_content() {
    let different = [
        ("pub fn a() { b && c }", "pub fn a() { b & &c }"),
        ("pub fn a() { (b,) }", "pub fn a() { (b) }"),
        ("pub fn a() { b }", "pub fn a() { b; }"),
        ("pub fn a() { [b, c] }", "pub fn a() { [b; c] }"),
        ("pub fn a() { \"b c\" }", "pub fn a() { \"b  c\" }"),
        ("pub fn a() { b }", "pub fn a() { 'b' }"),
        ("pub fn a() { { b } }", "pub fn a() { (b) }"),
        ("pub fn a() { \"1_0\" }", "pub fn a() { \"10\" }"),
        ("pub fn a() {}", "pub(crate) fn a() {}"),
    ];
    for (one, other) in different {
        assert_ne!(content(one, "a"), content(other, "a"), "{one} and {other}");
    }
}

#[test]
fn a_name_is_not_part_of_the_content() {
    assert_eq!(content("pub fn a(x: u8) -> u8 { x }", "a"), content("pub fn b(x: u8) -> u8 { x }", "b"));
    assert_eq!(unit("pub fn a(x: u8) { x; y }", "a").fingerprint, unit("pub fn b(x: u8) { x; y }", "b").fingerprint);
}

#[test]
fn the_interface_leaves_out_what_callers_cannot_see() {
    let same = [
        ("pub fn a(b: u8) { 1 }", "#[inline]\n#[allow(unused)]\npub fn a(c: u8) { 2 }"),
        ("pub struct a { pub b: u8, c: u8 }", "pub struct a { c: u16, d: u8, pub b: u8 }"),
        ("pub trait a { fn b(); fn c() { 1 } }", "pub trait a { fn c() { 2 } fn b(); }"),
    ];
    for (one, other) in same {
        assert_eq!(interface(one, "a"), interface(other, "a"), "{one} and {other}");
    }
    let different = [
        ("pub fn a(b: u8) {}", "pub fn a(b: u16) {}"),
        ("pub fn a() {}", "pub async fn a() {}"),
        ("pub fn a() {}", "pub(crate) fn a() {}"),
        ("pub fn a<T: Copy>() {}", "pub fn a<T>() {}"),
        ("pub fn a() {}", "#[must_use] pub fn a() {}"),
        ("pub struct a { pub b: u8 }", "pub struct a { pub b: u8, c: u8 }"),
        ("pub struct a;", "#[derive(Clone)] pub struct a;"),
        ("pub enum a { B, C }", "pub enum a { C, B }"),
        ("pub trait a { fn b(); }", "pub trait a { fn b() {} }"),
        ("pub trait a {}", "pub trait a: Copy {}"),
        ("pub type a = u8;", "pub type a = u16;"),
    ];
    for (one, other) in different {
        assert_ne!(interface(one, "a"), interface(other, "a"), "{one} and {other}");
    }
}

#[test]
fn a_types_traits_are_part_of_its_interface_wherever_they_are_implemented() {
    let alone = ("src/a.rs", "pub struct A;");
    let find = |files: &[(&str, &str)]| units(files).into_iter().find(|unit| unit.name == "A").unwrap();
    let before = find(&[alone, ("src/lib.rs", "")]);
    let after = find(&[alone, ("src/lib.rs", "mod a; impl Iterator for a::A { type Item = u8; fn next(&mut self) {} }")]);
    assert_ne!(before.interface_hash, after.interface_hash);
    assert_eq!(before.content_hash, after.content_hash);
    let other = find(&[alone, ("src/lib.rs", "mod a; impl Iterator for a::A { type Item = u8; fn next(&mut self) { 1 } }")]);
    assert_eq!(after.interface_hash, other.interface_hash);
}

#[test]
fn editing_a_method_changes_neither_its_type_nor_its_trait() {
    let ways = |body: &str| format!("pub struct A; impl A {{ pub fn b() {{ {body} }} }} pub trait T {{ fn c() {{ {body} }} }}");
    for name in ["A", "T"] {
        assert_eq!(unit(&ways("1"), name).content_hash, unit(&ways("2"), name).content_hash);
        assert_eq!(unit(&ways("1"), name).interface_hash, unit(&ways("2"), name).interface_hash);
    }
    assert_ne!(content(&ways("1"), "T::c"), content(&ways("2"), "T::c"));
}

#[test]
fn an_edit_keeps_most_of_the_fingerprint() {
    let body = |last: &str| format!("pub fn a() {{ let b = c(1); let d = e(b, 2); if d {{ f(); }} g(h, i); {last} }}");
    let (one, other) = (unit(&body("j(1)"), "a").fingerprint, unit(&body("k(2)"), "a").fingerprint);
    let shared = one.iter().filter(|hash| other.contains(hash)).count();
    assert!(shared * 2 > one.len() && one != other, "{shared} of {}", one.len());
}
