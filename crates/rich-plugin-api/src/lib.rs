//! The plugin contract for the `rich` Rust port.
//!
//! **Guide:** [Write a
//! plugin](https://buchochelliq-labs.github.io/rs-rich-cli/guide/write-a-plugin/)
//! on the rs-rich site shows it in use; these pages are the API reference.
//!
//! A plugin implements [`Plugin`]: it describes itself with [`PluginMetadata`]
//! and adds capabilities through a [`PluginRegistrar`]. A host (`rs-rich-ext`'s
//! `ExtensionRegistry`) calls [`Plugin::register`], checks the result, and then
//! makes the capabilities available to consoles and commands.
//!
//! This crate depends only on core `rich`, so a plugin never needs `rs-rich-ext`.
//! Everything first-party plugins do goes through this same contract.
//!
//! ```
//! # #[cfg(not(feature = "contract"))] fn main() {}
//! # #[cfg(feature = "contract")] fn main() {
//! use rich_plugin_api::{Plugin, PluginError, PluginMetadata, PluginRegistrar};
//! use rich::Theme;
//!
//! struct Solarized;
//!
//! impl Plugin for Solarized {
//!     fn metadata(&self) -> PluginMetadata {
//!         PluginMetadata::new("solarized", "Solarized themes", "1.0.0")
//!     }
//!     fn register(&self, registrar: &mut dyn PluginRegistrar) -> Result<(), PluginError> {
//!         let theme = Theme::from_styles([("repr.number", "#268bd2")], true)
//!             .map_err(PluginError::from_error)?;
//!         registrar.theme("solarized", theme);
//!         Ok(())
//!     }
//! }
//! # assert_eq!(Solarized.metadata().api_version, rich_plugin_api::PLUGIN_API_VERSION);
//! # }
//! ```
//!
//! **Three ways to load a plugin.** A host adds a plugin value it was given
//! (`add_plugin`). A plugin crate can also register itself for link-time
//! collection with [`export_plugin!`], so that depending on it is enough
//! ([`linked_plugins`]). And a plugin can be built as a native library or a
//! WASM module and loaded at run time, through the text-only ABI in [`abi`].
//! See [docs/design/plugin-loading.md](https://buchochelliq-labs.github.io/rs-rich-cli/design/plugin-loading/). Interactive [`component`]s are
//! stateful Rust values, so only the first two ways carry them: the runtime
//! ABI has no component kind.
//!
//! **Features.** `contract`, on by default, is the Rust contract: everything
//! written in `rich`'s types, with [`component`], [`environment`] and
//! [`export_plugin!`]. Without it (`default-features = false`) only the
//! runtime ABI ([`abi`], with [`export_dylib_plugin!`]) and
//! [`is_valid_name`] build, with no dependency at all, so a `cdylib` plugin
//! does not compile core.
//!
//! **Stability.** The crate follows SemVer, and [`PLUGIN_API_VERSION`]
//! changes exactly when its major does; a host refuses a plugin built for
//! another one rather than misbehaving. The promise covers:
//!
//! - **Its public dependencies.** The contract is written in `rs-rich`'s
//!   types (`Theme`, `Box`, `Text`, `Segment`, `Console`, `ColorSystem`,
//!   `Renderable`, `Highlighter`, `CodeHighlighter`, `FenceRenderer`,
//!   `ConsoleExtensions`), so it follows `rs-rich`'s major: an `rs-rich`
//!   major is a major of this crate, and a new `PLUGIN_API_VERSION`.
//!   [`export_plugin!`] needs `inventory` 0.3's `Collect` for
//!   [`LinkedPlugin`], so an `inventory` major is one too.
//! - **The traits.** Those a plugin implements ([`Plugin`],
//!   [`SourceRenderer`], [`TextTransform`], [`CustomAction`],
//!   [`PluginComponent`], [`environment::RenderEnvironment`]) and the one a
//!   host or a test implements ([`PluginRegistrar`]) stay open: a method
//!   added in a minor release comes with a default body.
//!   [`environment::ConsoleEnvironment`] is sealed.
//! - **The runtime ABI**, versioned on its own ([`abi::ABI_MAJOR`],
//!   [`abi::ABI_MINOR`]): the [`abi`] module says what changes which.
//! - **[`is_valid_name`]'s rule**: widening it is a minor, narrowing it a
//!   major.
//!
//! `#[doc(hidden)]` items, `__private` among them, are what the macros
//! expand to: they are outside the promise and may change in any release.
//!
//! **Threads.** [`Plugin`], [`SourceRenderer`], [`TextTransform`],
//! [`CustomAction`], [`environment::RenderEnvironment`] and
//! [`PluginComponent`] are `Send + Sync`, as rs-rich's `Renderable` and
//! `Highlighter` are: a host shares them between threads and consoles (a
//! component is driven by `&mut` on one thread, and may be read from
//! another while it renders). [`PluginRegistrar`] needs
//! neither: it is borrowed as `&mut dyn` for one `register` call. Every value
//! type is `Send + Sync`, except the `#[repr(C)]` ABI structs that carry raw
//! pointers. [`tests/auto_traits.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-plugin-api-v0.1.0/crates/rich-plugin-api/tests/auto_traits.rs) asserts this at compile time.

// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(clippy::return_self_not_must_use)]

#[cfg(feature = "contract")]
use std::fmt;
#[cfg(feature = "contract")]
use std::sync::Arc;

pub mod abi;
#[cfg(feature = "contract")]
pub mod component;
#[cfg(feature = "contract")]
pub mod environment;
#[cfg(feature = "contract")]
mod linked;

#[cfg(feature = "contract")]
pub use component::{ComponentFactory, PluginComponent};
/// What the macros expand to. Not part of the API: like every
/// `#[doc(hidden)]` item, it is outside the SemVer promise and may change in
/// any release.
#[doc(hidden)]
pub mod __private {
    pub use crate::abi::exported::Exported;
    #[cfg(feature = "contract")]
    pub use inventory;
}
#[cfg(feature = "contract")]
pub use linked::{LinkedPlugin, linked_plugins};

/// The README's example, compiled as a doctest (#967 D7). It is written in
/// the contract's types, so it needs `contract`.
#[cfg(all(doctest, feature = "contract"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

#[cfg(feature = "contract")]
use rich::r#box::Box as BoxStyle;
#[cfg(feature = "contract")]
use rich::{CodeHighlighter, FenceRenderer, Highlighter, Renderable, Text, Theme};

/// The version of this contract (the Rust traits) that this host implements.
/// A host accepts a plugin only if the plugin's
/// [`PluginMetadata::api_version`] equals it ([`is_supported_api_version`]).
///
/// It changes exactly when this crate's major version changes (0.x counting
/// as a major, as Cargo counts it), including a major forced by `rs-rich`'s
/// or `inventory`'s: 2 since 0.1.0, which plugins written for 0.0.x do not
/// compile against. It versions compile-time
/// plugins (added with `add_plugin` or linked with [`export_plugin!`]); a
/// runtime plugin is versioned by the ABI instead ([`abi::ABI_MAJOR`],
/// [`abi::ABI_MINOR`]). A marketplace listing of a Cargo crate names it as
/// `requires.plugin_api` in listing schema 1; schema 2 names the crate
/// versions instead, as a Cargo requirement (see [docs/design/marketplace.md](https://buchochelliq-labs.github.io/rs-rich-cli/design/marketplace/)).
///
/// ```
/// use rich_plugin_api::{is_supported_api_version, PluginMetadata, PLUGIN_API_VERSION};
///
/// assert_eq!(PLUGIN_API_VERSION, 2);
/// let metadata = PluginMetadata::new("solarized", "Solarized themes", "1.0.0");
/// assert_eq!(metadata.api_version, PLUGIN_API_VERSION);
/// assert!(is_supported_api_version(metadata.api_version));
/// ```
#[cfg(feature = "contract")]
pub const PLUGIN_API_VERSION: u32 = 2;

