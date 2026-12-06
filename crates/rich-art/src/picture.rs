//! Pictures for terminal graphics: decoded once, known to the terminal by
//! an id, uploaded once and placed by reference. Behind the `picture`
//! feature.
//!
//! - [`Picture`]: a decoded image with an id and a version. A new frame of
//!   one picture ([`Picture::next`], [`Picture::next_rgba`]: a video, an
//!   emulator's screen) keeps its id, so Kitty replaces the image it holds
//!   rather than keeping one per frame. [`Picture::animated`] carries an
//!   animation Kitty plays on its own clock, and [`Picture::still`] stops
//!   it.
//! - [`Picture::lines`]: the picture as cells, for drawing inside rows of
//!   one's own (a document, a chat line). With [`ImageView::pixels`] other
//!   than [`Pixels::Cells`], the cells carry a [`PictureTag`] in their
//!   style's meta; whatever paints the cells (intuiTUIve's
//!   `image_graphics`) reads the tags back and draws the pixels over them
//!   with [`Picture::encode_rows`], so a picture partly in view is drawn
//!   clipped to its rows shown.
//! - [`picture_bytes`]: what a picture's escapes have cost the terminal,
//!   counted by the painter ([`count_picture_bytes`]).
//! - [`Pacer`] and [`ByteBudget`] (the `frames` feature: video frame
//!   display): a moving picture's frame rate from a byte budget, stepping
//!   down Kitty, iTerm2, Sixel, then cells when the budget is short. With
//!   [`Picture::from_rgba`] and [`Picture::next_rgba`], RGBA frames go to
//!   every protocol with no PNG in between. Decoding video files is not
//!   rs-rich-art's; frames come from whoever has them (a browser's
//!   screencast, an emulator).
//!
//! # Process-wide state
//!
//! Pictures share four tables across the whole process, every console
//! included (several browser tabs served by rs-rich-web, an app with an
//! embedded terminal): the pictures [`Picture::find`] looks up (held
//! weakly, so a dropped picture leaves), the id namespace (ids are unique
//! in the process, so they never collide across terminals), and the
//! counters [`picture_bytes`] and [`picture_encodes`] read. A picture id's
//! counters are dropped when the id is released, so the tables hold only
//! live ids. The tables are mutexes that recover from poisoning.
//!
//! [`PictureTag`]'s style-meta keys (`rich_art.picture…`) are an
//! in-process protocol between rs-rich-art and whatever paints the cells;
//! they are never persisted and are outside the format promises.

#[cfg(feature = "frames")]
use std::collections::VecDeque;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use image::{DynamicImage, RgbaImage};
use rich::Style;
use rich::segment::Segment;
use rich::style::{Meta, MetaValue};

use crate::Raster;
use crate::decode::{DecodeError, DecodeLimits};
use crate::graphics::{AnimationFrame, CellPixels, encode_png_rgba, fit_cells};
use crate::{ImageAnchor, ImageArt, ImageBackground, ImageFit, ImageMode};

/// The longest side a decoded picture is kept at. Cells hold at most a few
/// pixels each, so a photo is shrunk once, when decoded, not on each draw.
pub const KEEP: u32 = 1536;

/// How a picture reaches the terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Pixels {
    /// In cells, as the view's mode draws them: any terminal.
    #[default]
    Cells,
    /// Kitty's graphics protocol with Unicode placeholders: the cells are
    /// placeholders, shown as the uploaded picture. Both features are required.
    Kitty,
    /// Sixel, drawn over the picture's half blocks (foot, WezTerm, mlterm,
    /// xterm with `-ti vt340`, Windows Terminal).
    Sixel,
    /// iTerm2's inline images, drawn over the half blocks (iTerm2,
    /// WezTerm).
    Iterm,
}

impl Pixels {
    /// The protocol the terminal is likely to speak, from the process
    /// environment: Kitty in Kitty and Ghostty, iTerm2's in iTerm2 and
    /// WezTerm, Sixel where Sixel looks supported, else cells. These are
    /// rs-rich-ext's rules, as [`console_capabilities`](crate::console_capabilities)
    /// applies them (see the crate docs' "Environment" section):
    /// `RICH_GRAPHICS` and `RICH_SIXEL` override detection, and unknown
    /// tmux/screen transport falls back to cells. It assumes output is a
    /// terminal; a caller with rs-rich-ext's report uses
    /// [`from_capabilities`](Self::from_capabilities).
    pub fn detect() -> Pixels {
        let found = crate::detect::process_protocols(true);
        Pixels::from_capabilities(
            &rich_plugin_api::environment::TargetCapabilities::default()
                .sixel(found.sixel)
                .kitty(found.kitty)
                .iterm(found.iterm),
        )
    }

    /// The protocol to draw with on a destination with these capabilities:
    /// Kitty, then iTerm2's, then Sixel, the first that is not
    /// [`Support::Unsupported`](rich_plugin_api::environment::Support), else
    /// cells.
    ///
    /// ```
    /// use rich_art::picture::Pixels;
    /// use rich_plugin_api::environment::{Support, TargetCapabilities};
    ///
    /// let wezterm = TargetCapabilities::default()
    ///     .sixel(Support::Inferred)
    ///     .iterm(Support::Inferred);
    /// assert_eq!(Pixels::from_capabilities(&wezterm), Pixels::Iterm);
    /// assert_eq!(Pixels::from_capabilities(&TargetCapabilities::default()), Pixels::Cells);
    /// ```
    pub fn from_capabilities(
        capabilities: &rich_plugin_api::environment::TargetCapabilities,
    ) -> Pixels {
        use rich_plugin_api::environment::Support;
        let shows = |support: Support| support != Support::Unsupported;
        if shows(capabilities.kitty) {
            Pixels::Kitty
        } else if shows(capabilities.iterm) {
            Pixels::Iterm
        } else if shows(capabilities.sixel) {
            Pixels::Sixel
        } else {
            Pixels::Cells
        }
    }

    /// Its name, as a status line says it: `kitty`, `iterm2`, `sixel`,
    /// `cells`.
    pub fn name(self) -> &'static str {
        match self {
            Pixels::Cells => "cells",
            Pixels::Kitty => "kitty",
            Pixels::Sixel => "sixel",
            Pixels::Iterm => "iterm2",
        }
    }

    /// The step down from it when bytes are short: Kitty, then iTerm2,
    /// then Sixel, then cells.
    pub fn lower(self) -> Option<Pixels> {
        match self {
            Pixels::Kitty => Some(Pixels::Iterm),
            Pixels::Iterm => Some(Pixels::Sixel),
            Pixels::Sixel => Some(Pixels::Cells),
            Pixels::Cells => None,
        }
    }

    const fn code(self) -> i64 {
        match self {
            Pixels::Cells => 0,
            Pixels::Kitty => 1,
            Pixels::Sixel => 2,
            Pixels::Iterm => 3,
        }
    }

    fn from_code(code: i64) -> Option<Pixels> {
        Some(match code {
            1 => Pixels::Kitty,
            2 => Pixels::Sixel,
            3 => Pixels::Iterm,
            _ => return None,
        })
    }
}

/// Representations a terminal can display. Cells are always supported.
/// Explicit low-level callers may retain the historical ladder with [`Self::all`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelFormats(u8);

impl PixelFormats {
    /// Only ordinary cells.
    pub const fn cells() -> Self {
        Self(1)
    }
    /// Every explicit codec, preserving the historical fallback ladder.
    pub const fn all() -> Self {
        Self(15)
    }
    #[must_use]
    /// Add a supported codec.
    pub const fn with(self, pixels: Pixels) -> Self {
        Self(self.0 | (1 << pixels.code()))
    }
    /// Whether this representation is supported.
    pub const fn contains(self, pixels: Pixels) -> bool {
        self.0 & (1 << pixels.code()) != 0
    }

    #[cfg(feature = "frames")]
    fn supported(self, mut pixels: Pixels) -> Pixels {
        while !self.contains(pixels) {
            pixels = pixels.lower().unwrap_or(Pixels::Cells);
        }
        pixels
    }
}

/// Immutable permissions for one encoding; legacy codecs allow native animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PictureEncoding {
    /// Physical cell dimensions used to fit the raster.
    pub cell_pixels: CellPixels,
    /// Whether native Kitty animation commands are supported.
    pub native_kitty_animation: bool,
}

impl Default for PictureEncoding {
    /// [`PictureEncoding::new`] with [`CellPixels::DEFAULT`].
    fn default() -> Self {
        PictureEncoding::new(CellPixels::DEFAULT)
    }
}

impl PictureEncoding {
    /// Set `cell_pixels`: physical cell dimensions used to fit the raster.
    #[must_use]
    pub fn cell_pixels(mut self, cell_pixels: CellPixels) -> Self {
        self.cell_pixels = cell_pixels;
        self
    }
}

impl PictureEncoding {
    /// Legacy explicit-codec permissions at these metrics.
    pub const fn new(cell_pixels: CellPixels) -> Self {
        Self {
            cell_pixels,
            native_kitty_animation: true,
        }
    }
    #[must_use]
    /// Select native animation support independently of static Kitty images.
    pub const fn native_kitty_animation(mut self, allowed: bool) -> Self {
        self.native_kitty_animation = allowed;
        self
    }
}

/// How a picture is drawn in its cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "builder methods return a new value; it does nothing until it is used"]
#[non_exhaustive]
pub struct ImageView {
    /// The cell mode: [`ImageMode::Blocks`] (half blocks) by default.
    pub mode: ImageMode,
    /// `None` (the default): as large as fits the rectangle, keeping the
    /// aspect ratio, at its top left. [`ImageFit::Contain`] centres it
    /// instead; [`ImageFit::Cover`] fills the rectangle, cropping around
    /// [`anchor`](Self::anchor); [`ImageFit::Stretch`] fills it exactly.
    pub fit: Option<ImageFit>,
    /// What a cover fit keeps.
    pub anchor: ImageAnchor,
    /// Transparent pixels show the terminal's background (`None`, the
    /// default), or this colour.
    pub background: Option<[u8; 3]>,
    /// Cells only ([`Pixels::Cells`], the default), or real pixels through
    /// a terminal graphics protocol.
    pub pixels: Pixels,
}

impl Default for ImageView {
    fn default() -> Self {
        ImageView {
            mode: ImageMode::Blocks,
            fit: None,
            anchor: ImageAnchor::Center,
            background: None,
            pixels: Pixels::Cells,
        }
    }
}

impl ImageView {
    /// A view with the defaults: the same as [`ImageView::default`].
    pub fn new() -> ImageView {
        ImageView::default()
    }

    /// Draw in `mode`: blocks, quadrants, Braille or ASCII.
    pub fn mode(mut self, mode: ImageMode) -> ImageView {
        self.mode = mode;
        self
    }

    /// Fit the rectangle so (see [`ImageView::fit`](Self#structfield.fit)).
    pub fn fit(mut self, fit: ImageFit) -> ImageView {
        self.fit = Some(fit);
        self
    }

    /// What a cover fit keeps.
    pub fn anchor(mut self, anchor: ImageAnchor) -> ImageView {
        self.anchor = anchor;
        self
    }

    /// Paint transparent pixels (and a contained image's margins) this
    /// colour.
    pub fn background(mut self, rgb: [u8; 3]) -> ImageView {
        self.background = Some(rgb);
        self
    }

    /// Draw real pixels through `pixels`' protocol (see [`Pixels`]).
    pub fn pixels(mut self, pixels: Pixels) -> ImageView {
        self.pixels = pixels;
        self
    }
}

/// A decoded picture, with the id terminal graphics know it by.
///
/// Two pictures are equal when they are the same frame of one picture:
/// the same [`id`](Picture::id) and [`version`](Picture::version).
/// Cloning is cheap.
///
/// ```
/// use rich_art::Raster;
/// use rich_art::picture::Picture;
///
/// let red = Picture::new(Raster::filled(4, 4, [255, 0, 0, 255]));
/// let blue = red.next(Raster::filled(4, 4, [0, 0, 255, 255]));
/// assert_eq!(red.id(), blue.id());
/// assert_ne!(red, blue);
/// ```
#[derive(Clone)]
pub struct Picture {
    shown: Arc<Shown>,
    bound: Option<bool>,
}

/// One frame of a picture.
struct Shown {
    family: Arc<Family>,
    bindings: Mutex<Vec<(BindingKey, Arc<KittyResource>)>>,
    id: u32,
    version: u32,
    image: Raster,
    animation: Option<Arc<[AnimationFrame]>>,
    /// Sent to Kitty as raw pixels (`f=32`, or `f=24` when opaque), not
    /// PNG: a live frame, where a PNG encode per frame costs more than the
    /// bytes it saves.
    raw: bool,
    /// The last escape made of the whole picture, and what it was made
    /// for: [`Picture::prepare`] makes it ahead, on a thread of the app's,
    /// so the painter finds it made.
    encoded: Mutex<Option<(Encoding, String)>>,
    /// Whether no pixel of `image` is transparent, worked out once.
    opaque: std::sync::OnceLock<bool>,
    /// The last whole picture fitted to cells for a part of it to be cut
    /// from (a picture partly in view), and what it was fitted to: a
    /// picture scrolled through a view is not resampled at every step.
    fitted: Mutex<Option<(FitKey, Arc<RgbaImage>)>>,
}

/// What a picture was fitted to: cells, fit, anchor and cell size.
type FitKey = (usize, usize, Option<ImageFit>, ImageAnchor, CellPixels);

/// What an escape of a whole picture was made for: the protocol, the
/// cells, and how it was fitted to them.
type Encoding = (
    Pixels,
    usize,
    usize,
    Option<ImageFit>,
    ImageAnchor,
    PictureEncoding,
    u32,
);

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        (self.shown.id, self.shown.version, self.bound)
            == (other.shown.id, other.shown.version, other.bound)
    }
}

impl Eq for Picture {}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("id", &self.shown.id)
            .field("version", &self.shown.version)
            .field("width", &self.shown.image.width())
            .field("height", &self.shown.image.height())
            .field("animated", &self.is_animated())
            .finish()
    }
}

/// Every picture's frames, by id and version, for [`Picture::find`]
/// (weakly: a frame nothing holds goes).
static PICTURES: Mutex<BTreeMap<(u32, u32), Weak<Shown>>> = Mutex::new(BTreeMap::new());
/// The bytes of escapes drawn for each logical picture id so far.
static DRAWN: Mutex<BTreeMap<u32, u64>> = Mutex::new(BTreeMap::new());

/// The escapes made of each picture id: [`picture_encodes`].
static ENCODED: Mutex<BTreeMap<u32, u64>> = Mutex::new(BTreeMap::new());

#[derive(Default)]
struct Namespace {
    next: u32,
    live: BTreeSet<u32>,
}
impl Namespace {
    fn allocate(&mut self, first: u32, last: u32) -> Option<u32> {
        let start = self.next.clamp(first, last);
        let mut id = start;
        loop {
            if self.live.insert(id) {
                self.next = if id == last { first } else { id + 1 };
                return Some(id);
            }
            id = if id == last { first } else { id + 1 };
            if id == start {
                return None;
            }
        }
    }
}
static IDS: Mutex<Namespace> = Mutex::new(Namespace {
    next: 1,
    live: BTreeSet::new(),
});

/// A reservation in the shared Kitty/logical ID namespace. Holding this small
/// lease keeps an ID from being reused; it holds no decoded pixels. Terminal
/// owners must keep it until their delete command has been written successfully.
#[derive(Debug)]
pub struct KittyResource {
    id: u32,
}
impl KittyResource {
    /// The actual terminal resource ID (which may differ from [`Picture::id`]).
    pub fn id(&self) -> u32 {
        self.id
    }
}
impl Drop for KittyResource {
    fn drop(&mut self) {
        IDS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .live
            .remove(&self.id);
        // The id may be given out again: its counters go with it, so the
        // process-wide tables hold only live ids.
        DRAWN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
        ENCODED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}
fn reserve(first: u32, last: u32) -> Option<Arc<KittyResource>> {
    IDS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .allocate(first, last)
        .map(|id| Arc::new(KittyResource { id }))
}
struct Family {
    id: Arc<KittyResource>,
    next_version: std::sync::atomic::AtomicU32,
}
type BindingKey = (usize, usize, Option<ImageFit>, ImageAnchor, bool);

impl Picture {
    /// `image`, under a new id.
    pub fn new(image: Raster) -> Picture {
        Picture::make(Self::family(), 0, image, None, false)
    }

