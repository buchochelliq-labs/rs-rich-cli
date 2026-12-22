//! The one graphics detection rs-rich-art does itself: for a console that
//! has no render environment (no rs-rich-ext `RenderTarget` attached), what
//! it can show, by rs-rich-ext's rules.
//!
//! rs-rich-ext's `capabilities` module is the detector, and a console with
//! a render environment is asked through it. This is its fallback, kept
//! private, and checked against the same table of environments
//! (`crates/rich-ext/tests/fixtures/graphics_detection.tsv`) in both crates'
//! tests, so the two give the same answer.

use rich::console::Console;
use rich_plugin_api::environment::{ConsoleEnvironment, Support, TargetCapabilities};

/// The graphics protocols an environment points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Protocols {
    pub(crate) sixel: Support,
    pub(crate) kitty: Support,
    pub(crate) iterm: Support,
}

/// The protocol `RICH_GRAPHICS` names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Graphics {
    None,
    Sixel,
    Kitty,
    Iterm,
}

/// rs-rich-ext's rules, over a variable lookup (empty values count as
/// unset) and whether output is a `terminal`:
///
/// 1. `RICH_GRAPHICS` (`none`/`0`/`no`/`off`/`false`, `sixel`, `kitty`,
///    `iterm`/`iterm2`) names the one protocol, confirmed;
/// 2. else `RICH_SIXEL` (`1`/`true`/`yes`/`on` or `0`/`false`/`no`/`off`)
///    confirms Sixel or turns graphics off;
/// 3. else nothing off a terminal, or inside tmux (`TMUX`) or GNU screen
///    (`STY`), whose graphics transport is not known;
/// 4. else, inferred: Sixel for `WT_SESSION` (when no `TERM_PROGRAM` names
///    another terminal), a `TERM` naming `sixel`,
///    `mlterm` or `foot`, or a `TERM_PROGRAM` naming WezTerm or mintty; Kitty
///    for Ghostty (`TERM_PROGRAM`, or a `TERM` naming it), `TERM=xterm-kitty`
///    or `KITTY_WINDOW_ID`; iTerm2's for `TERM_PROGRAM` iTerm.app or WezTerm.
///
/// Unrecognised values are ignored.
pub(crate) fn protocols(terminal: bool, var: &dyn Fn(&str) -> Option<String>) -> Protocols {
    let get = |name: &str| var(name).filter(|value| !value.is_empty());
    let none = Protocols {
        sixel: Support::Unsupported,
        kitty: Support::Unsupported,
        iterm: Support::Unsupported,
    };
    let one = |graphics: Graphics, support: Support| {
        let pick = |wanted| {
            if graphics == wanted {
                support
            } else {
                Support::Unsupported
            }
        };
        Protocols {
            sixel: pick(Graphics::Sixel),
            kitty: pick(Graphics::Kitty),
            iterm: pick(Graphics::Iterm),
        }
    };
    let graphics =
        get("RICH_GRAPHICS").and_then(|value| match value.trim().to_ascii_lowercase().as_str() {
            "none" | "0" | "no" | "off" | "false" => Some(Graphics::None),
            "sixel" => Some(Graphics::Sixel),
            "kitty" => Some(Graphics::Kitty),
            "iterm" | "iterm2" => Some(Graphics::Iterm),
            _ => None,
        });
    if let Some(graphics) = graphics {
        return one(graphics, Support::Confirmed);
    }
    let sixel =
        get("RICH_SIXEL").and_then(|value| match value.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        });
    if let Some(sixel) = sixel {
        let graphics = if sixel {
            Graphics::Sixel
        } else {
            Graphics::None
        };
        return one(graphics, Support::Confirmed);
    }
    if !terminal || get("TMUX").is_some() || get("STY").is_some() {
        return none;
    }
    let term = get("TERM").unwrap_or_default().to_ascii_lowercase();
    let program = get("TERM_PROGRAM").unwrap_or_default();
    let lower = program.to_ascii_lowercase();
    // `WT_SESSION` is inherited by what Windows Terminal starts, VS Code
    // included: it names Windows Terminal only where no `TERM_PROGRAM` names
    // another terminal.
    let sixel = (get("WT_SESSION").is_some() && program.is_empty())
        || ["sixel", "mlterm", "foot"].iter().any(|t| term.contains(t))
        || lower.contains("wezterm")
        || lower.contains("mintty");
    // Ghostty speaks Kitty's protocol; kitty itself is named by `TERM` or
    // `KITTY_WINDOW_ID`.
    let graphics = if lower == "ghostty"
        || term.contains("ghostty")
        || term == "xterm-kitty"
        || get("KITTY_WINDOW_ID").is_some()
    {
        Graphics::Kitty
    } else if program == "iTerm.app" || lower == "wezterm" {
        Graphics::Iterm
    } else {
        Graphics::None
    };
    let inferred = |yes: bool| {
        if yes {
            Support::Inferred
        } else {
            Support::Unsupported
        }
    };
    Protocols {
        sixel: inferred(sixel),
        kitty: inferred(graphics == Graphics::Kitty),
        iterm: inferred(graphics == Graphics::Iterm),
    }
}

