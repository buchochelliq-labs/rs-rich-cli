//! The shared tokenizer every `rich` parser reads its arguments through
//! (#964 items 10 and 11; [`docs/cli-contract.md`](https://buchochelliq-labs.github.io/rs-rich-cli/cli-contract/#flags), "Flags").
//!
//! [`tokenize`] runs once, before any parser sees the command line:
//!
//! - `--opt=value` becomes `--opt value` for every long option that takes
//!   a value, in every command, so all 17 parsers accept both spellings;
//!   a flag given a value (`--pager=yes`) is a usage error.
//! - A deprecated spelling ([`cli_spec::DEPRECATED`]) becomes its
//!   replacement, with a warning.
//! - Nothing after a bare `--` changes, and nothing after the program
//!   `rich spin` and `rich serve` run (their first word), which is that
//!   program's own.
//!
//! Clustered short flags (`-nL`) stay refused: `-h` is `--head` and `-v`
//! `--version`, as in rich-cli, so a cluster would be ambiguous.
//!
//! [`command_path`] names the command the envelope reports, and
//! [`experimental`] says whether it is outside the 1.0 promise.

use std::collections::BTreeMap;

use rich_ext::cli_doc::{ArgSpec, CommandSpec};

use crate::cli_spec;

/// The command line after [`tokenize`]: the arguments, and the warnings it
/// has for deprecated spellings.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Tokens {
    /// The arguments every parser reads.
    pub args: Vec<String>,
    /// One `… is deprecated; use …` warning per deprecated spelling used.
    pub warnings: Vec<String>,
}

/// The commands whose first word after them is a program to run: the
/// arguments from there on are the program's.
const PROGRAM_COMMANDS: &[&str] = &["spin", "serve"];

/// Every long switch the command `top` (`""` for the root) accepts, and
/// whether it takes a value: the root's options, which every render
/// command takes, then the command's own and its subcommands'.
fn switches(spec: &CommandSpec, top: &str) -> BTreeMap<String, bool> {
    fn add(out: &mut BTreeMap<String, bool>, args: &[ArgSpec]) {
        for arg in args.iter().filter(|arg| !arg.positional) {
            for switch in arg.switches() {
                if switch.starts_with("--") {
                    out.insert(switch, arg.takes_value());
                }
            }
        }
    }
    fn subtree(out: &mut BTreeMap<String, bool>, command: &CommandSpec) {
        add(out, &command.args);
        for sub in &command.subcommands {
            subtree(out, sub);
        }
    }
    let mut out = BTreeMap::new();
    add(&mut out, &spec.args);
    if let Some(command) = spec.find_subcommand(top) {
        subtree(&mut out, command);
    }
    out
}