    /// The image in `bytes` (any format [`decode`](crate::decode) reads),
    /// shrunk to at most [`KEEP`] pixels a side, under a new id, within
    /// the default [`DecodeLimits`].
    pub fn decode(bytes: &[u8]) -> Result<Picture, DecodeError> {
        Self::decode_with(bytes, &DecodeLimits::default())
    }

    /// [`decode`](Self::decode) within `limits` (a browser sets lower ones
    /// for a page's images).
    pub fn decode_with(bytes: &[u8], limits: &DecodeLimits) -> Result<Picture, DecodeError> {
        let image = crate::decode::decode_with(bytes, limits)?;
        Ok(Picture::new(shrink(image)))
    }

    /// The image in `bytes`, keeping an animation: an animated GIF, APNG or
    /// WebP of more than one frame becomes an [`animated`](Self::animated)
    /// picture (at most [`ANIMATION_FRAMES`] frames, each shrunk to at
    /// most [`ANIMATION_SIDE`] pixels a side, frames shorter than 20 ms
    /// merged into the next); anything else is [`decode`](Self::decode)d.
    pub fn decode_animated(bytes: &[u8]) -> Result<Picture, DecodeError> {
        Self::decode_animated_with(bytes, &DecodeLimits::default())
    }

    /// [`decode_animated`](Self::decode_animated) within `limits`: an
    /// animation's frames together take at most `limits.max_bytes` (and
    /// at most 256 MiB), and its canvas at most `limits.max_pixels`.
    pub fn decode_animated_with(
        bytes: &[u8],
        limits: &DecodeLimits,
    ) -> Result<Picture, DecodeError> {
        let animated = bytes.starts_with(b"GIF8")
            || bytes.starts_with(b"\x89PNG")
            || crate::graphics::is_webp(bytes);
        if animated {
            let budget = crate::graphics::FrameBudget {
                max_bytes: usize::try_from(limits.max_bytes.min(256 << 20)).unwrap_or(256 << 20),
                max_frames: ANIMATION_FRAMES.min(limits.max_frames),
                min_delay: Duration::from_millis(20),
            };
            if let Ok(frames) = crate::graphics::decode_animation_with(bytes, budget, limits)
                && frames.len() > 1
            {
                let (w, h) = frames[0].image.dimensions();
                let scale = (f64::from(ANIMATION_SIDE) / f64::from(w.max(h).max(1))).min(1.0);
                let width = ((f64::from(w) * scale).round() as u32).max(1);
                let height = ((f64::from(h) * scale).round() as u32).max(1);
                let frames = crate::graphics::resample(&frames, width, height, budget);
                if let Some(picture) = Picture::animated(frames) {
                    return Ok(picture);
                }
            }
        }
        Picture::decode_with(bytes, limits)
    }

    /// A frame of raw RGBA pixels, `width` x `height`, under a new id:
    /// no PNG in between, here or on its way to Kitty. `None` when the
    /// pixels are not `width * height * 4` bytes.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Option<Picture> {
        let image = Raster::from_rgba(width, height, rgba)?;
        Some(Picture::make(Self::family(), 0, image, None, true))
    }

    /// An animation (a GIF's frames, from
    /// [`decode_animation`](crate::graphics::decode_animation)): it shows
    /// its first frame, and Kitty plays all of them on its own clock, with
    /// no further bytes. `None` with no frames.
    pub fn animated(frames: Vec<AnimationFrame>) -> Option<Picture> {
        let first = frames.first()?.image.clone();
        let animation = (frames.len() > 1).then(|| frames.into());
        Some(Picture::make(Self::family(), 0, first, animation, false))
    }

    fn family() -> Arc<Family> {
        Arc::new(Family {
            id: reserve(1, 0x00ff_ffff)
                .or_else(|| reserve(0x0100_0000, u32::MAX))
                .expect("picture ID namespace exhausted"),
            next_version: std::sync::atomic::AtomicU32::new(1),
        })
    }

    fn make(
        family: Arc<Family>,
        version: u32,
        image: Raster,
        animation: Option<Arc<[AnimationFrame]>>,
        raw: bool,
    ) -> Picture {
        let id = family.id.id();
        let shown = Arc::new(Shown {
            family,
            bindings: Mutex::new(Vec::new()),
            id,
            version,
            image,
            animation,
            raw,
            encoded: Mutex::new(None),
            opaque: std::sync::OnceLock::new(),
            fitted: Mutex::new(None),
        });
        let mut pictures = PICTURES.lock().unwrap_or_else(|e| e.into_inner());
        pictures.retain(|_, weak| weak.strong_count() > 0);
        pictures.insert((id, version), Arc::downgrade(&shown));
        Picture { shown, bound: None }
    }

    /// The next frame of this picture: `image` under the same id, so a
    /// terminal that holds pictures (Kitty) replaces this one with it.
    #[must_use]
    pub fn next(&self, image: Raster) -> Picture {
        Picture::make(self.shown.family.clone(), self.bumped(), image, None, false)
            .with_binding(self.bound)
    }

    /// The next frame as raw RGBA pixels (see [`from_rgba`](Self::from_rgba)).
    /// `None` when the pixels are not `width * height * 4` bytes.
    pub fn next_rgba(&self, width: u32, height: u32, rgba: Vec<u8>) -> Option<Picture> {
        let image = Raster::from_rgba(width, height, rgba)?;
        Some(
            Picture::make(self.shown.family.clone(), self.bumped(), image, None, true)
                .with_binding(self.bound),
        )
    }

    /// This picture standing still on the frame it shows, under the same
    /// id: an animation stops (Kitty is sent the still frame in its place).
    #[must_use]
    pub fn still(&self) -> Picture {
        Picture::make(
            self.shown.family.clone(),
            self.bumped(),
            self.shown.image.clone(),
            None,
            self.shown.raw,
        )
        .with_binding(self.bound)
    }

