mod support;
use support::{edges, unresolved};

const LIB: &str = "src/lib.rs#";

fn one(text: &str, name: &str) -> Vec<String> {
    edges(&[("src/lib.rs", text)], &format!("{LIB}{name}"))
}

#[test]
fn follows_paths_through_modules_uses_and_other_crates() {
    let files = [
        ("a/src/lib.rs", "mod shapes; pub use shapes::Rect as Area; pub mod prelude { pub use crate::shapes::*; }"),
        ("a/src/shapes.rs", "pub struct Rect; pub fn area() {} pub mod deep;"),
        ("a/src/shapes/deep.rs", "pub fn down() { super::area(); crate::shapes::area(); self::own(); } pub fn own() {}"),
        ("b/src/main.rs", "use a::prelude::*; pub fn go() { area(); let x: a::Area; }"),
        ("b/src/bin/tool.rs", "use a::Area as Zone; pub fn go() { let x = Zone; crate::help(); } pub fn help() {}"),
    ];
    assert_eq!(edges(&files, "a/src/shapes/deep.rs#down"), ["calls a/src/shapes.rs#area", "calls a/src/shapes/deep.rs#own"]);
    assert_eq!(edges(&files, "b/src/main.rs#go"), ["calls a/src/shapes.rs#area", "references a/src/shapes.rs#Rect"]);
    assert_eq!(edges(&files, "b/src/bin/tool.rs#go"), ["references a/src/shapes.rs#Rect", "calls b/src/bin/tool.rs#help"]);
}

#[test]
fn knows_the_type_a_method_is_called_on() {
    let shared = "
        pub struct Pen { tip: Tip } pub struct Tip; pub struct Other;
        impl Pen { pub fn new() -> Self { Pen { tip: Tip } } pub fn find() -> Option<Pen> { None } pub fn draw(&self) { self.tip.press(); } }
        impl Tip { pub fn press(&self) {} } impl Other { pub fn press(&self) {} pub fn draw(&self) {} }";
    let draws = |body: &str| one(&format!("{shared} pub fn go(pen: &mut Pen, all: Vec<Pen>, one: Arc<Mutex<Pen>>) {{ {body} }}"), "go").contains(&format!("calls {LIB}Pen::draw"));
    for body in [
        "pen.draw()",
        "let p = Pen::new(); p.draw()",
        "Pen::find().unwrap().draw()",
        "if let Some(p) = Pen::find() { p.draw() }",
        "for p in &all { p.draw() }",
        "all[0].draw()",
        "one.lock().unwrap().draw()",
        "let p = Pen { tip: Tip }; (&p).draw()",
        "println!(\"{}\", pen.draw())",
        "assert!(matches!(pen.draw(), Some(1)))",
        "Pen::draw(pen)",
        "all.iter().map(Pen::draw)",
    ] {
        assert!(draws(body), "{body}");
    }
    assert_eq!(one(shared, "Pen::draw"), [format!("calls {LIB}Tip::press")]);
    let shadowed = "let pen = unknown(); pen.draw()";
    assert!(!draws(shadowed));
}

#[test]
fn finds_methods_a_trait_gives_a_type() {
    let text = "
        pub trait Shape { fn area(&self); fn twice(&self) { self.area() } }
        pub struct Square; impl Shape for Square { fn area(&self) {} }
        pub fn known(s: Square) { s.area(); s.twice(); }
        pub fn any<T: Shape>(t: T, d: &dyn Shape) { t.area(); d.area(); T::area(&t); }";
    assert_eq!(one(text, "known"), [format!("references {LIB}Square"), format!("calls {LIB}<Square as Shape>::area"), format!("calls {LIB}Shape::twice")]);
    assert_eq!(one(text, "Square"), [format!("conforms {LIB}Shape")]);
    assert_eq!(one(text, "any"), [format!("references {LIB}Shape")]);
    assert_eq!(unresolved(&[("src/lib.rs", text)], &format!("{LIB}any")), ["area: Shape declares it, and any type with that trait can have its own"]);
}