/// Whether this host accepts a plugin built against plugin API
/// `api_version`: only [`PLUGIN_API_VERSION`] itself.
///
/// This is the check `rs-rich-ext`'s `ExtensionRegistry::add_plugin` makes,
/// so a tool that chooses a plugin before adding it decides as the host will.
///
/// ```
/// use rich_plugin_api::{is_supported_api_version, PLUGIN_API_VERSION};
///
/// assert!(is_supported_api_version(PLUGIN_API_VERSION));
/// assert!(!is_supported_api_version(PLUGIN_API_VERSION + 1));
/// ```
#[cfg(feature = "contract")]
pub const fn is_supported_api_version(api_version: u32) -> bool {
    api_version == PLUGIN_API_VERSION
}

/// Makes a fresh regex [`Highlighter`] each time a host installs it, so one
/// registration can be installed onto many consoles. Shared, like
/// [`ComponentFactory`], so a host can keep it and hand it on.
#[cfg(feature = "contract")]
pub type HighlighterFactory = Arc<dyn Fn() -> Box<dyn Highlighter> + Send + Sync>;

/// Who a plugin is. Build it with [`PluginMetadata::new`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[cfg(feature = "contract")]
pub struct PluginMetadata {
    /// A stable, unique identifier: lowercase letters, digits, `-`, `_` and `.`.
    pub id: String,
    /// A human-readable name.
    pub name: String,
    /// The plugin's own version, usually `env!("CARGO_PKG_VERSION")`.
    pub version: String,
    /// The [`PLUGIN_API_VERSION`] the plugin was built against.
    pub api_version: u32,
    /// One line on what the plugin adds.
    pub description: Option<String>,
}

#[cfg(feature = "contract")]
impl PluginMetadata {
    /// Metadata for a plugin built against this crate's [`PLUGIN_API_VERSION`].
    pub fn new(id: impl Into<String>, name: impl Into<String>, version: impl Into<String>) -> Self {
        PluginMetadata {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            api_version: PLUGIN_API_VERSION,
            description: None,
        }
    }