    fn bumped(&self) -> u32 {
        // Branching from an old frame still allocates a unique live lookup key.
        loop {
            let version = self
                .shown
                .family
                .next_version
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if !PICTURES
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&(self.id(), version))
                .is_some_and(|w| w.strong_count() > 0)
            {
                return version;
            }
        }
    }

    fn with_binding(mut self, bound: Option<bool>) -> Self {
        self.bound = bound;
        self
    }

    /// Opt into independent terminal resources for each live version and fitted
    /// view. The logical ID and byte counter stay unchanged. Native animation is
    /// an immutable permission for this handle. Keep this handle alive while its
    /// prebuilt lines are in use; at most 128 fitted bindings are kept per frame.
    #[must_use]
    pub fn bound(&self, native_animation: bool) -> Self {
        self.clone().with_binding(Some(native_animation))
    }

    /// Reserve the resource used by this handle's lines and encoding. Legacy
    /// handles return their logical ID. Indexed consoles can use only IDs16–255;
    /// an unavailable ID/fit capacity returns `None` before placeholders are made.
    pub fn kitty_resource(
        &self,
        view: ImageView,
        cols: usize,
        rows: usize,
        truecolor: bool,
    ) -> Option<Arc<KittyResource>> {
        if cols == 0 || rows == 0 {
            return None;
        }
        let Some(native) = self.bound else {
            crate::kitty::id_color(self.id(), truecolor)?;
            return Some(self.shown.family.id.clone());
        };
        let key = (cols, rows, view.fit, view.anchor, native);
        let mut bindings = self
            .shown
            .bindings
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((_, resource)) = bindings.iter().find(|(k, _)| *k == key) {
            crate::kitty::id_color(resource.id(), truecolor)?;
            return Some(resource.clone());
        }
        if bindings.len() >= 128 {
            return None;
        }
        let resource = if truecolor {
            reserve(1, 0x00ff_ffff)
        } else {
            reserve(16, 255)
        }?;
        bindings.push((key, resource.clone()));
        Some(resource)
    }

    /// The frame `version` of picture `id`, while something holds it.
    pub fn find(id: u32, version: u32) -> Option<Picture> {
        let pictures = PICTURES.lock().unwrap_or_else(|e| e.into_inner());
        pictures
            .get(&(id, version))
            .and_then(Weak::upgrade)
            .map(|shown| Picture { shown, bound: None })
    }

    /// The id terminal graphics know it by, the same for every frame.
    pub fn id(&self) -> u32 {
        self.shown.id
    }

    /// Which frame of the picture this is.
    pub fn version(&self) -> u32 {
        self.shown.version
    }

    /// Its pixels (an animation's first frame).
    pub fn image(&self) -> &Raster {
        &self.shown.image
    }

    /// Whether no pixel of it is transparent (a video's frame, a JPEG):
    /// worked out once a frame.
    pub fn is_opaque(&self) -> bool {
        *self.shown.opaque.get_or_init(|| {
            let image = self.shown.image.dynamic();
            if !image.color().has_alpha() {
                return true;
            }
            match image {
                DynamicImage::ImageRgba8(rgba) => rgba.pixels().all(|p| p[3] == u8::MAX),
                other => other.to_rgba16().pixels().all(|p| p[3] == u16::MAX),
            }
        })
    }

    /// Whether, fitted to the cells `tag` was read from, the picture
    /// covers every pixel of them with none transparent: drawn over them in
    /// a protocol, it hides whatever the cells hold. A contained picture
    /// of another shape leaves transparent margins; an animation is not.
    pub fn covers_cells(&self, tag: &PictureTag, cell: CellPixels) -> bool {
        if self.is_animated() || !self.is_opaque() {
            return false;
        }
        match tag.fit {
            Some(ImageFit::Cover | ImageFit::Stretch) => true,
            None | Some(ImageFit::Contain | ImageFit::Native) => {
                let cell = CellPixels::new(cell.width(), cell.height());
                let (width, height) = cell.span(tag.cols, tag.rows);
                let image = &self.shown.image;
                crate::graphics::contained_size(image.width(), image.height(), width, height)
                    == (width, height)
            }
        }
    }

    /// Whether it carries an animation for Kitty to play.
    pub fn is_animated(&self) -> bool {
        self.shown.animation.is_some()
    }

    /// The animation's frames, if it has any.
    pub fn frames(&self) -> Option<&[AnimationFrame]> {
        self.shown.animation.as_deref()
    }

    /// The picture as `width` x `height` cells drawn as `view` says (a
    /// height of 0: as tall as it is at `width`), for drawing inside rows
    /// of one's own. With [`ImageView::pixels`] other than cells, the
    /// cells carry [`PictureTag`]s (Kitty's are its placeholders), and any
    /// rows of them can be shown: the painter draws the pixels of the rows
    /// shown.
    pub fn lines(
        &self,
        console: &rich::Console,
        view: ImageView,
        width: u16,
        height: u16,
    ) -> Vec<Vec<Segment>> {
        self.lines_with_metrics(console, view, width, height, CellPixels::DEFAULT)
    }

    /// Draw cells using measured physical cell dimensions. Unknown metrics can
    /// use [`CellPixels::DEFAULT`], which preserves the original cell output.
    pub fn lines_with_metrics(
        &self,
        console: &rich::Console,
        view: ImageView,
        width: u16,
        height: u16,
        cell: CellPixels,
    ) -> Vec<Vec<Segment>> {
        if width == 0 {
            return Vec::new();
        }
        let cell = CellPixels::new(cell.width(), cell.height());
        let mode = match view.mode {
            // Pixel protocols cannot reach the terminal through cells.
            ImageMode::Auto | ImageMode::Sixel | ImageMode::Kitty | ImageMode::Iterm => {
                ImageMode::Blocks
            }
            mode => mode,
        };
        // Cell renderers assume a cell is twice as tall as it is wide.
        // Adjust the image's sampling aspect to match the physical cell,
        // bounded before resampling. The protocol raster keeps the original.
        let image = if cell.width().saturating_mul(2) == cell.height() {
            Arc::clone(self.shown.image.shared())
        } else {
            let image = self.shown.image.dynamic();
            let ratio = (f64::from(cell.width()) * 2.0) / f64::from(cell.height().max(1));
            let w = f64::from(image.width().max(1));
            let h = f64::from(image.height().max(1)) * ratio;
            let scale = (f64::from(KEEP) / w.max(h)).min(1.0);
            let size = (
                (w * scale).round().max(1.0) as u32,
                (h * scale).round().max(1.0) as u32,
            );
            let filter = crate::resample::Filter::Lanczos3;
            Arc::new(
                crate::resample::resize_crop(image, filter, size, (0, 0), size).unwrap_or_else(
                    || image.resize_exact(size.0, size.1, image::imageops::FilterType::Lanczos3),
                ),
            )
        };
        let mut art = ImageArt::from_shared(image)
            .mode(mode)
            .anchor(view.anchor)
            .background_mode(match view.background {
                Some(rgb) => ImageBackground::Color(rgb),
                None => ImageBackground::TerminalDefault,
            })
            .width(usize::from(width));
        if height > 0 {
            art = match view.fit {
                Some(fit) => art.fit(fit).height(usize::from(height)),
                None => art
                    .max_width(usize::from(width))
                    .max_height(usize::from(height)),
            };
        }
        let options = console.options().update_width(usize::from(width));
        let options = if height == 0 {
            options
        } else {
            options.update_height(usize::from(height))
        };
        let mut lines = console.render_lines(&art, &options, false);
        if height > 0 {
            lines.truncate(usize::from(height));
        }
        if view.pixels != Pixels::Cells && mode == ImageMode::Blocks {
            lines = self.tag(console, view, lines);
        }
        lines
    }

    /// The cells of the picture drawn in pixels: tagged, and for Kitty,
    /// its placeholders.
    fn tag(
        &self,
        console: &rich::Console,
        view: ImageView,
        lines: Vec<Vec<Segment>>,
    ) -> Vec<Vec<Segment>> {
        let pixels = view.pixels;
        let rows = lines.len();
        let cols = lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|s| rich::cells::cell_len(&s.text))
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0);
        if rows == 0 || cols == 0 {
            return lines;
        }
        let tag = |row: usize| PictureTag {
            id: self.id(),
            version: self.version(),
            cols,
            rows,
            row,
            pixels,
            fit: view.fit,
            anchor: view.anchor,
        };
        if pixels == Pixels::Kitty {
            let truecolor = console.color_system() == Some(rich::color::ColorSystem::Truecolor);
            let Some(resource) = self.kitty_resource(view, cols, rows, truecolor) else {
                return lines;
            };
            let Some(colour) = crate::kitty::id_color(resource.id(), truecolor) else {
                return lines;
            };
            return (0..rows)
                .map(|row| {
                    let cells = crate::kitty::placeholder_row(row, cols).unwrap_or_default();
                    // Placeholder diacritics already carry exact row/column
                    // provenance. Keep a single style/segment for the whole row.
                    let provenance = self.bound.and_then(|native| {
                        CompactTag::new(tag(row), None, view.background, native)
                    });
                    let mut style = Style::new().with_color(colour.clone()).combine(
                        &provenance
                            .map(|tag| Style::from_meta(tag.metadata()))
                            .unwrap_or_else(|| tag(row).style()),
                    );
                    if provenance.is_none()
                        && let Some(native) = self.bound
                    {
                        let mut meta = Meta::new();
                        meta.insert("rich_art.picture.bound", MetaValue::Int(i64::from(native)));
                        style = style.combine(&Style::from_meta(meta));
                    }
                    vec![Segment::new(cells, Some(style))]
                })
                .collect();
        }
        lines
            .into_iter()
            .enumerate()
            .map(|(row, line)| tag_cells(line, tag(row), view.background, self.bound))
            .collect()
    }

    /// The escape that draws the whole picture in `cols` x `rows` cells
    /// through `pixels`, with the cursor on its top-left cell, leaving the
    /// cursor there. Kitty's uploads it with a virtual placement for its
    /// placeholder cells (an animation's frames too, playing). `None` for
    /// cells, or when it will not encode.
    pub fn encode(&self, pixels: Pixels, cols: usize, rows: usize) -> Option<String> {
        self.encode_fitted(
            pixels,
            cols,
            rows,
            None,
            ImageAnchor::Center,
            PictureEncoding::new(CellPixels::DEFAULT),
        )
    }

    /// The escape that draws rows `first` to `first + shown` of the cells
    /// `tag` was read from: the picture fitted as those cells were (its
    /// view's fit and anchor), through the tag's protocol. What a painter
    /// draws over a picture's tagged cells.
    pub fn encode_tag(&self, tag: &PictureTag, first: usize, shown: usize) -> Option<String> {
        self.encode_tag_with_metrics(tag, first, shown, CellPixels::DEFAULT)
    }

    /// Encode tagged rows using the measured physical cell size. Unknown metrics
    /// can use [`CellPixels::DEFAULT`] to preserve the conventional 8×16 output.
    pub fn encode_tag_with_metrics(
        &self,
        tag: &PictureTag,
        first: usize,
        shown: usize,
        cell: CellPixels,
    ) -> Option<String> {
        self.encode_tag_rect_with_metrics(
            tag,
            0..tag.cols,
            first..first.saturating_add(shown),
            cell,
        )
    }

    /// Encode a visible rectangle in the full tagged cell canvas. Fit and anchor
    /// the entire picture first, then crop; end coordinates clamp to the canvas.
    /// Empty, reversed or oversized canvases return `None`. Kitty uploads the
    /// whole fitted view: its coordinate-bearing placeholders perform the crop.
    pub fn encode_tag_rect_with_metrics(
        &self,
        tag: &PictureTag,
        columns: std::ops::Range<usize>,
        rows: std::ops::Range<usize>,
        cell: CellPixels,
    ) -> Option<String> {
        self.encode_tag_rect_with_context(tag, columns, rows, PictureEncoding::new(cell))
    }

    /// Encode a tagged rectangle with explicit native-animation permission.
    pub fn encode_tag_rect_with_context(
        &self,
        tag: &PictureTag,
        columns: std::ops::Range<usize>,
        rows: std::ops::Range<usize>,
        context: PictureEncoding,
    ) -> Option<String> {
        let cell = CellPixels::new(context.cell_pixels.width(), context.cell_pixels.height());
        if !raster_fits(tag.cols, tag.rows, cell) {
            return None;
        }
        let right = columns.end.min(tag.cols);
        let bottom = rows.end.min(tag.rows);
        if columns.start >= right || rows.start >= bottom {
            return None;
        }
        if tag.pixels == Pixels::Kitty
            || (columns.start == 0 && rows.start == 0 && right == tag.cols && bottom == tag.rows)
        {
            return self
                .encode_fitted(tag.pixels, tag.cols, tag.rows, tag.fit, tag.anchor, context);
        }
        if tag.pixels == Pixels::Cells {
            return None;
        }
        let whole = self.fitted_whole(tag.cols, tag.rows, tag.fit, tag.anchor, cell);
        self.encode_rect(
            &whole,
            tag.pixels,
            columns.start..right,
            rows.start..bottom,
            cell,
        )
    }

    /// The whole picture in `cols` x `rows` cells as `fit` says, made once
    /// for the last such fit asked.
    fn fitted_whole(
        &self,
        cols: usize,
        rows: usize,
        fit: Option<ImageFit>,
        anchor: ImageAnchor,
        cell: CellPixels,
    ) -> Arc<RgbaImage> {
        let key = (cols, rows, fit, anchor, cell);
        let mut kept = self.shown.fitted.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((made, whole)) = &*kept
            && *made == key
        {
            return whole.clone();
        }
        let whole =
            Arc::new(self.fitted(self.shown.image.dynamic(), cols, rows, fit, anchor, cell));
        *kept = Some((key, whole.clone()));
        whole
    }

    /// `image` in `cols` x `rows` cells as `fit` says (`None`: contained).
    fn fitted(
        &self,
        image: &DynamicImage,
        cols: usize,
        rows: usize,
        fit: Option<ImageFit>,
        anchor: ImageAnchor,
        cell: CellPixels,
    ) -> RgbaImage {
        match fit {
            None | Some(ImageFit::Contain) | Some(ImageFit::Native) => {
                fit_cells(image, cols, rows, cell)
            }
            Some(fit) => {
                let (width, height) = cell.span(cols, rows);
                crate::graphics::fill(image, width, height, fit, anchor)
            }
        }
    }

    /// Make the escape that draws the whole picture in `cols` x `rows`
    /// cells as `view` says (its protocol, fit and anchor) now, and keep
    /// it, so drawing the picture later in those cells finds it made: a
    /// live frame encoded on a thread of the app's rather than by the
    /// painter, on the thread that draws. Cells keep nothing (their
    /// characters are made as they are drawn). Whether there is an escape.
    pub fn prepare(&self, view: ImageView, cols: usize, rows: usize) -> bool {
        self.prepare_with_metrics(view, cols, rows, CellPixels::DEFAULT)
    }

    /// Prepare a whole-image escape using measured physical cell dimensions.
    pub fn prepare_with_metrics(
        &self,
        view: ImageView,
        cols: usize,
        rows: usize,
        cell: CellPixels,
    ) -> bool {
        self.prepare_with_context(view, cols, rows, PictureEncoding::new(cell))
    }

    /// Prepare with the same immutable permissions as the presentation source.
    pub fn prepare_with_context(
        &self,
        view: ImageView,
        cols: usize,
        rows: usize,
        context: PictureEncoding,
    ) -> bool {
        self.encode_fitted(view.pixels, cols, rows, view.fit, view.anchor, context)
            .is_some()
    }

    /// Whether the whole-image escape for this view and measured cell size
    /// is already cached. This can be used to check worker preparation.
    pub fn is_prepared_with_metrics(
        &self,
        view: ImageView,
        cols: usize,
        rows: usize,
        cell: CellPixels,
    ) -> bool {
        self.is_prepared_with_context(view, cols, rows, PictureEncoding::new(cell))
    }

    /// Whether preparation matches both geometry and permissions.
    pub fn is_prepared_with_context(
        &self,
        view: ImageView,
        cols: usize,
        rows: usize,
        mut context: PictureEncoding,
    ) -> bool {
        context.cell_pixels =
            CellPixels::new(context.cell_pixels.width(), context.cell_pixels.height());
        if let Some(native) = self.bound {
            context.native_kitty_animation &= native;
        }
        let id = if view.pixels == Pixels::Kitty {
            let Some(resource) = self.kitty_resource(view, cols, rows, true) else {
                return false;
            };
            resource.id()
        } else {
            self.id()
        };
        let key = (view.pixels, cols, rows, view.fit, view.anchor, context, id);
        self.shown
            .encoded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|(made, _)| *made == key)
    }

    fn encode_fitted(
        &self,
        pixels: Pixels,
        cols: usize,
        rows: usize,
        fit: Option<ImageFit>,
        anchor: ImageAnchor,
        context: PictureEncoding,
    ) -> Option<String> {
        let cell = CellPixels::new(context.cell_pixels.width(), context.cell_pixels.height());
        let context = PictureEncoding {
            cell_pixels: cell,
            native_kitty_animation: self.bound.unwrap_or(true) && context.native_kitty_animation,
        };
        if !raster_fits(cols, rows, cell) {
            return None;
        }
        let resource = if pixels == Pixels::Kitty {
            self.kitty_resource(
                ImageView {
                    fit,
                    anchor,
                    pixels,
                    ..ImageView::new()
                },
                cols,
                rows,
                true,
            )
        } else {
            None
        };
        if pixels == Pixels::Kitty && resource.is_none() {
            return None;
        }
        let id = resource.as_ref().map_or(self.id(), |r| r.id());
        let key = (pixels, cols, rows, fit, anchor, context, id);
        if let Some((made, escape)) = &*self.shown.encoded.lock().unwrap_or_else(|e| e.into_inner())
            && *made == key
        {
            return Some(escape.clone());
        }
        let escape = self.encode_new(pixels, cols, rows, fit, anchor, context)?;
        *self.shown.encoded.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, escape.clone()));
        Some(escape)
    }

    fn encode_new(
        &self,
        pixels: Pixels,
        cols: usize,
        rows: usize,
        fit: Option<ImageFit>,
        anchor: ImageAnchor,
        context: PictureEncoding,
    ) -> Option<String> {
        self.encode_new_inner(pixels, cols, rows, fit, anchor, context)
    }

    fn encode_new_inner(
        &self,
        pixels: Pixels,
        cols: usize,
        rows: usize,
        fit: Option<ImageFit>,
        anchor: ImageAnchor,
        context: PictureEncoding,
    ) -> Option<String> {
        if pixels != Pixels::Cells {
            count_encode(self.id());
        }
        let cell = context.cell_pixels;
        let resource = if pixels == Pixels::Kitty {
            Some(self.kitty_resource(
                ImageView {
                    fit,
                    anchor,
                    pixels,
                    ..ImageView::new()
                },
                cols,
                rows,
                true,
            )?)
        } else {
            None
        };
        let id = resource.as_ref().map_or(self.id(), |r| r.id());
        let fitted = |image: &DynamicImage| self.fitted(image, cols, rows, fit, anchor, cell);
        match pixels {
            Pixels::Cells => None,
            Pixels::Kitty if context.native_kitty_animation && self.shown.animation.is_some() => {
                let frames: Vec<_> = self
                    .frames()?
                    .iter()
                    .map(|frame| AnimationFrame {
                        image: Raster::from_rgba8(fitted(frame.image.dynamic())),
                        delay: frame.delay,
                    })
                    .collect();
                crate::kitty::transmit_animation(id, &frames, cols, rows)
            }
            Pixels::Kitty => {
                let fitted = fitted(self.shown.image.dynamic());
                if self.shown.raw {
                    let (width, height) = fitted.dimensions();
                    // A video's frames are opaque: three bytes a pixel,
                    // zlib-compressed at its fastest (`o=z`): a camera's
                    // picture about halves, a flat one shrinks tenfold, for
                    // a few milliseconds on the thread that encodes it,
                    // against hundreds of kilobytes of base64 a frame the
                    // terminal would otherwise read.
                    if fitted.pixels().all(|p| p[3] == 255) {
                        let rgb = DynamicImage::ImageRgba8(fitted).into_rgb8();
                        return Some(crate::kitty::transmit_raw(
                            &crate::kitty::RawImage::new(
                                crate::kitty::RawFormat::Rgb,
                                rgb.as_raw(),
                                width,
                                height,
                            ),
                            &crate::kitty::Transmit::new(id, cols, rows).compress(true),
                        ));
                    }
                    return Some(crate::kitty::transmit_raw(
                        &crate::kitty::RawImage::new(
                            crate::kitty::RawFormat::Rgba,
                            fitted.as_raw(),
                            width,
                            height,
                        ),
                        &crate::kitty::Transmit::new(id, cols, rows),
                    ));
                }
                let png = encode_png_rgba(&fitted)?;
                Some(crate::kitty::transmit(id, &png, cols, rows))
            }
            Pixels::Sixel => {
                let image = Raster::from_rgba8(fitted(self.shown.image.dynamic()));
                let sixel = crate::SixelArt::new(image)
                    .cell_pixels(cell)
                    .encode_cells(cols, rows)?;
                Some(format!("\x1b7{sixel}\x1b8"))
            }
            Pixels::Iterm => {
                let png = encode_png_rgba(&fitted(self.shown.image.dynamic()))?;
                Some(format!(
                    "\x1b7{}\x1b8",
                    crate::iterm::inline_image(&png, cols, rows)
                ))
            }
        }
    }

    /// The escape that draws rows `first` to `first + shown` of the
    /// picture fitted to `cols` x `rows` cells: a picture partly in view.
    /// Kitty's placeholders draw row by row, so for Kitty this is
    /// [`encode`](Self::encode). `None` for cells, or when no rows show.
    pub fn encode_rows(
        &self,
        pixels: Pixels,
        cols: usize,
        rows: usize,
        first: usize,
        shown: usize,
    ) -> Option<String> {
        self.encode_rows_with_metrics(pixels, cols, rows, first, shown, CellPixels::DEFAULT)
    }

    /// Encode visible rows using measured physical cell dimensions.
    pub fn encode_rows_with_metrics(
        &self,
        pixels: Pixels,
        cols: usize,
        rows: usize,
        first: usize,
        shown: usize,
        cell: CellPixels,
    ) -> Option<String> {
        let cell = CellPixels::new(cell.width(), cell.height());
        if !raster_fits(cols, rows, cell) {
            return None;
        }
        let shown = shown.min(rows.saturating_sub(first));
        if shown == 0 {
            return None;
        }
        if pixels == Pixels::Kitty || (first == 0 && shown >= rows) {
            return self.encode_fitted(
                pixels,
                cols,
                rows,
                None,
                ImageAnchor::Center,
                PictureEncoding::new(cell),
            );
        }
        let whole = self.fitted_whole(cols, rows, None, ImageAnchor::Center, cell);
        self.encode_part(&whole, pixels, cols, first, shown, cell)
    }

    /// Rows `first` to `first + shown` of `whole`, the picture already
    /// fitted to all its cells, through Sixel or iTerm2.
    fn encode_part(
        &self,
        whole: &RgbaImage,
        pixels: Pixels,
        cols: usize,
        first: usize,
        shown: usize,
        cell: CellPixels,
    ) -> Option<String> {
        self.encode_rect(whole, pixels, 0..cols, first..first + shown, cell)
    }

    fn encode_rect(
        &self,
        whole: &RgbaImage,
        pixels: Pixels,
        columns: std::ops::Range<usize>,
        rows: std::ops::Range<usize>,
        cell: CellPixels,
    ) -> Option<String> {
        let cols = columns.end - columns.start;
        let shown = rows.end - rows.start;
        if pixels != Pixels::Cells {
            count_encode(self.id());
        }
        let part = image::imageops::crop_imm(
            whole,
            columns.start as u32 * cell.width(),
            rows.start as u32 * cell.height(),
            cols as u32 * cell.width(),
            shown as u32 * cell.height(),
        )
        .to_image();
        match pixels {
            Pixels::Sixel => {
                let sixel = crate::SixelArt::new(Raster::from_rgba8(part))
                    .cell_pixels(cell)
                    .encode_cells(cols, shown)?;
                Some(format!("\x1b7{sixel}\x1b8"))
            }
            Pixels::Iterm => {
                let png = encode_png_rgba(&part)?;
                Some(format!(
                    "\x1b7{}\x1b8",
                    crate::iterm::inline_image(&png, cols, shown)
                ))
            }
            Pixels::Kitty | Pixels::Cells => None,
        }
    }

    /// The escape that frees what the terminal holds for picture `id`
    /// (Kitty's image data; Sixel and iTerm2 hold nothing).
    pub fn release(id: u32) -> String {
        crate::kitty::delete(id)
    }
}

// Blocks and Kitty placeholders are single-cell graphemes. Divide before
// attaching provenance so later segment clipping keeps exact source columns.
fn tag_cells(
    line: Vec<Segment>,
    tag: PictureTag,
    background: Option<[u8; 3]>,
    bound: Option<bool>,
) -> Vec<Segment> {
    let compact = bound.and_then(|native| CompactTag::new(tag, Some(0), background, native));
    let mut row_meta = tag.metadata();
    row_meta.insert("rich_art.picture.column", MetaValue::Int(0));
    if let Some(rgb) = background {
        row_meta.insert(
            "rich_art.picture.background",
            MetaValue::List(
                rgb.into_iter()
                    .map(|v| MetaValue::Int(i64::from(v)))
                    .collect(),
            ),
        );
    }
    if let Some(native) = bound {
        row_meta.insert("rich_art.picture.bound", MetaValue::Int(i64::from(native)));
    }
    let mut out = Vec::with_capacity(tag.cols);
    let mut column = 0;
    let mut append = |mut segment: Segment, column: usize| {
        // Keep one final metadata map per cell, in the same insertion order
        // as style_at + background. Consuming the sampled style avoids cloning
        // that map through several temporary styles for every source column.
        let meta: Meta = if let Some(compact) = compact.filter(|_| column < tag.cols) {
            compact.at(column).metadata()
        } else {
            row_meta
                .iter()
                .map(|(key, value)| {
                    let value = if key == "rich_art.picture.column" {
                        MetaValue::Int(column as i64)
                    } else {
                        value.clone()
                    };
                    (key, value)
                })
                .collect()
        };
        let style = segment.style.take().unwrap_or_default();
        let meta = if style.meta_ref().is_some() {
            let mut merged = style.meta();
            merged.update(&meta);
            merged
        } else {
            meta
        };
        segment.style = Some(style.with_meta(meta));
        out.push(segment);
    };
    for segment in line {
        // BlockArt normally emits one cell per segment. Avoid allocating
        // splitter vectors on that path; retain it for merged input segments.
        let cells = rich::cells::cell_len(&segment.text);
        if cells == 1 {
            append(segment, column);
            column += 1;
        } else {
            for pieces in Segment::divide(&[segment], &(1..=cells).collect::<Vec<_>>()) {
                for segment in pieces {
                    append(segment, column);
                }
                column += 1;
            }
        }
    }
    out
}

