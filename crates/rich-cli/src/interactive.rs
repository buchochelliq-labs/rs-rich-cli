//! `rich choose`, `rich filter`, `rich input`, `rich confirm`,
//! `rich pager`, `rich write`, `rich file`, `rich color`, `rich asset`,
//! `rich explore` and `rich date` (#493, #494, #465, #719): the
//! rs-rich-interact components as
//! shell commands. Not upstream: a CLI convenience over the rs-rich-interact
//! library.
//!
//! They are made for scripts. The answer goes to standard output and the
//! component paints on standard error, so `choice=$(rich choose a b c)`
//! works; keys come from the terminal even when standard input is the list
//! (`ls | rich filter`). The exit code reports what happened: 0 answered
//! (for `confirm`, yes), 1 cancelled (for `confirm`, no), 130 interrupted
//! with Ctrl+C, 2 a usage error, 3 no answer without a terminal.
//!
//! Without a terminal they follow rs-rich-interact's degradation policy:
//! `input`, `confirm`, `color` and `asset`, and `choose` from arguments, ask
//! (and `date`) line by line on standard error; `choose` from standard
//! input and `file`
//! answer with `--selected`; `filter` prints the lines that match `--value`,
//! so it is a fuzzy `grep` in a pipeline; `pager` writes the content out;
//! `write` answers with what standard input held; `explore` prints the
//! document's tree, as `rich --inspect` would.
//!
//! `--mouse` (#476) turns mouse reporting on where a command has something
//! to click: rows, buttons, the border beside a preview. It is off by
//! default, since it takes text selection away from the terminal.
use super::*;

use std::io::{IsTerminal, Read};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rich_ext::cli_doc::{ArgSpec, CommandSpec};
use rich_interact::datetime::{Date, DateTime, Time};
use rich_interact::item::{Item, Preview};
use rich_interact::{
    AssetKind, AssetPicker, Choice, ColorFormat, ColorPicker, Confirm, DataExplorer, DatePicker,
    DateTimePicker, Error as RunError, Fallback, FileMode, FilePicker, Input, LoopOptions,
    MultiSelect, NotInteractive, Outcome, Output, Pager, Policy, RunOptions, Select,
    SessionOptions, TextArea, TimePicker,
};

use crate::inspect::InputFormat;

/// The commands, in the order help lists them.
const COMMANDS: &[&str] = &[
    "choose", "filter", "input", "confirm", "pager", "write", "file", "color", "asset", "explore",
    "date",
];

/// The command word, when the first word that is not an option is one and
/// no render mode flag came before it (`rich -p choose` prints the word).
pub(super) fn requested(args: &[String]) -> Option<&'static str> {
    let word = super::subcommand_word(args)?;
    COMMANDS.iter().copied().find(|command| word == *command)
}

pub(super) const EXIT_CANCELLED: u8 = 1;
pub(super) const EXIT_INTERRUPTED: u8 = 130;
/// What an outcome rs-rich-interact may add later is reported as (exit 3,
/// the input class): no answer.
pub(super) const NO_ANSWER: &str = "no answer";

/// The most standard input (or a paged file) read, so an endless input such
/// as `yes` ends with an error instead of exhausting memory.
const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
/// The most items `choose` and `filter` read from standard input.
pub(super) const MAX_ITEMS: usize = 1_000_000;
/// The most nodes `explore` lists. The explorer keeps a few hundred bytes a
/// node, so 64 MiB of `[0,0,…]` (32 million nodes) would take gigabytes;
/// past this a document is better narrowed first (`--inspect --select`).
const MAX_EXPLORE_NODES: usize = 1_000_000;
/// How long a `--preview` command may run before it is killed.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(5);
/// The most output kept from a `--preview` command.
const PREVIEW_MAX_BYTES: usize = 1024 * 1024;
/// The most lines of a preview kept for the pane.
const PREVIEW_MAX_LINES: usize = 1000;

