//! `rich record TAPE…`: run scripted terminal sessions and render them
//! (rs-rich-record, #599). Not upstream: a CLI convenience over the
//! rs-rich-record library.
use super::*;

use std::path::{Path, PathBuf};

use crate::report::Level::{Note, Warning};
use rich_record::record as recorder;
use rich_record::render::Fonts;
use rich_record::{Formats, Options, Problem, Provenance, Tape, WriteOptions, tape};

/// Whether the first word that is not an option is `record`, with no render
/// mode flag before it (`rich -p record` prints the word).
pub(super) fn requested(args: &[String]) -> bool {
    subcommand_word(args) == Some("record")
}

struct Args {
    tapes: Vec<PathBuf>,
    output: PathBuf,
    bin_dir: Option<PathBuf>,
    check: bool,
    /// What `--format` and `--no-video` allow.
    formats: Formats,
    /// Whether `--format` was given. Without it, a tape writes its own
    /// choice (its `Output`, or every format but the APNG), so a tape with
    /// no `Output` writes no APNG; with it, `--format apng` or `all` writes
    /// one.
    format_given: bool,
    /// Whether `--no-video` was given.
    no_video: bool,
    font: Option<PathBuf>,
    /// `--window-frame`, `--caption` and `--key-overlay`: over the tape's.
    window_frame: Option<bool>,
    caption: Option<String>,
    key_overlay: Option<bool>,
    /// `--fps`: video frames a second, over the tape's `Set Framerate`.
    fps: Option<f64>,
    /// `--audio`: record the program's sound, as `Set Audio on` does.
    audio: bool,
}

fn parse_formats(value: &str) -> Result<Formats, String> {
    let mut formats = Formats::NONE;
    for name in value.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        match name {
            "all" => formats = Formats::ALL,
            other => match rich_record::Format::parse(other) {
                Some(format) => formats = formats.with(format),
                None => {
                    return Err(format!(
                        "unknown --format {other:?} (choose from png, svg, cast, gif, apng, \
                         mp4, html, all)"
                    ));
                }
            },
        }
    }
    Ok(formats)
}

fn parse_switch(name: &str, value: &str) -> Result<bool, String> {
    match value {
        "on" | "true" => Ok(true),
        "off" | "false" => Ok(false),
        other => Err(format!("{name} takes on or off, not {other:?}")),
    }
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args {
        tapes: Vec::new(),
        output: PathBuf::from("recordings"),
        bin_dir: std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf)),
        check: false,
        formats: Formats::ALL,
        format_given: false,
        no_video: false,
        font: None,
        window_frame: None,
        caption: None,
        key_overlay: None,
        fps: None,
        audio: false,
    };
    let mut seen_command = false;
    let mut iter = args.iter();
    let mut options_done = false;
    while let Some(arg) = iter.next() {
        if options_done || !arg.starts_with('-') || arg == "-" {
            if !seen_command && arg == "record" {
                seen_command = true;
            } else {
                parsed.tapes.push(fs_path(arg));
            }
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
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
            "--" => options_done = true,
            "--check" => parsed.check = true,
            "--audio" => parsed.audio = true,
            "--no-video" => {
                parsed.formats = parsed.formats.intersect(Formats::NO_VIDEO);
                parsed.no_video = true;
            }
            "--fps" => {
                let text = value()?;
                let fps = text
                    .parse::<f64>()
                    .ok()
                    .filter(|fps| tape::FRAME_RATES.contains(fps))
                    .ok_or_else(|| format!("--fps takes frames a second, 1 to 60, not {text:?}"))?;
                parsed.fps = Some(fps);
            }
            "--output" | "-o" => parsed.output = fs_path(&value()?),
            "--bin-dir" => parsed.bin_dir = Some(fs_path(&value()?)),
            "--format" => {
                parsed.formats = parse_formats(&value()?)?;
                parsed.format_given = true;
            }
            "--font" => parsed.font = Some(fs_path(&value()?)),
            "--window-frame" => parsed.window_frame = Some(parse_switch(name, &value()?)?),
            "--key-overlay" => parsed.key_overlay = Some(parse_switch(name, &value()?)?),
            "--caption" => parsed.caption = Some(value()?),
            "--no-color" | "--no-config" | "--machine-json" => {}
            // Read by `wants_json_report`, as every command's.
            "--report" => {
                ReportFormat::Human.apply_option(name, Some(&value()?))?;
            }
            other => return Err(format!("unknown option {other} for `rich record`")),
        }
    }
    if parsed.tapes.is_empty() {
        return Err("`rich record` needs at least one TAPE".into());
    }
    Ok(parsed)
}