// Reject oversized raster requests before allocating the fitted canvas.
fn raster_fits(cols: usize, rows: usize, cell: CellPixels) -> bool {
    if !(1..=4096).contains(&cols) || !(1..=4096).contains(&rows) {
        return false;
    }
    let (width, height) = cell.span(cols, rows);
    u64::from(width) * u64::from(height) <= crate::sixel_art::MAX_PIXELS
}

/// The most frames [`Picture::decode_animated`] keeps.
pub const ANIMATION_FRAMES: usize = 240;
/// The longest side of an animation's frames as
/// [`Picture::decode_animated`] keeps them.
pub const ANIMATION_SIDE: u32 = 640;

/// An animated picture's frames stepped by the clock, for a terminal that
/// cannot play the animation itself (Sixel, iTerm2, cells; Kitty plays
/// [`Picture::animated`] on its own). Each frame is a [`Picture`] under
/// the animation's id, so a painter makes each frame's escape once and
/// draws it again each loop.
///
/// ```
/// use std::time::{Duration, Instant};
/// use rich_art::Raster;
/// use rich_art::graphics::AnimationFrame;
/// use rich_art::picture::{Picture, Player};
///
/// let frames = (0..3u8)
///     .map(|k| AnimationFrame {
///         image: Raster::filled(4, 4, [k * 80, 0, 0, 255]),
///         delay: Duration::from_millis(100),
///     })
///     .collect();
/// let gif = Picture::animated(frames).unwrap();
/// let start = Instant::now();
/// let mut player = Player::new(&gif, start).unwrap();
/// assert_eq!(player.index(), 0);
/// assert!(player.advance(start + Duration::from_millis(150)));
/// assert_eq!(player.index(), 1);
/// assert_eq!(player.frame().id(), gif.id());
/// ```
#[derive(Clone, Debug)]
pub struct Player {
    frames: Vec<Picture>,
    delays: Vec<Duration>,
    at: usize,
    since: Instant,
}

impl Player {
    /// A player of `picture`'s animation from its first frame at `now`;
    /// `None` for a picture that is not animated.
    pub fn new(picture: &Picture, now: Instant) -> Option<Player> {
        let animation = picture.frames()?;
        let mut frames: Vec<Picture> = Vec::with_capacity(animation.len());
        for frame in animation {
            let image = frame.image.clone();
            let next = match frames.last() {
                Some(last) => last.next(image),
                None => picture.next(image),
            };
            frames.push(next);
        }
        Some(Player {
            delays: animation.iter().map(|f| f.delay).collect(),
            frames,
            at: 0,
            since: now,
        })
    }

    /// The frame showing.
    pub fn frame(&self) -> &Picture {
        &self.frames[self.at]
    }

    /// Which frame shows, from 0.
    pub fn index(&self) -> usize {
        self.at
    }

    /// How many frames it has.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Whether it has no frames (never: [`new`](Self::new) refuses that).
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Whether the frame showing has had its time by `now`.
    pub fn due(&self, now: Instant) -> bool {
        now.duration_since(self.since) >= self.delays[self.at]
    }

    /// How long until the frame showing has had its time.
    pub fn wait(&self, now: Instant) -> Duration {
        self.delays[self.at].saturating_sub(now.duration_since(self.since))
    }

    /// Move on to the frame the clock says shows at `now`, skipping those
    /// whose time went by (a terminal too slow for every frame skips
    /// frames rather than slowing the animation down); `true` when the
    /// frame changed.
    pub fn advance(&mut self, now: Instant) -> bool {
        let start = self.at;
        let mut skipped = 0;
        while self.due(now) && skipped < self.frames.len() {
            self.since += self.delays[self.at];
            self.at = (self.at + 1) % self.frames.len();
            skipped += 1;
        }
        // A long pause (frozen, off screen) starts again from now.
        if skipped == self.frames.len() {
            self.since = now;
        }
        self.at != start
    }
}

/// `image` shrunk to at most [`KEEP`] pixels a side.
pub fn shrink(image: Raster) -> Raster {
    if image.width() > KEEP || image.height() > KEEP {
        Raster::from_dynamic(image.dynamic().thumbnail(KEEP, KEEP))
    } else {
        image
    }
}

/// What a cell of a picture drawn in pixels says, in its style's meta:
/// the picture's frame, its size in cells, which of its rows, and the
/// protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PictureTag {
    /// The picture's id, as terminal graphics know it ([`Picture::id`]).
    pub id: u32,
    /// Which frame of the picture ([`Picture::version`]).
    pub version: u32,
    /// The picture's width in cells.
    pub cols: usize,
    /// The picture's height in cells.
    pub rows: usize,
    /// Which of its rows this cell is in.
    pub row: usize,
    /// The protocol its pixels are drawn with.
    pub pixels: Pixels,
    /// How the cells were fitted ([`ImageView::fit`]), so the pixels
    /// drawn over them are fitted the same way.
    pub fit: Option<ImageFit>,
    /// Where the fitted picture sits in its cells ([`ImageView::anchor`]).
    pub anchor: ImageAnchor,
}

const FITS: [ImageFit; 4] = [
    ImageFit::Contain,
    ImageFit::Cover,
    ImageFit::Stretch,
    ImageFit::Native,
];
const ANCHORS: [ImageAnchor; 9] = [
    ImageAnchor::Center,
    ImageAnchor::Top,
    ImageAnchor::Bottom,
    ImageAnchor::Left,
    ImageAnchor::Right,
    ImageAnchor::TopLeft,
    ImageAnchor::TopRight,
    ImageAnchor::BottomLeft,
    ImageAnchor::BottomRight,
];

// Opt-in bound handles carry exact provenance in three bit-pattern words.
// No origin inference is involved: Screen/Frame clipping copies each source column.
// Legacy public styles and out-of-domain geometry keep the original representation.
#[derive(Clone, Copy)]
struct CompactTag {
    identity: u64,
    geometry: u64,
    flags: u64,
}

impl CompactTag {
    const KEY: &'static str = "rich_art.picture.compact";
    const VERSION: u64 = 1 << 38;
    const COLUMN: u64 = 1 << 10;
    const BACKGROUND: u64 = 1 << 11;

    fn new(
        tag: PictureTag,
        column: Option<usize>,
        background: Option<[u8; 3]>,
        native: bool,
    ) -> Option<Self> {
        let cols = u16::try_from(tag.cols).ok()?;
        let rows = u16::try_from(tag.rows).ok()?;
        let row = u16::try_from(tag.row).ok()?;
        if cols == 0 || rows == 0 || row >= rows || column.is_some_and(|column| column >= tag.cols)
        {
            return None;
        }
        if tag.pixels == Pixels::Cells {
            return None;
        }
        let fit = tag.fit.map_or(Some(0), |fit| {
            FITS.iter()
                .position(|candidate| *candidate == fit)
                .map(|at| at + 1)
        })?;
        let anchor = ANCHORS.iter().position(|anchor| *anchor == tag.anchor)?;
        let mut flags = Self::VERSION
            | tag.pixels.code() as u64
            | (fit as u64) << 3
            | (anchor as u64) << 6
            | ((if native { 2 } else { 1 }) << 12);
        if column.is_some() {
            flags |= Self::COLUMN;
        }
        if let Some([r, g, b]) = background {
            flags |=
                Self::BACKGROUND | ((u64::from(r) << 16 | u64::from(g) << 8 | u64::from(b)) << 14);
        }
        Some(Self {
            identity: u64::from(tag.id) << 32 | u64::from(tag.version),
            geometry: u64::from(cols) << 48
                | u64::from(rows) << 32
                | u64::from(row) << 16
                | column.unwrap_or(0) as u64,
            flags,
        })
    }

    fn at(self, column: usize) -> Self {
        Self {
            geometry: (self.geometry & !0xffff) | column as u64,
            ..self
        }
    }

    fn metadata(self) -> Meta {
        let mut meta = Meta::new();
        meta.insert(
            Self::KEY,
            MetaValue::Tuple(
                [self.identity, self.geometry, self.flags]
                    .into_iter()
                    .map(|word| MetaValue::Int(i64::from_ne_bytes(word.to_ne_bytes())))
                    .collect(),
            ),
        );
        meta
    }

    fn of(style: &Style) -> Option<Self> {
        let MetaValue::Tuple(words) = style.meta_ref()?.get(Self::KEY)? else {
            return None;
        };
        if words.len() != 3 {
            return None;
        }
        let word = |at| match words.get(at)? {
            MetaValue::Int(value) => Some(u64::from_ne_bytes(value.to_ne_bytes())),
            _ => None,
        };
        let compact = Self {
            identity: word(0)?,
            geometry: word(1)?,
            flags: word(2)?,
        };
        let flags = compact.flags;
        // Exact version, reserved bits, supported protocol/enums and canonical absence.
        if flags >> 38 != 1
            || Pixels::from_code((flags & 7) as i64).is_none()
            || (flags >> 3 & 7) > FITS.len() as u64
            || (flags >> 6 & 15) >= ANCHORS.len() as u64
            || !matches!(flags >> 12 & 3, 1 | 2)
            || flags & Self::BACKGROUND == 0 && flags >> 14 & 0xffffff != 0
        {
            return None;
        }
        let tag = compact.tag();
        let column = compact.geometry & 0xffff;
        if tag.cols == 0
            || tag.rows == 0
            || tag.row >= tag.rows
            || flags & Self::COLUMN != 0 && column >= tag.cols as u64
            || flags & Self::COLUMN == 0 && column != 0
        {
            return None;
        }
        Some(compact)
    }

    fn tag(self) -> PictureTag {
        PictureTag {
            id: (self.identity >> 32) as u32,
            version: self.identity as u32,
            cols: (self.geometry >> 48) as usize,
            rows: (self.geometry >> 32 & 0xffff) as usize,
            row: (self.geometry >> 16 & 0xffff) as usize,
            pixels: Pixels::from_code((self.flags & 7) as i64).expect("checked compact protocol"),
            fit: (self.flags >> 3 & 7)
                .checked_sub(1)
                .and_then(|at| FITS.get(at as usize).copied()),
            anchor: ANCHORS[(self.flags >> 6 & 15) as usize],
        }
    }

    fn background(self) -> Option<[u8; 3]> {
        (self.flags & Self::BACKGROUND != 0).then(|| {
            let rgb = self.flags >> 14;
            [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
        })
    }
}

impl PictureTag {
    /// The tag of row `row` of frame `version` of picture `id`, drawn in
    /// `cols × rows` cells with `pixels`, unfitted and centred (see
    /// [`fit`](Self::fit) and [`anchor`](Self::anchor)).
    pub fn new(
        id: u32,
        version: u32,
        cols: usize,
        rows: usize,
        row: usize,
        pixels: Pixels,
    ) -> PictureTag {
        PictureTag {
            id,
            version,
            cols,
            rows,
            row,
            pixels,
            fit: None,
            anchor: ImageAnchor::default(),
        }
    }

    /// Set `fit`: how the cells were fitted.
    #[must_use]
    pub fn fit(mut self, fit: Option<ImageFit>) -> Self {
        self.fit = fit;
        self
    }

    /// Set `anchor`: where the fitted picture sits in its cells.
    #[must_use]
    pub fn anchor(mut self, anchor: ImageAnchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// The meta key: `[id, cols, rows, row, protocol, version, fit,
    /// anchor]`.
    pub const META_KEY: &'static str = "rich_art.picture";

    /// The tag a cell's style carries, if any.
    pub fn of(style: &Style) -> Option<PictureTag> {
        // A valid compact carrier is authoritative; malformed private metadata
        // cannot mask a valid public legacy tag.
        if let Some(compact) = CompactTag::of(style) {
            return Some(compact.tag());
        }
        let MetaValue::List(items) = style.meta_ref()?.get(Self::META_KEY)? else {
            return None;
        };
        let int = |i: usize| match items.get(i) {
            Some(MetaValue::Int(v)) => Some(*v),
            _ => None,
        };
        Some(PictureTag {
            id: u32::try_from(int(0)?).ok()?,
            cols: usize::try_from(int(1)?).ok()?,
            rows: usize::try_from(int(2)?).ok()?,
            row: usize::try_from(int(3)?).ok()?,
            pixels: Pixels::from_code(int(4)?)?,
            version: int(5).and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
            fit: int(6)
                .and_then(|v| usize::try_from(v).ok())
                .and_then(|v| v.checked_sub(1))
                .and_then(|v| FITS.get(v).copied()),
            anchor: int(7)
                .and_then(|v| usize::try_from(v).ok())
                .and_then(|v| ANCHORS.get(v).copied())
                .unwrap_or_default(),
        })
    }

    /// Bound-handle permission carried by these cells. `None` is the legacy
    /// logical-ID path; the public tag literal is unchanged.
    pub fn binding_of(style: &Style) -> Option<bool> {
        if let Some(compact) = CompactTag::of(style) {
            return Some(compact.flags >> 12 & 3 == 2);
        }
        match style.meta_ref()?.get("rich_art.picture.bound")? {
            MetaValue::Int(0) => Some(false),
            MetaValue::Int(1) => Some(true),
            _ => None,
        }
    }

    /// The style that carries this tag.
    pub fn style(&self) -> Style {
        Style::from_meta(self.metadata())
    }

    fn metadata(&self) -> Meta {
        let mut meta = Meta::new();
        meta.insert(
            Self::META_KEY,
            MetaValue::List(vec![
                MetaValue::Int(i64::from(self.id)),
                MetaValue::Int(self.cols as i64),
                MetaValue::Int(self.rows as i64),
                MetaValue::Int(self.row as i64),
                MetaValue::Int(self.pixels.code()),
                MetaValue::Int(i64::from(self.version)),
                MetaValue::Int(
                    self.fit
                        .and_then(|f| FITS.iter().position(|x| *x == f))
                        .map_or(0, |at| at as i64 + 1),
                ),
                MetaValue::Int(ANCHORS.iter().position(|a| *a == self.anchor).unwrap_or(0) as i64),
            ]),
        );
        meta
    }

    /// A tag with the exact source column attached. This additive metadata
    /// survives clipping; old `style()` tags remain valid for whole-width runs.
    pub fn style_at(&self, column: usize) -> Style {
        let mut meta = self.metadata();
        if column < self.cols
            && let Ok(column) = i64::try_from(column)
        {
            meta.insert("rich_art.picture.column", MetaValue::Int(column));
        }
        Style::from_meta(meta)
    }

    /// Exact source column, when present and valid for the style's picture tag.
    pub fn column_of(style: &Style) -> Option<usize> {
        if let Some(compact) = CompactTag::of(style) {
            return (compact.flags & CompactTag::COLUMN != 0)
                .then_some((compact.geometry & 0xffff) as usize);
        }
        let tag = Self::of(style)?;
        let MetaValue::Int(column) = style.meta_ref()?.get("rich_art.picture.column")? else {
            return None;
        };
        let column = usize::try_from(*column).ok()?;
        (column < tag.cols).then_some(column)
    }

    /// The explicitly requested image background, if any. Absence means the
    /// terminal default, as in [`ImageView::background`]. This provenance is
    /// separate from the half-block fallback's sampled foreground/background.
    pub fn background_of(style: &Style) -> Option<[u8; 3]> {
        if let Some(compact) = CompactTag::of(style) {
            return compact.background();
        }
        let MetaValue::List(rgb) = style.meta_ref()?.get("rich_art.picture.background")? else {
            return None;
        };
        let channel = |i| match rgb.get(i)? {
            MetaValue::Int(v) => u8::try_from(*v).ok(),
            _ => None,
        };
        Some([channel(0)?, channel(1)?, channel(2)?])
    }

    /// The frame it tags, while something holds it.
    pub fn picture(&self) -> Option<Picture> {
        Picture::find(self.id, self.version)
    }
}

/// The bytes the terminal has been sent to draw picture `id` (every frame
/// of it) so far, as the painter counted them ([`count_picture_bytes`]):
/// what a moving picture costs. A picture drawn in cells costs its cells,
/// which the painter sends as text, and counts nothing here.
pub fn picture_bytes(id: u32) -> u64 {
    DRAWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .copied()
        .unwrap_or(0)
}

/// How many escapes have been made of picture `id` (every frame of it,
/// whole or a part in view, in any protocol) so far: what drawing it cost
/// in encoding, as [`picture_bytes`] counts what it cost in bytes. An
/// escape made once and drawn again counts once.
pub fn picture_encodes(id: u32) -> u64 {
    ENCODED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .copied()
        .unwrap_or(0)
}

fn count_encode(id: u32) {
    *ENCODED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id)
        .or_default() += 1;
}

/// Count `bytes` more sent to the terminal for picture `id`: called by
/// whatever writes a picture's escape.
pub fn count_picture_bytes(id: u32, bytes: u64) {
    *DRAWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id)
        .or_default() += bytes;
}

