//! A console's render environment: what the destination it renders for can
//! show, for renderables nested anywhere in the output.
//!
//! Not part of upstream `rich`. These types lived in core's `protocol`
//! module until 0.1.0 (#949); core now keeps only a generic per-console slot
//! ([`rich::protocol::ConsoleExtensions`]), and this module defines what goes
//! in it. They live in the plugin contract so a plugin crate (rs-rich-art's
//! images, rs-rich-mermaid's `mmdc`) can read them without depending on
//! rs-rich-ext, which re-exports this module as `rich_ext::environment`.
//! rs-rich-ext's `RenderTarget` attaches itself as its consoles'
//! environment; image and diagram renderers read it to choose between pixels
//! and text.

use std::sync::Arc;

use rich::Console;
use rich::color::ColorSystem;
use rich::protocol::ConsoleExtensions;

/// Evidence for an optional output protocol; inference is not confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Support {
    /// The destination cannot show it.
    Unsupported,
    /// Detection suggests the destination shows it, without confirming it.
    Inferred,
    /// The destination is known to show it.
    Confirmed,
}

/// Immutable destination capabilities supplied by an extension. No detection or I/O.
///
/// Built from its [`Default`] (an 80×24 Unicode destination with no colour,
/// interaction, hyperlinks or graphics: a plain capture) and the setters:
///
/// ```
/// use rich::ColorSystem;
/// use rich_plugin_api::environment::{Support, TargetCapabilities};
///
/// let caps = TargetCapabilities::default()
///     .width(100)
///     .color_system(Some(ColorSystem::Truecolor))
///     .interactive(true)
///     .sixel(Support::Inferred);
/// assert_eq!((caps.width, caps.height), (100, 24));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TargetCapabilities {
    /// Width in cells.
    pub width: usize,
    /// Height in lines.
    pub height: usize,
    /// The colours it shows; `None` for none.
    pub color_system: Option<ColorSystem>,
    /// Whether it is an interactive terminal (cursor control, graphics).
    pub interactive: bool,
    /// Whether it shows Unicode (box drawing, emoji) rather than ASCII only.
    pub unicode: bool,
    /// Whether it shows OSC 8 hyperlinks.
    pub hyperlinks: bool,
    /// Whether it shows Sixel graphics.
    pub sixel: Support,
}

impl TargetCapabilities {
    /// Set `width`: width in cells.
    #[must_use]
    pub fn width(mut self, width: usize) -> Self {
        self.width = width;
        self
    }

    /// Set `height`: height in lines.
    #[must_use]
    pub fn height(mut self, height: usize) -> Self {
        self.height = height;
        self
    }

    /// Set `color_system`: the colours it shows; `None` for none.
    #[must_use]
    pub fn color_system(mut self, color_system: Option<ColorSystem>) -> Self {
        self.color_system = color_system;
        self
    }

    /// Set `interactive`: whether it is an interactive terminal (cursor control, graphics).
    #[must_use]
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    /// Set `unicode`: whether it shows Unicode (box drawing, emoji)
    #[must_use]
    pub fn unicode(mut self, unicode: bool) -> Self {
        self.unicode = unicode;
        self
    }

    /// Set `hyperlinks`: whether it shows OSC 8 hyperlinks.
    #[must_use]
    pub fn hyperlinks(mut self, hyperlinks: bool) -> Self {
        self.hyperlinks = hyperlinks;
        self
    }

    /// Set `sixel`: whether it shows Sixel graphics.
    #[must_use]
    pub fn sixel(mut self, sixel: Support) -> Self {
        self.sixel = sixel;
        self
    }
}

impl Default for TargetCapabilities {
    fn default() -> Self {
        TargetCapabilities {
            width: 80,
            height: 24,
            color_system: None,
            interactive: false,
            unicode: true,
            hyperlinks: false,
            sixel: Support::Unsupported,
        }
    }
}

/// Optional context shared by nested renderables without changing their protocol.
///
/// Meant to be implemented: by rs-rich-ext's `RenderTarget`, and by any type
/// that describes a destination. A method added in a minor release comes
/// with a default body. `Send + Sync`, since a console and its clones share
/// it between threads. A renderable reads it through
/// [`ConsoleEnvironment`]:
///
/// ```
/// use std::sync::Arc;
///
/// use rich::Console;
/// use rich_plugin_api::environment::{ConsoleEnvironment, RenderEnvironment, TargetCapabilities};
///
/// struct Wide;
///
/// impl RenderEnvironment for Wide {
///     fn capabilities(&self) -> TargetCapabilities {
///         TargetCapabilities::default().width(120).hyperlinks(true)
///     }
/// }
///
/// let mut console = Console::new();
/// console.set_render_environment(Some(Arc::new(Wide)));
/// let caps = console.render_environment().map(|env| env.capabilities());
/// assert_eq!(caps.map(|caps| caps.width), Some(120));
/// // A clone shares it; `None` detaches it.
/// assert!(console.clone().render_environment().is_some());
/// console.set_render_environment(None);
/// assert!(console.render_environment().is_none());
/// ```
pub trait RenderEnvironment: Send + Sync {
    /// What the destination can show.
    fn capabilities(&self) -> TargetCapabilities;
}

mod sealed {
    /// Only this crate implements [`ConsoleEnvironment`](super::ConsoleEnvironment).
    pub trait Sealed {}
    impl Sealed for rich::Console {}
}

/// The value [`ConsoleEnvironment`] keeps in a console's extension slot.
struct EnvironmentSlot(Arc<dyn RenderEnvironment>);

/// Attach/query a per-console immutable render environment.
///
/// Implemented for [`Console`] over core's per-console extension slot, so a
/// console's clones share it. [`RenderEnvironment`] has an example.
///
/// Sealed: only [`Console`] implements it, so a method can be added in a
/// minor release.
pub trait ConsoleEnvironment: sealed::Sealed {
    /// Attach `value` as the console's environment; `None` removes it.
    fn set_render_environment(&mut self, value: Option<Arc<dyn RenderEnvironment>>);
    /// The console's environment, if one is attached.
    fn render_environment(&self) -> Option<&dyn RenderEnvironment>;
}

impl ConsoleEnvironment for Console {
    fn set_render_environment(&mut self, value: Option<Arc<dyn RenderEnvironment>>) {
        self.set_extension(value.map(EnvironmentSlot));
    }

    fn render_environment(&self) -> Option<&dyn RenderEnvironment> {
        self.extension::<EnvironmentSlot>().map(|slot| &*slot.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(usize);

    impl RenderEnvironment for Fixed {
        fn capabilities(&self) -> TargetCapabilities {
            TargetCapabilities {
                width: self.0,
                height: 24,
                color_system: None,
                interactive: false,
                unicode: true,
                hyperlinks: false,
                sixel: Support::Unsupported,
            }
        }
    }

    #[test]
    fn environment_rides_on_the_console_and_its_clones() {
        let mut console = Console::new();
        assert!(console.render_environment().is_none());
        console.set_render_environment(Some(Arc::new(Fixed(80))));
        let clone = console.clone();
        assert_eq!(clone.render_environment().unwrap().capabilities().width, 80);
        console.set_render_environment(None);
        assert!(console.render_environment().is_none());
        assert!(clone.render_environment().is_some());
    }
}