/// The commands' help: registered with the root spec in `cli_spec`.
pub(super) fn commands() -> Vec<CommandSpec> {
    let preview = ArgSpec::option("preview").value_name("COMMAND").help(
        "Show COMMAND's output for the focused item beside the list; `{}` is the item, \
         shell-quoted, and $COLUMNS the pane's width (e.g. `rich {} --force-terminal`)",
    );
    let mouse = ArgSpec::flag("mouse").help(
        "Report the mouse: click a row to focus it and again to pick it, drag the border beside \
         a preview (off by default: it takes text selection from the terminal)",
    );
    let height = ArgSpec::option("height")
        .value_name("ROWS")
        .help("Show at most ROWS at once (default 10), fewer when the terminal is shorter");
    let pick = |name: &str, about: &str| {
        CommandSpec::new(name)
            .about(about)
            .usage(format!("{name} [OPTIONS] [ITEM...]"))
            .arg(
                ArgSpec::positional("ITEM")
                    .multiple(true)
                    .help("The items; without any, one per line from standard input"),
            )
            .arg(
                ArgSpec::option("header")
                    .value_name("TEXT")
                    .help("The prompt above the list"),
            )
            .arg(
                ArgSpec::flag("multi")
                    .help("Pick several: Tab marks, Enter returns the marked items, one per line"),
            )
            .arg(
                ArgSpec::option("selected")
                    .value_name("ITEM")
                    .multiple(true)
                    .help("Focus ITEM (with --multi, mark it); the answer without a terminal"),
            )
            .arg(ArgSpec::option("height").value_name("ROWS").help(
                "Show at most ROWS items at once (default 10), fewer when the terminal is \
                         shorter",
            ))
            .arg(preview.clone())
            .arg(mouse.clone())
    };
    vec![
        pick(
            "choose",
            "Pick from ITEMs with a fuzzy-filtered list and print the choice; exits 1 when \
             cancelled",
        )
        .example(
            "branch=$(git branch --format='%(refname:short)' | rich choose)",
            "A branch",
        )
        .example(
            "rich choose --preview 'rich {} --force-terminal' *.md",
            "Preview each file as rich renders it",
        ),
        pick(
            "filter",
            "Type to filter ITEMs and print the choice; without a terminal, print the lines \
             that match --value",
        )
        .arg(
            ArgSpec::option("value")
                .value_name("QUERY")
                .help("Start with QUERY typed"),
        )
        .example("ls | rich filter", "Pick a file")
        .example(
            "rich filter --value err < log.txt",
            "Fuzzy grep in a pipeline",
        ),
        CommandSpec::new("input")
            .about("Read one line with editing and history, and print it")
            .usage("input [OPTIONS]")
            .arg(
                ArgSpec::option("prompt")
                    .value_name("TEXT")
                    .help("The prompt (default \"Input\")"),
            )
            .arg(
                ArgSpec::option("placeholder")
                    .value_name("TEXT")
                    .help("Shown while the line is empty"),
            )
            .arg(
                ArgSpec::option("value")
                    .value_name("TEXT")
                    .help("Start with TEXT typed"),
            )
            .arg(
                ArgSpec::option("default")
                    .value_name("TEXT")
                    .help("The answer to an empty line, and without a terminal"),
            )
            .arg(
                ArgSpec::flag("password")
                    .help("Hide what is typed; without a terminal, read with echo off"),
            )
            .arg(
                ArgSpec::flag("required")
                    .help("Refuse an empty answer: Enter shows an error under the line and waits"),
            )
            .example(
                "name=$(rich input --prompt Name --placeholder 'Ada Lovelace')",
                "A name",
            )
            .example(
                "rich input --prompt Project --required",
                "An answer that cannot be empty",
            ),
        CommandSpec::new("confirm")
            .about("Ask a yes-or-no question; exits 0 for yes and 1 for no")
            .usage("confirm [OPTIONS] [QUESTION]")
            .arg(ArgSpec::positional("QUESTION").help("The question (default \"Are you sure?\")"))
            .arg(
                ArgSpec::option("default")
                    .value_name("ANSWER")
                    .choices(["yes", "no"])
                    .help("The focused answer, and the answer without a terminal"),
            )
            .arg(
                ArgSpec::option("affirmative")
                    .value_name("LABEL")
                    .help("The yes label (default Yes)"),
            )
            .arg(
                ArgSpec::option("negative")
                    .value_name("LABEL")
                    .help("The no label (default No)"),
            )
            .arg(ArgSpec::flag("mouse").help("Report the mouse: the answers are buttons to click"))
            .example(
                "rich confirm 'Deploy to production?' && ./deploy",
                "Guard a command",
            ),
        CommandSpec::new("pager")
            .about(
                "Page FILE (or standard input), keeping its colours: arrows and Space scroll, / \
                 searches, q quits; without a terminal, write it out",
            )
            .usage("pager [OPTIONS] [FILE]")
            .arg(ArgSpec::positional("FILE").help("The file; `-` or none reads standard input"))
            .arg(
                ArgSpec::option("search")
                    .value_name("QUERY")
                    .help("Start with QUERY searched"),
            )
            .arg(ArgSpec::option("sticky").value_name("LINES").help(
                "Keep the first LINES lines on top while the rest scroll; `table` (the \
                 default) keeps a table's header there when the content starts with one, 0 \
                 nothing",
            ))
            .example("git log --color | rich pager", "Page coloured output")
            .example(
                "PAGER='rich pager' rich data.csv --pager",
                "Page a table with its header on top",
            ),
        CommandSpec::new("write")
            .about(
                "Write several lines and print them: Enter starts a line, Ctrl+D submits, Esc \
                 cancels; without a terminal, print standard input",
            )
            .usage("write [OPTIONS]")
            .arg(
                ArgSpec::option("header")
                    .value_name("TEXT")
                    .help("The prompt above the text (default \"Write\")"),
            )
            .arg(
                ArgSpec::option("placeholder")
                    .value_name("TEXT")
                    .help("Shown while the text is empty"),
            )
            .arg(
                ArgSpec::option("value")
                    .value_name("TEXT")
                    .help("Start with TEXT (standard input, when it is piped, otherwise)"),
            )
            .arg(
                ArgSpec::option("height")
                    .value_name("ROWS")
                    .help("Rows of text shown (default 5), fewer when the terminal is shorter"),
            )
            .arg(
                ArgSpec::option("char-limit")
                    .value_name("N")
                    .help(
                        "At most N characters (grapheme clusters: an emoji sequence or an accented \
                         letter is one), line breaks included",
                    ),
            )
            .arg(ArgSpec::flag("show-line-numbers").help("Number the lines"))
            .example(
                "message=$(rich write --header 'Commit message')",
                "A multi-line answer",
            ),
        CommandSpec::new("file")
            .about(
                "Browse from DIR (default .) and print the path picked: type to filter, → opens, ← \
                 goes up, Ctrl+T shows hidden files, and with --multi Tab marks several; without \
                 a terminal, print --selected",
            )
            .usage("file [OPTIONS] [DIR]")
            .arg(ArgSpec::positional("DIR").help("Where to start (default the current directory)"))
            .arg(
                ArgSpec::option("header")
                    .value_name("TEXT")
                    .help("The prompt above the list"),
            )
            .arg(height.clone())
            .arg(
                ArgSpec::option("value")
                    .value_name("QUERY")
                    .help("Start with QUERY typed"),
            )
            .arg(ArgSpec::flag("multi").help(
                "Pick several: Tab marks in any directory, Enter prints the marked paths, one \
                 per line, in the order marked",
            ))
            .arg(
                ArgSpec::option("selected")
                    .value_name("PATH")
                    .multiple(true)
                    .help("The answer without a terminal (with --multi, mark PATH; repeatable)"),
            )
            .arg(ArgSpec::flag("all").help("Show hidden files to begin with"))
            .arg(ArgSpec::flag("directory").help(
                "Pick directories (files are not listed, unless --file is given too: then either)",
            ))
            .arg(ArgSpec::flag("file").help("Pick files (the default)"))
            .arg(
                ArgSpec::option("extension")
                    .value_name("EXT")
                    .multiple(true)
                    .help("List only files ending in .EXT (repeatable, or comma-separated)"),
            )
            .arg(mouse.clone())
            .example("$EDITOR \"$(rich file src)\"", "Open a file picked from src")
            .example("rich file --directory ~", "Pick a directory")
            .example(
                "rich file --multi --extension md docs | xargs wc -l",
                "Pick several Markdown files",
            ),
        CommandSpec::new("color")
            .about(
                "Pick a colour and print it: rich's named colours, the 256 palette (Tab), or hex and \
                 rgb typed in, with a live swatch",
            )
            .usage("color [OPTIONS]")
            .arg(
                ArgSpec::option("header")
                    .value_name("TEXT")
                    .help("The prompt (default \"Colour\")"),
            )
            .arg(
                ArgSpec::option("value")
                    .value_name("TEXT")
                    .help("Start with TEXT typed: a name to filter by, or a colour"),
            )
            .arg(
                ArgSpec::option("default")
                    .value_name("COLOR")
                    .help("The answer without a terminal, and to an empty line"),
            )
            .arg(
                ArgSpec::option("format")
                    .value_name("FORMAT")
                    .choices(["hex", "name", "rgb"])
                    .help("How to print it: #rrggbb (default), a rich name, or rgb(r,g,b)"),
            )
            .arg(height.clone())
            .arg(mouse.clone())
            .example(
                "rich --style \"bold $(rich color --format name)\" --print Hello",
                "Style text with a picked colour",
            ),
        CommandSpec::new("asset")
            .about("Pick an emoji, a box style or a spinner, with a preview, and print it")
            .usage("asset [OPTIONS]")
            .arg(
                ArgSpec::option("kind")
                    .value_name("KIND")
                    .choices(["emoji", "box", "spinner", "micro"])
                    .help(
                        "What to pick (default emoji): an emoji prints as itself, a box style, \
                         spinner or micro asset by name",
                    ),
            )
            .arg(
                ArgSpec::option("header")
                    .value_name("TEXT")
                    .help("The prompt above the list"),
            )
            .arg(height.clone())
            .arg(
                ArgSpec::option("value")
                    .value_name("QUERY")
                    .help("Start with QUERY typed"),
            )
            .arg(
                ArgSpec::option("selected")
                    .value_name("NAME")
                    .help("Focus NAME; the answer without a terminal and to an empty line"),
            )
            .arg(mouse.clone())
            .arg(ArgSpec::flag("micro-project").help(
                "With --kind micro, list the project's ./.rich/micro/ assets too (trust it)",
            ))
            .example(
                "rich asset --kind box",
                "Pick one of rich's box styles by name, for --panel",
            )
            .example(
                "rich asset --kind micro",
                "Pick a micro asset by name, for :micro:NAME: in --print --emoji text",
            ),
        CommandSpec::new("explore")
            .about(
                "Explore a JSON, YAML, TOML, XML, INI or .env document: ← → fold, type to search, \
                 Ctrl+Y copies the path and Alt+Y the value (OSC 52), Enter prints the path; \
                 without a terminal, print the tree",
            )
            .usage("explore [OPTIONS] [FILE]")
            .arg(ArgSpec::positional("FILE").help("The document; `-` or none reads standard input"))
            .arg(
                ArgSpec::option("format")
                    .value_name("FORMAT")
                    .choices(["auto", "json", "yaml", "toml", "xml", "ini", "env"])
                    .help(
                        "The document's format (default auto: from the file name, then the \
                         content), as for --inspect",
                    ),
            )
            .arg(
                ArgSpec::option("header")
                    .value_name("TEXT")
                    .help("The prompt above the tree (default the file name)"),
            )
            .arg(height)
            .arg(
                ArgSpec::option("value")
                    .value_name("QUERY")
                    .help("Start with QUERY searched"),
            )
            .arg(
                ArgSpec::option("print")
                    .value_name("WHAT")
                    .choices(["path", "value"])
                    .help(
                        "What Enter prints: the node's JSONPath (default), or its value (a \
                         string as it is, anything else as JSON)",
                    ),
            )
            .arg(ArgSpec::flag("icons").help(
                "Mark true, false and null values with the status/success, status/error and \
                 status/info micro assets (drawn as the terminal can, or their emoji)",
            ))
            .arg(mouse)
            .example("rich explore package.json", "Browse a document")
            .example(
                "rich --inspect --select \"$(rich explore config.yaml)\" config.yaml",
                "Pick a node, then show it",
            )
            .example(
                "kubectl get pods -o json | rich explore --print value",
                "Pick a value from a command's output",
            ),
        date_command(),
    ]
}

/// Parsed options, for every command (each takes its own subset).
#[derive(Default)]
struct Args {
    command: &'static str,
    positionals: Vec<String>,
    header: Option<String>,
    multi: bool,
    selected: Vec<String>,
    height: Option<usize>,
    preview: Option<String>,
    value: Option<String>,
    prompt: Option<String>,
    placeholder: Option<String>,
    default: Option<String>,
    /// `rich input --password`: what is typed is masked.
    masked: bool,
    /// `rich input --required`.
    required: bool,
    affirmative: Option<String>,
    negative: Option<String>,
    search: Option<String>,
    /// `rich pager --sticky`: the lines kept on top; `None` is a table's
    /// header.
    sticky: Option<usize>,
    mouse: bool,
    char_limit: Option<usize>,
    line_numbers: bool,
    all: bool,
    directory: bool,
    file: bool,
    extensions: Vec<String>,
    format: Option<String>,
    /// `rich explore --format`.
    data_format: Option<InputFormat>,
    /// `rich explore --print`: `value` rather than the path.
    print_value: bool,
    kind: Option<String>,
    /// `rich explore --icons`.
    icons: bool,
    /// `--micro-project`: the project's micro assets are trusted.
    micro_project: bool,
    /// `rich date --min` and `--max`.
    min: Option<String>,
    max: Option<String>,
    /// `rich date --seconds` and `--twelve-hour`.
    seconds: bool,
    twelve_hour: bool,
    /// The global `--no-color`.
    no_color: bool,
}