/// Tokenize `args` (the arguments after the program name) with the
/// deprecated spellings in `deprecated` (`(old, new)` long names, without
/// dashes).
pub(crate) fn tokenize_with(
    args: Vec<String>,
    deprecated: &[(&str, &str)],
) -> Result<Tokens, String> {
    // Every word is looked at, not only those before the first `--`: one
    // that is an option's value (`--head -- --width=3`) ends nothing, and
    // only the loop below knows which it is.
    let needs_work = args.iter().any(|arg| {
        arg.starts_with("--")
            && (arg.contains('=') || deprecated.iter().any(|(old, _)| arg.get(2..) == Some(*old)))
    });
    if !needs_work {
        return Ok(Tokens {
            args,
            warnings: Vec::new(),
        });
    }
    let spec = cli_spec::spec();
    let top = crate::subcommand_word(&args)
        .and_then(|word| spec.find_subcommand(word))
        .map(|command| command.name.clone())
        .unwrap_or_default();
    let known = switches(&spec, &top);
    let program_after = PROGRAM_COMMANDS.contains(&top.as_str());
    let mut out = Tokens::default();
    let mut iter = args.into_iter();
    let mut positionals = 0usize;
    while let Some(arg) = iter.next() {
        if arg == "--" {
            out.args.push(arg);
            out.args.extend(iter.by_ref());
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            positionals += 1;
            out.args.push(arg);
            // `rich spin COMMAND …`: the program and its arguments.
            if program_after && positionals > 1 {
                out.args.extend(iter.by_ref());
                break;
            }
            continue;
        }
        if !arg.starts_with("--") {
            let takes = known.get(&arg).copied().unwrap_or(false)
                || crate::VALUE_OPTIONS.contains(&arg.as_str());
            out.args.push(arg);
            if takes && let Some(value) = iter.next() {
                out.args.push(value);
            }
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name.to_string(), Some(value.to_string())),
            None => (arg.clone(), None),
        };
        let name = match deprecated
            .iter()
            .find(|(old, _)| name.get(2..) == Some(*old))
        {
            Some((old, new)) => {
                out.warnings.push(format!(
                    "--{old} is deprecated; use --{new} (removed in 2.0)"
                ));
                format!("--{new}")
            }
            None => name,
        };
        match (known.get(&name).copied(), inline) {
            (Some(true), Some(value)) => {
                out.args.push(name);
                out.args.push(value);
            }
            (Some(false), Some(_)) => {
                return Err(format!("{name} does not take a value"));
            }
            (Some(true), None) => {
                out.args.push(name);
                if let Some(value) = iter.next() {
                    out.args.push(value);
                }
            }
            // A flag, or a spelling no parser knows (it says so itself).
            (Some(false), None) => out.args.push(name),
            (None, inline) => out.args.push(match inline {
                Some(value) => format!("{name}={value}"),
                None => name,
            }),
        }
    }
    Ok(out)
}

/// [`tokenize_with`] the CLI's own deprecated spellings.
pub(crate) fn tokenize(args: Vec<String>) -> Result<Tokens, String> {
    tokenize_with(args, cli_spec::DEPRECATED)
}

/// The command path a report names: the subcommand and, for a command
/// with its own (`plugin install`, `config show`), that one too, by their
/// canonical names; `""` for the root render (`rich FILE`, `rich -m …`).
pub(crate) fn command_path(args: &[String]) -> String {
    let Some(word) = crate::subcommand_word(args) else {
        return String::new();
    };
    let spec = cli_spec::spec();
    let Some(top) = spec.find_subcommand(word) else {
        return String::new();
    };
    let mut path = top.name.clone();
    if !top.subcommands.is_empty() {
        let known = switches(&spec, &top.name);
        let mut iter = args.iter().skip_while(|arg| *arg != word).skip(1);
        while let Some(arg) = iter.next() {
            if arg == "--" {
                break;
            }
            if arg.starts_with('-') && arg != "-" {
                if known.get(arg).copied().unwrap_or(false) {
                    iter.next();
                }
                continue;
            }
            if let Some(sub) = top.find_subcommand(arg) {
                path.push(' ');
                path.push_str(&sub.name);
            }
            break;
        }
    }
    path
}

/// Whether the command line uses an experimental part of the CLI (#964
/// item 1): the `mermaid`, `dot`, `profile` and `serve` commands, `deps
/// --graph`, `schema --er`, `--infer` and `--highlighter lumis`. (An Arrow
/// schema and a `.mmd` or `.dot` file found by extension are marked when
/// they are read.)
pub(crate) fn experimental(args: &[String], command: &str) -> bool {
    let top = command.split(' ').next().unwrap_or_default();
    if cli_spec::EXPERIMENTAL_COMMANDS.contains(&top) {
        return true;
    }
    let options: Vec<&str> = args
        .iter()
        .take_while(|arg| *arg != "--")
        .map(String::as_str)
        .collect();
    cli_spec::EXPERIMENTAL_OPTIONS
        .iter()
        .any(|(scope, option)| {
            (scope.is_empty() || *scope == top) && options.contains(&format!("--{option}").as_str())
        })
        || options
            .windows(2)
            .any(|pair| pair == ["--highlighter", "lumis"])
}