/// [`protocols`] over the process environment.
pub(crate) fn process_protocols(terminal: bool) -> Protocols {
    protocols(terminal, &|name| std::env::var(name).ok())
}

/// What `console` can show: its render environment's capabilities when one
/// is attached (rs-rich-ext's `RenderTarget`, through
/// [`ConsoleEnvironment`]), else the console's own facts with the graphics
/// protocols detected from the process environment by rs-rich-ext's rules
/// (see the crate docs' "Environment" section).
///
/// Without an environment: the console's size; its colour system, or none
/// when colour is off (`NO_COLOR`, `no_color`); interactive when it is a
/// terminal; Unicode unless it is ASCII-only; no hyperlinks; and no cell
/// size. A console that is not a terminal shows no graphics, one that is
/// recording (for an export) none but Sixel's, which an export drops, and a
/// build without the `sixel` feature no Sixel.
///
/// ```
/// use rich::Console;
/// use rich_art::console_capabilities;
/// use rich_plugin_api::environment::Support;
///
/// // Not a terminal: no graphics, whatever the environment says.
/// let console = Console::builder().force_terminal(false).build();
/// let caps = console_capabilities(&console);
/// assert!(!caps.interactive);
/// assert_eq!(caps.kitty, Support::Unsupported);
/// ```
pub fn console_capabilities(console: &Console) -> TargetCapabilities {
    if let Some(environment) = console.render_environment() {
        return environment.capabilities();
    }
    let terminal = console.is_terminal();
    let found = process_protocols(terminal);
    let graphics = |support: Support| {
        if terminal && !console.record() {
            support
        } else {
            Support::Unsupported
        }
    };
    TargetCapabilities::default()
        .width(console.width())
        .height(console.height())
        // No-colour mode keeps the colour system (as upstream does) but
        // strips every colour on output, so it counts as no colour here.
        .color_system(console.color_system().filter(|_| !console.no_color()))
        .interactive(terminal)
        .unicode(!console.ascii_only())
        // Without the `sixel` feature nothing here can draw Sixel.
        .sixel(if terminal && cfg!(feature = "sixel") {
            found.sixel
        } else {
            Support::Unsupported
        })
        .kitty(graphics(found.kitty))
        .iterm(graphics(found.iterm))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table rs-rich-ext's detector is checked against too.
    const TABLE: &str = include_str!("../../rich-ext/tests/fixtures/graphics_detection.tsv");

    fn support(word: &str) -> Support {
        match word {
            "no" => Support::Unsupported,
            "inferred" => Support::Inferred,
            "confirmed" => Support::Confirmed,
            other => panic!("unknown support {other:?}"),
        }
    }

    #[test]
    fn the_fallback_follows_the_shared_table() {
        let mut rows = 0;
        for line in TABLE
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let columns: Vec<&str> = line.split('\t').collect();
            let [tty, vars, sixel, kitty, iterm] = columns[..] else {
                panic!("bad row {line:?}");
            };
            let pairs: Vec<(&str, &str)> = vars
                .split(' ')
                .filter(|p| *p != "-")
                .map(|p| p.split_once('=').expect("NAME=value"))
                .collect();
            let var = |name: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| v.to_string())
            };
            let found = protocols(tty == "yes", &var);
            assert_eq!(
                (found.sixel, found.kitty, found.iterm),
                (support(sixel), support(kitty), support(iterm)),
                "{line}"
            );
            rows += 1;
        }
        assert!(rows > 30, "the table has {rows} rows");
    }
}