fn parse_args(command: &'static str, args: &[String]) -> Result<Args, String> {
    let mut parsed = Args {
        command,
        ..Args::default()
    };
    let allowed: &[&str] = match command {
        "choose" => &[
            "--header",
            "--multi",
            "--selected",
            "--height",
            "--preview",
            "--mouse",
        ],
        "filter" => &[
            "--header",
            "--multi",
            "--selected",
            "--height",
            "--preview",
            "--value",
            "--mouse",
        ],
        "write" => &[
            "--header",
            "--placeholder",
            "--value",
            "--height",
            "--char-limit",
            "--show-line-numbers",
        ],
        "file" => &[
            "--header",
            "--multi",
            "--height",
            "--value",
            "--selected",
            "--all",
            "--directory",
            "--file",
            "--extension",
            "--mouse",
        ],
        "color" => &[
            "--header",
            "--value",
            "--default",
            "--format",
            "--height",
            "--mouse",
        ],
        "asset" => &[
            "--kind",
            "--header",
            "--height",
            "--value",
            "--selected",
            "--mouse",
            "--micro-project",
            "--no-micro-project",
        ],
        "input" => &[
            "--prompt",
            "--placeholder",
            "--value",
            "--default",
            "--password",
            "--required",
        ],
        "confirm" => &["--default", "--affirmative", "--negative", "--mouse"],
        "date" => &[
            "--kind",
            "--header",
            "--value",
            "--default",
            "--min",
            "--max",
            "--seconds",
            "--twelve-hour",
            "--mouse",
        ],
        "explore" => &[
            "--format", "--header", "--height", "--value", "--print", "--mouse", "--icons",
        ],
        _ => &["--search", "--sticky"],
    };
    let mut seen_command = false;
    let mut options_done = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if options_done || !arg.starts_with('-') || arg == "-" {
            if !seen_command && arg == command {
                seen_command = true;
            } else {
                parsed.positionals.push(arg.clone());
            }
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        if name == "--" {
            options_done = true;
            continue;
        }
        // The global options every command takes. `--report` was read by
        // `dispatch`; here it only has to be well formed.
        match name {
            "--no-config" | "--machine-json" => continue,
            "--no-color" => {
                parsed.no_color = true;
                continue;
            }
            // Spelled as the other commands take it: `--report json`.
            "--report" if inline.is_none() => {
                ReportFormat::Human.apply_option(name, iter.next().map(String::as_str))?;
                continue;
            }
            _ => {}
        }
        if !allowed.contains(&name) {
            return Err(format!("unknown option {name} for `rich {command}`"));
        }
        let mut value = || -> Result<String, String> {
            match inline.clone() {
                Some(value) => Ok(value),
                None => iter
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{name} needs a value")),
            }
        };
        match name {
            "--header" => parsed.header = Some(value()?),
            "--multi" => parsed.multi = true,
            "--password" => parsed.masked = true,
            "--mouse" => parsed.mouse = true,
            "--icons" => parsed.icons = true,
            "--micro-project" => parsed.micro_project = true,
            "--no-micro-project" => parsed.micro_project = false,
            "--show-line-numbers" => parsed.line_numbers = true,
            "--all" => parsed.all = true,
            "--directory" => parsed.directory = true,
            "--file" => parsed.file = true,
            "--char-limit" => {
                let chars = value()?;
                parsed.char_limit = Some(
                    chars
                        .parse::<usize>()
                        .ok()
                        .filter(|chars| *chars > 0)
                        .ok_or_else(|| {
                            format!("--char-limit: {chars:?} is not a positive number")
                        })?,
                );
            }
            "--extension" => {
                for extension in value()?.split(',') {
                    let extension = extension.trim().trim_start_matches('.');
                    if !extension.is_empty() {
                        parsed.extensions.push(extension.to_string());
                    }
                }
            }
            "--kind" if command == "date" => {
                let kind = value()?;
                if !matches!(kind.as_str(), "date" | "time" | "datetime") {
                    return Err(format!("--kind: {kind:?} is not date, time or datetime"));
                }
                parsed.kind = Some(kind);
            }
            "--min" => parsed.min = Some(value()?),
            "--max" => parsed.max = Some(value()?),
            "--seconds" => parsed.seconds = true,
            "--twelve-hour" => parsed.twelve_hour = true,
            "--format" if command == "explore" => {
                parsed.data_format = Some(InputFormat::parse(&value()?)?);
            }
            "--print" => {
                let what = value()?;
                parsed.print_value = match what.as_str() {
                    "path" => false,
                    "value" => true,
                    _ => return Err(format!("--print: {what:?} is not path or value")),
                };
            }
            "--format" => {
                let format = value()?;
                if !matches!(format.as_str(), "hex" | "name" | "rgb") {
                    return Err(format!("--format: {format:?} is not hex, name or rgb"));
                }
                parsed.format = Some(format);
            }
            "--kind" => {
                let kind = value()?;
                let micro = cfg!(feature = "art") && kind == "micro";
                if !micro && !matches!(kind.as_str(), "emoji" | "box" | "spinner") {
                    return Err(format!(
                        "--kind: {kind:?} is not emoji, box, spinner or micro{}",
                        if cfg!(feature = "art") {
                            ""
                        } else {
                            " (micro needs a build with the art feature)"
                        }
                    ));
                }
                parsed.kind = Some(kind);
            }
            "--required" => parsed.required = true,
            "--selected" => parsed.selected.push(value()?),
            "--height" => {
                let rows = value()?;
                parsed.height = Some(
                    rows.parse::<usize>()
                        .ok()
                        .filter(|rows| *rows > 0)
                        .ok_or_else(|| format!("--height: {rows:?} is not a positive number"))?,
                );
            }
            "--preview" => parsed.preview = Some(value()?),
            "--value" => parsed.value = Some(value()?),
            "--prompt" => parsed.prompt = Some(value()?),
            "--placeholder" => parsed.placeholder = Some(value()?),
            "--default" => parsed.default = Some(value()?),
            "--affirmative" => parsed.affirmative = Some(value()?),
            "--negative" => parsed.negative = Some(value()?),
            "--sticky" => {
                let lines = value()?;
                parsed.sticky = match lines.as_str() {
                    "table" => None,
                    lines => Some(lines.parse::<usize>().map_err(|_| {
                        format!("--sticky: {lines:?} is not a number of lines or table")
                    })?),
                };
            }
            _ => parsed.search = Some(value()?),
        }
    }
    // Arguments that were not valid Unicode are text here (items, prompts),
    // shown lossily; only the pager's FILE and the file picker's DIR and
    // --selected are paths, read through fs_path.
    if !matches!(command, "pager" | "file" | "explore") {
        for positional in &mut parsed.positionals {
            *positional = text_arg(positional);
        }
    }
    for text in [
        &mut parsed.header,
        &mut parsed.preview,
        &mut parsed.value,
        &mut parsed.prompt,
        &mut parsed.placeholder,
        &mut parsed.default,
        &mut parsed.affirmative,
        &mut parsed.negative,
        &mut parsed.search,
        &mut parsed.min,
        &mut parsed.max,
    ]
    .into_iter()
    .flatten()
    {
        *text = text_arg(text);
    }
    if command != "file" {
        for selected in &mut parsed.selected {
            *selected = text_arg(selected);
        }
    }
    match command {
        "input" if !parsed.positionals.is_empty() => {
            return Err("`rich input` takes no arguments; the prompt is --prompt".into());
        }
        "confirm" if parsed.positionals.len() > 1 => {
            return Err("`rich confirm` takes one QUESTION; quote it".into());
        }
        "confirm" => {
            if let Some(default) = parsed.default.as_deref()
                && !matches!(default, "yes" | "no")
            {
                return Err(format!("--default: {default:?} is not yes or no"));
            }
        }
        "pager" if parsed.positionals.len() > 1 => return Err("`rich pager` pages one FILE".into()),
        "explore" if parsed.positionals.len() > 1 => {
            return Err("`rich explore` explores one FILE".into());
        }
        "date" => date_values(&parsed).map(|_| ())?,
        "write" | "color" | "asset" if !parsed.positionals.is_empty() => {
            return Err(format!(
                "`rich {command}` takes no arguments; the prompt is --header"
            ));
        }
        "color"
            if parsed
                .default
                .as_deref()
                .is_some_and(|default| !ColorPicker::is_color(default)) =>
        {
            let default = parsed.default.as_deref().unwrap_or_default();
            return Err(format!("--default: {default:?} is not a colour"));
        }
        "file" if parsed.positionals.len() > 1 => {
            return Err("`rich file` starts from one DIR".into());
        }
        "explore" if parsed.icons && !cfg!(feature = "art") => {
            return Err("--icons needs a build with the art feature".into());
        }
        "file" if parsed.selected.len() > 1 && !parsed.multi => {
            return Err("--selected is given once, unless with --multi".into());
        }
        "asset" if parsed.selected.len() > 1 => {
            return Err("--selected is given once".into());
        }
        _ => {}
    }
    Ok(parsed)
}

pub(super) fn dispatch(command: &'static str, args: &[String]) -> ExitCode {
    let json = wants_json_report(args);
    if args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--help")
    {
        let no_color = cli_spec::no_color_requested(args);
        if let Some(help) = cli_spec::subcommand_help(&[command], no_color) {
            authoring::out(&format!("{help}\n"));
        }
        return ExitCode::SUCCESS;
    }
    let result = parse_args(command, args).map_err(|message| (ExitClass::Usage, message));
    let result = result.and_then(|args| match command {
        "choose" | "filter" => pick(&args),
        "input" => input(&args),
        "confirm" => confirm(&args),
        "write" => write(&args),
        "file" => file(&args),
        "color" => color(&args),
        "asset" => asset(&args),
        "explore" => explore(&args),
        "date" => date(&args),
        _ => pager(&args),
    });
    match result {
        Ok(code) => report(json, code),
        Err((ExitClass::Usage, message)) => {
            emit_error(json, ExitClass::Usage, &format!("{message} (try --help)"))
        }
        Err((class, message)) => emit_error(json, class, &message),
    }
}

