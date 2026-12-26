mod support;
use support::{respond_to, test_uses, units};

fn used_by(files: &[(&str, &str)], path: &str) -> Vec<String> {
    test_uses(files).into_iter().find(|(file, _)| file == path).unwrap_or_else(|| panic!("no tests for {path}")).1
}

#[test]
fn reads_the_tests_beside_the_code() {
    let text = "
        pub struct Pen; impl Pen { pub fn new() -> Pen { Pen } pub fn draw(&self) {} fn wipe(&self) {} }
        fn private() {} pub fn unused() { only_here(); } fn only_here() {}
        #[cfg(test)] mod tests {
            use super::*;
            fn pen() -> Pen { Pen::new() }
            #[test] fn draws() { pen().draw(); assert_eq!(private(), ()); }
        }";
    assert_eq!(used_by(&[("src/lib.rs", text)], "src/lib.rs"), ["src/lib.rs#Pen", "src/lib.rs#Pen::draw", "src/lib.rs#Pen::new", "src/lib.rs#private"]);
}

#[test]
fn counts_only_test_code() {
    let text = "
        fn a() {} fn b() {} fn c() {}
        #[test] fn alone() { a() }
        #[cfg(test)] impl T { fn made() { b() } } struct T;
        #[cfg(not(test))] fn real() { c() }";
    assert_eq!(used_by(&[("src/lib.rs", text)], "src/lib.rs"), ["src/lib.rs#a", "src/lib.rs#b"]);
    assert!(used_by(&[("src/lib.rs", "fn a() { b() } fn b() {}")], "src/lib.rs").is_empty());
}

#[test]
fn reads_integration_tests_whole_and_through_the_crate_name() {
    let files = [
        ("kit/src/lib.rs", "mod shapes; pub use shapes::area;"),
        ("kit/src/shapes.rs", "pub fn area() {} pub fn other() {}"),
        ("kit/tests/areas.rs", "use kit::area; #[test] fn works() { helper() } fn helper() { area() }"),
    ];
    assert_eq!(used_by(&files, "kit/tests/areas.rs"), ["kit/src/shapes.rs#area"]);
    assert!(used_by(&files, "kit/src/shapes.rs").is_empty());
}

#[test]
fn follows_test_modules_to_their_files() {
    let code = "fn a() {} fn b() {} #[cfg(test)] mod tests; #[cfg(test)] #[path = \"odd.rs\"] mod named; mod plain;";
    let files = [
        ("src/pen.rs", code),
        ("src/lib.rs", "mod pen;"),
        ("src/pen/tests.rs", "use super::*; mod deep; #[test] fn helper() { a() }"),
        ("src/pen/tests/deep.rs", "#[tokio::test] async fn more() { crate::pen::b() }"),
        ("src/odd.rs", "#[rstest] fn odd() { crate::pen::b() }"),
        ("src/pen/plain.rs", "#[test] fn no() {} fn plain() { super::a() }"),
    ];
    assert_eq!(used_by(&files, "src/pen/tests.rs"), ["src/pen.rs#a"]);
    assert_eq!(used_by(&files, "src/pen/tests/deep.rs"), ["src/pen.rs#b"]);
    assert_eq!(used_by(&files, "src/odd.rs"), ["src/pen.rs#b"]);
    assert!(used_by(&files, "src/pen/plain.rs").is_empty());
}

#[test]
fn says_nothing_of_tests_unless_asked_and_changes_no_unit() {
    let files = [("src/lib.rs", "fn a() {} #[cfg(test)] fn b() {} #[cfg(not(test))] fn b() { a() }"), ("src/bad.rs", "fn {")];
    let plain = respond_to(&files);
    assert!(plain.files.iter().all(|file| file.test_uses.is_none()));
    // A file that was not read has no tests to speak of.
    assert_eq!(test_uses(&files).len(), 1);
    assert_eq!(units(&files[..1]).iter().map(|unit| unit.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}

#[test]
fn leaves_out_helpers_with_no_tests_and_benchmarks() {
    let files = [
        ("src/lib.rs", "pub fn a() {}"),
        ("tests/common/mod.rs", "pub fn setup() { crate_name::a(); made::a(); }"),
        ("tests/made.rs", "use poetic::a; make_tests!(one, two); fn check() { a() }"),
        ("tests/checked.rs", "use poetic::a; quickcheck! { fn holds() -> bool { a() } }"),
        ("tests/plain.rs", "use poetic::a; fn helper() { a() }"),
        ("benches/speed.rs", "use poetic::a; #[bench] fn fast() { a() }"),
    ];
    // Without a manifest, the crate is called after its folder.
    let files: Vec<(String, &str)> = files.iter().map(|(path, text)| (format!("poetic/{path}"), *text)).collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), *text)).collect();
    for (path, uses) in test_uses(&files) {
        let expected: &[&str] = if path.ends_with("made.rs") || path.ends_with("checked.rs") { &["poetic/src/lib.rs#a"] } else { &[] };
        assert_eq!(uses, expected, "{path}");
    }
}

#[test]
fn reads_the_calls_in_macros_that_make_tests() {
    let text = "
        pub struct Pen; impl Pen { pub fn new() -> Pen { Pen } } fn a() {} fn b() {} fn c() {} fn d() {}
        macro_rules! outside { () => { d() } }
        #[cfg(test)] mod tests {
            use super::{a, b, c, d, Pen};
            macro_rules! check { ($name:ident, $c:expr) => { #[test] fn $name() { assert_eq!(a($c), x.b()); Pen::new(); let c = $c; fn d() {} other::a::b(); } }; }
            check!(one, 1);
        }";
    assert_eq!(used_by(&[("src/lib.rs", text)], "src/lib.rs"), ["src/lib.rs#Pen", "src/lib.rs#Pen::new", "src/lib.rs#a"]);
}
