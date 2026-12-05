//! CLI boundary: observe the selected console once, then attach immutable policy.
use rich::Console;
use rich_ext::capabilities::{
    Capabilities, ColorDepth, Environment, Field, Origin, Overrides, Report, SystemEnvironment,
};
use rich_ext::environment::ConsoleEnvironment;
use rich_ext::target::{RenderTarget, TargetKind};
use std::sync::Arc;

/// The process environment, with the console's own answer to whether
/// output is a terminal (`--force-terminal` included).
struct ConsoleTerminal<'a>(&'a Console);

impl Environment for ConsoleTerminal<'_> {
    fn var(&self, name: &str) -> Option<String> {
        SystemEnvironment.var(name)
    }
    fn is_terminal(&self) -> bool {
        self.0.is_terminal()
    }
    fn size(&self) -> Option<(usize, usize)> {
        None
    }
    fn is_windows(&self) -> bool {
        SystemEnvironment.is_windows()
    }
    fn cell_pixels(&self) -> Option<(u16, u16)> {
        SystemEnvironment.cell_pixels()
    }
}

pub(super) fn observe(console: &Console, overrides: &Overrides) -> Report {
    // What the built console resolved, observed; then the graphics
    // protocols and the cell size as the one detector finds them; then the
    // caller's overrides, through its report (rs-rich-ext's
    // `capabilities`, #952 item 5, #954 item 4).
    fn observed<T>(value: T, reason: &str) -> Field<T> {
        Field::new(value, Origin::Observed, reason)
    }
    // `no_color` strips colour on output without clearing the colour
    // system (upstream's model), so colour reaches the target only when
    // both allow it.
    let color =
        ColorDepth::from_color_system(console.color_system().filter(|_| !console.no_color()));
    let mut report = Report::default()
        .width(observed(console.width(), "the console's width"))
        .height(observed(console.height(), "the console's height"))
        .interactive(observed(console.is_terminal(), "the console is a terminal"))
        .color(observed(color, "the console's colour system"))
        .unicode(observed(
            !console.ascii_only(),
            "the console is not ASCII-only",
        ))
        .hyperlinks(observed(console.is_terminal(), "the console is a terminal"));
    let detected = Capabilities::detect(&ConsoleTerminal(console));
    report.sixel = detected.sixel;
    report.graphics = detected.graphics;
    report.cell_pixels = detected.cell_pixels;
    // Console stores resolved dimensions, not their origins. Reconstruct only
    // provenance here; rendering continues to use the immutable console values.
    let terminal = terminal_size::terminal_size();
    for (field, environment) in [
        (&mut report.width, "COLUMNS"),
        (&mut report.height, "LINES"),
    ] {
        let environment_size = std::env::var(environment)
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| *v > 0);
        if environment_size.is_none() && terminal.is_none() {
            field.origin = Origin::Default;
        }
    }
    report.apply(overrides);
    report
}

/// A report's provenance as `rich doctor` names it: `configured` (an
/// override or a `RICH_*` variable), `detected`, `inferred` or `default`.
pub(super) fn provenance(report: &Report) -> Vec<(&'static str, &'static str)> {
    let name = |origin: &Origin| match origin {
        Origin::Override => "configured",
        Origin::Environment(var) if var.starts_with("RICH_") => "configured",
        Origin::Environment(_) | Origin::Observed => "detected",
        Origin::Inferred => "inferred",
        _ => "default",
    };
    vec![
        ("width", name(&report.width.origin)),
        ("height", name(&report.height.origin)),
        ("color_system", name(&report.color.origin)),
        ("interactive", name(&report.interactive.origin)),
        ("unicode", name(&report.unicode.origin)),
        ("hyperlinks", name(&report.hyperlinks.origin)),
        ("sixel", name(&report.sixel.origin)),
    ]
}

pub(super) fn attach(console: &mut Console) {
    let caps = observe(console, &Overrides::default()).to_target_capabilities();
    let kind = if caps.interactive {
        TargetKind::Terminal
    } else {
        TargetKind::Capture
    };
    let target = RenderTarget::new(kind, caps, console.theme().clone());
    console.set_render_environment(Some(Arc::new(target)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rich::ColorSystem;

    #[test]
    fn a_legacy_windows_console_reaches_the_target_as_windows() {
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Windows))
            .build();
        let observed = observe(&console, &Overrides::default());
        assert_eq!(
            observed.to_target_capabilities().color_system,
            Some(ColorSystem::Windows)
        );
        let configured = observe(
            &Console::builder()
                .color_system(Some(ColorSystem::Truecolor))
                .build(),
            &Overrides::default().color(Some(ColorDepth::from_color_system(Some(
                ColorSystem::Windows,
            )))),
        );
        assert_eq!(
            configured.to_target_capabilities().color_system,
            Some(ColorSystem::Windows)
        );
    }
}
