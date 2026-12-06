//! `Send` and `Sync` of rs-rich-micro's public types, asserted at compile
//! time (#955 item 21), as the other crates' are. Losing either on a type
//! listed here is a breaking change, so it fails this test's build rather
//! than passing unnoticed. Every public type is both: the one `Cell` and
//! `Rc` in the crate are in a private type that never leaves a call, and
//! the drawing state is behind mutexes. `MicroView<R>`, `MarkdownView<R>`
//! and `MicroRows<R>` are when `R` is.

#![allow(dead_code)]

use rich::Text;
use rich_micro::cache::{ImageCache, Prepared};
use rich_micro::create::PackageSpec;
use rich_micro::package::{Loaded, Pack, RejectedPackage};
use rich_micro::pipeline::{Magnified, Pipeline, Processed, Transparency};
use rich_micro::{
    AssetKind, CellSize, Collision, Fallback, FallbackPreference, FallbackRenderer, ImageError,
    ImageFormat, ImageInfo, ImageRef, Layer, LimitKind, LoadReport, LoadWarning, LoadWarningKind,
    ManifestProblem, MarkdownView, MarkupDiagnostic, MarkupDiagnosticKind, MicroAsset,
    MicroAssetRef, MicroError, MicroGraphics, MicroMeta, MicroMode, MicroPlacement, MicroPlugin,
    MicroRegistry, MicroRoots, MicroRows, MicroTransform, MicroView, Origin, PackageLimits,
    PackageLocation, PreparedMarkdown, PreparedMarkup, Rejected, Selection, UnsafePathReason,
    Variants,
};

fn send_sync<T: Send + Sync>() {}

#[test]
fn the_model_and_registry_are_send_and_sync() {
    send_sync::<MicroAsset>();
    send_sync::<AssetKind>();
    send_sync::<CellSize>();
    send_sync::<ImageFormat>();
    send_sync::<ImageInfo>();
    send_sync::<ImageRef>();
    send_sync::<Variants>();
    send_sync::<Fallback>();
    send_sync::<Origin>();
    send_sync::<Layer>();
    send_sync::<PackageLocation>();
    send_sync::<MicroRegistry>();
    send_sync::<MicroRoots>();
    send_sync::<LoadReport>();
    send_sync::<Rejected>();
    send_sync::<Collision>();
    send_sync::<LoadWarning>();
    send_sync::<LoadWarningKind>();
    send_sync::<PackageLimits>();
    send_sync::<Pack>();
    send_sync::<RejectedPackage>();
    send_sync::<Loaded>();
}

#[test]
fn errors_are_send_and_sync() {
    send_sync::<MicroError>();
    send_sync::<ManifestProblem>();
    send_sync::<LimitKind>();
    send_sync::<UnsafePathReason>();
    send_sync::<ImageError>();
}

#[test]
fn markup_and_rendering_are_send_and_sync() {
    send_sync::<PreparedMarkup>();
    send_sync::<PreparedMarkdown>();
    send_sync::<MarkdownView<Text>>();
    send_sync::<MarkupDiagnostic>();
    send_sync::<MarkupDiagnosticKind>();
    send_sync::<MicroTransform>();
    send_sync::<MicroAssetRef>();
    send_sync::<MicroPlugin>();
    send_sync::<MicroMeta>();
    send_sync::<MicroPlacement<'static>>();
    send_sync::<MicroView<Text>>();
    send_sync::<MicroRows<Text>>();
    send_sync::<FallbackPreference>();
    send_sync::<FallbackRenderer>();
}

#[test]
fn drawing_and_authoring_are_send_and_sync() {
    send_sync::<MicroGraphics>();
    send_sync::<MicroMode>();
    send_sync::<Selection>();
    send_sync::<ImageCache>();
    send_sync::<Prepared>();
    send_sync::<Pipeline>();
    send_sync::<Processed>();
    send_sync::<Transparency>();
    send_sync::<Magnified>();
    send_sync::<PackageSpec>();
}