/// The report envelope, on standard error, for an answered command; an
/// answer of no (exit 1) or an interrupt (130) is not a failure to report.
pub(super) fn report(json: bool, code: ExitCode) -> ExitCode {
    if json && code == ExitCode::SUCCESS {
        emit_success_report(ReportFormat::Json);
    }
    code
}

pub(super) type Answer = Result<ExitCode, (ExitClass, String)>;

/// Painted on standard error, inline below the cursor.
pub(super) fn run_options(fallback: Fallback, no_color: bool) -> RunOptions {
    RunOptions::default()
        .policy(Policy::default().fallback(fallback).tty_keys(true))
        .session(
            SessionOptions::default()
                .output(Output::Stderr)
                .bracketed_paste(true),
        )
        .paint(LoopOptions::default().no_color(no_color || LoopOptions::default().no_color))
}

/// Print `lines` and exit 0, or report how the component ended.
fn finish(outcome: Result<Outcome<Vec<String>>, RunError>) -> Answer {
    match outcome {
        Ok(Outcome::Done(lines)) => {
            let mut out = String::new();
            for line in lines {
                out.push_str(&line);
                out.push('\n');
            }
            write_stdout(&out)
        }
        Ok(Outcome::Cancelled) => Ok(ExitCode::from(EXIT_CANCELLED)),
        Ok(Outcome::Interrupted) => Ok(ExitCode::from(EXIT_INTERRUPTED)),
        // An ending this version does not know: no answer.
        Ok(_) => Err((ExitClass::Input, NO_ANSWER.to_string())),
        Err(error) => Err((ExitClass::Input, error.to_string())),
    }
}

pub(super) fn write_stdout(text: &str) -> Answer {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Ok(()) => Ok(ExitCode::SUCCESS),
        // A consumer such as `head` may stop reading: that is success.
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(ExitCode::SUCCESS),
        Err(error) => Err((
            ExitClass::Input,
            format!("could not write the answer: {error}"),
        )),
    }
}

/// At most `limit` bytes of `reader`, or an input error (exit 3) naming
/// `what` when there is more.
pub(super) fn read_bounded(
    reader: impl Read,
    limit: usize,
    what: &str,
) -> Result<Vec<u8>, (ExitClass, String)> {
    let mut bytes = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| (ExitClass::Input, format!("could not read {what}: {error}")))?;
    if bytes.len() > limit {
        return Err((
            ExitClass::Input,
            format!("{what} is over the {} MiB limit", limit / (1024 * 1024)),
        ));
    }
    Ok(bytes)
}

/// Standard input, up to [`MAX_INPUT_BYTES`], as text: invalid UTF-8 is
/// replaced rather than failing the command.
pub(super) fn read_stdin() -> Result<String, (ExitClass, String)> {
    let bytes = read_bounded(std::io::stdin().lock(), MAX_INPUT_BYTES, "standard input")?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `choose` and `filter`.
fn pick(args: &Args) -> Answer {
    let from_stdin = args.positionals.is_empty() || args.positionals == ["-"];
    let items: Vec<String> = if from_stdin {
        if std::io::stdin().is_terminal() {
            return Err((
                ExitClass::Usage,
                format!(
                    "`rich {}` needs ITEMs, or lines on standard input",
                    args.command
                ),
            ));
        }
        let text = read_stdin()?;
        if text.lines().nth(MAX_ITEMS).is_some() {
            return Err((
                ExitClass::Input,
                format!("standard input is over the {MAX_ITEMS} line limit"),
            ));
        }
        // `filter` keeps every line, as grep would; a blank choice is no
        // choice.
        text.lines()
            .filter(|line| args.command == "filter" || !line.trim().is_empty())
            .map(str::to_string)
            .collect()
    } else {
        args.positionals.clone()
    };
    if items.is_empty() {
        return Err((ExitClass::Usage, "no items to choose from".into()));
    }
    let options = run_options(
        if from_stdin {
            // Standard input was the list, so there is nothing left to ask on.
            Fallback::Default
        } else {
            Fallback::Prompt
        },
        args.no_color,
    );
    // Without a terminal, `filter` is a filter: the matching lines, best
    // first.
    if args.command == "filter" && options.policy.detect_for(options.session.output).is_err() {
        let query = args.value.as_deref().unwrap_or("");
        let ranked = rich_interact::fuzzy::rank(query, items.iter().map(String::as_str));
        let out: String = ranked
            .into_iter()
            .map(|(index, _)| format!("{}\n", items[index]))
            .collect();
        return write_stdout(&out);
    }
    let prompt = args.header.clone().unwrap_or_else(|| match args.command {
        "filter" => "Filter".to_string(),
        _ => "Choose".to_string(),
    });
    let entries: Vec<Item<String>> = items
        .iter()
        .map(|item| {
            // Items are often names from elsewhere (files, branches): paint
            // their controls as text, but answer with the item as it came.
            let entry = Item::new(item.clone(), crate::controls::visible(item));
            match &args.preview {
                Some(command) => entry.preview(Preview::Renderable(Arc::new(CommandPreview::new(
                    command.clone(),
                    item.clone(),
                )))),
                None => entry,
            }
        })
        .collect();
    let selected: Vec<usize> = args
        .selected
        .iter()
        .filter_map(|wanted| items.iter().position(|item| item == wanted))
        .collect();
    if args.multi {
        // Nothing marked is no default: without a terminal, say so (exit 3)
        // rather than answer with nothing.
        if selected.is_empty()
            && options.policy.fallback == Fallback::Default
            && let Err(reason) = options.policy.detect_for(options.session.output)
        {
            return Err((
                ExitClass::Input,
                RunError::NotInteractive(NotInteractive::NoDefault(reason)).to_string(),
            ));
        }
        let mut select = MultiSelect::new(prompt, entries)
            .marked(selected)
            .with_mouse(args.mouse);
        if args.preview.is_some() {
            select = select.repaint_every(PREVIEW_REPAINT);
        }
        if let Some(rows) = args.height {
            select = select.height(rows);
        }
        if let Some(query) = &args.value {
            select = select.query(query.clone());
        }
        finish(rich_interact::run(select, &options))
    } else {
        let mut select = Select::new(prompt, entries).with_mouse(args.mouse);
        if args.preview.is_some() {
            select = select.repaint_every(PREVIEW_REPAINT);
        }
        if let Some(&index) = selected.first() {
            select = select.default(index);
        }
        if let Some(rows) = args.height {
            select = select.height(rows);
        }
        if let Some(query) = &args.value {
            select = select.query(query.clone());
        }
        finish(rich_interact::run(select, &options).map(|outcome| outcome.map(|value| vec![value])))
    }
}

fn input(args: &Args) -> Answer {
    let prompt = args.prompt.clone().unwrap_or_else(|| "Input".into());
    let mut input = if args.masked {
        Input::masked(prompt)
    } else {
        Input::new(prompt)
    };
    if let Some(placeholder) = &args.placeholder {
        input = input.placeholder(placeholder.clone());
    }
    if let Some(value) = &args.value {
        input = input.value(value.clone());
    }
    if let Some(default) = &args.default {
        input = input.default(default.clone());
    }
    if args.required {
        input = input.validate(|answer| {
            if answer.trim().is_empty() {
                Err("an answer is required".into())
            } else {
                Ok(())
            }
        });
    }
    let outcome = rich_interact::run(input, &run_options(Fallback::Prompt, args.no_color));
    finish(outcome.map(|outcome| outcome.map(|line| vec![line])))
}

fn confirm(args: &Args) -> Answer {
    let question = args
        .positionals
        .first()
        .cloned()
        .unwrap_or_else(|| "Are you sure?".into());
    let yes = args.affirmative.clone().unwrap_or_else(|| "Yes".into());
    let no = args.negative.clone().unwrap_or_else(|| "No".into());
    let mut sheet = Confirm::new(question)
        .choices([Choice::new("yes", yes, 'y'), Choice::new("no", no, 'n')])
        .with_mouse(args.mouse);
    if let Some(default) = args.default.as_deref() {
        sheet = sheet.default(default);
    }
    match rich_interact::run(sheet, &run_options(Fallback::Prompt, args.no_color)) {
        Ok(Outcome::Done(answer)) if answer == "yes" => Ok(ExitCode::SUCCESS),
        Ok(Outcome::Done(_)) | Ok(Outcome::Cancelled) => Ok(ExitCode::from(EXIT_CANCELLED)),
        Ok(Outcome::Interrupted) => Ok(ExitCode::from(EXIT_INTERRUPTED)),
        // An ending this version does not know: no answer.
        Ok(_) => Err((ExitClass::Input, NO_ANSWER.to_string())),
        Err(error) => Err((ExitClass::Input, error.to_string())),
    }
}

/// The degraded pager's copy of `reader` to standard output: as it is,
/// or with `terminal`, line by line through
/// [`crate::controls::neutralize_for_decoder`].
fn copy_degraded(reader: &mut dyn Read, terminal: bool) -> std::io::Result<u64> {
    let mut stdout = std::io::stdout().lock();
    if !terminal {
        return std::io::copy(reader, &mut stdout);
    }
    copy_sanitized(reader, &mut stdout)
}

/// `reader` to `out`, each line decoded (lossily) and passed through
/// [`crate::controls::neutralize_for_decoder`].
fn copy_sanitized(reader: &mut dyn Read, out: &mut dyn Write) -> std::io::Result<u64> {
    let mut reader = std::io::BufReader::new(reader);
    let mut line = Vec::new();
    let mut total = 0;
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        let text = crate::controls::neutralize_for_decoder(&String::from_utf8_lossy(&line));
        out.write_all(text.as_bytes())?;
    }
    out.flush()?;
    Ok(total)
}

