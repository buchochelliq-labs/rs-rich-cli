use rich::{ColorSystem, Console, ConsoleOptions, Renderable, Segment, Style, Text, Theme};
use rich_ext::environment::{ConsoleEnvironment, RenderEnvironment, Support, TargetCapabilities};
use rich_ext::target::{RenderTarget, TargetKind};

fn target(kind: TargetKind, width: usize, height: usize) -> RenderTarget {
    RenderTarget::new(
        kind,
        TargetCapabilities::default()
            .width(width)
            .height(height)
            .color_system(Some(ColorSystem::Truecolor))
            .interactive(true)
            .unicode(true)
            .hyperlinks(false)
            .sixel(Support::Confirmed),
        Theme::default_theme(),
    )
}
struct PanicRenderable;
impl Renderable for PanicRenderable {
    fn rich_render(&self, _: &Console, _: &ConsoleOptions) -> Vec<Segment> {
        panic!("empty viewport rendered child")
    }
}
#[test]
fn empty_viewports_do_not_invoke_children() {
    for (w, h) in [(0, 8), (8, 0), (0, 0)] {
        let t = target(TargetKind::Capture, w, h);
        assert!(t.segments(&PanicRenderable).is_empty());
        assert_eq!(t.text(&PanicRenderable), "");
    }
}
struct StyledControls;
impl Renderable for StyledControls {
    fn rich_render(&self, _: &Console, _: &ConsoleOptions) -> Vec<Segment> {
        vec![
            Segment::new(
                "hello",
                Some(Style::parse("red link https://example.com").unwrap()),
            ),
            Segment {
                text: "\x1b[2J".into(),
                style: None,
                control: true,
            },
        ]
    }
}
#[test]
fn capture_preserves_colour_but_removes_links_and_controls() {
    let t = target(TargetKind::Capture, 80, 25);
    let out = t.text(&StyledControls);
    assert!(out.contains("\x1b[31mhello"), "{out:?}");
    assert!(!out.contains("https://"));
    assert!(!out.contains("\x1b[2J"));
    assert_eq!(t.capabilities().sixel, Support::Unsupported);
}
#[test]
fn plain_stream_normalises_requested_terminal_capabilities() {
    let t = target(TargetKind::PlainStream, 80, 25);
    assert_eq!(t.text(&StyledControls), "hello");
    assert!(!t.capabilities().interactive);
    assert_eq!(t.capabilities().color_system, None);
}
struct NestedContext;
impl Renderable for NestedContext {
    fn rich_render(&self, c: &Console, o: &ConsoleOptions) -> Vec<Segment> {
        assert_eq!(c.render_environment().unwrap().capabilities().width, 80);
        Text::new("nested").rich_render(c, o)
    }
}
#[test]
fn target_context_is_attached_without_changing_legacy_console() {
    assert!(Console::new().render_environment().is_none());
    assert!(
        target(TargetKind::Capture, 80, 25)
            .text(&NestedContext)
            .contains("nested")
    );
    fn assert_send<T: Send>() {}
    assert_send::<Console>();
}
#[test]
fn explicit_target_ignores_ambient_terminal_settings() {
    if std::env::var_os("RICH_TARGET_CHILD").is_some() {
        let out = target(TargetKind::Capture, 80, 25).text(&StyledControls);
        assert!(out.contains("\x1b[31mhello"));
        return;
    }
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "explicit_target_ignores_ambient_terminal_settings",
        ])
        .env("RICH_TARGET_CHILD", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .env("COLUMNS", "1")
        .env("LINES", "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
}

#[test]
#[allow(clippy::field_reassign_with_default)]
fn capability_overrides_keep_configuration_and_inference_distinct() {
    // What `target::resolve_capabilities` did until 0.1.0 (#952 item 5),
    // through the one detector: observed facts, a heuristic's sixel and
    // explicit overrides, each keeping its origin.
    use rich_ext::capabilities::{ColorDepth, Field, Origin, Overrides, Report};
    let mut report = Report::default();
    report.interactive = Field::new(true, Origin::Observed, "a terminal");
    report.color = Field::new(ColorDepth::TrueColor, Origin::Observed, "truecolor");
    report.unicode = Field::new(true, Origin::Observed, "unicode");
    report.hyperlinks = Field::new(true, Origin::Observed, "hyperlinks");
    report.sixel = Field::new(true, Origin::Inferred, "the sixel heuristic");
    report.apply(&Overrides {
        width: Some(42),
        color: Some(ColorDepth::None),
        ..Default::default()
    });
    let caps = report.to_target_capabilities();
    assert_eq!(caps.width, 42);
    assert_eq!(caps.height, 25);
    assert_eq!(caps.color_system, None);
    assert_eq!(caps.sixel, Support::Inferred);
    assert_eq!(report.width.origin, Origin::Override);
    assert_eq!(report.height.origin, Origin::Default);
    assert_eq!(report.sixel.origin, Origin::Inferred);
    // An observed sixel is confirmed, as `Support::Confirmed` was.
    report.sixel = Field::new(true, Origin::Observed, "observed");
    assert_eq!(report.to_target_capabilities().sixel, Support::Confirmed);
}

#[test]
#[allow(clippy::field_reassign_with_default)]
fn the_legacy_windows_colour_system_survives_the_detector() {
    // `target::resolve_capabilities` kept `ColorSystem::Windows` until 0.1.0;
    // the one detector keeps it too (#952 item 5): observed or configured,
    // it reaches the target's capabilities unchanged, not as `Standard`.
    use rich_ext::capabilities::{ColorDepth, Field, Origin, Overrides, Report};
    for system in [
        None,
        Some(ColorSystem::Windows),
        Some(ColorSystem::Standard),
        Some(ColorSystem::EightBit),
        Some(ColorSystem::Truecolor),
    ] {
        assert_eq!(ColorDepth::from_color_system(system).color_system(), system);
    }
    assert_eq!(ColorDepth::parse("windows"), Some(ColorDepth::Windows));
    assert_eq!(ColorDepth::Windows.name(), "windows");

    let mut observed = Report::default();
    observed.color = Field::new(
        ColorDepth::from_color_system(Some(ColorSystem::Windows)),
        Origin::Observed,
        "the console's colour system",
    );
    assert_eq!(
        observed.to_target_capabilities().color_system,
        Some(ColorSystem::Windows)
    );

    let mut configured = Report::default();
    configured.color = Field::new(ColorDepth::TrueColor, Origin::Observed, "observed");
    configured.apply(&Overrides {
        color: Some(ColorDepth::from_color_system(Some(ColorSystem::Windows))),
        ..Default::default()
    });
    assert_eq!(configured.color.origin, Origin::Override);
    assert_eq!(
        configured.to_target_capabilities().color_system,
        Some(ColorSystem::Windows)
    );
}