/// How many of `args` are rich's own: up to a bare `--`, or up to the
/// program `rich spin COMMAND …` runs, whose arguments are its own (as the
/// tokenizer and `spin`'s parser read them).
fn rich_part(args: &[String]) -> usize {
    let spec = cli_spec::spec();
    let top = crate::subcommand_word(args)
        .and_then(|word| spec.find_subcommand(word))
        .map(|command| command.name.clone())
        .unwrap_or_default();
    let program_after = PROGRAM_COMMANDS.contains(&top.as_str());
    let known = switches(&spec, &top);
    let mut positionals = 0usize;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            return i;
        }
        if !arg.starts_with('-') || arg == "-" {
            positionals += 1;
            if program_after && positionals > 1 {
                return i;
            }
        } else if !arg.contains('=')
            && (known.get(arg).copied().unwrap_or(false)
                || crate::VALUE_OPTIONS.contains(&arg.as_str()))
        {
            i += 1;
        }
        i += 1;
    }
    args.len()
}

/// Whether the command line only asks for help or the version, which print
/// their text and no envelope.
pub(crate) fn informational(args: &[String], command: &str) -> bool {
    let options = || args[..rich_part(args)].iter();
    // `-h` is `--head` for the render commands, as in rich-cli.
    let short_help = matches!(
        command.split(' ').next().unwrap_or_default(),
        "console" | "spin" | "plugin"
    );
    options().any(|arg| arg == "--help" || arg == "--version" || (short_help && arg == "-h"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    fn split(args: &[&str]) -> Result<Vec<String>, String> {
        tokenize(words(args)).map(|tokens| tokens.args)
    }

    #[test]
    fn help_after_spins_program_is_the_programs() {
        let informational = |args: &[&str]| {
            let args = words(args);
            informational(&args, &command_path(&args))
        };
        assert!(informational(&["spin", "--help"]));
        assert!(informational(&["--report", "json", "spin", "-h"]));
        assert!(!informational(&["spin", "sh", "-c", "exit 7", "--help"]));
        assert!(!informational(&[
            "--report",
            "json",
            "spin",
            "true",
            "--version"
        ]));
        assert!(!informational(&["spin", "--", "prog", "--help"]));
        assert!(informational(&["--help"]));
    }

    #[test]
    fn inline_values_split_for_options_that_take_one() {
        assert_eq!(
            split(&["--width=40", "--report=json", "x.md"]).unwrap(),
            words(&["--width", "40", "--report", "json", "x.md"])
        );
        // A value may hold `=` itself, and may be empty.
        assert_eq!(
            split(&["-p", "--title=a=b", "hi"]).unwrap(),
            words(&["-p", "--title", "a=b", "hi"])
        );
        assert_eq!(
            split(&["--title=", "x"]).unwrap(),
            words(&["--title", "", "x"])
        );
        // Subcommands' own options too.
        assert_eq!(
            split(&["spin", "--spinner=dots", "true"]).unwrap(),
            words(&["spin", "--spinner", "dots", "true"])
        );
    }

    #[test]
    fn a_flag_given_a_value_is_refused() {
        let error = split(&["--pager=yes", "x"]).unwrap_err();
        assert!(error.contains("--pager does not take a value"), "{error}");
    }

    #[test]
    fn values_and_what_follows_double_dash_or_a_program_are_untouched() {
        assert_eq!(
            split(&["--title", "--width=3", "x"]).unwrap(),
            words(&["--title", "--width=3", "x"])
        );
        assert_eq!(
            split(&["-p", "--", "--width=3"]).unwrap(),
            words(&["-p", "--", "--width=3"])
        );
        assert_eq!(
            split(&["spin", "--title=Build", "make", "--jobs=4"]).unwrap(),
            words(&["spin", "--title", "Build", "make", "--jobs=4"])
        );
        // An option no parser knows is left for its parser to refuse.
        assert_eq!(split(&["--bogus=1"]).unwrap(), words(&["--bogus=1"]));
    }

    /// The nightly `cli_files` fuzz target's finding (2026-12-15 and
    /// 2026-12-19): a `--` that is an option's value ends nothing, as the
    /// parsers read it (`--head` takes the next word, whatever it is). The
    /// tokenizer split what followed only when an earlier word had an `=`.
    #[test]
    fn a_double_dash_that_is_a_value_ends_nothing() {
        assert_eq!(
            split(&["--head", "--", "--width=3"]).unwrap(),
            words(&["--head", "--", "--width", "3"])
        );
        assert_eq!(
            split(&["-h", "--", "--width=3"]).unwrap(),
            words(&["-h", "--", "--width", "3"])
        );
        // The same line with an inline value before it always split.
        assert_eq!(
            split(&["--title=x", "--head", "--", "--width=3"]).unwrap(),
            words(&["--title", "x", "--head", "--", "--width", "3"])
        );
        // The next `--` is the end, and what follows it is untouched.
        assert_eq!(
            split(&["--head", "--", "--", "--width=3"]).unwrap(),
            words(&["--head", "--", "--", "--width=3"])
        );
        // The fuzzer's lines, each read twice to the same words.
        for found in [
            &["*e", "--jobs=2", "e", "--jobs", "--", "--width=3@"][..],
            &["e --jobs=4", "pin", "-h", "--", "--width=8"][..],
        ] {
            let once = split(found).unwrap();
            assert_eq!(tokenize(once.clone()).unwrap().args, once, "{found:?}");
        }
    }

    #[test]
    fn deprecated_spellings_become_their_replacement_with_a_warning() {
        let tokens =
            tokenize_with(words(&["--old-width=40", "x"]), &[("old-width", "width")]).unwrap();
        assert_eq!(tokens.args, words(&["--width", "40", "x"]));
        assert_eq!(
            tokens.warnings,
            ["--old-width is deprecated; use --width (removed in 2.0)"]
        );
    }

    #[test]
    fn long_switches_agree_about_taking_a_value_within_a_command() {
        // Within one command and its subcommands, a long switch either
        // takes a value or does not, or `--name=value` could split
        // differently from the parser that reads it.
        fn walk(command: &CommandSpec, seen: &mut BTreeMap<String, bool>, path: &str) {
            for arg in command.args.iter().filter(|arg| !arg.positional) {
                for switch in arg.switches().into_iter().filter(|s| s.starts_with("--")) {
                    let takes = arg.takes_value();
                    let known = *seen.entry(switch.clone()).or_insert(takes);
                    assert_eq!(known, takes, "{path} {switch}");
                }
            }
            for sub in &command.subcommands {
                walk(sub, seen, &format!("{path} {}", sub.name));
            }
        }
        for command in &cli_spec::spec().subcommands {
            walk(command, &mut BTreeMap::new(), &command.name);
        }
    }

    #[test]
    fn command_paths_are_canonical() {
        let path = |args: &[&str]| command_path(&words(args));
        assert_eq!(path(&["README.md"]), "");
        assert_eq!(path(&["-m", "x"]), "");
        assert_eq!(path(&["md", "x"]), "markdown");
        assert_eq!(path(&["plugin", "install", "x"]), "plugin install");
        assert_eq!(path(&["--report", "json", "config", "show"]), "config show");
        assert_eq!(path(&["--", "plugin"]), "");
    }

    #[test]
    fn the_experimental_set_is_recognised() {
        let is = |args: &[&str]| {
            let args = words(args);
            experimental(&args, &command_path(&args))
        };
        assert!(is(&["mmd", "x"]));
        assert!(is(&["graphviz", "x"]));
        assert!(is(&["deps", "--graph"]));
        assert!(is(&["schema", "--er", "x.sql"]));
        assert!(is(&["--csv", "--infer", "x.csv"]));
        assert!(is(&["--highlighter", "lumis", "x.rs"]));
        assert!(!is(&["deps"]));
        assert!(!is(&["markdown", "x"]));
        assert!(!is(&["-p", "--", "--infer"]));
    }
}