fn pager(args: &Args) -> Answer {
    let path = args
        .positionals
        .first()
        .map(String::as_str)
        .filter(|path| *path != "-");
    if path.is_none() && std::io::stdin().is_terminal() {
        return Err((
            ExitClass::Usage,
            "`rich pager` needs a FILE, or text on standard input".into(),
        ));
    }
    let open = |path: &str| {
        std::fs::File::open(fs_path(path))
            .map_err(|error| (ExitClass::Input, format!("could not read {path}: {error}")))
    };
    // The pager owns standard output: without a terminal there, it is only
    // the content.
    let options = RunOptions::default()
        .policy(Policy::default().tty_keys(true))
        .session(SessionOptions::default().alternate_screen(true).mouse(true))
        .paint(LoopOptions::default().no_color(args.no_color || LoopOptions::default().no_color));
    if options.policy.detect_for(Output::Stdout).is_err() {
        // Into a pipe or a file: byte for byte, whatever the encoding,
        // streamed rather than held (#957 item 13). Onto a terminal (under
        // `TERM=dumb` or `CI`, or with stdin redirected), each line through
        // the shared sanitizer, as the interactive pager shows it: styles
        // kept, other escape sequences shown rather than run.
        let terminal = std::io::stdout().is_terminal();
        let copied = match path {
            Some(path) => copy_degraded(&mut open(path)?, terminal),
            None => copy_degraded(&mut std::io::stdin().lock(), terminal),
        };
        return match copied {
            Ok(_) => Ok(ExitCode::SUCCESS),
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(ExitCode::SUCCESS),
            Err(error) => Err((
                ExitClass::Input,
                format!("could not copy the content: {error}"),
            )),
        };
    }
    let source = match path {
        Some(path) => {
            String::from_utf8_lossy(&read_bounded(open(path)?, MAX_INPUT_BYTES, path)?).into_owned()
        }
        None => read_stdin()?,
    };
    // A file's last newline ends its last line; it is not an empty line
    // after it, as a pager such as `less` shows it.
    let source = source.strip_suffix('\n').unwrap_or(&source);
    let text = Text::from_ansi(source, rich::style::StyleType::default());
    // A table's header stays on top (#716), or the lines asked for.
    let mut pager = match args.sticky {
        None => Pager::new(text).sticky_table_header(true),
        Some(lines) => Pager::new(text).sticky_header(lines),
    };
    if let Some(query) = &args.search {
        pager = pager.search(query.clone());
    }
    match rich_interact::run(pager, &options) {
        Ok(Outcome::Interrupted) => Ok(ExitCode::from(EXIT_INTERRUPTED)),
        Ok(_) => Ok(ExitCode::SUCCESS),
        Err(error) => Err((ExitClass::Input, error.to_string())),
    }
}

/// `rich write`: several lines. Piped standard input is the text to start
/// with or, without a terminal to edit it on, the answer.
fn write(args: &Args) -> Answer {
    let options = run_options(Fallback::Prompt, args.no_color);
    let mut value = args.value.clone();
    if !std::io::stdin().is_terminal() {
        let piped = read_stdin()?;
        // The last line ending, `\r\n` as well as `\n`, ends the text.
        let text = match piped.strip_suffix('\n') {
            Some(text) => text.strip_suffix('\r').unwrap_or(text),
            None => &piped,
        };
        if options.policy.detect_for(options.session.output).is_err() {
            // No input at all answers with --value, as without a terminal
            // the other commands answer with their default.
            let text = match (&args.value, piped.is_empty()) {
                (Some(value), true) => value.as_str(),
                _ => text,
            };
            let text = match args.char_limit {
                Some(limit) => TextArea::truncate(text, limit),
                None => text,
            };
            return write_stdout(&format!("{text}\n"));
        }
        value.get_or_insert(text.to_string());
    }
    let mut area = TextArea::new(args.header.clone().unwrap_or_else(|| "Write".into()))
        .line_numbers(args.line_numbers);
    if let Some(limit) = args.char_limit {
        area = area.char_limit(limit);
    }
    if let Some(rows) = args.height {
        area = area.height(rows);
    }
    if let Some(placeholder) = &args.placeholder {
        area = area.placeholder(placeholder.clone());
    }
    if let Some(value) = &value {
        area = area.value(value);
    }
    finish(rich_interact::run(area, &options).map(|outcome| outcome.map(|text| vec![text])))
}

/// `rich file`: a path picked from DIR. Without a terminal, `--selected`
/// or no answer (exit 3). An action a plugin registered (#491) prints what
/// it returns, or its name and the path, tab-separated.
fn file(args: &Args) -> Answer {
    let root = args
        .positionals
        .first()
        .map_or_else(|| std::path::PathBuf::from("."), |dir| fs_path(dir));
    if !root.is_dir() {
        return Err((
            ExitClass::Input,
            format!("{} is not a directory", controls::shown(&path_arg(&root))),
        ));
    }
    let mode = match (args.directory, args.file) {
        (true, true) => FileMode::Both,
        (true, false) => FileMode::Directory,
        _ => FileMode::File,
    };
    let registry = plugin_registry(MermaidBackend::Off);
    let actions = rich_interact::item::Actions::from_registry(&registry);
    let mut picker = FilePicker::new(args.header.clone().unwrap_or_else(|| "File".into()), root)
        .mode(mode)
        .show_hidden(args.all)
        .extensions(&args.extensions)
        .actions(actions)
        .with_mouse(args.mouse);
    if let Some(selected) = args.selected.first() {
        picker = picker.default(fs_path(selected));
    }
    if let Some(rows) = args.height {
        picker = picker.height(rows);
    }
    if let Some(query) = &args.value {
        picker = picker.query(query.clone());
    }
    let options = run_options(Fallback::Default, args.no_color);
    if args.multi {
        // Without a terminal, --selected as given, as for one path.
        let selected: Vec<_> = args.selected.iter().map(|path| fs_path(path)).collect();
        let mut picker = picker.multiple().marked(selected.clone());
        if !selected.is_empty() {
            picker = picker.defaults(selected);
        }
        return match rich_interact::run(&mut picker, &options) {
            Ok(Outcome::Done(paths)) => match picker.picker().action() {
                // An action is done to the focused entry only.
                Some(id) => file_action(&registry, id, &paths[0]),
                None => write_paths(&paths),
            },
            Ok(Outcome::Cancelled) => Ok(ExitCode::from(EXIT_CANCELLED)),
            Ok(Outcome::Interrupted) => Ok(ExitCode::from(EXIT_INTERRUPTED)),
            // An ending this version does not know: no answer.
            Ok(_) => Err((ExitClass::Input, NO_ANSWER.to_string())),
            Err(error) => Err((ExitClass::Input, error.to_string())),
        };
    }
    let outcome = rich_interact::run(&mut picker, &options);
    match outcome {
        Ok(Outcome::Done(path)) => match picker.action() {
            Some(id) => file_action(&registry, id, &path),
            None => write_paths(std::slice::from_ref(&path)),
        },
        Ok(Outcome::Cancelled) => Ok(ExitCode::from(EXIT_CANCELLED)),
        Ok(Outcome::Interrupted) => Ok(ExitCode::from(EXIT_INTERRUPTED)),
        // An ending this version does not know: no answer.
        Ok(_) => Err((ExitClass::Input, NO_ANSWER.to_string())),
        Err(error) => Err((ExitClass::Input, error.to_string())),
    }
}

/// `rich file`'s answer when a plugin's action (#491) picked `path`: what
/// the action returns, or its name and the path, tab-separated.
fn file_action(registry: &rich_ext::ExtensionRegistry, id: &str, path: &std::path::Path) -> Answer {
    let value = rich_interact::display_path(path);
    let action = registry
        .actions()
        .into_iter()
        .find(|(name, _, _)| *name == id)
        .map(|(_, _, action)| action);
    match action.map(|action| action.run("file", &value)) {
        Some(Ok(Some(output))) => write_stdout(&format!("{output}\n")),
        Some(Err(error)) => Err((ExitClass::Input, error.to_string())),
        _ => write_stdout(&format!("{id}\t{value}\n")),
    }
}

/// Paths, each and a line break, on standard output, byte for byte where
/// paths are bytes, so a name that is not UTF-8 reaches the script intact.
fn write_paths(paths: &[std::path::PathBuf]) -> Answer {
    use std::io::Write;
    let mut bytes = Vec::new();
    for path in paths {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            bytes.extend_from_slice(path.as_os_str().as_bytes());
        }
        #[cfg(not(unix))]
        bytes.extend_from_slice(path.to_string_lossy().as_bytes());
        bytes.push(b'\n');
    }
    let mut stdout = std::io::stdout().lock();
    match stdout.write_all(&bytes).and_then(|()| stdout.flush()) {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(ExitCode::SUCCESS),
        Err(error) => Err((
            ExitClass::Input,
            format!("could not write the answer: {error}"),
        )),
    }
}