/// A byte budget for moving pictures: how many bytes a second the terminal
/// takes for them, and the frame rates allowed.
#[cfg(feature = "frames")]
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ByteBudget {
    /// Bytes a second, shared by every moving picture.
    pub bytes_per_second: u64,
    /// The most frames a second a picture shows: a ceiling, not a target.
    pub max_fps: f64,
    /// Below this rate a picture steps down to a cheaper protocol.
    pub min_fps: f64,
}

#[cfg(feature = "frames")]
impl Default for ByteBudget {
    /// A local terminal's: [`ByteBudget::new`] with 4 MB a second.
    fn default() -> Self {
        ByteBudget::new(4 * 1024 * 1024)
    }
}

#[cfg(feature = "frames")]
impl ByteBudget {
    /// Set `bytes_per_second`: bytes a second, shared by every moving picture.
    #[must_use]
    pub fn bytes_per_second(mut self, bytes_per_second: u64) -> Self {
        self.bytes_per_second = bytes_per_second;
        self
    }

    /// Set `max_fps`: the most frames a second a picture shows: a ceiling, not a target.
    #[must_use]
    pub fn max_fps(mut self, max_fps: f64) -> Self {
        self.max_fps = max_fps;
        self
    }

    /// Set `min_fps`: below this rate a picture steps down to a cheaper protocol.
    #[must_use]
    pub fn min_fps(mut self, min_fps: f64) -> Self {
        self.min_fps = min_fps;
        self
    }
}

#[cfg(feature = "frames")]
impl ByteBudget {
    /// A budget of `bytes_per_second`, at most 8 frames a second, stepping
    /// down below 2.
    pub fn new(bytes_per_second: u64) -> ByteBudget {
        ByteBudget {
            bytes_per_second,
            max_fps: 8.0,
            min_fps: 2.0,
        }
    }

    /// The budget's guess when nothing was measured: 4 MB a second on this
    /// machine, 256 kB a second over SSH (`SSH_CONNECTION` or `SSH_TTY`
    /// set).
    pub fn guess() -> ByteBudget {
        if over_ssh() {
            ByteBudget::new(256 * 1024)
        } else {
            ByteBudget::new(4 * 1024 * 1024)
        }
    }
}

/// Whether the terminal is at the far end of an SSH link.
#[cfg(feature = "frames")]
pub(crate) fn over_ssh() -> bool {
    std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some()
}

/// How long a pacer's window of frames sent is.
#[cfg(feature = "frames")]
const WINDOW: Duration = Duration::from_secs(2);

/// One moving picture's frame rate and protocol, kept within its share of
/// a [`ByteBudget`]: it learns what a frame costs from what was sent, gives
/// the rate that share allows (at most the ceiling), and steps down a
/// protocol when that rate is under the budget's floor.
///
/// ```
/// use rich_art::picture::{ByteBudget, Pacer, Pixels};
///
/// // 60 kB a second for a 40 x 12 cell picture in Sixel: too few frames,
/// // so it steps down to cells.
/// let budget = ByteBudget::new(60_000);
/// let mut pacer = Pacer::new(Pixels::Sixel, 40, 12);
/// while pacer.settle(&budget, 1.0) {}
/// assert_eq!(pacer.pixels(), Pixels::Cells);
/// assert!(pacer.fps(&budget, 1.0) >= budget.min_fps);
/// ```
#[cfg(feature = "frames")]
#[derive(Clone, Debug)]
pub struct Pacer {
    pixels: Pixels,
    formats: PixelFormats,
    cols: usize,
    rows: usize,
    cell: CellPixels,
    /// Frames sent in the last [`WINDOW`]: when, and their bytes.
    sent: VecDeque<(Instant, u64, Option<u64>)>,
    /// Reservations are separate from bytes that have actually been sent.
    pending: VecDeque<(u64, u64)>,
    /// Current protocol/geometry generation for eligible measurements.
    generation: u64,
    /// What a frame costs at this protocol, measured; else estimated.
    measured: Option<f64>,
    /// The time the last frame was due at, on the even spacing frames
    /// keep to, and that spacing: a frame that comes a little early or
    /// late (a thread's hop on its way) keeps to its slot.
    slot: Option<Instant>,
    last_scheduled: Option<Instant>,
    spacing: Duration,
}

#[cfg(feature = "frames")]
impl Pacer {
    /// A picture of `cols` x `rows` cells starting at `pixels`.
    pub fn new(pixels: Pixels, cols: usize, rows: usize) -> Pacer {
        Self::with_formats(pixels, cols, rows, PixelFormats::all())
    }

    /// Pace only supported representations, skipping unavailable intermediate codecs.
    pub fn with_formats(pixels: Pixels, cols: usize, rows: usize, formats: PixelFormats) -> Pacer {
        Pacer {
            pixels: formats.supported(pixels),
            formats,
            cols: cols.max(1),
            rows: rows.max(1),
            cell: CellPixels::DEFAULT,
            sent: VecDeque::new(),
            pending: VecDeque::new(),
            generation: 0,
            measured: None,
            slot: None,
            last_scheduled: None,
            spacing: Duration::ZERO,
        }
    }

    /// Its protocol now.
    pub fn pixels(&self) -> Pixels {
        self.pixels
    }

