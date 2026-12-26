mod support;
use support::{names, respond_to, unit, units};

#[test]
fn every_function_type_and_trait_is_a_unit() {
    let text = "
        pub fn a() {} pub(crate) fn b() {} pub(super) fn c() {} pub(self) fn d() {} fn e() {}
        pub struct F; struct G; pub enum H {} pub union I { x: u8 } pub trait J {} pub type K = u8;
        pub const L: u8 = 1; pub static M: u8 = 1; macro_rules! n { () => {} }
        #[unsafe(no_mangle)] extern \"C\" fn o() {} #[no_mangle] fn p() {}";
    assert_eq!(names(text), ["a", "b", "c", "d", "e", "F", "G", "H", "I", "J", "K", "o", "p"]);
}

#[test]
fn methods_are_named_as_rust_names_them() {
    let text = "
        pub struct S<T>(T);
        impl<T> S<T> { pub fn new() {} fn private() {} }
        impl<T> Clone for S<T> { fn clone(&self) {} }
        impl<'a> From<&'a str> for S<u8> { fn from(x: &'a str) {} }
        impl From<Vec<u8>> for S<u8> { fn from(x: Vec<u8>) {} }
        impl fmt::Display for &S<u8> { fn fmt() {} }";
    assert_eq!(names(text), ["S", "S::new", "S::private", "<S as Clone>::clone", "<S<u8> as From<&str>>::from", "<S<u8> as From<Vec<u8>>>::from", "<&S<u8> as Display>::fmt"]);
    assert_eq!(unit(text, "S::new").owner.as_deref(), Some("src/lib.rs#S"));
}

#[test]
fn code_inside_a_function_is_part_of_it() {
    assert_eq!(names("fn main() { fn inner() {} struct A; impl A { fn b() {} } }"), ["main"]);
}

#[test]
fn private_code_says_so_in_its_interface() {
    assert_ne!(unit("fn a() {}", "a").interface_hash, unit("pub fn a() {}", "a").interface_hash);
}

#[test]
fn a_trait_owns_the_methods_it_provides() {
    let text = "pub trait T { fn required(&self); fn provided(&self) { 1; } }";
    assert_eq!(names(text), ["T", "T::provided"]);
    assert_eq!(unit(text, "T::provided").owner.as_deref(), Some("src/lib.rs#T"));
}

#[test]
fn inline_modules_are_part_of_the_name() {
    assert_eq!(names("mod a { pub mod b { pub struct C; impl C { pub fn d() {} } } }"), ["a::b::C", "a::b::C::d"]);
}

#[test]
fn test_code_is_left_out() {
    let text = "
        #[cfg(test)] mod tests { pub fn a() {} }
        #[test] pub fn b() {} #[tokio::test] pub async fn c() {}
        #[cfg(all(test, unix))] pub fn d() {} #[cfg(any(test, unix))] pub fn e() {} #[cfg(not(test))] pub fn f() {}";
    assert_eq!(names(text), ["e", "f"]);
    assert!(names("#![cfg(test)] pub fn a() {}").is_empty());
}

#[test]
fn declarations_for_different_platforms_are_one_unit() {
    let text = "/// Opens.\n#[cfg(unix)]\npub fn open(a: u8) {}\n\n#[cfg(windows)]\npub fn open(a: u16) {}\n";
    let found = units(&[("src/lib.rs", text)]);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].start_line, found[0].end_line), (2, 6));
    assert_eq!(found[0].signature_text, "pub fn open(a: u8)\npub fn open(a: u16)");
}

#[test]
fn items_inside_a_macro_that_takes_items_are_read() {
    let text = "pin_project! { pub struct A { #[pin] pub b: u8 } } impl A { pub fn c() {} } bitflags! { pub struct D: u32 { const E = 1; } }";
    assert_eq!(names(text), ["A", "A::c"]);
}

#[test]
fn reports_where_a_unit_is_and_what_it_says() {
    let text = "#!/usr/bin/env run\n//! File.\n\n/// Draws é.\n///\n/// Twice.\n#[inline]\npub fn draw<T>(\n    a: T,\n) -> u8\nwhere\n    T: Copy,\n{\n    1\n}\n";
    let found = unit(text, "draw");
    assert_eq!((found.start_line, found.end_line), (7, 15));
    assert_eq!(found.docs.as_deref(), Some("Draws é.\n\nTwice."));
    assert_eq!(found.signature_text, "pub fn draw<T>(\n    a: T,\n) -> u8\nwhere\n    T: Copy,");
    assert_eq!((found.kind, found.framework), ("function", "none"));
    let block = unit("/** Holds.\n * More. */\npub(crate) struct A<T> { pub b: T }", "A");
    assert_eq!((block.docs.as_deref(), block.signature_text.as_str(), block.kind), (Some("Holds.\nMore."), "pub(crate) struct A<T>", "type"));
}

#[test]
fn a_file_that_cannot_be_read_is_an_error_and_the_rest_are_read() {
    let response = respond_to(&[("src/a.rs", "pub fn a() {}\npub fn ("), ("src/b.rs", "pub fn b() {}"), ("src/c.rs", "pub fn c() { \n")]);
    assert!(response.files[0].error.as_ref().unwrap().starts_with("syntax error at line 2"), "{:?}", response.files[0].error);
    assert!(response.files[0].units.is_none());
    assert_eq!(response.files[1].units.as_ref().unwrap().len(), 1);
    assert!(response.files[2].error.is_some());
}

#[test]
fn a_file_missing_from_disk_is_an_error() {
    let request = poetics_rust::protocol::Request {
        protocol: 1,
        root: "/nowhere".into(),
        files: vec![poetics_rust::protocol::RequestFile { path: "a.rs".into(), text: None }],
        tests: false,
    };
    assert!(poetics_rust::respond(&request).files[0].error.as_ref().unwrap().contains("could not be read"));
}

#[test]
fn an_attribute_inside_a_body_is_not_before_the_function() {
    let found = unit("#[inline]\nfn a(b: u8) {\n    #![allow(unused)]\n    b;\n}", "a");
    assert_eq!((found.signature_text.as_str(), found.start_line, found.end_line), ("fn a(b: u8)", 1, 5));
}