/// `rich color`: a colour, printed as `--format` says.
fn color(args: &Args) -> Answer {
    let format = args
        .format
        .as_deref()
        .and_then(ColorFormat::parse)
        .unwrap_or_default();
    let mut picker = ColorPicker::new(args.header.clone().unwrap_or_else(|| "Colour".into()))
        .format(format)
        .with_mouse(args.mouse);
    if let Some(default) = &args.default {
        picker = picker.default(default.clone());
    }
    if let Some(value) = &args.value {
        picker = picker.value(value.clone());
    }
    if let Some(rows) = args.height {
        picker = picker.height(rows);
    }
    let outcome = rich_interact::run(picker, &run_options(Fallback::Prompt, args.no_color));
    finish(outcome.map(|outcome| outcome.map(|color| vec![color])))
}

/// `rich asset`: an emoji, or a box style's or spinner's name.
fn asset(args: &Args) -> Answer {
    let kind = args
        .kind
        .as_deref()
        .and_then(AssetKind::parse)
        .unwrap_or_default();
    let prompt = args.header.clone().unwrap_or_else(|| {
        match kind {
            AssetKind::Emoji => "Emoji",
            AssetKind::Box => "Box style",
            AssetKind::Spinner => "Spinner",
            // `Micro`, which exists whenever anything in the build turns on
            // rs-rich-interact's `micro` feature.
            #[allow(unreachable_patterns)]
            _ => "Micro asset",
        }
        .to_string()
    });
    // Micro assets are drawn in their rows where the terminal can.
    #[cfg(feature = "art")]
    let (picker, graphics) = if args.kind.as_deref() == Some("micro") {
        let registry = std::sync::Arc::new(crate::micro::registry(args.micro_project));
        (
            AssetPicker::micro(prompt, &registry),
            Some(crate::micro::picker_graphics(registry)),
        )
    } else {
        (AssetPicker::new(prompt, kind), None)
    };
    #[cfg(not(feature = "art"))]
    let picker = AssetPicker::new(prompt, kind);
    let mut picker = picker.with_mouse(args.mouse);
    if let Some(selected) = args.selected.first() {
        let name = selected.trim_matches(':');
        if !picker.items().iter().any(|item| item.label == name) {
            let kind = args.kind.as_deref().unwrap_or("emoji");
            return Err((
                ExitClass::Usage,
                format!(
                    "--selected: {selected:?} is not a{} {kind} name",
                    if kind == "emoji" { "n" } else { "" }
                ),
            ));
        }
        picker = picker.default(selected);
    }
    if let Some(rows) = args.height {
        picker = picker.height(rows);
    }
    if let Some(query) = &args.value {
        picker = picker.query(query.clone());
    }
    let options = run_options(Fallback::Prompt, args.no_color);
    #[cfg(feature = "art")]
    let outcome = match &graphics {
        Some(graphics) => crate::micro::run_drawn(picker, &options, graphics),
        None => rich_interact::run(picker, &options),
    };
    #[cfg(not(feature = "art"))]
    let outcome = rich_interact::run(picker, &options);
    finish(outcome.map(|outcome| outcome.map(|asset| vec![asset])))
}

/// `rich explore`: a document's path or value, picked from its tree.
/// Without a terminal, the tree is printed, as `rich --inspect` prints it.
fn explore(args: &Args) -> Answer {
    let path = args
        .positionals
        .first()
        .map(String::as_str)
        .filter(|path| *path != "-");
    if path.is_none() && std::io::stdin().is_terminal() {
        return Err((
            ExitClass::Usage,
            "`rich explore` needs a FILE, or a document on standard input".into(),
        ));
    }
    let source = match path {
        Some(path) => {
            let file = std::fs::File::open(fs_path(path))
                .map_err(|error| (ExitClass::Input, format!("could not read {path}: {error}")))?;
            String::from_utf8_lossy(&read_bounded(file, MAX_INPUT_BYTES, path)?).into_owned()
        }
        None => read_stdin()?,
    };
    let format = args.data_format.unwrap_or(InputFormat::Auto);
    let document = crate::inspect::parse_node(format, &source, path)
        .map_err(|message| (ExitClass::Input, message))?;
    let name = path.map_or_else(|| "stdin".to_string(), controls::shown);
    let options = run_options(Fallback::Default, args.no_color);
    if options.policy.detect_for(options.session.output).is_err() {
        // No terminal to explore on: the whole tree, as --inspect draws it.
        let console = crate::console_builder().no_color(args.no_color).build();
        console.print(&rich_ext::data::Explorer::new(&document).root_label(name));
        return Ok(ExitCode::SUCCESS);
    }
    if more_nodes_than(&document, MAX_EXPLORE_NODES) {
        return Err((
            ExitClass::Input,
            format!(
                "{name} has more than {MAX_EXPLORE_NODES} nodes, too many to explore; \
                 narrow it first with `rich --inspect --select PATH`"
            ),
        ));
    }
    let mut explorer =
        DataExplorer::new(args.header.clone().unwrap_or(name), document).with_mouse(args.mouse);
    if let Some(rows) = args.height {
        explorer = explorer.height(rows);
    }
    if let Some(query) = &args.value {
        explorer = explorer.query(query.clone());
    }
    // The icons are drawn as images where the terminal can.
    #[cfg(feature = "art")]
    let registry = args
        .icons
        .then(|| std::sync::Arc::new(rich_micro::MicroRegistry::builtin()));
    #[cfg(feature = "art")]
    if let Some(registry) = &registry {
        explorer = explorer.icons(|_, node| crate::micro::value_icon(registry, node));
    }
    #[cfg(feature = "art")]
    let graphics = registry.map(crate::micro::picker_graphics);
    #[cfg(feature = "art")]
    let outcome = match &graphics {
        Some(graphics) => crate::micro::run_drawn(&mut explorer, &options, graphics),
        None => rich_interact::run(&mut explorer, &options),
    };
    #[cfg(not(feature = "art"))]
    let outcome = rich_interact::run(&mut explorer, &options);
    match outcome {
        Ok(Outcome::Done(path)) => {
            let answer = if args.print_value {
                explorer
                    .document()
                    .at(&path)
                    .map(rich_ext::data::copy_text)
                    .unwrap_or_default()
            } else {
                rich_interact::json_path(&path)
            };
            write_stdout(&format!("{answer}\n"))
        }
        Ok(Outcome::Cancelled) => Ok(ExitCode::from(EXIT_CANCELLED)),
        Ok(Outcome::Interrupted) => Ok(ExitCode::from(EXIT_INTERRUPTED)),
        // An ending this version does not know: no answer.
        Ok(_) => Err((ExitClass::Input, NO_ANSWER.to_string())),
        Err(error) => Err((ExitClass::Input, error.to_string())),
    }
}

/// Whether `document` has more than `limit` nodes, counting no further.
fn more_nodes_than(document: &rich_ext::data::Node, limit: usize) -> bool {
    use rich_ext::data::Value;
    let mut count = 0;
    let mut stack = vec![document];
    while let Some(node) = stack.pop() {
        count += 1;
        if count > limit {
            return true;
        }
        match &node.value {
            Value::Seq(items) => stack.extend(items),
            Value::Map(entries) => stack.extend(entries.iter().map(|(_, value)| value)),
            _ => {}
        }
    }
    false
}

/// `rich date`'s help (#719).
fn date_command() -> CommandSpec {
    CommandSpec::new("date")
        .about(
            "Pick a date on a month grid, a time of day, or both, and print it as 2026-10-17, \
             14:30 or 2026-10-17 14:30; without a terminal, read one typed in",
        )
        .usage("date [OPTIONS]")
        .arg(
            ArgSpec::option("kind")
                .value_name("KIND")
                .choices(["date", "time", "datetime"])
                .help("What to pick (default date): a day, a time of day, or a day and a time"),
        )
        .arg(
            ArgSpec::option("header")
                .value_name("TEXT")
                .help("The prompt (default \"Date\", \"Time\" or \"Date and time\")"),
        )
        .arg(
            ArgSpec::option("value")
                .value_name("VALUE")
                .help("Start at VALUE (default today, or now, in UTC)"),
        )
        .arg(ArgSpec::option("default").value_name("VALUE").help(
            "The answer without a terminal and to an empty line; the start too, unless \
             --value is given",
        ))
        .arg(ArgSpec::option("min").value_name("VALUE").help(
            "The earliest that can be picked: earlier days are dimmed and cannot be reached, \
             and an earlier time is refused with a message",
        ))
        .arg(
            ArgSpec::option("max")
                .value_name("VALUE")
                .help("The latest that can be picked"),
        )
        .arg(ArgSpec::flag("seconds").help(
            "Pick and print the seconds too (14:30:05), with --kind time or datetime; without \
             it every value is to the minute, and --min rounds up to one",
        ))
        .arg(ArgSpec::flag("twelve-hour").help(
            "Show a 12-hour clock with AM and PM, with --kind time or datetime (the answer is \
             still printed on a 24-hour one)",
        ))
        .arg(ArgSpec::flag("mouse").help(
            "Report the mouse: click a day to select it and again to pick it, click a time \
             field; the wheel turns the month",
        ))
        .example(
            "due=$(rich date --header Due --min today)",
            "A day from today on",
        )
        .example(
            "rich date --kind datetime --min '2026-10-17 09:00' --max '2026-10-31 17:00'",
            "A meeting slot within a range",
        )
}