impl Args {
    /// The formats a recording may write ([`WriteOptions::formats`]):
    /// `--format` as given (less what `--no-video` skips), or the stills
    /// and cast with `--no-video` alone; `None`, the tape's own choice (its
    /// `Output`, or every format but the APNG).
    fn formats(&self) -> Option<Formats> {
        (self.format_given || self.no_video).then_some(self.formats)
    }
}

/// `path` as `provenance.json` records it: relative to the current
/// directory (the repository) when it is inside it, so no home directory
/// reaches a committed file; otherwise as given.
fn provenance_path(path: &Path) -> String {
    let relative = std::env::current_dir()
        .ok()
        .and_then(|cwd| path.strip_prefix(cwd).ok().map(Path::to_path_buf));
    relative
        .unwrap_or_else(|| path.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/")
}

/// The commit checked out in the current directory, if it is a git
/// repository.
fn current_commit() -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!commit.is_empty()).then_some(commit)
}

/// How `--check` sums up a screenshot.
fn status(problems: &[Problem], name: &str) -> &'static str {
    match problems.iter().find(|p| p.name() == name) {
        Some(Problem::Differs { .. }) => "DIFFERS",
        Some(Problem::Missing { .. }) => "MISSING",
        Some(Problem::Unreadable { .. }) => "UNREADABLE",
        Some(Problem::Mask { .. }) => "MASK FAILED",
        _ => "ok",
    }
}

/// A tape's name: its file name without the extension.
fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "tape".into(), |s| s.to_string_lossy().into_owned())
}

