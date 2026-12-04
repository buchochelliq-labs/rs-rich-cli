//! A crate that renames its rs-rich-ext dependency still gets working
//! expansions (#951 item 4): the macros look rs-rich-ext up in the calling
//! crate's `Cargo.toml` with `proc-macro-crate`, where a fixed `::rich_ext`
//! would not resolve.
//!
//! The fixture is a package of its own (its own `[workspace]`), written under
//! `CARGO_TARGET_TMPDIR` with this workspace's `Cargo.lock`, so it builds
//! with the locked versions and needs no network. It depends on rs-rich-ext
//! as `ext` (with `macros`) and on rs-rich-macros as `m`, and uses both
//! routes: `ext::richf!` and its print macros, and `m::richf!` directly.

use std::path::{Path, PathBuf};
use std::process::Command;

const MANIFEST: &str = r#"[package]
name = "renamed-fixture"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[dependencies]
ext = { package = "rs-rich-ext", path = "CRATES/rich-ext", default-features = false, features = ["macros"] }
m = { package = "rs-rich-macros", path = "CRATES/rich-macros" }
rich = { package = "rs-rich", path = "CRATES/rich", default-features = false }
"#;

const MAIN: &str = r#"
use ext::RichRecord;
use ext::inspect::Inspectable as _;

#[derive(RichRecord)]
#[rich(title = "Row")]
struct Row {
    #[rich(style = "bold")]
    a: u8,
}

#[derive(Debug, m::RichRecord)]
struct Direct<T>(T);

/// Inspected.
#[derive(Debug, ext::Inspectable)]
#[inspect(methods)]
struct Point {
    pub x: i32,
}

#[ext::inspect]
impl Point {
    pub fn get(&self) -> i32 {
        self.x
    }
}

fn main() {
    let x = 1;
    assert_eq!(ext::richf!("[bold]{x}[/]").plain(), "1");
    assert_eq!(m::richf!("{x}|{}", 2).plain(), "1|2");
    assert_eq!(ext::markup!("[b]x[/b]"), "[b]x[/b]");
    assert_eq!(m::style!("bold"), rich::Style::parse("bold").unwrap());
    assert_eq!(ext::theme_key!("repr.number"), "repr.number");
    ext::rich_println!("[bold]{x}[/]");
    let console = rich::Console::builder().width(20).build();
    assert_eq!(console.render_to_string(&Row { a: 3 }), "Row\na: 3");
    assert_eq!(Direct('c').rich_record().1[0].value, "'c'");
    let point = Point { x: 4 };
    assert_eq!(point.get(), 4);
    assert_eq!(point.inspect_type().doc, " Inspected.");
    assert_eq!(point.inspect_methods()[0].name, "get");
    println!("renamed dependency ok");
}
"#;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_renamed_rs_rich_ext_works() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let root = crates.parent().unwrap();
    let fixture = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("renamed-dependency");
    let crates_path = crates.to_str().unwrap().replace('\\', "/");
    write(
        &fixture.join("Cargo.toml"),
        &MANIFEST.replace("CRATES", &crates_path),
    );
    write(&fixture.join("src/main.rs"), MAIN);
    std::fs::copy(root.join("Cargo.lock"), fixture.join("Cargo.lock")).unwrap();

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(cargo)
        .args(["run", "--quiet", "--manifest-path"])
        .arg(fixture.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(fixture.join("target"))
        // The outer build's target directory is locked while tests run.
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("run cargo");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("renamed dependency ok"),
        "the fixture failed\n--- stdout\n{stdout}\n--- stderr\n{stderr}"
    );
}
