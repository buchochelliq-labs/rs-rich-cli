//! Explicit destinations for deterministic, nested rendering. No environment probes.
//!
//! A [`RenderTarget`] renders for a [`TargetCapabilities`]; the one detector
//! that makes one, with each value's origin, is
//! [`capabilities`](crate::capabilities), through
//! [`Report::to_target_capabilities`](crate::capabilities::Report::to_target_capabilities).
//! This module's own resolution (`TargetObservations`, `TargetOverrides`,
//! `CapabilityOrigin`, `DetectedCapabilities`, `resolve_capabilities`) was
//! merged into it in 0.1.0.
use crate::environment::{ConsoleEnvironment, RenderEnvironment, Support, TargetCapabilities};
use crate::frame::Frame;
use rich::protocol::{CodeHighlighting, ConsoleCodeHighlighting};
use rich::{Console, Renderable, Segment, Theme};
use std::sync::Arc;

/// Output policy, independent of any writer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TargetKind {
    /// An interactive terminal: capabilities as given.
    Terminal,
    /// A pipe or log file: no colour, hyperlinks, interaction or graphics.
    PlainStream,
    /// A capture for tests or snapshots: not interactive, no graphics.
    Capture,
    /// HTML export: not interactive, no graphics.
    Html,
    /// SVG export: not interactive, no graphics.
    Svg,
    /// Anything else: capabilities as given.
    Custom,
}

/// A complete immutable rendering context. Construct one per destination.
#[derive(Clone, Debug)]
pub struct RenderTarget {
    kind: TargetKind,
    capabilities: TargetCapabilities,
    theme: Theme,
    /// The default code highlighter for this target's consoles.
    code_highlighting: Option<CodeHighlighting>,
}
impl RenderTarget {
    /// A target of `kind` for `caps` (narrowed to what `kind` allows) with
    /// `theme`.
    pub fn new(kind: TargetKind, mut caps: TargetCapabilities, theme: Theme) -> Self {
        if !matches!(kind, TargetKind::Terminal | TargetKind::Custom) {
            caps.interactive = false;
            caps.sixel = Support::Unsupported;
        }
        if kind == TargetKind::PlainStream {
            caps.color_system = None;
            caps.hyperlinks = false;
        }
        if !caps.interactive {
            caps.sixel = Support::Unsupported;
        }
        Self {
            kind,
            capabilities: caps,
            theme,
            code_highlighting: None,
        }
    }
    /// Give this target's consoles a default code highlighter (see
    /// [`ConsoleCodeHighlighting`]).
    #[must_use]
    pub fn code_highlighting(mut self, highlighting: Option<CodeHighlighting>) -> Self {
        self.code_highlighting = highlighting;
        self
    }
    /// The kind of destination.
    pub fn kind(&self) -> TargetKind {
        self.kind
    }
    /// A console set up for this target: its size, colours, Unicode, theme
    /// and code highlighter, and the target as its render environment.
    pub fn console(&self) -> Console {
        let c = self.capabilities;
        let mut console = Console::builder()
            .width(c.width)
            .height(c.height)
            .force_terminal(c.interactive)
            .color_system(c.color_system)
            .no_color(c.color_system.is_none())
            .ascii_only(!c.unicode)
            .legacy_windows(false)
            .safe_box(true)
            .emoji(c.unicode)
            .highlight(false)
            .theme(self.theme.clone())
            .build();
        console.set_render_environment(Some(Arc::new(self.clone())));
        console.set_code_highlighting(self.code_highlighting.clone());
        console
    }
    /// `value` rendered for this target, as segments.
    pub fn segments(&self, value: &dyn Renderable) -> Vec<Segment> {
        self.segments_on(&self.console(), value)
    }
    fn segments_on(&self, console: &Console, value: &dyn Renderable) -> Vec<Segment> {
        let c = self.capabilities;
        if c.width == 0 || c.height == 0 {
            return Vec::new();
        }
        let mut segments = value.rich_render(
            console,
            &console.options().update_dimensions(c.width, c.height),
        );
        segments.retain(|segment| !segment.control || c.interactive);
        if !c.hyperlinks {
            for segment in &mut segments {
                segment.style = segment.style.as_ref().map(|s| s.update_link(None));
            }
        }
        segments
    }
    /// The render as a [`Frame`], with the same filtering as
    /// [`RenderTarget::segments`]. Control segments are not content, so the
    /// frame drops them even on an interactive target.
    pub fn frame(&self, value: &dyn Renderable) -> Frame {
        Frame::from_segments(&self.segments(value))
    }
    /// [`RenderTarget::frame`] with the semantic regions the renderables
    /// report (see [`RegionRecorder`](crate::frame::RegionRecorder)). The bytes are the same.
    pub fn frame_with_regions(&self, value: &dyn Renderable) -> Frame {
        self.segments_and_frame_with_regions(value).1
    }
    /// One render with a region sink: its segments (region tags still in
    /// their styles) and the frame with regions built from them.
    pub(crate) fn segments_and_frame_with_regions(
        &self,
        value: &dyn Renderable,
    ) -> (Vec<Segment>, Frame) {
        use rich::protocol::ConsoleRegions;
        let recorder = std::sync::Arc::new(crate::frame::RegionRecorder::new());
        let mut console = self.console();
        console.set_region_sink(Some(recorder.clone()));
        let segments = self.segments_on(&console, value);
        let frame = Frame::from_segments(&segments).with_regions(&recorder);
        (segments, frame)
    }
    /// `value` rendered for this target, as text with escape sequences.
    pub fn text(&self, value: &dyn Renderable) -> String {
        self.console().segments_to_string(&self.segments(value))
    }
}
impl RenderEnvironment for RenderTarget {
    fn capabilities(&self) -> TargetCapabilities {
        self.capabilities
    }
}