pub(super) fn dispatch(args: &[String]) -> ExitCode {
    let json = wants_json_report(args);
    if args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--help")
    {
        let no_color = cli_spec::no_color_requested(args);
        if let Some(help) = cli_spec::subcommand_help(&["record"], no_color) {
            authoring::out(&format!("{help}\n"));
        }
        return ExitCode::SUCCESS;
    }
    let args = match parse_args(args) {
        Ok(args) => args,
        Err(message) => {
            return emit_error(
                json,
                ExitClass::Usage,
                &format!("{message} (try `rich record --help`)"),
            );
        }
    };
    let fonts = match &args.font {
        Some(path) => match std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Fonts::load(bytes).map_err(|e| e.to_string()))
        {
            Ok(fonts) => fonts,
            Err(error) => {
                return emit_error(
                    json,
                    ExitClass::Input,
                    &format!("cannot load --font {}: {error}", path.display()),
                );
            }
        },
        None => Fonts::embedded(),
    };
    let mut options = Options::default().audio(args.audio);
    if let Some(dir) = &args.bin_dir {
        options = options.bin_dir(dir.clone());
    }
    if let Ok(repo) = std::env::current_dir() {
        options = options.repo(repo);
    }
    if let Some(fps) = args.fps {
        options = options.frame_rate(fps);
    }
    let fonts = std::sync::Arc::new(fonts);
    let mut write_options = WriteOptions::default().theme(options.theme.clone());
    write_options.fonts = Some(fonts);
    write_options.formats = args.formats();
    // A tape's name picks its output directory (`--output/<stem>`), which
    // `write` fills and prunes: `...tape` would name `..`, the directory
    // above. Refused, for every tape, before anything runs.
    for path in &args.tapes {
        let stem = stem(path);
        if !recorder::is_valid_stem(&stem) {
            return emit_error(
                json,
                ExitClass::Input,
                &format!(
                    "{}: the tape's name {stem:?} cannot name a recording directory; \
                     rename the tape",
                    path.display()
                ),
            );
        }
    }
    let mut failures = 0;
    let mut mismatches = 0;
    // Every tape read and parsed first, and the programs they need reported
    // before any runs, each once.
    let mut tapes = Vec::with_capacity(args.tapes.len());
    let mut warned = std::collections::BTreeSet::new();
    for path in &args.tapes {
        let shown = path.display();
        let source = match std::fs::read(path) {
            Ok(source) => source,
            Err(error) => {
                return emit_error(
                    json,
                    ExitClass::Input,
                    &format!("cannot read {shown}: {error}"),
                );
            }
        };
        let parsed = tape::parse(&String::from_utf8_lossy(&source));
        // `--check` writes no video: only the shells matter then.
        let needs = if args.check {
            WriteOptions::default().formats(Formats::NONE)
        } else {
            write_options.clone()
        };
        if let Ok(parsed) = &parsed {
            for requirement in recorder::requirements(parsed, &needs) {
                let line = requirement.to_string();
                if !matches!(requirement.availability, recorder::Availability::Found)
                    && warned.insert(line.clone())
                {
                    crate::report::line(Warning, format!("warning: {line}"), line.clone());
                }
            }
        }
        tapes.push((path, source, parsed));
    }
    let commit = current_commit();
    for (path, source, parsed) in tapes {
        let stem = stem(path);
        let shown = path.display();
        crate::report::line(Note, &shown, shown.to_string());
        // A tape that does not parse fails, as one that does not run does;
        // the others still run.
        let parsed: Tape = match parsed {
            Ok(parsed) => parsed,
            Err(error) => {
                crate::report::line(
                    Warning,
                    format!("  FAILED: {error}"),
                    format!("{shown}: {error}"),
                );
                failures += 1;
                continue;
            }
        };
        if let Some(warning) =
            no_shared_format(parsed.outputs.as_deref().unwrap_or_default(), args.formats)
        {
            crate::report::line(
                Warning,
                format!("  warning: {warning}"),
                format!("{shown}: {warning}"),
            );
        }
        let recording = match recorder::record(&parsed, &stem, &options) {
            Ok(recording) => recording,
            Err(error) => {
                crate::report::line(
                    Warning,
                    format!("  FAILED: {error}"),
                    format!("{shown}: {error}"),
                );
                failures += 1;
                continue;
            }
        };
        for warning in &recording.warnings {
            crate::report::line(
                Warning,
                format!("  warning: {warning}"),
                format!("{shown}: {warning}"),
            );
        }
        let dir = args.output.join(&stem);
        if args.check {
            let problems = recorder::check(&recording, &dir);
            for (name, _) in &recording.shots {
                let status = status(&problems, name);
                crate::report::line(
                    Note,
                    format!("  {name}: {status}"),
                    format!("{stem}/{name}: {status}"),
                );
            }
            for problem in &problems {
                if let Problem::Orphaned { name } = problem {
                    crate::report::line(
                        Note,
                        format!("  {name}: ORPHANED"),
                        format!("{stem}/{name}: ORPHANED"),
                    );
                }
            }
            for problem in &problems {
                crate::report::line(
                    Warning,
                    format!("{stem}: {problem}"),
                    format!("{stem}: {problem}"),
                );
            }
            mismatches += problems.len();
            continue;
        }
        let mut look = recording.look.clone();
        if let Some(window) = args.window_frame {
            look.window = window;
        }
        if let Some(caption) = &args.caption {
            look.caption = Some(caption.clone()).filter(|c| !c.is_empty());
        }
        if let Some(keys) = args.key_overlay {
            look.key_overlay = keys;
        }
        let mut provenance = Provenance::new(provenance_path(path), source)
            .rich(format!("rich (rs-rich-cli) {VERSION}"));
        if let Some(commit) = &commit {
            provenance = provenance.commit(commit.clone());
        }
        let options = write_options.clone().look(look).provenance(provenance);
        match recorder::write(&recording, &dir, &options) {
            Ok(written) => {
                for file in &written.paths {
                    crate::report::line(
                        Note,
                        format!("  {}", file.display()),
                        file.display().to_string(),
                    );
                }
                for skipped in &written.skipped {
                    let file = skipped.path.strip_prefix(&dir).unwrap_or(&skipped.path);
                    let line = format!("{}: skipped {}", skipped.reason, file.display());
                    crate::report::line(Note, format!("  {line}"), line);
                }
            }
            Err(error) => {
                return emit_error(
                    json,
                    ExitClass::Data,
                    &format!("cannot write {}: {error}", dir.display()),
                );
            }
        }
    }
    if failures > 0 {
        return emit_error(
            json,
            ExitClass::Data,
            &format!("{} tape problem(s)", failures + mismatches),
        );
    }
    // `--check` found screenshots that differ: a check's failure, exit 5
    // (#964 item 5a), with `error.kind` "mismatch".
    if mismatches > 0 {
        return crate::emit_failure(
            json,
            ExitClass::Gate,
            Some("mismatch"),
            &format!("{mismatches} screenshot problem(s)"),
        );
    }
    if json {
        emit_success_report(ReportFormat::Json);
    }
    ExitCode::SUCCESS
}

