//! The `cornacai` command line, which the binary runs (`__main`): its
//! flags, the `--` form and its exit codes are the crate's promise (see
//! the crate docs).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::app::{Launch, Options, app};
use crate::clean::printable;
use crate::config::{
    AgentChoice, AgentSetting, Config, agent_choices, config_path, listed_agent,
    marketplace_agents, move_from_home, rich_plugin_dir, sessions_path,
};
use crate::store::{SessionStore, ago, now};

const USAGE: &str = "\
Usage: cornacai [OPTIONS] [-- AGENT COMMAND…]

A terminal client for coding agents over the Agent Client Protocol.

Options:
  --agent CMD       the agent's launch command (split on spaces); or give it
                    after `--`. Saved as the default the first time.
  --cwd DIR         the workspace (default: the current directory)
  --shell CMD       the shell pane's command (default: $SHELL, else sh)
  --no-read         do not let the agent read files through Cornacai
  --no-write        do not let the agent write files through Cornacai
  --no-terminal     do not let the agent run commands through Cornacai
  --pty             run the agent's commands on a PTY (else as configured;
                    pipes when a PTY cannot be opened)
  --no-color        draw with attributes only, no colour (as NO_COLOR does)
  --theme NAME      the theme: auto (by the terminal's background, the
                    default), tide-dark, tide-light, dark, light, mono, or
                    a palette theme such as nord (else as configured)
  --stylesheet FILE a stylesheet over the theme (else as configured)
  --keep-conversations
                    keep each conversation and the prompts typed on disk,
                    beside the session file (else as configured; off)
  --resume ID       reopen session ID (session/load) instead of a new one
  --prompt-file FILE
                    send FILE's text as the first prompt, once the session
                    is open (for a program that starts Cornacai for one job)
  --sessions        list the sessions kept to reopen, newest first
  --agents          list the agents Cornacai knows, and which are installed
  -h, --help        this help
  -V, --version     the version

Keys: Enter sends, Alt+Enter adds a line, @ names a file, Esc cancels the
turn, Ctrl+N opens a session, Ctrl+O reopens an earlier one, Alt+N and
Alt+P switch sessions (Alt+1…9 picks one), Ctrl+T the shell pane, F2 the
agent's log, Ctrl+R restarts the agent (every tab keeps its conversation
and draft), Ctrl+Q quits.

The configuration is cornacai/config.toml in $XDG_CONFIG_HOME (else
~/.config, %APPDATA% on Windows); the sessions kept are
cornacai/sessions.jsonl in $XDG_STATE_HOME (else ~/.local/state,
%LOCALAPPDATA% on Windows).

Exit codes: 0 done, 1 failed, 2 a usage error.";

#[derive(Default)]
struct Args {
    agent: Option<Vec<String>>,
    cwd: Option<PathBuf>,
    shell: Option<Vec<String>>,
    no_read: bool,
    no_write: bool,
    no_terminal: bool,
    no_color: bool,
    theme: Option<String>,
    stylesheet: Option<PathBuf>,
    keep_conversations: bool,
    pty: bool,
    resume: Option<String>,
    prompt_file: Option<PathBuf>,
}

enum Run {
    Help,
    Version,
    Agents,
    Sessions,
    Start(Args),
}

