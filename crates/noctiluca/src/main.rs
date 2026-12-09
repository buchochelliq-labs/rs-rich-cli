//! `noctiluca`: a terminal web browser. See `noctiluca --help` and
//! [`docs/design/browser.md`](https://buchochelliq-labs.github.io/rs-rich-cli/design/browser/). The binary lives in the library
//! (`src/cli.rs`), so what it uses stays crate-private.

fn main() -> std::process::ExitCode {
    noctiluca::__private::main()
}