    /// Add a one-line description.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// Turns source text into a renderable: a diagram, a data format, a report.
/// Registered under a name with [`PluginRegistrar::renderer`].
///
/// Meant to be implemented by plugins; a method added in a minor release
/// comes with a default body. `Send + Sync`, so a host can share one between
/// threads, and what it renders is `Send + Sync` too.
///
/// ```
/// use rich::{Console, Renderable, Text};
/// use rich_plugin_api::{PluginError, SourceRenderer};
///
/// /// Shows a comma-separated row's fields one per line.
/// struct Fields;
///
/// impl SourceRenderer for Fields {
///     fn render(&self, source: &str) -> Result<Box<dyn Renderable>, PluginError> {
///         if source.is_empty() {
///             return Err(PluginError::other("an empty row"));
///         }
///         Ok(Box::new(Text::new(source.replace(',', "\n"))))
///     }
/// }
///
/// let rendered = Fields.render("a,b").unwrap();
/// assert_eq!(Console::new().render_to_string(&*rendered).lines().count(), 2);
/// assert!(Fields.render("").is_err());
/// ```
#[cfg(feature = "contract")]
pub trait SourceRenderer: Send + Sync {
    /// Render `source`. Errors should say what was wrong with the input.
    fn render(&self, source: &str) -> Result<Box<dyn Renderable>, PluginError>;
}

/// Rewrites a [`Text`]: keeps some lines, styles matches, masks secrets.
/// Registered under a name with [`PluginRegistrar::transform`]; a host chains
/// named transforms into a pipeline.
///
/// The text comes from the input being rendered, so treat it as untrusted.
/// Change styles freely; text a transform adds must not carry terminal control
/// sequences.
///
/// Meant to be implemented by plugins; a method added in a minor release
/// comes with a default body. `Send + Sync`, so a host can share one between
/// threads.
///
/// ```
/// use rich::Text;
/// use rich_plugin_api::{PluginError, TextTransform};
///
/// struct Upper;
///
/// impl TextTransform for Upper {
///     fn transform(&self, text: Text) -> Result<Text, PluginError> {
///         Ok(Text::new(text.plain().to_uppercase()))
///     }
/// }
///
/// assert_eq!(Upper.transform(Text::new("hi")).unwrap().plain(), "HI");
/// ```
#[cfg(feature = "contract")]
pub trait TextTransform: Send + Sync {
    /// Transform `text`. Errors should say what was wrong with the input.
    fn transform(&self, text: Text) -> Result<Text, PluginError>;
}

#[cfg(feature = "contract")]
impl<T: TextTransform + ?Sized> TextTransform for Arc<T> {
    fn transform(&self, text: Text) -> Result<Text, PluginError> {
        (**self).transform(text)
    }
}

/// A custom action on interactive views: list items, table rows, tree
/// nodes and file entries. A host shows it in a view's action menu, and on
/// its key if it has one; when the user picks it, the view reports the
/// action's name and target, and the host may call [`run`](Self::run).
///
/// Meant to be implemented by plugins; a method added in a minor release
/// comes with a default body, as every method but `label` has. `Send +
/// Sync`, so a host can share one between threads. The target kinds
/// (`item`, `row`, `node`, `file`) are an open set of strings: a host may
/// pass a new one in a minor release, so match the ones you handle and
/// refuse the rest.
///
/// ```
/// use rich_plugin_api::{CustomAction, PluginError};
///
/// struct CopyPath;
///
/// impl CustomAction for CopyPath {
///     fn label(&self) -> String {
///         "Copy path".into()
///     }
///     fn key(&self) -> Option<String> {
///         Some("ctrl+y".into())
///     }
///     fn applies(&self, kind: &str, _value: &str) -> bool {
///         kind == "file"
///     }
///     fn run(&self, _kind: &str, value: &str) -> Result<Option<String>, PluginError> {
///         Ok(Some(format!("copied {value}")))
///     }
/// }
///
/// assert!(CopyPath.applies("file", "a.txt") && !CopyPath.applies("row", "a\tb"));
/// assert_eq!(CopyPath.run("file", "a.txt").unwrap().as_deref(), Some("copied a.txt"));
/// ```
#[cfg(feature = "contract")]
pub trait CustomAction: Send + Sync {
    /// The label a menu shows.
    fn label(&self) -> String;

    /// A key that picks it directly, as a key name (`ctrl+o`, `f5`), or
    /// `None` (the default): from the menu only.
    fn key(&self) -> Option<String> {
        None
    }

    /// Whether it applies to a target: its kind (`item`, `row`, `node` or
    /// `file`) and its value (an item's text, a row's cells joined by tabs,
    /// a node's path of labels joined by `/`, a file's path). All, by
    /// default.
    fn applies(&self, kind: &str, value: &str) -> bool {
        let _ = (kind, value);
        true
    }