fn parse(args: &[String]) -> Result<Run, String> {
    let mut parsed = Args::default();
    let mut it = args.iter();
    let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(Run::Help),
            "-V" | "--version" => return Ok(Run::Version),
            "--agents" => return Ok(Run::Agents),
            "--sessions" => return Ok(Run::Sessions),
            "--pty" => parsed.pty = true,
            "--resume" => parsed.resume = Some(value("--resume")?),
            "--prompt-file" => parsed.prompt_file = Some(PathBuf::from(value("--prompt-file")?)),
            "--agent" => parsed.agent = Some(words(&value("--agent")?)),
            "--cwd" => parsed.cwd = Some(PathBuf::from(value("--cwd")?)),
            "--shell" => parsed.shell = Some(words(&value("--shell")?)),
            "--no-read" => parsed.no_read = true,
            "--no-write" => parsed.no_write = true,
            "--no-terminal" => parsed.no_terminal = true,
            "--no-color" => parsed.no_color = true,
            "--theme" => {
                let name = value("--theme")?;
                if !rich_intuituive::Theme::is_choice(&name) {
                    return Err(format!(
                        "--theme `{name}`: {}",
                        crate::config::theme_names()
                    ));
                }
                parsed.theme = Some(name);
            }
            "--stylesheet" => parsed.stylesheet = Some(PathBuf::from(value("--stylesheet")?)),
            "--keep-conversations" => parsed.keep_conversations = true,
            "--" => {
                parsed.agent = Some(it.by_ref().cloned().collect());
                break;
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    if parsed.agent.as_ref().is_some_and(Vec::is_empty) {
        return Err("the agent command is empty".into());
    }
    Ok(Run::Start(parsed))
}

pub(crate) fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args) {
        Ok(Run::Help) => println!("{USAGE}"),
        Ok(Run::Version) => println!("{}", version()),
        Ok(Run::Agents) => agents(),
        Ok(Run::Sessions) => sessions(),
        Ok(Run::Start(args)) => {
            if let Err(error) = start(args) {
                // Every line on its own, inert: a path or a name may hold
                // anything.
                for line in error.lines() {
                    eprintln!("cornacai: {}", printable(line));
                }
                return ExitCode::FAILURE;
            }
        }
        Err(error) => {
            eprintln!("cornacai: {}\n\n{USAGE}", printable(&error));
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

/// `--version`'s line: a test build says it is one.
fn version() -> String {
    let fake = if cfg!(feature = "__fake-agent") {
        " (+__fake-agent)"
    } else {
        ""
    };
    format!("cornacai {}{fake}", env!("CARGO_PKG_VERSION"))
}

/// What `--agents` and the first-run picker say of where an agent comes
/// from: the marketplace listing, its tier and the variables it reads.
fn origin(agent: &AgentChoice) -> String {
    let Some((id, tier)) = &agent.listing else {
        return String::new();
    };
    let mut out = format!(" (marketplace: {}, {})", printable(id), printable(tier));
    if !agent.env.is_empty() {
        let names: Vec<String> = agent.env.iter().map(|n| printable(n)).collect();
        out.push_str(&format!(" reads {}", names.join(", ")));
    }
    out
}

/// The agents to offer: built in, then those recorded from the
/// marketplace.
fn choices() -> Vec<AgentChoice> {
    let listed = rich_plugin_dir()
        .map(|dir| marketplace_agents(&dir))
        .unwrap_or_default();
    agent_choices(&listed)
}

fn agents() {
    for agent in choices() {
        let mark = if agent.installed() {
            "installed"
        } else {
            "not found"
        };
        println!(
            "{:<28} {:<28} {mark}{}\n{:<28} install: {}",
            printable(&agent.name),
            crate::clean::shell_line(&agent.command),
            origin(&agent),
            "",
            printable(&agent.install)
        );
    }
    println!(
        "\nMore agents are listed in the marketplace: rich plugin search --kind agent; \
         `rich plugin install ID` records one here."
    );
}

fn sessions() {
    let Some(path) = sessions_path() else {
        println!("No state directory: set HOME or XDG_STATE_HOME (LOCALAPPDATA on Windows).");
        return;
    };
    let kept = SessionStore::new(path).list();
    if kept.is_empty() {
        println!("No sessions are kept yet.");
        return;
    }
    let now = now();
    for session in kept {
        let title = if session.title.is_empty() {
            "untitled".to_string()
        } else {
            printable(&session.title)
        };
        println!(
            "{}  {title}  ({})\n    {} in {}",
            printable(&session.id),
            ago(session.last_used, now),
            printable(&session.agent),
            printable(&session.cwd.display().to_string())
        );
    }
    println!(
        "\nReopen one with: cornacai --resume ID (with the same agent, in the same directory)"
    );
}

fn start(args: Args) -> Result<(), String> {
    let path = config_path();
    let mut notices = Vec::new();
    if let Some(path) = &path
        && let Some(moved) = move_from_home(path, &[".config", "cornacai", "config.toml"])
    {
        notices.push(format!("[warning]{}[/]", crate::clean::markup(&moved)));
    }
    let config = match &path {
        Some(path) => Config::load(path).map_err(|e| e.to_string())?,
        None => Config::default(),
    };
    for warning in config.warnings() {
        let what = crate::clean::markup(&warning.text);
        notices.push(if warning.loud {
            format!("[b][error]config.toml:[/][/] [error]{what}[/]")
        } else {
            format!("[warning]config.toml:[/] {what}")
        });
    }
    let cwd = match args.cwd {
        Some(dir) => dir,
        None => std::env::current_dir().map_err(|e| e.to_string())?,
    };
    let cwd = cwd
        .canonicalize()
        .map_err(|e| format!("{}: {e}", cwd.display()))?;
    // Read before anything starts: a prompt that cannot be read stops here.
    let first_prompt = match &args.prompt_file {
        Some(file) => {
            let text = std::fs::read_to_string(file)
                .map_err(|e| format!("--prompt-file {}: {e}", file.display()))?;
            if text.trim().is_empty() {
                return Err(format!(
                    "--prompt-file {}: the file is empty",
                    file.display()
                ));
            }
            Some(text.trim_end().to_string())
        }
        None => None,
    };
    let (launch, restarts) = match fake_agent()? {
        Some(fake) => fake,
        None => (
            Launch::Command(choose_agent(args.agent, &config, path.as_deref())?),
            Vec::new(),
        ),
    };
    let shell = args.shell.or(config.shell).unwrap_or_else(|| {
        vec![
            std::env::var("SHELL")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "sh".into()),
        ]
    });
    let mut options = Options::new(launch, &cwd)
        .shell_command(shell)
        .pty(args.pty || config.pty)
        .cancel_grace(config.cancel_grace)
        .read_files(config.read && !args.no_read)
        .write_files(config.write && !args.no_write)
        .terminals(config.terminal && !args.no_terminal);
    for transcript in restarts {
        options = options.then_replay(transcript);
    }
    if let Some(path) = sessions_path() {
        if let Some(moved) =
            move_from_home(&path, &[".local", "state", "cornacai", "sessions.jsonl"])
        {
            notices.push(format!("[warning]{}[/]", crate::clean::markup(&moved)));
        }
        options = options
            .session_file(path)
            .keep_conversations(args.keep_conversations || config.keep_conversations);
    }
    if let Some(id) = args.resume {
        options = options.resume(id);
    }
    if let Some(text) = first_prompt {
        options = options.first_prompt(text);
    }
    let (app, _handle) = app(options.notices(notices));
    // A keys file beside the configuration remaps the bindings by id.
    let config_dir = path.as_deref().and_then(Path::parent);
    let app = match config_dir {
        Some(dir) => app.keymap_file(dir.join("keys.toml")),
        None => app,
    };
    // The look: the flag's theme, else the file's; with neither, the
    // light theme on a terminal that says its background is light, and
    // otherwise intuiTUIve's default (which `INTUITUIVE_THEME` may name).
    // Then the user's stylesheet.
    let theme = match args.theme.or(config.theme) {
        Some(name) => rich_intuituive::Theme::chosen(&name),
        None if rich_intuituive::Theme::terminal_is_dark() == Some(false) => {
            Some(rich_intuituive::Theme::tide_light())
        }
        None => None,
    };
    let app = match theme {
        Some(theme) => app.theme(theme),
        None => app,
    };
    let sheet = match (&args.stylesheet, &config.stylesheet) {
        (Some(given), _) => Some(crate::config::sheet_path(given, None)),
        (None, Some(written)) => Some(crate::config::sheet_path(written, config_dir)),
        (None, None) => None,
    };
    let app = match sheet {
        Some(sheet) => app.stylesheet_file(sheet),
        None => app,
    };
    // `NO_COLOR` (any value but the empty one) or `--no-color`: attributes
    // only (bold, dim, reverse, underline), no colour sequence at all.
    let app = if args.no_color || no_color_env() {
        app.console(
            rich_intuituive::rich::Console::builder()
                .color_system(None)
                .force_terminal(true)
                .build(),
        )
    } else {
        app
    };
    app.title("Cornacai").run().map_err(|e| e.to_string())
}

/// Whether the environment asks for no colour: `NO_COLOR` set to anything
/// but the empty string (<https://no-color.org>).
fn no_color_env() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
}