/// What `rich date` picks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DateKind {
    Date,
    Time,
    DateTime,
}

/// `rich date`'s values, parsed for its `--kind`: the start, the default,
/// the earliest and the latest.
struct DateValues {
    kind: DateKind,
    value: Option<DateTime>,
    default: Option<DateTime>,
    min: Option<DateTime>,
    max: Option<DateTime>,
}

/// Parse `rich date`'s values for its kind, or say which is wrong (a usage
/// error).
fn date_values(args: &Args) -> Result<DateValues, String> {
    if !args.positionals.is_empty() {
        return Err("`rich date` takes no arguments; the prompt is --header".into());
    }
    let kind = match args.kind.as_deref() {
        Some("time") => DateKind::Time,
        Some("datetime") => DateKind::DateTime,
        _ => DateKind::Date,
    };
    // A day has no seconds to pick and no clock to show.
    for (flag, on) in [
        ("--seconds", args.seconds),
        ("--twelve-hour", args.twelve_hour),
    ] {
        if on && kind == DateKind::Date {
            return Err(format!("{flag} needs --kind time or datetime"));
        }
    }
    let parse = |name: &str, value: &Option<String>| -> Result<Option<DateTime>, String> {
        let Some(text) = value else {
            return Ok(None);
        };
        let parsed = match kind {
            DateKind::Date => text.parse::<Date>().map(DateTime::from),
            DateKind::Time => text.parse::<Time>().map(|time| Date::today_utc().at(time)),
            DateKind::DateTime => text.parse::<DateTime>(),
        };
        parsed
            .map(Some)
            .map_err(|error| format!("--{name}: {error}"))
    };
    let values = DateValues {
        kind,
        value: parse("value", &args.value)?,
        default: parse("default", &args.default)?,
        min: parse("min", &args.min)?,
        max: parse("max", &args.max)?,
    };
    // What the range compares: a day, a time, or both.
    let key = |at: DateTime| match kind {
        DateKind::Date => (Some(at.date), None),
        DateKind::Time => (None, Some(at.time)),
        DateKind::DateTime => (Some(at.date), Some(at.time)),
    };
    if let (Some(min), Some(max)) = (values.min, values.max)
        && key(min) > key(max)
    {
        return Err("--min is after --max".into());
    }
    // Without --seconds the picker works to the minute: the default is
    // compared as it is printed, so one before --min only by its seconds
    // is outside.
    let shown = |at: DateTime| match kind {
        DateKind::Time | DateKind::DateTime if !args.seconds => at.date.at(Time {
            second: 0,
            ..at.time
        }),
        _ => at,
    };
    if let Some(default) = values.default.map(shown) {
        let early = values.min.is_some_and(|min| key(default) < key(min));
        let late = values.max.is_some_and(|max| key(default) > key(max));
        if early || late {
            return Err("--default is outside --min and --max".into());
        }
    }
    Ok(values)
}

/// `rich date` (#719): a date, a time or both, printed in ISO 8601 form.
fn date(args: &Args) -> Answer {
    let values = date_values(args).map_err(|message| (ExitClass::Usage, message))?;
    let options = run_options(Fallback::Prompt, args.no_color);
    let header = |default: &str| args.header.clone().unwrap_or_else(|| default.to_string());
    let seconds = args.seconds;
    let answer = match values.kind {
        DateKind::Date => {
            // The default, then the value, as `rich color` takes them: an
            // explicit --value says where to start.
            let mut picker = DatePicker::new(header("Date")).with_mouse(args.mouse);
            if let Some(default) = values.default {
                picker = picker.default(default.date);
            }
            if let Some(value) = values.value {
                picker = picker.value(value.date);
            }
            if let Some(min) = values.min {
                picker = picker.min(min.date);
            }
            if let Some(max) = values.max {
                picker = picker.max(max.date);
            }
            rich_interact::run(picker, &options)
                .map(|outcome| answer_line(outcome, |date| date.to_string()))
        }
        DateKind::Time => {
            let mut picker = TimePicker::new(header("Time"))
                .seconds(seconds)
                .twelve_hour(args.twelve_hour)
                .with_mouse(args.mouse);
            if let Some(default) = values.default {
                picker = picker.default(default.time);
            }
            if let Some(value) = values.value {
                picker = picker.value(value.time);
            }
            if let Some(min) = values.min {
                picker = picker.min(min.time);
            }
            if let Some(max) = values.max {
                picker = picker.max(max.time);
            }
            rich_interact::run(picker, &options)
                .map(|outcome| answer_line(outcome, |time| time.format(seconds, false)))
        }
        DateKind::DateTime => {
            let mut picker = DateTimePicker::new(header("Date and time"))
                .seconds(seconds)
                .twelve_hour(args.twelve_hour)
                .with_mouse(args.mouse);
            if let Some(default) = values.default {
                picker = picker.default(default);
            }
            if let Some(value) = values.value {
                picker = picker.value(value);
            }
            if let Some(min) = values.min {
                picker = picker.min(min);
            }
            if let Some(max) = values.max {
                picker = picker.max(max);
            }
            rich_interact::run(picker, &options)
                .map(|outcome| answer_line(outcome, |at| at.format(seconds, false)))
        }
    };
    finish(answer)
}

/// An outcome with its answer as the line to print.
fn answer_line<T>(outcome: Outcome<T>, line: impl FnOnce(T) -> String) -> Outcome<Vec<String>> {
    outcome.map(|value| vec![line(value)])
}

/// How often a picker with `--preview` repaints, so a preview shows as
/// soon as its command finishes.
const PREVIEW_REPAINT: Duration = Duration::from_millis(100);

/// Where a preview command has got to.
enum PreviewState {
    /// Not drawn yet.
    Idle,
    Running,
    Done(Box<Text>),
}

/// `--preview COMMAND` for one item: the command starts the first time the
/// item's preview is drawn, at the pane's width, on a thread of its own, so
/// a slow command never holds up the keys (Ctrl+C included); the pane says
/// it is running until the output (colours kept) arrives, and reuses it
/// after that. A command still running after [`PREVIEW_TIMEOUT`] is killed,
/// and at most [`PREVIEW_MAX_BYTES`] of its output is kept.
struct CommandPreview {
    command: String,
    item: String,
    state: Arc<Mutex<PreviewState>>,
    /// The running command, killed when the picker is dropped.
    child: Arc<Mutex<Option<std::process::Child>>>,
    /// How long the command may run: [`PREVIEW_TIMEOUT`], shorter in tests.
    timeout: Duration,
}

impl CommandPreview {
    fn new(command: String, item: String) -> CommandPreview {
        CommandPreview {
            command,
            item,
            state: Arc::new(Mutex::new(PreviewState::Idle)),
            child: Arc::new(Mutex::new(None)),
            timeout: PREVIEW_TIMEOUT,
        }
    }

    /// Start the command for a pane `width` columns wide.
    fn start(&self, width: usize) -> Result<(), String> {
        let command = if self.command.contains("{}") {
            self.command
                .replace("{}", &quote_item(&self.item, cfg!(windows))?)
        } else {
            self.command.clone()
        };
        #[cfg(windows)]
        let mut process = {
            use std::os::windows::process::CommandExt;
            // `/S /C "…"`: cmd strips the outer quotes and runs the rest
            // as typed, instead of the C runtime's escaping it ignores.
            let mut process = std::process::Command::new("cmd");
            process
                .args(["/D", "/S", "/C"])
                .raw_arg(format!("\"{command}\""));
            process
        };
        #[cfg(not(windows))]
        let mut process = {
            use std::os::unix::process::CommandExt;
            let mut process = std::process::Command::new("sh");
            // A process group of its own, so a timeout or the picker's end
            // kills what the command started (`a | b`, `x & wait`) too.
            process.arg("-c").arg(&command).process_group(0);
            process
        };
        let mut child = process
            .env("COLUMNS", width.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|error| format!("preview failed: {error}"))?;
        let stdout = Arc::new(Mutex::new(Vec::new()));
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let readers = [
            child
                .stdout
                .take()
                .map(|pipe| drain(pipe, Arc::clone(&stdout))),
            child
                .stderr
                .take()
                .map(|pipe| drain(pipe, Arc::clone(&stderr))),
        ];
        *self.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
        let (state, child) = (Arc::clone(&self.state), Arc::clone(&self.child));
        let timeout = self.timeout;
        std::thread::spawn(move || {
            let started = Instant::now();
            let mut timed_out = false;
            let status = loop {
                std::thread::sleep(Duration::from_millis(20));
                let mut guard = child.lock().unwrap_or_else(|e| e.into_inner());
                // Taken: the picker is gone.
                let Some(running) = guard.as_mut() else {
                    return;
                };
                match running.try_wait() {
                    Ok(Some(status)) => break Some(status),
                    Ok(None) if started.elapsed() < timeout => {}
                    Ok(None) | Err(_) => {
                        timed_out = true;
                        kill_tree(running);
                        break running.wait().ok();
                    }
                }
            };
            child.lock().unwrap_or_else(|e| e.into_inner()).take();
            // The rest of the output, for a moment: a background process
            // the command left may hold the pipes open.
            let deadline = Instant::now() + Duration::from_millis(200);
            while readers.iter().flatten().any(|reader| !reader.is_finished())
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            let take = |buffer: &Arc<Mutex<Vec<u8>>>| {
                std::mem::take(&mut *buffer.lock().unwrap_or_else(|e| e.into_inner()))
            };
            let mut bytes = take(&stdout);
            if !status.is_some_and(|status| status.success()) {
                bytes.extend(take(&stderr));
            }
            let cut = bytes.len() > PREVIEW_MAX_BYTES;
            bytes.truncate(PREVIEW_MAX_BYTES);
            let text = String::from_utf8_lossy(&bytes);
            let mut lines: Vec<&str> = text.lines().take(PREVIEW_MAX_LINES).collect();
            while lines.last().is_some_and(|line| line.is_empty()) {
                lines.pop();
            }
            let mut shown = lines.join("\n");
            if timed_out {
                shown.push_str(&format!(
                    "\n(preview timed out after {} s)",
                    timeout.as_secs()
                ));
            } else if cut {
                shown.push_str("\n(preview cut at 1 MiB)");
            }
            let text = Text::from_ansi(
                shown.trim_start_matches('\n'),
                rich::style::StyleType::default(),
            );
            *state.lock().unwrap_or_else(|e| e.into_inner()) = PreviewState::Done(Box::new(text));
        });
        Ok(())
    }
}