    /// Do it to a target. `Ok(Some(text))` is output for the host to show;
    /// the default does nothing, leaving the host to act on the name. The
    /// value comes from what the user browsed, so treat it as untrusted.
    fn run(&self, kind: &str, value: &str) -> Result<Option<String>, PluginError> {
        let _ = (kind, value);
        Ok(None)
    }
}

/// What a plugin can add. [`Plugin::register`] receives one of these.
///
/// Names are checked by the host when `register` returns: they must be
/// non-empty and use lowercase letters, digits, `-`, `_` and `.`, and two
/// plugins may not register the same capability under the same name.
///
/// Implemented by hosts (rs-rich-ext's `ExtensionRegistry` stages a
/// plugin's registrations through one), and by a plugin's own tests, to
/// check `register` without a host. Both are supported: it stays open, and
/// every method added in a minor release comes with a no-op default, as
/// [`action`](Self::action) and [`component`](Self::component) have. It
/// needs neither `Send` nor `Sync`: a host lends it as `&mut dyn` for one
/// `register` call.
///
/// ```
/// use std::sync::Arc;
///
/// use rich::r#box::Box as BoxStyle;
/// use rich::{CodeHighlighter, FenceRenderer, Theme};
/// use rich_plugin_api::{
///     HighlighterFactory, Plugin, PluginError, PluginMetadata, PluginRegistrar, SourceRenderer,
///     TextTransform,
/// };
///
/// /// Records the themes a plugin registers, to test it without a host.
/// #[derive(Default)]
/// struct Recorder(Vec<String>);
///
/// impl PluginRegistrar for Recorder {
///     fn highlighter(&mut self, _: HighlighterFactory) {}
///     fn code_highlighter(&mut self, _: &str, _: Arc<dyn CodeHighlighter>) {}
///     fn theme(&mut self, name: &str, _: Theme) {
///         self.0.push(name.to_string());
///     }
///     fn box_style(&mut self, _: &str, _: BoxStyle) {}
///     fn renderer(&mut self, _: &str, _: Arc<dyn SourceRenderer>) {}
///     fn fence_renderer(&mut self, _: &str, _: Arc<dyn FenceRenderer>) {}
///     fn transform(&mut self, _: &str, _: Arc<dyn TextTransform>) {}
/// }
///
/// struct Dark;
///
/// impl Plugin for Dark {
///     fn metadata(&self) -> PluginMetadata {
///         PluginMetadata::new("dark", "Dark", "1.0.0")
///     }
///     fn register(&self, registrar: &mut dyn PluginRegistrar) -> Result<(), PluginError> {
///         registrar.theme("dark", Theme::new());
///         Ok(())
///     }
/// }
///
/// let mut recorder = Recorder::default();
/// Dark.register(&mut recorder).unwrap();
/// assert_eq!(recorder.0, ["dark"]);
/// ```
#[cfg(feature = "contract")]
pub trait PluginRegistrar {
    /// A regex highlighter applied to printed text.
    fn highlighter(&mut self, factory: HighlighterFactory);

    /// A syntax-highlighting engine, selectable by `name`.
    fn code_highlighter(&mut self, name: &str, highlighter: Arc<dyn CodeHighlighter>);

    /// A named theme.
    fn theme(&mut self, name: &str, theme: Theme);

    /// A named table/panel box style.
    fn box_style(&mut self, name: &str, style: BoxStyle);

    /// A named source renderer.
    fn renderer(&mut self, name: &str, renderer: Arc<dyn SourceRenderer>);

    /// A renderer for Markdown fences whose language is `language` (for
    /// example `"mermaid"`), used in place of highlighting them as code.
    fn fence_renderer(&mut self, language: &str, renderer: Arc<dyn FenceRenderer>);

    /// A named text transform.
    fn transform(&mut self, name: &str, transform: Arc<dyn TextTransform>);

    /// A named custom action for interactive views. A host without them
    /// ignores it, which is the default.
    fn action(&mut self, name: &str, action: Arc<dyn CustomAction>) {
        let _ = (name, action);
    }

    /// A named interactive component (see [`component`]): a view an app
    /// or the CLI mounts by name, beside the built-in components. `factory`
    /// makes a fresh one for every mount. A host without interactive views
    /// ignores it, which is the default.
    fn component(&mut self, name: &str, factory: ComponentFactory) {
        let _ = (name, factory);
    }
}

/// Something that extends `rich`.
///
/// Meant to be implemented by plugins (the crate docs have an example); a
/// method added in a minor release comes with a default body. `Send +
/// Sync`, so a host can keep one and call it from any thread.
#[cfg(feature = "contract")]
pub trait Plugin: Send + Sync {
    /// Who the plugin is. Called before [`register`](Self::register).
    fn metadata(&self) -> PluginMetadata;