    /// A new size in cells: what a frame costs is estimated again. Cancel
    /// reservations for frames that will no longer be shown.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        if (cols.max(1), rows.max(1)) != (self.cols, self.rows) {
            self.cols = cols.max(1);
            self.rows = rows.max(1);
            self.measured = None;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Use measured physical cell dimensions for estimates. A change clears
    /// the previous per-frame measurement but retains the rolling byte window
    /// and reservations. Cancel reservations for superseded frames explicitly.
    ///
    /// ```
    /// use rich_art::graphics::CellPixels;
    /// use rich_art::picture::{Pacer, Pixels};
    /// let mut pacer = Pacer::new(Pixels::Kitty, 4, 3);
    /// pacer.set_cell_pixels(CellPixels::new(12, 24));
    /// assert_eq!(pacer.bytes_per_frame(), 4608.0);
    /// ```
    pub fn set_cell_pixels(&mut self, cell: CellPixels) -> bool {
        let cell = CellPixels::new(cell.width(), cell.height());
        if self.cell == cell {
            return false;
        }
        self.cell = cell;
        self.measured = None;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// What one frame of `cols` x `rows` cells is likely to cost through
    /// `pixels`, before anything is measured: a PNG photo at about a third
    /// of its raw size, base64 for Kitty and iTerm2, about half a byte a
    /// pixel for Sixel, and 40 bytes a cell for half blocks in true colour.
    pub fn estimate(pixels: Pixels, cols: usize, rows: usize) -> u64 {
        Self::estimate_with_metrics(pixels, cols, rows, CellPixels::DEFAULT)
    }

    /// Estimate using measured physical cell dimensions. Estimates are
    /// provisional: actual encoded bytes replace them after transmission.
    pub fn estimate_with_metrics(
        pixels: Pixels,
        cols: usize,
        rows: usize,
        cell: CellPixels,
    ) -> u64 {
        let (w, h) = CellPixels::new(cell.width(), cell.height()).span(cols, rows);
        let area = u64::from(w) * u64::from(h);
        match pixels {
            Pixels::Kitty | Pixels::Iterm => area * 4 / 3,
            Pixels::Sixel => area / 2,
            Pixels::Cells => (cols * rows) as u64 * 40,
        }
    }

    /// What a frame costs now: measured, else [`estimate`](Self::estimate)d.
    pub fn bytes_per_frame(&self) -> f64 {
        self.measured
            .unwrap_or_else(|| {
                Pacer::estimate_with_metrics(self.pixels, self.cols, self.rows, self.cell) as f64
            })
            .max(1.0)
    }

    /// The frames a second its `share` (0 to 1) of `budget` allows, at most
    /// the ceiling.
    pub fn fps(&self, budget: &ByteBudget, share: f64) -> f64 {
        let allowed = budget.bytes_per_second as f64 * share.clamp(0.0, 1.0);
        (allowed / self.bytes_per_frame()).min(budget.max_fps)
    }

    /// Whether a frame may be sent at `now`: its slot at that rate has
    /// come, and the bytes sent in the last two seconds leave room for one
    /// more.
    ///
    /// Frames keep to even slots a frame's time apart, not to a frame's
    /// time after the last one sent: one that comes up to a quarter of a
    /// frame early is on time for its slot, so frames that come at the
    /// rate with a little jitter are all sent, instead of each early one
    /// waiting a whole frame more. Two are never less than half a frame
    /// apart, and the rate stays at most the ceiling.
    pub fn due(&mut self, now: Instant, budget: &ByteBudget, share: f64) -> bool {
        self.due_with_replacement(now, budget, share, false)
    }

    /// Check whether a frame may replace the oldest pending frame. The
    /// check retains that reservation; cancel it only when committing the
    /// replacement. With no pending frame this is identical to [`due`](Self::due).
    pub fn due_replacing_pending(&mut self, now: Instant, budget: &ByteBudget, share: f64) -> bool {
        self.due_with_replacement(now, budget, share, true)
    }

    fn due_with_replacement(
        &mut self,
        now: Instant,
        budget: &ByteBudget,
        share: f64,
        replace: bool,
    ) -> bool {
        self.forget(now);
        let per_second = budget.bytes_per_second as f64 * share.clamp(0.0, 1.0);
        if per_second <= 0.0 {
            return false;
        }
        // Spaced for the frame planned for, so frames that grow do not
        // come in a burst that fills the window and then a gap.
        let next = self.next_frame();
        let fps = (per_second / next).min(budget.max_fps);
        let spacing = Duration::from_secs_f64(1.0 / fps.max(f64::MIN_POSITIVE)).min(WINDOW);
        self.spacing = spacing;
        if let Some(last) = self.last_scheduled {
            let slot = self.slot.unwrap_or(last) + spacing;
            if now + spacing / 4 < slot || now.duration_since(last) < spacing / 2 {
                return false;
            }
        }
        let used = self.recent_bytes().saturating_add(
            self.pending
                .iter()
                .skip(usize::from(replace))
                .map(|(bytes, _)| *bytes)
                .fold(0u64, u64::saturating_add),
        );
        used as f64 + next <= per_second * WINDOW.as_secs_f64()
    }

    /// What the next frame may cost, for keeping the window under its
    /// cap: the largest frame of the last two seconds at this protocol or
    /// the average, whichever is more, so one large frame among small ones
    /// cannot push the window over.
    fn next_frame(&self) -> f64 {
        let largest = self
            .sent
            .iter()
            .filter(|(_, _, generation)| *generation == Some(self.generation))
            .map(|(_, b, _)| *b)
            .max()
            .unwrap_or(0) as f64;
        largest.max(self.bytes_per_frame())
    }

    /// Reserve the estimated bytes for a scheduled frame until it is observed
    /// or cancelled. Call [`observe_bytes`](Self::observe_bytes) with
    /// `measure = true` when the painter reports the oldest current-generation
    /// frame, or [`cancel_pending`](Self::cancel_pending) when it is superseded.
    ///
    /// ```
    /// use std::time::Instant;
    /// use rich_art::picture::{Pacer, Pixels};
    /// let mut pacer = Pacer::new(Pixels::Sixel, 4, 3);
    /// let now = Instant::now();
    /// pacer.schedule(now);
    /// // Cancel a superseded frame before recording an unrelated old one.
    /// pacer.cancel_pending();
    /// // A late frame from earlier metrics belongs in the byte window,
    /// // but should not become the estimate for the current metrics.
    /// pacer.observe_bytes(now, 1000, false);
    /// assert_eq!(pacer.recent_bytes(), 1000);
    /// ```
    pub fn schedule(&mut self, now: Instant) {
        self.forget(now);
        self.mark_slot(now);
        self.pending
            .push_back((self.next_frame().ceil() as u64, self.generation));
    }

    /// Release the oldest unobserved reservation when its frame is superseded.
    /// Returns whether a reservation was removed. A late write is still
    /// recorded separately through [`observe_bytes`](Self::observe_bytes).
    pub fn cancel_pending(&mut self) -> bool {
        self.pending.pop_front().is_some()
    }

    /// Add actually transmitted bytes to the rolling window. Set `measure`
    /// only for an observation of the oldest scheduled frame at the current
    /// protocol and cell metrics; this reconciles its reservation. With
    /// `measure = false`, reservations are untouched and bytes count only
    /// toward the window, not the next-frame estimate.
    pub fn observe_bytes(&mut self, now: Instant, bytes: u64, measure: bool) {
        if measure {
            if let Some(index) = self
                .pending
                .iter()
                .position(|(_, generation)| *generation == self.generation)
            {
                self.pending.remove(index);
            }
            self.measured = Some(match self.measured {
                Some(before) => before * 0.7 + bytes as f64 * 0.3,
                None => bytes as f64,
            });
        }
        self.sent
            .push_back((now, bytes, measure.then_some(self.generation)));
        self.forget(now);
    }

    fn mark_slot(&mut self, now: Instant) {
        let next = self.slot.map(|slot| slot + self.spacing);
        self.slot = Some(match next {
            Some(slot) if now + self.spacing / 4 >= slot && now < slot + self.spacing => slot,
            _ => now,
        });
        self.last_scheduled = Some(now);
    }

    /// A frame was sent at `now`, costing `bytes` (counted by the painter,
    /// [`picture_bytes`], or `None` to take the estimate).
    pub fn sent(&mut self, now: Instant, bytes: Option<u64>) {
        let bytes = bytes.unwrap_or_else(|| self.bytes_per_frame() as u64);
        self.mark_slot(now);
        self.measured = Some(match self.measured {
            Some(before) => before * 0.7 + bytes as f64 * 0.3,
            None => bytes as f64,
        });
        self.sent.push_back((now, bytes, Some(self.generation)));
        self.forget(now);
    }

    fn forget(&mut self, now: Instant) {
        while self
            .sent
            .front()
            .is_some_and(|(at, _, _)| now.duration_since(*at) > WINDOW)
        {
            self.sent.pop_front();
        }
    }

    /// Step down a protocol if the rate allowed is under the floor; `true`
    /// when it stepped.
    pub fn settle(&mut self, budget: &ByteBudget, share: f64) -> bool {
        if self.fps(budget, share) >= budget.min_fps {
            return false;
        }
        match self
            .pixels
            .lower()
            .map(|lower| self.formats.supported(lower))
        {
            Some(lower) => {
                self.pixels = lower;
                self.measured = None;
                self.generation = self.generation.wrapping_add(1);
                true
            }
            None => false,
        }
    }

    /// The bytes sent in the last two seconds, excluding pending reservations.
    pub fn recent_bytes(&self) -> u64 {
        self.sent
            .iter()
            .map(|(_, b, _)| *b)
            .fold(0u64, u64::saturating_add)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn solid(r: u8) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, Rgb([r, 0, 0])))
    }

    #[test]
    fn animated_decodes_keep_the_callers_limits() {
        let none = DecodeLimits::default().max_pixels(0);
        let png = crate::graphics::encode_png(&Raster::filled(1, 1, [9, 9, 9, 255])).unwrap();
        assert!(matches!(
            Picture::decode_animated_with(&png, &none),
            Err(DecodeError::TooLarge)
        ));
        assert!(Picture::decode_animated_with(&png, &DecodeLimits::default()).is_ok());

        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&RgbImage::from_pixel(4, 4, Rgb([200, 10, 10])))
            .unwrap();
        for decode in [Picture::decode_with, Picture::decode_animated_with] {
            assert!(matches!(
                decode(&jpeg, &DecodeLimits::default().max_pixels(15)),
                Err(DecodeError::TooLarge)
            ));
            assert!(decode(&jpeg, &DecodeLimits::default().max_pixels(16)).is_ok());
        }

        // Sized from the header, on both paths: no pixels follow it.
        let huge = crate::decode::header_only_png(100_000, 100_000);
        assert!(matches!(
            Picture::decode_animated(&huge),
            Err(DecodeError::TooLarge)
        ));
        let png = crate::decode::header_only_png(2000, 2000);
        let cap = DecodeLimits::default().max_pixels(2000 * 2000 - 1);
        assert!(matches!(
            Picture::decode_animated_with(&png, &cap),
            Err(DecodeError::TooLarge)
        ));
    }

    #[test]
    fn a_released_id_drops_its_counters() {
        let picture = Picture::new(Raster::filled(2, 2, [1, 2, 3, 255]));
        let id = picture.id();
        count_picture_bytes(id, 10);
        count_encode(id);
        assert_eq!((picture_bytes(id), picture_encodes(id)), (10, 1));
        drop(picture);
        assert_eq!((picture_bytes(id), picture_encodes(id)), (0, 0));
    }

    #[test]
    fn detect_obeys_multiplexer_and_explicit_graphics_override() {
        if let Ok(expected) = std::env::var("TEST_PICTURE_DETECT") {
            assert_eq!(Pixels::detect().name(), expected);
            return;
        }
        let binary = std::env::current_exe().unwrap();
        for (forced, expected) in [
            (None, "cells"),
            (Some("kitty"), "kitty"),
            (Some("none"), "cells"),
        ] {
            let mut command = std::process::Command::new(&binary);
            command
                .args([
                    "--exact",
                    "picture::tests::detect_obeys_multiplexer_and_explicit_graphics_override",
                ])
                .env("TEST_PICTURE_DETECT", expected)
                .env("TERM_PROGRAM", "ghostty")
                .env("TERM", "xterm-ghostty")
                .env("TMUX", "/tmp/tmux")
                .env_remove("KITTY_WINDOW_ID")
                .env_remove("RICH_SIXEL");
            match forced {
                Some(value) => {
                    command.env("RICH_GRAPHICS", value);
                }
                None => {
                    command.env_remove("RICH_GRAPHICS");
                }
            }
            assert!(command.status().unwrap().success(), "forced={forced:?}");
        }
    }

    #[cfg(feature = "frames")]
    #[test]
    fn restricted_fallback_skips_unavailable_formats() {
        let mut pacer = Pacer::with_formats(
            Pixels::Kitty,
            40,
            10,
            PixelFormats::cells().with(Pixels::Kitty),
        );
        let budget = ByteBudget::new(60_000);
        while pacer.settle(&budget, 1.0) {}
        assert_eq!(
            pacer.pixels(),
            Pixels::Cells,
            "Kitty-only terminal cannot render an intermediate codec"
        );
    }

    #[test]
    fn prepared_encoding_permissions_never_alias() {
        let picture = Picture::animated(vec![
            AnimationFrame {
                image: crate::Raster::from_rgba8(RgbaImage::from_pixel(
                    2,
                    2,
                    image::Rgba([255, 0, 0, 255]),
                )),
                delay: Duration::from_millis(50),
            },
            AnimationFrame {
                image: crate::Raster::from_rgba8(RgbaImage::from_pixel(
                    2,
                    2,
                    image::Rgba([0, 0, 255, 255]),
                )),
                delay: Duration::from_millis(50),
            },
        ])
        .unwrap();
        let view = ImageView::new().pixels(Pixels::Kitty);
        let native = PictureEncoding::new(CellPixels::new(10, 20));
        let restricted = native.native_kitty_animation(false);
        for context in [native, restricted, native, restricted] {
            assert!(picture.prepare_with_context(view, 2, 2, context));
            assert!(picture.is_prepared_with_context(view, 2, 2, context));
            assert!(!picture.is_prepared_with_context(
                view,
                2,
                2,
                context.native_kitty_animation(!context.native_kitty_animation)
            ));
            let tag = PictureTag {
                id: picture.id(),
                version: picture.version(),
                cols: 2,
                rows: 2,
                row: 0,
                pixels: Pixels::Kitty,
                fit: None,
                anchor: view.anchor,
            };
            let out = picture
                .encode_tag_rect_with_context(&tag, 0..2, 0..2, context)
                .unwrap();
            assert_eq!(out.contains("a=f"), context.native_kitty_animation);
            assert_eq!(out.contains("a=a"), context.native_kitty_animation);
        }
        assert!(
            picture.encode(Pixels::Kitty, 2, 2).unwrap().contains("a=f"),
            "legacy default remains native"
        );
    }

    #[cfg(feature = "frames")]
    #[test]
    fn restricted_downgrade_keeps_spending_and_pending_reservations() {
        let mut p = Pacer::with_formats(
            Pixels::Kitty,
            40,
            10,
            PixelFormats::cells().with(Pixels::Kitty),
        );
        let now = Instant::now();
        p.observe_bytes(now, 100_000, false);
        p.schedule(now);
        assert!(p.settle(&ByteBudget::new(60_000), 1.0));
        assert_eq!(p.pixels(), Pixels::Cells);
        assert_eq!(p.recent_bytes(), 100_000);
        assert!(p.cancel_pending());
        assert!(!p.cancel_pending());
        let mut legacy = Pacer::new(Pixels::Kitty, 40, 10);
        while legacy.settle(&ByteBudget::new(60_000), 1.0) {}
        assert_eq!(legacy.pixels(), Pixels::Sixel);
    }

    #[test]
    fn legacy_picture_id_wraps_to_a_representable_free_colour() {
        if std::env::var_os("TEST_LEGACY_ID_WRAP_CHILD").is_some() {
            IDS.lock().unwrap().next = 0x0100_0000;
            let picture = Picture::new(crate::Raster::from_dynamic(solid(1)));
            assert!(
                crate::kitty::id_color(picture.id(), true).is_some(),
                "legacy picture ID {} cannot be represented",
                picture.id()
            );
            return;
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "picture::tests::legacy_picture_id_wraps_to_a_representable_free_colour",
            ])
            .env("TEST_LEGACY_ID_WRAP_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn bounded_namespace_wraps_without_reusing_live_or_unrepresentable_ids() {
        let mut ids = Namespace {
            next: 254,
            ..Namespace::default()
        };
        assert_eq!(ids.allocate(16, 255), Some(254));
        assert_eq!(ids.allocate(16, 255), Some(255));
        assert_eq!(ids.allocate(16, 255), Some(16));
        for _ in 0..237 {
            assert!((16..=255).contains(&ids.allocate(16, 255).unwrap()));
        }
        assert_eq!(ids.allocate(16, 255), None);
        ids.live.remove(&17);
        assert_eq!(ids.allocate(16, 255), Some(17));
        assert_eq!(ids.live.len(), 240);
    }

    #[test]
    fn bound_view_capacity_falls_back_before_placeholder_generation() {
        let picture = Picture::new(crate::Raster::from_dynamic(solid(200))).bound(false);
        let view = ImageView::new()
            .pixels(Pixels::Kitty)
            .fit(ImageFit::Stretch);
        for cols in 1..=128 {
            assert!(picture.kitty_resource(view, cols, 1, true).is_some());
        }
        assert!(picture.kitty_resource(view, 129, 1, true).is_none());
        let console = rich::Console::builder()
            .width(129)
            .color_system(Some(rich::ColorSystem::Truecolor))
            .build();
        let lines = picture.lines(&console, view, 129, 1);
        assert!(!lines.is_empty());
        assert!(
            lines
                .iter()
                .flatten()
                .all(|s| !s.text.contains(crate::kitty::PLACEHOLDER))
        );
        assert!(
            lines
                .iter()
                .flatten()
                .all(|s| s.style.as_ref().and_then(PictureTag::of).is_none())
        );
        assert_eq!(picture.shown.bindings.lock().unwrap().len(), 128);
    }

    #[test]
    fn bound_indexed_lines_are_representable_or_ordinary_cells() {
        let picture = Picture::new(crate::Raster::from_dynamic(solid(200))).bound(false);
        let view = ImageView::new()
            .pixels(Pixels::Kitty)
            .fit(ImageFit::Stretch);
        let console = rich::Console::builder()
            .width(2)
            .color_system(Some(rich::ColorSystem::EightBit))
            .build();
        let lines = picture.lines(&console, view, 2, 1);
        if let Some(resource) = picture.kitty_resource(view, 2, 1, false) {
            assert!((16..=255).contains(&resource.id()));
            assert_eq!(
                lines[0][0].style.as_ref().unwrap().color(),
                crate::kitty::id_color(resource.id(), false).as_ref()
            );
        } else {
            assert!(
                lines
                    .iter()
                    .flatten()
                    .all(|s| !s.text.contains(crate::kitty::PLACEHOLDER))
            );
        }
    }

    #[test]
    fn bound_prepare_and_prebuilt_lines_share_identity_across_metrics() {
        let original = Picture::new(crate::Raster::from_dynamic(solid(200)));
        let picture = original.bound(false);
        let view = ImageView::new()
            .pixels(Pixels::Kitty)
            .fit(ImageFit::Stretch);
        let console = rich::Console::builder()
            .width(2)
            .color_system(Some(rich::ColorSystem::Truecolor))
            .build();
        let lines = picture.lines(&console, view, 2, 2);
        let tag = PictureTag::of(lines[0][0].style.as_ref().unwrap()).unwrap();
        let resource = picture.kitty_resource(view, 2, 2, true).unwrap();
        for cell in [
            CellPixels::DEFAULT,
            CellPixels::new(12, 24),
            CellPixels::DEFAULT,
        ] {
            assert!(picture.prepare_with_metrics(view, 2, 2, cell));
            let before = picture_bytes(original.id());
            assert!(picture.is_prepared_with_metrics(view, 2, 2, cell));
            let out = picture.encode_tag_with_metrics(&tag, 0, 2, cell).unwrap();
            assert!(out.contains(&format!("i={},", resource.id())));
            assert_eq!(
                lines[0][0].style.as_ref().unwrap().color(),
                crate::kitty::id_color(resource.id(), true).as_ref()
            );
            assert_eq!(
                picture_bytes(original.id()),
                before,
                "preparation is not a write"
            );
        }
        let legacy = original.encode(Pixels::Kitty, 2, 2).unwrap();
        assert!(legacy.contains(&format!("i={},", original.id())));
        assert_ne!(resource.id(), original.id());
        assert_eq!(picture.id(), original.id());
    }

    #[test]
    fn branches_keep_distinct_weak_lookup_versions() {
        let original = Picture::new(crate::Raster::from_dynamic(solid(10)));
        let a = original.next(crate::Raster::from_dynamic(solid(20)));
        let b = original.next(crate::Raster::from_dynamic(solid(30)));
        assert_ne!(a.version(), b.version());
        assert_eq!(
            Picture::find(a.id(), a.version()).unwrap().image(),
            a.image()
        );
        assert_eq!(
            Picture::find(b.id(), b.version()).unwrap().image(),
            b.image()
        );
    }

    #[test]
    fn fallback_cells_follow_physical_aspect_ratio() {
        let picture = Picture::new(crate::Raster::from_dynamic(solid(200)));
        let console = rich::Console::builder().width(4).build();
        assert_eq!(
            picture
                .lines_with_metrics(&console, ImageView::new(), 4, 0, CellPixels::DEFAULT)
                .len(),
            2
        );
        assert_eq!(
            picture
                .lines_with_metrics(&console, ImageView::new(), 4, 0, CellPixels::new(12, 12))
                .len(),
            4
        );
    }

    #[test]
    fn prepared_metric_escape_is_reused_and_other_metrics_rebuild() {
        let picture = Picture::from_rgba(4, 4, vec![255; 64]).unwrap();
        let view = ImageView::new()
            .fit(ImageFit::Stretch)
            .pixels(Pixels::Kitty);
        let cell = CellPixels::new(10, 20);
        assert!(picture.prepare_with_metrics(view, 4, 2, cell));
        let tag = PictureTag {
            id: picture.id(),
            version: picture.version(),
            cols: 4,
            rows: 2,
            row: 0,
            pixels: view.pixels,
            fit: view.fit,
            anchor: view.anchor,
        };
        // A sentinel in the prepared slot demonstrates that the painter's
        // exact matching request returns that slot instead of encoding again.
        picture.shown.encoded.lock().unwrap().as_mut().unwrap().1 = "prepared".into();
        assert_eq!(
            picture.encode_tag_with_metrics(&tag, 0, 2, cell).as_deref(),
            Some("prepared")
        );
        let changed = picture
            .encode_tag_with_metrics(&tag, 0, 2, CellPixels::new(12, 24))
            .unwrap();
        assert!(changed.contains("s=48,v=48"));
        assert!(!picture.is_prepared_with_metrics(view, 4, 2, cell));
    }

    #[test]
    fn cropped_rows_clamp_to_image_and_out_of_range_is_empty() {
        let picture = Picture::from_rgba(4, 4, vec![255; 64]).unwrap();
        for pixels in [Pixels::Iterm, Pixels::Sixel] {
            assert!(picture.encode_rows(pixels, 4, 3, usize::MAX, 3).is_none());
            let encoded = picture.encode_rows(pixels, 4, 3, 2, 3).unwrap();
            if pixels == Pixels::Iterm {
                assert!(encoded.contains("height=1"), "{encoded:?}");
            } else {
                assert!(encoded.contains("\"1;1;32;16"), "{encoded:?}");
            }
        }
    }

    #[test]
    fn rectangular_crops_fit_full_source_before_cropping_at_all_metrics() {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(77, 31, |x, y| {
            image::Rgba([
                (x * 3) as u8,
                (y * 7) as u8,
                (x + y) as u8,
                if x < 5 { 0 } else { 255 },
            ])
        }));
        let picture = Picture::new(crate::Raster::from_dynamic(image.clone()));
        let mut tag = PictureTag {
            id: picture.id(),
            version: picture.version(),
            cols: 8,
            rows: 4,
            row: 0,
            pixels: Pixels::Iterm,
            fit: Some(ImageFit::Stretch),
            anchor: ImageAnchor::Center,
        };
        for cell in [
            CellPixels::new(8, 16),
            CellPixels::new(10, 20),
            CellPixels::new(12, 24),
        ] {
            for fit in [
                ImageFit::Stretch,
                ImageFit::Cover,
                ImageFit::Contain,
                ImageFit::Native,
            ] {
                for anchor in [
                    ImageAnchor::Left,
                    ImageAnchor::Right,
                    ImageAnchor::Top,
                    ImageAnchor::Bottom,
                ] {
                    tag.fit = Some(fit);
                    tag.anchor = anchor;
                    let whole = crate::graphics::fill_pixels(
                        &crate::Raster::from_dynamic(image.clone()),
                        8 * cell.width(),
                        4 * cell.height(),
                        fit,
                        anchor,
                    )
                    .to_rgba8();
                    for (columns, rows) in [(4..8, 1..2), (0..4, 0..3), (2..7, 2..4)] {
                        let expected = image::imageops::crop_imm(
                            &whole,
                            columns.start as u32 * cell.width(),
                            rows.start as u32 * cell.height(),
                            (columns.end - columns.start) as u32 * cell.width(),
                            (rows.end - rows.start) as u32 * cell.height(),
                        )
                        .to_image();
                        let encoded = picture
                            .encode_tag_rect_with_metrics(&tag, columns, rows, cell)
                            .unwrap();
                        assert!(encoded.contains(&crate::graphics::base64(
                            &crate::graphics::encode_png_rgba(&expected).unwrap()
                        )));
                    }
                }
            }
        }
        for (columns, rows) in [
            (usize::MAX..usize::MAX, 0..1),
            (0..0, 0..1),
            (std::ops::Range { start: 4, end: 2 }, 0..1),
            (0..1, 4..5),
        ] {
            assert!(
                picture
                    .encode_tag_rect_with_metrics(&tag, columns, rows, CellPixels::DEFAULT)
                    .is_none()
            );
        }
        assert_eq!(
            picture.encode_tag_rect_with_metrics(
                &tag,
                4..usize::MAX,
                2..usize::MAX,
                CellPixels::DEFAULT
            ),
            picture.encode_tag_rect_with_metrics(&tag, 4..8, 2..4, CellPixels::DEFAULT)
        );
        for cols in [0, 4097, usize::MAX] {
            tag.cols = cols;
            assert!(
                picture
                    .encode_tag_rect_with_metrics(&tag, 0..1, 0..1, CellPixels::DEFAULT)
                    .is_none()
            );
        }
    }

    #[test]
    fn compact_provenance_round_trips_checked_boundaries_and_rejects_malformed_words() {
        let tag = PictureTag {
            id: u32::MAX,
            version: u32::MAX,
            cols: u16::MAX as usize,
            rows: u16::MAX as usize,
            row: u16::MAX as usize - 1,
            pixels: Pixels::Iterm,
            fit: Some(ImageFit::Native),
            anchor: ImageAnchor::BottomRight,
        };
        for pixels in [Pixels::Iterm, Pixels::Sixel, Pixels::Kitty] {
            for fit in [
                None,
                Some(ImageFit::Contain),
                Some(ImageFit::Cover),
                Some(ImageFit::Stretch),
                Some(ImageFit::Native),
            ] {
                for anchor in ANCHORS {
                    for background in [None, Some([0, 255, 128])] {
                        for native in [false, true] {
                            for column in [None, Some(0), Some(tag.cols - 1)] {
                                let tag = PictureTag {
                                    pixels,
                                    fit,
                                    anchor,
                                    ..tag
                                };
                                let compact =
                                    CompactTag::new(tag, column, background, native).unwrap();
                                let style = Style::from_meta(compact.metadata());
                                assert_eq!(PictureTag::of(&style), Some(tag));
                                assert_eq!(PictureTag::column_of(&style), column);
                                assert_eq!(PictureTag::binding_of(&style), Some(native));
                                assert_eq!(PictureTag::background_of(&style), background);
                            }
                        }
                    }
                }
            }
        }
        for invalid in [
            PictureTag { cols: 0, ..tag },
            PictureTag { rows: 0, ..tag },
            PictureTag {
                row: tag.rows,
                ..tag
            },
            PictureTag {
                cols: tag.cols + 1,
                ..tag
            },
            PictureTag {
                rows: tag.rows + 1,
                ..tag
            },
            PictureTag {
                pixels: Pixels::Cells,
                ..tag
            },
        ] {
            assert!(CompactTag::new(invalid, Some(0), None, false).is_none());
        }
        assert!(CompactTag::new(tag, Some(tag.cols), None, false).is_none());
        let valid = CompactTag::new(tag, Some(0), None, false).unwrap();
        for flags in [
            valid.flags | 1 << 63,
            valid.flags & !(255 << 38),
            (valid.flags & !(255 << 38)) | 2 << 38,
            valid.flags & !7,
            (valid.flags & !7) | 4,
            (valid.flags & !(7 << 3)) | 5 << 3,
            (valid.flags & !(15 << 6)) | 9 << 6,
            valid.flags & !(3 << 12),
            valid.flags | 3 << 12,
            valid.flags | 1 << 14,
        ] {
            assert!(
                PictureTag::of(&Style::from_meta(CompactTag { flags, ..valid }.metadata()))
                    .is_none(),
                "flags={flags:x}"
            );
        }
        for geometry in [
            0,
            valid.geometry & 0xffff_ffff,
            valid.geometry & 0xffff_0000_ffff_ffff,
            (valid.geometry & !0xffff_0000) | (tag.rows as u64) << 16,
            valid.geometry | tag.cols as u64,
        ] {
            assert!(
                PictureTag::of(&Style::from_meta(
                    CompactTag { geometry, ..valid }.metadata()
                ))
                .is_none(),
                "geometry={geometry:x}"
            );
        }
        let absent_column = CompactTag {
            flags: valid.flags & !CompactTag::COLUMN,
            ..valid.at(1)
        };
        assert!(PictureTag::of(&Style::from_meta(absent_column.metadata())).is_none());
        for words in [
            vec![],
            vec![MetaValue::Int(1); 2],
            vec![MetaValue::Bool(true); 3],
            vec![MetaValue::Int(1); 4],
        ] {
            let style = Style::from_meta(
                [(CompactTag::KEY, MetaValue::Tuple(words))]
                    .into_iter()
                    .collect(),
            );
            assert!(PictureTag::of(&style).is_none());
        }
    }

    #[test]
    fn compact_provenance_preserves_style_metadata_precedence_and_checked_legacy_fallback() {
        let tag = PictureTag {
            id: 23,
            version: 7,
            cols: 2,
            rows: 1,
            row: 0,
            pixels: Pixels::Iterm,
            fit: Some(ImageFit::Cover),
            anchor: ImageAnchor::Left,
        };
        let original = Style::parse("bold italic red on blue link https://example.test")
            .unwrap()
            .combine(&tag.style_at(1))
            .with_meta({
                let mut meta = tag.style_at(1).meta();
                meta.insert(
                    "user",
                    MetaValue::Tuple(vec![MetaValue::Bool(true), MetaValue::Int(-3)]),
                );
                meta
            });
        let cells = tag_cells(
            vec![Segment::new("▀▄", Some(original.clone()))],
            tag,
            Some([12, 34, 56]),
            Some(true),
        );
        for (column, cell) in cells.iter().enumerate() {
            let style = cell.style.as_ref().unwrap();
            assert_eq!(style.clone().with_meta(original.meta()), original);
            assert_eq!(
                style.meta_ref().unwrap().get("user"),
                original.meta_ref().unwrap().get("user")
            );
            assert_eq!(PictureTag::of(style), Some(tag));
            assert_eq!(PictureTag::column_of(style), Some(column));
            assert_eq!(PictureTag::background_of(style), Some([12, 34, 56]));
            assert_eq!(PictureTag::binding_of(style), Some(true));
        }
        let mut legacy = tag.style_at(1).meta();
        legacy.insert(
            CompactTag::KEY,
            MetaValue::Tuple(vec![MetaValue::Int(0); 3]),
        );
        assert_eq!(PictureTag::of(&Style::from_meta(legacy)), Some(tag));
        let outside = PictureTag {
            cols: u16::MAX as usize + 1,
            ..tag
        };
        let fallback = tag_cells(vec![Segment::new("X", None)], outside, None, Some(false));
        let style = fallback[0].style.as_ref().unwrap();
        assert!(style.meta_ref().unwrap().get(CompactTag::KEY).is_none());
        assert_eq!(PictureTag::of(style), Some(outside));
        assert_eq!(PictureTag::column_of(style), Some(0));
        assert_eq!(PictureTag::binding_of(style), Some(false));
        assert!(matches!(
            tag.style().meta_ref().unwrap().get(PictureTag::META_KEY),
            Some(MetaValue::List(_))
        ));
    }

    #[test]
    fn bound_native_lines_use_compact_exact_provenance_and_legacy_lines_stay_public() {
        let picture = Picture::new(crate::Raster::from_dynamic(solid(200)));
        let console = rich::Console::builder()
            .force_terminal(true)
            .color_system(Some(rich::color::ColorSystem::Truecolor))
            .build();
        let view = ImageView {
            pixels: Pixels::Iterm,
            background: Some([1, 2, 3]),
            ..ImageView::default()
        };
        let bound = picture.bound(false);
        let lines = bound.lines(&console, view, 4, 3);
        for (row, line) in lines.iter().enumerate() {
            for (column, segment) in line.iter().enumerate() {
                let style = segment.style.as_ref().unwrap();
                let tag = PictureTag::of(style).unwrap();
                assert_eq!(
                    (tag.id, tag.version, tag.row, tag.cols, tag.rows),
                    (picture.id(), picture.version(), row, 4, 3)
                );
                assert_eq!(PictureTag::column_of(style), Some(column));
                assert_eq!(PictureTag::background_of(style), Some([1, 2, 3]));
                assert_eq!(PictureTag::binding_of(style), Some(false));
                let meta = style.meta_ref().unwrap();
                assert_eq!(
                    meta.len(),
                    1,
                    "bound metadata still has nested per-property maps"
                );
                assert!(meta.iter().any(|(_, value)| matches!(value, MetaValue::Tuple(words) if words.len() == 3 && words.iter().all(|word| matches!(word, MetaValue::Int(_))))));
            }
        }
        let unbound = picture.lines(&console, view, 4, 3);
        assert!(matches!(
            unbound[0][0]
                .style
                .as_ref()
                .unwrap()
                .meta_ref()
                .unwrap()
                .get(PictureTag::META_KEY),
            Some(MetaValue::List(_))
        ));
        assert_eq!(
            PictureTag::binding_of(unbound[0][0].style.as_ref().unwrap()),
            None
        );
    }

    #[test]
    fn source_column_metadata_is_additive_and_validated() {
        let tag = PictureTag {
            id: 1,
            version: 0,
            cols: 8,
            rows: 4,
            row: 1,
            pixels: Pixels::Iterm,
            fit: None,
            anchor: ImageAnchor::Center,
        };
        assert_eq!(PictureTag::column_of(&tag.style()), None);
        assert_eq!(PictureTag::of(&tag.style_at(5)), Some(tag));
        assert_eq!(PictureTag::column_of(&tag.style_at(5)), Some(5));
        assert_eq!(PictureTag::column_of(&tag.style_at(8)), None);
        assert_eq!(PictureTag::column_of(&tag.style_at(usize::MAX)), None);
    }

    #[test]
    fn tagging_merged_cells_keeps_existing_style_metadata_and_order() {
        let tag = PictureTag {
            id: 1,
            version: 2,
            cols: 2,
            rows: 1,
            row: 0,
            pixels: Pixels::Iterm,
            fit: Some(ImageFit::Cover),
            anchor: ImageAnchor::Right,
        };
        let mut meta = Meta::new();
        meta.insert("before", MetaValue::Tuple(vec![MetaValue::Bool(true)]));
        meta.insert("rich_art.picture.column", MetaValue::Int(99));
        meta.insert("rich_art.picture", MetaValue::None);
        let original = Style::parse("bold red on blue").unwrap().with_meta(meta);
        for background in [None, Some([12, 34, 56])] {
            let tagged = tag_cells(
                vec![Segment::new("▀▄", Some(original.clone()))],
                tag,
                background,
                None,
            );
            assert_eq!(tagged.len(), 2);
            for (column, segment) in tagged.iter().enumerate() {
                let mut background_meta = Meta::new();
                if let Some(rgb) = background {
                    background_meta.insert(
                        "rich_art.picture.background",
                        MetaValue::List(rgb.map(|v| MetaValue::Int(v.into())).to_vec()),
                    );
                }
                let expected = original.combine(
                    &tag.style_at(column)
                        .combine(&Style::from_meta(background_meta)),
                );
                assert_eq!(segment.style.as_ref(), Some(&expected));
                assert_eq!(segment.text, if column == 0 { "▀" } else { "▄" });
            }
        }
    }

    #[test]
    fn measured_cell_size_controls_full_and_cropped_rasters() {
        let picture = Picture::from_rgba(4, 4, vec![255; 4 * 4 * 4]).unwrap();
        let mut tag = PictureTag {
            id: picture.id(),
            version: picture.version(),
            cols: 4,
            rows: 3,
            row: 0,
            pixels: Pixels::Kitty,
            fit: Some(ImageFit::Stretch),
            anchor: ImageAnchor::Center,
        };
        for (width, height) in [(8, 16), (10, 20), (12, 24)] {
            let cell = CellPixels::new(width, height);
            let full = picture.encode_tag_with_metrics(&tag, 0, 3, cell).unwrap();
            assert!(
                full.contains(&format!("s={},v={}", width * 4, height * 3)),
                "{full:?}"
            );
            tag.pixels = Pixels::Iterm;
            let cropped = picture.encode_tag_with_metrics(&tag, 1, 1, cell).unwrap();
            let expected = RgbaImage::from_pixel(width * 4, height, image::Rgba([255; 4]));
            let png = crate::graphics::encode_png_rgba(&expected).unwrap();
            assert!(cropped.contains(&crate::graphics::base64(&png)));
            tag.pixels = Pixels::Sixel;
            let sixel = picture.encode_tag_with_metrics(&tag, 0, 3, cell).unwrap();
            assert!(sixel.contains(&format!("\"1;1;{};{}", width * 4, height * 3)));
            let sixel = picture.encode_tag_with_metrics(&tag, 1, 1, cell).unwrap();
            assert!(sixel.contains(&format!("\"1;1;{};{}", width * 4, height)));
            tag.pixels = Pixels::Kitty;
        }
    }

    #[test]
    fn frames_keep_the_id_and_are_found_while_held() {
        let first = Picture::new(crate::Raster::from_dynamic(solid(1)));
        let second = first.next(crate::Raster::from_dynamic(solid(2)));
        assert_eq!((first.id(), second.version()), (second.id(), 1));
        assert!(Picture::find(first.id(), 1).is_some_and(|p| p == second));
        let id = second.id();
        drop(second);
        assert!(Picture::find(id, 1).is_none());
        assert!(Picture::find(id, 0).is_some());
    }

    #[test]
    fn tags_read_back_and_lines_are_tagged() {
        let picture = Picture::new(crate::Raster::from_dynamic(solid(3)));
        let console = rich::Console::builder().width(4).build();
        let lines = picture.lines(&console, ImageView::new().pixels(Pixels::Sixel), 4, 2);
        let tag = PictureTag::of(lines[0][0].style.as_ref().unwrap()).unwrap();
        assert_eq!(
            (tag.id, tag.cols, tag.rows, tag.row, tag.pixels),
            (picture.id(), 4, 2, 0, Pixels::Sixel)
        );
        assert_eq!(tag.picture(), Some(picture.clone()));
        // Cells only: no tags.
        let plain = picture.lines(&console, ImageView::new(), 4, 2);
        assert!(
            plain[0]
                .iter()
                .all(|s| s.style.as_ref().and_then(PictureTag::of).is_none())
        );
    }

    #[test]
    fn encodes_each_protocol_and_rows_shown() {
        let picture = Picture::new(crate::Raster::from_dynamic(solid(200)));
        assert!(
            picture
                .encode(Pixels::Sixel, 4, 2)
                .unwrap()
                .starts_with("\x1b7\x1bP")
        );
        assert!(
            picture
                .encode(Pixels::Iterm, 4, 2)
                .unwrap()
                .contains("height=2;")
        );
        assert!(
            picture
                .encode_rows(Pixels::Iterm, 4, 4, 1, 2)
                .unwrap()
                .contains("height=2;")
        );
        assert!(
            picture
                .encode(Pixels::Kitty, 4, 2)
                .unwrap()
                .contains("f=100")
        );
        assert!(picture.encode(Pixels::Cells, 4, 2).is_none());
        // A raw frame goes to Kitty as raw pixels, not PNG: RGB when it is
        // opaque, RGBA when it is not.
        let raw = Picture::from_rgba(2, 2, vec![255; 16]).unwrap();
        let sent = raw.encode(Pixels::Kitty, 4, 2).unwrap();
        assert!(sent.contains("f=24") && sent.contains(",o=z,"), "{sent}");
        // Compressed: a flat 64x64 frame takes under a tenth of its raw size.
        let flat = Picture::from_rgba(64, 64, vec![255; 64 * 64 * 4]).unwrap();
        let sent = flat.encode(Pixels::Kitty, 8, 4).unwrap();
        assert!(sent.len() < 64 * 64 * 3 / 10, "{} bytes", sent.len());
        let clear = Picture::from_rgba(2, 2, [255, 0, 0, 128].repeat(4)).unwrap();
        assert!(clear.encode(Pixels::Kitty, 4, 2).unwrap().contains("f=32"));
        assert!(Picture::from_rgba(2, 2, vec![0; 3]).is_none());
    }

    #[test]
    fn a_prepared_escape_is_what_drawing_finds() {
        let picture = Picture::from_rgba(8, 8, vec![200; 8 * 8 * 4]).unwrap();
        let view = ImageView::new().fit(ImageFit::Cover).pixels(Pixels::Sixel);
        assert!(picture.prepare(view, 4, 2));
        let made = picture.shown.encoded.lock().unwrap().clone().unwrap();
        assert_eq!(
            made.0,
            (
                Pixels::Sixel,
                4,
                2,
                Some(ImageFit::Cover),
                ImageAnchor::Center,
                PictureEncoding::new(CellPixels::DEFAULT),
                picture.id()
            )
        );
        // The painter's call for the whole picture in those cells is it.
        let tag = PictureTag {
            id: picture.id(),
            version: picture.version(),
            cols: 4,
            rows: 2,
            row: 0,
            pixels: Pixels::Sixel,
            fit: Some(ImageFit::Cover),
            anchor: ImageAnchor::Center,
        };
        assert_eq!(picture.encode_tag(&tag, 0, 2), Some(made.1));
        // Other cells make another; cells keep nothing.
        assert_ne!(
            picture.encode(Pixels::Sixel, 2, 1),
            picture.encode(Pixels::Sixel, 4, 2)
        );
        assert!(!picture.prepare(view.pixels(Pixels::Cells), 4, 2));
    }

    #[test]
    fn an_animated_gif_decodes_with_its_frames_and_plays() {
        let frames: Vec<AnimationFrame> = (0..4u8)
            .map(|k| AnimationFrame {
                image: crate::Raster::from_rgba8(RgbaImage::from_pixel(
                    1000,
                    500,
                    image::Rgba([k * 60, 0, 0, 255]),
                )),
                delay: Duration::from_millis(100),
            })
            .collect();
        let gif = crate::graphics::encode_gif(&frames).unwrap();
        let picture = Picture::decode_animated(&gif).unwrap();
        assert!(picture.is_animated());
        let kept = picture.frames().unwrap();
        assert_eq!(kept.len(), 4);
        assert_eq!(kept[0].image.dimensions(), (640, 320));
        // A still stays still.
        let png = crate::graphics::encode_png_rgba(&RgbaImage::new(2, 2)).unwrap();
        assert!(!Picture::decode_animated(&png).unwrap().is_animated());
        // Played: a frame each 100 ms, a slow clock skipping frames.
        let start = Instant::now();
        let mut player = Player::new(&picture, start).unwrap();
        assert!(!player.advance(start + Duration::from_millis(50)));
        assert!(player.advance(start + Duration::from_millis(100)));
        assert_eq!(player.index(), 1);
        assert!(player.advance(start + Duration::from_millis(350)));
        assert_eq!(player.index(), 3);
        assert!(player.wait(start + Duration::from_millis(350)) <= Duration::from_millis(50));
        // Every frame keeps the picture's id, each its own version.
        let versions: std::collections::HashSet<u32> = (0..4)
            .map(|_| {
                let later = player.since + Duration::from_millis(100);
                player.advance(later);
                assert_eq!(player.frame().id(), picture.id());
                player.frame().version()
            })
            .collect();
        assert_eq!(versions.len(), 4);
    }

    #[test]
    fn the_pixels_are_fitted_as_the_cells_were() {
        // A wide picture in square-ish cells: contained, it leaves bands;
        // covered, it fills them, as its half blocks under it do.
        let wide = Picture::new(crate::Raster::from_dynamic(DynamicImage::ImageRgb8(
            RgbImage::from_pixel(100, 10, Rgb([255, 0, 0])),
        )));
        let console = rich::Console::builder().width(4).build();
        let view = ImageView::new()
            .fit(ImageFit::Cover)
            .anchor(ImageAnchor::Top)
            .pixels(Pixels::Iterm);
        let lines = wide.lines(&console, view, 4, 4);
        let tag = PictureTag::of(lines[0][0].style.as_ref().unwrap()).unwrap();
        assert_eq!(
            (tag.fit, tag.anchor),
            (Some(ImageFit::Cover), ImageAnchor::Top)
        );
        let covered = wide.fitted(
            wide.image().dynamic(),
            4,
            4,
            tag.fit,
            tag.anchor,
            CellPixels::DEFAULT,
        );
        assert!(covered.pixels().all(|p| p.0[3] == 255));
        let contained = wide.fitted(
            wide.image().dynamic(),
            4,
            4,
            None,
            ImageAnchor::Center,
            CellPixels::DEFAULT,
        );
        assert!(contained.pixels().any(|p| p.0[3] == 0));
        assert_ne!(
            wide.encode_tag(&tag, 0, 4),
            wide.encode(Pixels::Iterm, 4, 4)
        );
        // Part of it, for a picture partly in view.
        assert!(wide.encode_tag(&tag, 1, 2).unwrap().contains("height=2;"));
    }

    #[test]
    fn bytes_are_counted_per_picture() {
        let picture = Picture::new(crate::Raster::from_dynamic(solid(4)));
        assert_eq!(picture_bytes(picture.id()), 0);
        count_picture_bytes(picture.id(), 10);
        count_picture_bytes(picture.id(), 5);
        assert_eq!(picture_bytes(picture.id()), 15);
    }

    #[cfg(feature = "frames")]
    #[test]
    fn replacement_budget_check_keeps_old_reservation_until_committed() {
        let mut p = Pacer::new(Pixels::Sixel, 1, 1);
        let budget = ByteBudget::new(1000);
        let start = Instant::now();
        p.observe_bytes(start, 1900, false);
        assert!(p.due(start, &budget, 1.0));
        p.schedule(start);
        let next = start + Duration::from_millis(100);
        assert!(p.due_replacing_pending(next, &budget, 1.0));
        assert!(
            !p.due(next, &budget, 1.0),
            "the check itself must not release the old reservation"
        );
        assert!(!p.due_replacing_pending(next, &ByteBudget::new(980), 1.0));
        assert!(p.cancel_pending());
        p.schedule(next);
        p.observe_bytes(next, 64, true);
        assert_eq!(p.recent_bytes(), 1964);
        assert!(!p.cancel_pending());
    }

    #[cfg(feature = "frames")]
    #[test]
    fn cancelled_unseen_frame_releases_reservation_for_replacement() {
        let mut p = Pacer::new(Pixels::Sixel, 1, 1);
        let budget = ByteBudget::new(1000);
        let start = Instant::now();
        p.observe_bytes(start, 1900, false);
        assert!(p.due(start, &budget, 1.0));
        p.schedule(start);
        p.cancel_pending();
        assert!(p.due(start + Duration::from_millis(100), &budget, 1.0));
        p.schedule(start + Duration::from_millis(100));
        p.observe_bytes(start + Duration::from_millis(110), 64, true);
        assert_eq!(p.recent_bytes(), 1964);
        assert!(!p.due(start + Duration::from_millis(225), &budget, 1.0));
    }

    #[cfg(feature = "frames")]
    #[test]
    fn pending_frame_reserves_budget_until_observed_or_cancelled() {
        let mut p = Pacer::new(Pixels::Sixel, 1, 1);
        let budget = ByteBudget::new(1000);
        let start = Instant::now();
        p.observe_bytes(start, 1900, false);
        assert!(p.due(start, &budget, 1.0));
        p.schedule(start);
        assert!(!p.due(start + Duration::from_millis(100), &budget, 1.0));
        p.observe_bytes(start + Duration::from_millis(101), 64, true);
        assert_eq!(p.recent_bytes(), 1964);
        assert!(!p.due(start + Duration::from_millis(200), &budget, 1.0));
    }

    #[cfg(feature = "frames")]
    #[test]
    fn late_old_observation_does_not_reconcile_current_reservation() {
        let mut p = Pacer::new(Pixels::Sixel, 1, 1);
        let start = Instant::now();
        p.schedule(start);
        p.set_cell_pixels(CellPixels::new(12, 24));
        assert!(p.cancel_pending());
        p.schedule(start + Duration::from_millis(125));
        p.observe_bytes(start + Duration::from_millis(126), 100, false);
        assert!(
            p.cancel_pending(),
            "stale bytes must not consume the new reservation"
        );
        assert!(!p.cancel_pending());
        assert_eq!(p.recent_bytes(), 100);
    }

    #[cfg(feature = "frames")]
    #[test]
    fn new_generation_at_the_same_instant_keeps_its_outlier() {
        let mut p = Pacer::new(Pixels::Sixel, 1, 1);
        let start = Instant::now();
        p.observe_bytes(start, 100, true);
        p.set_cell_pixels(CellPixels::new(12, 24));
        p.observe_bytes(start, 10_000, true);
        p.observe_bytes(start, 1_000, true);
        assert!(!p.due(start, &ByteBudget::new(10_000), 1.0));
    }

    #[cfg(feature = "frames")]
    #[test]
    fn stale_bytes_do_not_remove_current_geometry_outliers() {
        let mut p = Pacer::new(Pixels::Sixel, 1, 1);
        p.set_cell_pixels(CellPixels::new(12, 24));
        let start = Instant::now();
        let budget = ByteBudget::new(10_000);
        p.observe_bytes(start, 10_000, true);
        p.observe_bytes(start, 1_000, true);
        assert_eq!(p.bytes_per_frame(), 7_300.0);
        assert!(!p.due(start, &budget, 1.0));
        p.observe_bytes(start, 1, false);
        assert!(!p.due(start, &budget, 1.0));
        assert_eq!(p.recent_bytes(), 11_001);
    }

    #[cfg(feature = "frames")]
    #[test]
    fn scheduled_frames_account_observed_bytes_without_moving_the_clock() {
        let mut pacer = Pacer::new(Pixels::Sixel, 4, 3);
        let budget = ByteBudget::new(10_000_000);
        let start = Instant::now();
        assert!(pacer.due(start, &budget, 1.0));
        pacer.schedule(start);
        let estimate = pacer.bytes_per_frame();
        pacer.observe_bytes(start + Duration::from_millis(120), 43_210, false);
        assert_eq!(pacer.recent_bytes(), 43_210);
        assert_eq!(pacer.bytes_per_frame(), estimate);
        assert!(pacer.due(start + Duration::from_millis(125), &budget, 1.0));
        pacer.observe_bytes(start + Duration::from_millis(126), 7_000, true);
        assert_eq!(pacer.recent_bytes(), 50_210);
        assert_eq!(pacer.bytes_per_frame(), 7_000.0);
    }

    #[cfg(feature = "frames")]
    #[test]
    fn pacer_estimates_the_measured_raster_area_before_first_frame() {
        let mut pacer = Pacer::new(Pixels::Kitty, 4, 3);
        let default = pacer.bytes_per_frame();
        pacer.set_cell_pixels(CellPixels::new(12, 24));
        assert_eq!(pacer.bytes_per_frame(), default * 2.25);
        pacer.sent(Instant::now(), Some(456));
        assert_eq!(pacer.bytes_per_frame(), 456.0);
        pacer.set_cell_pixels(CellPixels::new(10, 20));
        assert_ne!(pacer.bytes_per_frame(), 456.0);
    }

    #[cfg(feature = "frames")]
    #[test]
    fn a_large_frame_among_small_ones_keeps_the_window_under_its_cap() {
        let budget = ByteBudget::new(100_000);
        let mut pacer = Pacer::new(Pixels::Sixel, 20, 10);
        let start = Instant::now();
        let mut sent: Vec<(Instant, u64)> = Vec::new();
        for tick in 0..1000u64 {
            let now = start + Duration::from_millis(tick * 10);
            if pacer.due(now, &budget, 1.0) {
                // Every seventh frame is five times the others.
                let bytes = if sent.len() % 7 == 6 { 40_000 } else { 8_000 };
                pacer.sent(now, Some(bytes));
                sent.push((now, bytes));
            }
        }
        // No two-second window holds more than its cap.
        for (at, _) in &sent {
            let window: u64 = sent
                .iter()
                .filter(|(t, _)| *t >= *at && t.duration_since(*at) < WINDOW)
                .map(|(_, b)| b)
                .sum();
            assert!(window <= 200_000, "{window} bytes in two seconds");
        }
        assert!(sent.len() > 20, "{} frames", sent.len());
    }

    #[cfg(feature = "frames")]
    #[test]
    fn the_pacer_keeps_to_its_share_and_steps_down() {
        let budget = ByteBudget::new(100_000);
        let mut pacer = Pacer::new(Pixels::Kitty, 20, 10);
        let start = Instant::now();
        // Frames of 25 kB: four a second at most, never above the ceiling.
        let mut sent = 0;
        for tick in 0..200u64 {
            let now = start + Duration::from_millis(tick * 10);
            if pacer.due(now, &budget, 1.0) {
                pacer.sent(now, Some(25_000));
                sent += 1;
            }
        }
        assert!((7..=9).contains(&sent), "{sent} frames in 2 s");
        assert!(pacer.recent_bytes() <= 200_000);
        assert!(!pacer.settle(&budget, 1.0));
        // Half the budget, frames of 100 kB: under the floor, so it steps.
        pacer.sent(start, Some(100_000));
        pacer.sent(start, Some(100_000));
        assert!(pacer.settle(&budget, 0.5));
        assert_eq!(pacer.pixels(), Pixels::Iterm);
        // The ceiling: tiny frames still at most eight a second.
        let mut tiny = Pacer::new(Pixels::Cells, 2, 1);
        assert_eq!(tiny.fps(&budget, 1.0), 8.0);
        let mut count = 0;
        for tick in 0..100u64 {
            let now = start + Duration::from_millis(tick * 10);
            if tiny.due(now, &budget, 1.0) {
                tiny.sent(now, Some(10));
                count += 1;
            }
        }
        assert!(count <= 9, "{count}");
    }

    #[cfg(feature = "frames")]
    #[test]
    fn growing_frames_are_spaced_not_sent_in_a_burst_and_a_gap() {
        // A small first frame, then frames of 60 kB, at 100 kB a second:
        // spaced by what the next may cost, so no long gap follows a burst
        // of frames paced for the small one, and every two seconds stay
        // within the cap.
        let budget = ByteBudget::new(100_000);
        let mut pacer = Pacer::new(Pixels::Kitty, 20, 10);
        let start = Instant::now();
        let mut sent: Vec<(Duration, u64)> = Vec::new();
        for tick in 0..400u64 {
            let at = Duration::from_millis(tick * 10);
            let now = start + at;
            if pacer.due(now, &budget, 1.0) {
                let bytes = if sent.is_empty() { 10_000 } else { 60_000 };
                pacer.sent(now, Some(bytes));
                sent.push((at, bytes));
            }
        }
        let gaps: Vec<Duration> = sent.windows(2).map(|w| w[1].0 - w[0].0).collect();
        let longest = gaps.iter().max().copied().unwrap_or_default();
        assert!(longest <= Duration::from_millis(1000), "{sent:?}");
        for (i, (at, _)) in sent.iter().enumerate() {
            let window: u64 = sent[..=i]
                .iter()
                .filter(|(t, _)| *at - *t <= Duration::from_secs(2))
                .map(|(_, b)| b)
                .sum();
            assert!(window <= 200_000, "{window} by {at:?}");
        }
    }

    #[cfg(feature = "frames")]
    #[test]
    fn frames_that_come_with_jitter_keep_the_rate() {
        // Thirty a second allowed, frames coming thirty a second, each up
        // to 5 ms early or late: every one is sent, none closer than half
        // a frame, and never more than the ceiling.
        let mut budget = ByteBudget::new(u64::MAX / 4);
        budget.max_fps = 30.0;
        let mut pacer = Pacer::new(Pixels::Cells, 10, 5);
        let start = Instant::now();
        let jitter = [0i64, 5, -5, 3, -4, 1, -2, 5, -5, 0];
        let mut sent = Vec::new();
        for k in 0..300i64 {
            let at = k * 1000 / 30 + jitter[k as usize % jitter.len()] + 10;
            let now = start + Duration::from_millis(at as u64);
            if pacer.due(now, &budget, 1.0) {
                pacer.sent(now, Some(100));
                sent.push(at);
            }
        }
        assert!(sent.len() >= 298, "{} of 300 sent", sent.len());
        let gaps: Vec<i64> = sent.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|g| *g >= 16), "{gaps:?}");
        // Twice as many coming: still thirty a second.
        let mut pacer = Pacer::new(Pixels::Cells, 10, 5);
        let count = (0..600u64)
            .filter(|k| {
                let now = start + Duration::from_millis(k * 1000 / 60);
                let due = pacer.due(now, &budget, 1.0);
                if due {
                    pacer.sent(now, Some(100));
                }
                due
            })
            .count();
        assert!((295..=302).contains(&count), "{count} in 10 s");
    }

    #[cfg(feature = "frames")]
    #[test]
    fn after_a_step_down_frames_are_spaced_for_the_lower_protocol() {
        // One Kitty frame of 270 kB at 400 kB a second steps down; the
        // iTerm2 frames of 45 kB after it are spaced for 45 kB, not 270.
        let budget = ByteBudget::new(400_000);
        let mut pacer = Pacer::new(Pixels::Kitty, 40, 10);
        let start = Instant::now();
        pacer.sent(start, Some(270_000));
        assert!(pacer.settle(&budget, 1.0));
        let mut sent = Vec::new();
        for tick in 1..150u64 {
            let now = start + Duration::from_millis(tick * 10);
            if pacer.due(now, &budget, 1.0) {
                pacer.sent(now, Some(45_000));
                sent.push(tick * 10);
            }
        }
        assert!(sent.len() >= 8, "{sent:?}");
        assert!(pacer.recent_bytes() <= 800_000);
    }
}