#[test]
fn never_guesses() {
    let text = "
        pub struct A; pub struct B; impl A { pub fn go(&self) {} pub fn only(&self) {} } impl B { pub fn go(&self) {} }
        impl From<u8> for A { fn from(x: u8) {} } impl Clone for A { fn clone(&self) {} }
        pub fn f(x: Unknown) { x.go(); x.only(); A::from(1); x.clone(); x.absent(); x.only(1); }";
    assert_eq!(one(text, "f"), [format!("references {LIB}A")]);
    assert_eq!(
        unresolved(&[("src/lib.rs", text)], &format!("{LIB}f")),
        ["go: more than one unit is named go", "only: called on a value whose type is not known", "from: more than one implementation could be meant"]
    );
}

#[test]
fn a_nearer_name_hides_a_unit() {
    let text = "
        use other::Hidden;
        pub fn u64() {} pub fn draw() {} pub fn local(draw: u8) { draw; u64::from(1); }
        pub fn inner() { fn draw() {} draw(); }
        pub fn foreign() { Hidden::new(); }
        pub mod a { pub fn plain() { draw() } }";
    for name in ["local", "inner", "foreign", "a::plain"] {
        assert!(one(text, name).is_empty(), "{name}: {:?}", one(text, name));
    }
}

#[test]
fn a_function_can_share_a_module_s_name() {
    let files = [("src/lib.rs", "mod render; use render::render; pub fn go() { render(); render::other(); }"), ("src/render.rs", "pub fn render() {} pub fn other() {}")];
    assert_eq!(edges(&files, "src/lib.rs#go"), ["calls src/render.rs#render", "calls src/render.rs#other"]);
}

#[test]
fn patterns_and_variants_use_their_type() {
    let text = "pub enum E { A(Inner), B { c: Inner } } pub struct Inner; impl Inner { pub fn go(&self) {} }
        pub fn f(e: E) { match e { E::A(x) => x.go(), E::B { c } => c.go() } }";
    assert_eq!(one(text, "f"), [format!("references {LIB}E"), format!("calls {LIB}Inner::go")]);
}

#[test]
fn modules_that_use_each_other_do_not_take_for_ever() {
    let files: Vec<(String, String)> = (0..40)
        .map(|i| (format!("src/m{i}.rs"), (0..40).map(|j| format!("use crate::m{j}::*; ")).collect::<String>() + &format!("pub fn f{i}() {{ f{}(); absent(); }}", (i + 1) % 40)))
        .collect();
    let mut all: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    all.push(("src/lib.rs", ""));
    assert_eq!(edges(&all, "src/m3.rs#f3"), ["calls src/m4.rs#f4"]);
}

#[test]
fn reads_crates_names_from_their_manifests() {
    let root = std::env::temp_dir().join(format!("poetics-rust-{}", std::process::id()));
    let files = [
        ("ui/Cargo.toml", "[package]\nname = \"my-ui\" # The name.\n"),
        ("ui/src/lib.rs", "pub fn draw() {}"),
        ("core/Cargo.toml", "[package]\nname = \"core-things\"\n[lib]\nname = \"things\"\n"),
        ("core/src/lib.rs", "pub fn thing() {}"),
        ("app/Cargo.toml", "[package]\nname = \"app\"\n[dependencies]\ntui = { path = \"../ui\", package = \"my-ui\" }\n[dependencies.stuff]\npackage = \"things\"\n"),
        ("app/src/main.rs", "pub fn go() { tui::draw(); things::thing(); stuff::thing(); }"),
    ];
    for (path, text) in files {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    }
    let sources = files.iter().filter(|(path, _)| path.ends_with(".rs")).map(|(path, _)| poetics_rust::protocol::RequestFile { path: (*path).to_owned(), text: None }).collect();
    let response = poetics_rust::respond(&poetics_rust::protocol::Request { protocol: 1, root: root.to_str().unwrap().to_owned(), files: sources, tests: false });
    std::fs::remove_dir_all(&root).unwrap();
    let edges: Vec<&str> = response.files[2].units.as_ref().unwrap()[0].edges.iter().map(|edge| edge.to.as_str()).collect();
    assert_eq!(edges, ["ui/src/lib.rs#draw", "core/src/lib.rs#thing"]);
}
