//! CLI boundary: observe the selected console once, then attach immutable policy.
use rich::Console;
use rich_ext::capabilities::{ColorDepth, Field, Origin, Overrides, Report};
use rich_ext::environment::ConsoleEnvironment;
use rich_ext::target::{RenderTarget, TargetKind};
use std::sync::Arc;

// A report is filled in field by field from its default, not with a struct
// literal: it is an output record that may become `#[non_exhaustive]`.
#[allow(clippy::field_reassign_with_default)]
pub(super) fn observe(console: &Console, overrides: &Overrides) -> Report {
    // What the built console resolved, observed; then the CLI's sixel
    // heuristic; then the caller's overrides, through the one detector's
    // report (rs-rich-ext's `capabilities`, #952 item 5).
    fn observed<T>(value: T, reason: &str) -> Field<T> {
        Field::new(value, Origin::Observed, reason)
    }
    let mut report = Report::default();
    report.width = observed(console.width(), "the console's width");
    report.height = observed(console.height(), "the console's height");
    report.interactive = observed(console.is_terminal(), "the console is a terminal");
    // `no_color` strips colour on output without clearing the colour
    // system (upstream's model), so colour reaches the target only when
    // both allow it.
    report.color = observed(
        ColorDepth::from_color_system(console.color_system().filter(|_| !console.no_color())),
        "the console's colour system",
    );
    report.unicode = observed(!console.ascii_only(), "the console is not ASCII-only");
    report.hyperlinks = observed(console.is_terminal(), "the console is a terminal");
    report.sixel = observed(false, "no Sixel heuristic matched");
    #[cfg(feature = "art")]
    if console.is_terminal() && rich_art::sixel::is_probably_supported() {
        report.sixel = Field::new(true, Origin::Inferred, "rich-art's Sixel heuristic");
    }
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
            &Overrides {
                color: Some(ColorDepth::from_color_system(Some(ColorSystem::Windows))),
                ..Default::default()
            },
        );
        assert_eq!(
            configured.to_target_capabilities().color_system,
            Some(ColorSystem::Windows)
        );
    }
}