    /// Add capabilities. If this returns an error, the host keeps nothing the
    /// plugin registered.
    fn register(&self, registrar: &mut dyn PluginRegistrar) -> Result<(), PluginError>;
}

/// One thing a plugin registered, as a host reports it.
///
/// A host may report a new kind in a minor release, so a `match` needs a
/// `_` arm. It displays as a host names it in messages:
///
/// ```
/// use rich_plugin_api::Capability;
///
/// assert_eq!(Capability::Theme("dark".into()).to_string(), "theme \"dark\"");
/// assert_eq!(Capability::Highlighter.to_string(), "highlighter");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
#[cfg(feature = "contract")]
pub enum Capability {
    /// A regex highlighter (these are not named).
    Highlighter,
    /// A code highlighter, by name.
    CodeHighlighter(String),
    /// A theme, by name.
    Theme(String),
    /// A box style, by name.
    BoxStyle(String),
    /// A renderer, by name.
    Renderer(String),
    /// A Markdown fence renderer, by language.
    FenceRenderer(String),
    /// A text transform, by name.
    Transform(String),
    /// An action, by name.
    Action(String),
    /// A component, by name.
    Component(String),
}

#[cfg(feature = "contract")]
impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Capability::Highlighter => write!(f, "highlighter"),
            Capability::CodeHighlighter(name) => write!(f, "code highlighter {name:?}"),
            Capability::Theme(name) => write!(f, "theme {name:?}"),
            Capability::BoxStyle(name) => write!(f, "box style {name:?}"),
            Capability::Renderer(name) => write!(f, "renderer {name:?}"),
            Capability::FenceRenderer(language) => write!(f, "fence renderer {language:?}"),
            Capability::Transform(name) => write!(f, "transform {name:?}"),
            Capability::Action(name) => write!(f, "action {name:?}"),
            Capability::Component(name) => write!(f, "component {name:?}"),
        }
    }
}

/// Why a plugin could not be added, or a renderer failed.
///
/// [`Failed`](Self::Failed) and [`Other`](Self::Other) can carry the error
/// underneath, which [`Error::source`](std::error::Error::source) returns.
/// It is held in an [`Arc`], so a `PluginError` stays `Clone`; it is not
/// `PartialEq`, because an underlying error need not be. Build those two
/// with [`PluginError::other`], [`PluginError::from_error`] and
/// [`PluginError::failed`], and add a source with
/// [`with_source`](Self::with_source). A runtime plugin's errors cross the
/// ABI ([`abi`]) as text, so they carry no source.
///
/// A new variant may come in a minor release, so a `match` needs a `_` arm.
///
/// ```
/// use std::error::Error;
///
/// use rich_plugin_api::PluginError;
///
/// let parse = "x".parse::<u32>().unwrap_err();
/// let error = PluginError::from_error(parse);
/// assert_eq!(error.to_string(), "invalid digit found in string");
/// assert!(error.source().unwrap().is::<std::num::ParseIntError>());
///
/// let failed = PluginError::failed("solarized", "a bad theme").with_source(error);
/// assert_eq!(
///     failed.to_string(),
///     "plugin \"solarized\" failed to register: a bad theme"
/// );
/// assert!(matches!(PluginError::other("no input"), PluginError::Other { .. }));
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
#[cfg(feature = "contract")]
pub enum PluginError {
    /// The plugin was built for another [`PLUGIN_API_VERSION`].
    IncompatibleApi {
        /// The plugin's id.
        plugin: String,
        /// The API version it was built for.
        built_for: u32,
        /// This host's API version.
        host: u32,
    },
    /// A plugin with this id is already registered.
    DuplicatePlugin {
        /// The id.
        id: String,
    },
    /// Two plugins registered the same capability under the same name.
    Conflict {
        /// The capability both registered.
        capability: Capability,
        /// The plugin that registered it first.
        existing: String,
        /// The plugin that registered it again.
        plugin: String,
    },
    /// An id or capability name is empty or uses characters other than
    /// lowercase letters, digits, `-`, `_` and `.`.
    InvalidName {
        /// The plugin's id.
        plugin: String,
        /// The name refused.
        name: String,
    },
    /// The plugin's own `register` failed. Built with
    /// [`PluginError::failed`].
    #[non_exhaustive]
    Failed {
        /// The plugin's id.
        plugin: String,
        /// What it said went wrong.
        message: String,
        /// The error it returned, if any.
        source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    },
    /// A plugin-defined error, for example from a [`SourceRenderer`]. Built
    /// with [`PluginError::other`] or [`PluginError::from_error`].
    #[non_exhaustive]
    Other {
        /// What went wrong, as shown.
        message: String,
        /// The error underneath, if any.
        source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    },
}