/// Read `pipe` into `sink` until it ends or holds more than
/// [`PREVIEW_MAX_BYTES`]; then the pipe is closed, and a command still
/// writing gets a broken pipe.
fn drain(
    mut pipe: impl Read + Send + 'static,
    sink: Arc<Mutex<Vec<u8>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(read) => {
                    let mut sink = sink.lock().unwrap_or_else(|e| e.into_inner());
                    let room = (PREVIEW_MAX_BYTES + 1).saturating_sub(sink.len());
                    sink.extend_from_slice(&buffer[..read.min(room)]);
                    if read >= room {
                        return;
                    }
                }
            }
        }
    })
}

impl Drop for CommandPreview {
    fn drop(&mut self) {
        let running = self.child.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut child) = running {
            kill_tree(&mut child);
            let _ = child.wait();
        }
    }
}

/// Kill a preview command and everything it started: on Unix its process
/// group (the command leads one of its own), on Windows its process tree.
#[allow(unsafe_code)]
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        if let Ok(pgid) = libc::pid_t::try_from(child.id()) {
            // SAFETY: `kill` takes plain integers; a negative pid names the
            // process group the child leads, and it has not been reaped
            // yet, so the id cannot have been reused.
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ = child.kill();
}

impl Renderable for CommandPreview {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        let text = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            match &*state {
                PreviewState::Done(text) => (**text).clone(),
                PreviewState::Running => Text::new("…"),
                PreviewState::Idle => {
                    *state = PreviewState::Running;
                    drop(state);
                    match self.start(options.max_width) {
                        Ok(()) => Text::new("…"),
                        Err(message) => {
                            let text = Text::new(message);
                            *self.state.lock().unwrap_or_else(|e| e.into_inner()) =
                                PreviewState::Done(Box::new(text.clone()));
                            text
                        }
                    }
                }
            }
        };
        text.rich_render(console, options)
    }
}

/// `item` as one word for the shell `--preview` runs: `sh` or, when
/// `windows`, `cmd.exe`. cmd has no quoting that keeps `%`, `!`, `"` and
/// the like literal inside a double-quoted word, so an item holding one of
/// them (or a line break) is refused rather than run.
fn quote_item(item: &str, windows: bool) -> Result<String, String> {
    if !windows {
        return Ok(format!("'{}'", item.replace('\'', "'\\''")));
    }
    let unsafe_for_cmd = |c: char| {
        matches!(
            c,
            '"' | '%' | '!' | '^' | '&' | '|' | '<' | '>' | '(' | ')' | '\n' | '\r'
        ) || c.is_control()
    };
    if item.contains(unsafe_for_cmd) {
        return Err(format!(
            "no preview: {:?} holds characters cmd.exe cannot be given safely",
            crate::controls::visible(item)
        ));
    }
    Ok(format!("\"{item}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn the_degraded_pager_on_a_terminal_keeps_styles_and_shows_other_escapes() {
        let content = b"\x1b[31mred\x1b[0m\n\x1b]52;c;aGk=\x07clip\n\x1b]0;title\x07\xff\n";
        let mut out = Vec::new();
        let copied = copy_sanitized(&mut &content[..], &mut out).unwrap();
        assert_eq!(copied, content.len() as u64);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("\x1b[31mred\x1b[0m"), "{text:?}");
        assert!(!text.contains("\x1b]"), "{text:?}");
        assert!(!text.contains('\x07'), "{text:?}");
        assert_eq!(text.lines().count(), 3, "{text:?}");
    }

    #[test]
    fn a_command_word_is_found_after_global_options() {
        assert_eq!(
            requested(&args(&["--no-color", "choose", "a"])),
            Some("choose")
        );
        assert_eq!(requested(&args(&["README.md"])), None);
        assert_eq!(requested(&args(&["--", "choose"])), None);
    }

    #[test]
    fn options_are_checked_per_command() {
        let parsed = parse_args("choose", &args(&["choose", "--multi", "a", "b"])).unwrap();
        assert!(parsed.multi);
        assert_eq!(parsed.positionals, ["a", "b"]);
        assert!(parse_args("input", &args(&["input", "--multi"])).is_err());
        assert!(parse_args("confirm", &args(&["confirm", "--default", "maybe"])).is_err());
        assert!(parse_args("choose", &args(&["choose", "--height", "0"])).is_err());
    }

    #[test]
    fn items_are_quoted_as_one_shell_word() {
        assert_eq!(quote_item("it's", false).unwrap(), "'it'\\''s'");
        assert_eq!(
            quote_item("$(touch x) `y` \"z\"", false).unwrap(),
            "'$(touch x) `y` \"z\"'"
        );
    }

    #[test]
    fn items_cmd_cannot_quote_are_refused() {
        assert_eq!(
            quote_item("My Documents\\a b.txt", true).unwrap(),
            "\"My Documents\\a b.txt\""
        );
        for item in [
            "x\" & calc & \"",
            "%PATH%",
            "!x!",
            "a^b",
            "a|b",
            "a<b",
            "a>b",
            "a&b",
            "a\nb",
            "(x)",
        ] {
            assert!(quote_item(item, true).is_err(), "{item:?}");
        }
    }

    /// A preview command that leaves a grandchild (`sleep 30 &`), and the
    /// file the grandchild's pid is written to.
    #[cfg(target_os = "linux")]
    fn preview_with_grandchild(dir: &std::path::Path) -> (CommandPreview, std::path::PathBuf) {
        let pidfile = dir.join("pid");
        let path = quote_item(pidfile.to_str().unwrap(), false).unwrap();
        let command = format!("sleep 30 & echo $! > {path}; wait");
        (CommandPreview::new(command, String::new()), pidfile)
    }

    /// The pid in `pidfile`, once the command has written it.
    #[cfg(target_os = "linux")]
    fn grandchild_pid(pidfile: &std::path::Path) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(pid) = std::fs::read_to_string(pidfile)
                .ok()
                .and_then(|text| text.trim().parse().ok())
            {
                return pid;
            }
            assert!(Instant::now() < deadline, "no pid written");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Whether `pid` is still running: present and not a zombie waiting
    /// for a parent (a container's init may never reap it).
    #[cfg(target_os = "linux")]
    fn running(pid: u32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            stat.rsplit_once(')')
                .is_some_and(|(_, rest)| !rest.trim_start().starts_with('Z'))
        })
    }

    #[cfg(target_os = "linux")]
    fn wait_until_gone(pid: u32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while running(pid) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn preview_timeout_kills_the_commands_background_processes() {
        let dir = tempfile::tempdir().unwrap();
        let (mut preview, pidfile) = preview_with_grandchild(dir.path());
        preview.timeout = Duration::from_millis(300);
        preview.start(80).unwrap();
        let pid = grandchild_pid(&pidfile);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !matches!(
            *preview.state.lock().unwrap(),
            PreviewState::Done(ref text) if text.plain().contains("timed out")
        ) {
            assert!(Instant::now() < deadline, "the preview never timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        let gone = wait_until_gone(pid);
        if !gone {
            let _ = std::process::Command::new("kill")
                .arg(pid.to_string())
                .status();
        }
        assert!(gone, "the preview's `sleep 30` outlived its timeout");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn dropping_a_preview_kills_the_commands_background_processes() {
        let dir = tempfile::tempdir().unwrap();
        let (preview, pidfile) = preview_with_grandchild(dir.path());
        preview.start(80).unwrap();
        let pid = grandchild_pid(&pidfile);
        drop(preview);
        let gone = wait_until_gone(pid);
        if !gone {
            let _ = std::process::Command::new("kill")
                .arg(pid.to_string())
                .status();
        }
        assert!(gone, "the preview's `sleep 30` outlived the picker");
    }
}