/// The agent to start: the one given, the configured one (a marketplace
/// listing resolved again now), or one picked from those installed (and
/// saved: a listing by its id, a built-in agent by its command).
fn choose_agent(
    given: Option<Vec<String>>,
    config: &Config,
    path: Option<&std::path::Path>,
) -> Result<Vec<String>, String> {
    if let Some(agent) = given {
        if config.agent.is_none()
            && let Some(path) = path
        {
            let _ = Config::save_agent(path, &AgentSetting::Command(agent.clone()));
        }
        return Ok(agent);
    }
    match &config.agent {
        Some(AgentSetting::Command(agent)) => return Ok(agent.clone()),
        Some(AgentSetting::Listing(id)) => {
            return listed_agent(rich_plugin_dir().as_deref(), id).map(|agent| agent.command);
        }
        None => {}
    }
    let all = choices();
    let found: Vec<&AgentChoice> = all.iter().filter(|a| a.installed()).collect();
    let chosen = match found.len() {
        0 => {
            let mut message = String::from(
                "no agent is configured and none of the known ones is installed. Install one, \
                 or give a command with --agent:\n",
            );
            for agent in &all {
                message.push_str(&format!(
                    "  {:<28} {}\n",
                    printable(&agent.name),
                    printable(&agent.install)
                ));
            }
            message
                .push_str("More are listed in the marketplace: rich plugin search --kind agent\n");
            return Err(message);
        }
        1 => found[0],
        _ => {
            println!("Which agent?");
            for (i, agent) in found.iter().enumerate() {
                println!(
                    "  {}. {} ({}){}",
                    i + 1,
                    printable(&agent.name),
                    crate::clean::shell_line(&agent.command),
                    origin(agent)
                );
            }
            print!("> ");
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            std::io::stdin()
                .lock()
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            let n: usize = line.trim().parse().map_err(|_| "no agent chosen")?;
            *found.get(n.wrapping_sub(1)).ok_or("no agent chosen")?
        }
    };
    let setting = match &chosen.listing {
        Some((id, _)) => AgentSetting::Listing(id.clone()),
        None => AgentSetting::Command(chosen.command.clone()),
    };
    if let Some(path) = path {
        let _ = Config::save_agent(path, &setting);
    }
    Ok(chosen.command.clone())
}

/// A launch and the recordings for its restarts.
type Fake = (Launch, Vec<rich_acp::replay::Transcript>);

/// With the test-only `__fake-agent` feature: the recordings
/// `CORNACAI_FAKE_AGENT` names (a list, as `PATH` is), replayed instead of
/// an agent: the first, then one per restart. One that does not read is
/// an error, not a panic.
#[cfg(feature = "__fake-agent")]
fn fake_agent() -> Result<Option<Fake>, String> {
    let Some(paths) = std::env::var_os("CORNACAI_FAKE_AGENT") else {
        return Ok(None);
    };
    let mut transcripts = Vec::new();
    for path in std::env::split_paths(&paths) {
        let transcript = rich_acp::replay::Transcript::read(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        transcripts.push(transcript);
    }
    if transcripts.is_empty() {
        return Ok(None);
    }
    let first = transcripts.remove(0);
    Ok(Some((Launch::replay(first, None), transcripts)))
}

#[cfg(not(feature = "__fake-agent"))]
fn fake_agent() -> Result<Option<Fake>, String> {
    Ok(None)
}