#[cfg(feature = "contract")]
impl PluginError {
    /// A plugin-defined error saying `message`, with no source.
    pub fn other(message: impl Into<String>) -> Self {
        PluginError::Other {
            message: message.into(),
            source: None,
        }
    }

    /// A plugin-defined error from `error`: its message is `error`'s, and
    /// `error` is its source. For `?` on a foreign error:
    /// `.map_err(PluginError::from_error)?`.
    pub fn from_error(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        PluginError::Other {
            message: error.to_string(),
            source: Some(Arc::new(error)),
        }
    }

    /// The plugin `plugin`'s own `register` failed, saying `message`. A host
    /// builds this; add the plugin's error with
    /// [`with_source`](Self::with_source).
    pub fn failed(plugin: impl Into<String>, message: impl Into<String>) -> Self {
        PluginError::Failed {
            plugin: plugin.into(),
            message: message.into(),
            source: None,
        }
    }

    /// Set the error underneath [`Failed`](Self::Failed) or
    /// [`Other`](Self::Other). The other variants are the host's own
    /// refusals, with nothing underneath, and are returned as they are.
    #[must_use]
    pub fn with_source(mut self, error: impl std::error::Error + Send + Sync + 'static) -> Self {
        if let PluginError::Failed { source, .. } | PluginError::Other { source, .. } = &mut self {
            *source = Some(Arc::new(error));
        }
        self
    }
}

#[cfg(feature = "contract")]
impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginError::IncompatibleApi {
                plugin,
                built_for,
                host,
            } => write!(
                f,
                "plugin {plugin:?} was built for plugin API {built_for}, but this host supports \
                 plugin API {host}; use a version of the plugin built for API {host}"
            ),
            PluginError::DuplicatePlugin { id } => {
                write!(f, "a plugin with id {id:?} is already registered")
            }
            PluginError::Conflict {
                capability,
                existing,
                plugin,
            } => write!(
                f,
                "plugin {plugin:?} registers {capability}, which plugin {existing:?} already provides"
            ),
            PluginError::InvalidName { plugin, name } => write!(
                f,
                "plugin {plugin:?} uses the invalid name {name:?}: use lowercase letters, digits, \
                 '-', '_' and '.', starting with a letter or digit"
            ),
            PluginError::Failed {
                plugin, message, ..
            } => {
                write!(f, "plugin {plugin:?} failed to register: {message}")
            }
            PluginError::Other { message, .. } => f.write_str(message),
        }
    }
}

#[cfg(feature = "contract")]
impl std::error::Error for PluginError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PluginError::Failed { source, .. } | PluginError::Other { source, .. } => source
                .as_deref()
                .map(|error| error as &(dyn std::error::Error + 'static)),
            _ => None,
        }
    }
}

