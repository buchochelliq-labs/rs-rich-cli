//! `noctiluca`: a terminal web browser. See `noctiluca --help` and
//! `docs/design/browser.md`. The binary lives in the library
//! (`src/cli.rs`), so what it uses stays crate-private.

fn main() -> std::process::ExitCode {
    noctiluca::__private::main()
}