/// A tape whose `Output` shares no format with `--format` (or
/// `--no-video`) writes only its text screenshots: say so, rather than
/// write nothing else in silence.
fn no_shared_format(outputs: &[rich_record::Output], requested: Formats) -> Option<String> {
    if outputs.is_empty() {
        return None;
    }
    let chosen: Formats = outputs.iter().map(|output| output.format).collect();
    (chosen.intersect(requested) == Formats::NONE).then(|| {
        let names: Vec<&str> = outputs.iter().map(|o| o.format.extension()).collect();
        format!(
            "its Output ({}) and --format share no format, so only text screenshots are \
             written",
            names.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_output_that_shares_no_format_is_reported() {
        let outputs = tape::parse("Output gif html\nScreenshot x\n")
            .unwrap()
            .outputs
            .unwrap();
        let svg_only = parse_formats("svg").unwrap();
        let warning = no_shared_format(&outputs, svg_only).unwrap();
        assert!(warning.contains("gif, html"), "{warning}");
        assert_eq!(no_shared_format(&outputs, Formats::ALL), None);
        assert_eq!(no_shared_format(&[], svg_only), None);
    }

    #[test]
    fn routes_and_parses() {
        assert!(requested(&strings(&["record", "a.tape"])));
        assert!(requested(&strings(&["--no-color", "record"])));
        assert!(!requested(&strings(&["notes.md"])));
        let args = parse_args(&strings(&[
            "record",
            "--check",
            "--output=media",
            "--format",
            "png,cast",
            "a.tape",
        ]))
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(args.check && args.format_given);
        assert_eq!(args.output, PathBuf::from("media"));
        assert_eq!(args.formats, parse_formats("cast,png").unwrap());
        assert_eq!(args.tapes, [PathBuf::from("a.tape")]);
        assert!(parse_args(&strings(&["record"])).is_err());
        assert!(parse_args(&strings(&["record", "--format", "webm", "a"])).is_err());
        let args = parse_args(&strings(&[
            "record",
            "--format=html,gif",
            "--window-frame",
            "off",
            "--caption=Saved",
            "--key-overlay=off",
            "a.tape",
        ]))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(args.formats, parse_formats("gif,html").unwrap());
        assert_eq!(args.window_frame, Some(false));
        assert_eq!(args.key_overlay, Some(false));
        assert_eq!(args.caption.as_deref(), Some("Saved"));
        let args = parse_args(&strings(&[
            "record",
            "--fps",
            "35",
            "--format=apng",
            "a.tape",
        ]))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(args.fps, Some(35.0));
        assert_eq!(args.formats, parse_formats("apng").unwrap());
        assert!(!args.audio, "sound is off unless asked");
        let args = parse_args(&strings(&["record", "--audio", "a.tape"])).unwrap();
        assert!(args.audio);
        for bad in ["0", "61", "fast"] {
            let Err(error) = parse_args(&strings(&["record", "--fps", bad, "a"])) else {
                panic!("--fps {bad} was accepted");
            };
            assert!(error.contains("--fps"), "{error}");
        }
        let args = parse_args(&strings(&["record", "--no-video", "a"])).unwrap();
        assert_eq!(args.formats, Formats::NO_VIDEO);
        assert!(!args.format_given);
        assert_eq!(
            parse_args(&strings(&["record", "--format", "all", "a"]))
                .unwrap()
                .formats,
            Formats::ALL
        );
        let Err(error) = parse_args(&strings(&["record", "--window-frame=maybe", "a"])) else {
            panic!("--window-frame=maybe was accepted");
        };
        assert!(error.contains("on or off"), "{error}");
    }

    #[test]
    fn the_tape_chooses_unless_a_format_is_given() {
        let formats = |args: &[&str]| {
            parse_args(&strings(args))
                .unwrap_or_else(|e| panic!("{e}"))
                .formats()
        };
        // No `--format`: the tape's own choice (no APNG without `Output`).
        assert_eq!(formats(&["record", "a"]), None);
        for format in ["apng", "all", "gif,apng"] {
            assert!(
                formats(&["record", "--format", format, "a"])
                    .unwrap()
                    .contains(rich_record::Format::Apng)
            );
        }
        // `--no-video` alone: the stills and the cast.
        assert_eq!(
            formats(&["record", "--no-video", "a"]),
            Some(Formats::NO_VIDEO)
        );
        assert_eq!(
            formats(&["record", "--format", "gif,png", "--no-video", "a"]),
            Some(parse_formats("png").unwrap())
        );
    }

    #[test]
    fn provenance_keeps_paths_relative() {
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(
            provenance_path(&cwd.join("docs/tapes/a.tape")),
            "docs/tapes/a.tape"
        );
        assert_eq!(
            provenance_path(Path::new("docs/tapes/a.tape")),
            "docs/tapes/a.tape"
        );
    }

    #[test]
    fn stems_come_from_the_file_name() {
        assert_eq!(stem(Path::new("docs/tapes/hero.tape")), "hero");
        assert_eq!(stem(Path::new("...tape")), "..");
        assert_eq!(stem(Path::new("..tape")), ".");
        assert!(!recorder::is_valid_stem(&stem(Path::new("x/...tape"))));
        assert!(recorder::is_valid_stem(&stem(Path::new("x/a.b.tape"))));
    }
}