/// Whether `name` is a valid plugin id or capability name: lowercase
/// letters, digits, `-`, `_` and `.`, starting with a letter or digit so it
/// is never read as a flag (`-x`) or a path component (`.`, `..`), and at
/// most 64 bytes.
///
/// The one naming rule for plugin ids, capability names, marketplace ids and
/// micro names. The limit and the characters are part of the API promise:
/// widening them is a minor release, narrowing them a major one.
///
/// ```
/// use rich_plugin_api::is_valid_name;
///
/// assert!(is_valid_name("my-plugin_2.x"));
/// assert!(!is_valid_name("-x") && !is_valid_name("Upper") && !is_valid_name(&"a".repeat(65)));
/// ```
pub fn is_valid_name(name: &str) -> bool {
    name.len() <= 64
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_cli_values() {
        for good in ["syntect", "lumis", "ansi_dark", "a.b-c", "7z"] {
            assert!(is_valid_name(good), "{good}");
        }
        for bad in [
            "",
            "-",
            "-x",
            "--help",
            ".",
            "..",
            "_x",
            "Upper",
            "a b",
            &"x".repeat(65),
        ] {
            assert!(!is_valid_name(bad), "{bad:?}");
        }
    }

    #[cfg(feature = "contract")]
    #[test]
    fn only_this_api_version_is_supported() {
        assert!(is_supported_api_version(PLUGIN_API_VERSION));
        assert!(is_supported_api_version(
            PluginMetadata::new("a", "A", "1").api_version
        ));
        assert!(!is_supported_api_version(PLUGIN_API_VERSION + 1));
        assert!(!is_supported_api_version(PLUGIN_API_VERSION - 1));
    }

    #[cfg(feature = "contract")]
    #[test]
    fn metadata_targets_this_api_version() {
        let meta = PluginMetadata::new("x", "X", "1.0.0").description("does x");
        assert_eq!(meta.api_version, PLUGIN_API_VERSION);
        assert_eq!(meta.description.as_deref(), Some("does x"));
    }

    #[test]
    fn names_are_restricted() {
        for good in ["syntect", "lumis", "my-plugin_2.x"] {
            assert!(is_valid_name(good), "{good}");
        }
        for bad in [
            "",
            "Upper",
            "has space",
            "semi;colon",
            "\u{1b}]0;x",
            &"a".repeat(65),
        ] {
            assert!(!is_valid_name(bad), "{bad:?}");
        }
    }

    #[cfg(feature = "contract")]
    #[test]
    fn errors_name_both_sides() {
        let conflict = PluginError::Conflict {
            capability: Capability::Theme("dark".into()),
            existing: "a".into(),
            plugin: "b".into(),
        };
        let message = conflict.to_string();
        assert!(message.contains("\"a\"") && message.contains("\"b\"") && message.contains("dark"));
        let incompatible = PluginError::IncompatibleApi {
            plugin: "old".into(),
            built_for: 0,
            host: PLUGIN_API_VERSION,
        };
        assert!(incompatible.to_string().contains("plugin API 0"));
    }

    #[cfg(feature = "contract")]
    #[test]
    fn errors_carry_their_source() {
        use std::error::Error as _;

        let parse = "x".parse::<u32>().unwrap_err();
        let error = PluginError::from_error(parse.clone());
        assert_eq!(error.to_string(), parse.to_string());
        let source = error.source().expect("a source");
        assert_eq!(
            source.downcast_ref::<std::num::ParseIntError>(),
            Some(&parse)
        );
        // Cloning shares the source.
        assert!(error.clone().source().is_some());

        let failed = PluginError::failed("p", "bad input").with_source(error);
        assert_eq!(
            failed.to_string(),
            "plugin \"p\" failed to register: bad input"
        );
        assert!(failed.source().unwrap().is::<PluginError>());

        assert!(PluginError::other("plain").source().is_none());
        let refusal = PluginError::DuplicatePlugin { id: "x".into() }.with_source(parse);
        assert!(refusal.source().is_none());
    }
}
