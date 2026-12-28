//! The app: the tree, its runtime, and the loop that runs them.
//!
//! [`App::run`] takes the terminal (the alternate screen, raw mode, the
//! mouse), and gives it back on every way out, including a panic. It drives
//! the terminal with crossterm; [`App::run_with`] picks termion or termwiz
//! instead, behind the crate's features of those names. Each turn
//! of the loop it runs work other threads sent through a
//! [`Proxy`], fires due timers, draws what changed and reads
//! one event:
//!
//! - **keys** go to the focused node, then bubble to each ancestor until a
//!   binding uses them; Tab and Shift+Tab move the focus through the
//!   [focusable](crate::Node::focusable) nodes; Ctrl+C ends the app;
//! - **clicks** go to the deepest clickable node under the pointer, found
//!   from the rectangles the last frame laid out, and focus it;
//! - **resizes** lay everything out again.
//!
//! An app is a stack of screens. The first is the one `App::new` builds;
//! a handler opens more with [`Ctx::push`] (a full screen) or [`Ctx::modal`]
//! (a box over the screen below it) and closes them with [`Ctx::pop`]. Keys
//! and clicks go to the top screen only, and each screen keeps its own
//! focus.
//!
//! [`App::inline`] runs in the normal screen instead, in a region of a
//! few rows below the cursor that stays in the scrollback when the app
//! ends.
//!
//! [`App::run_on`] runs on any [`Backend`], including `rich-interact`'s
//! headless driver, so tests script keys and read frames without a
//! terminal.

use std::collections::HashMap;
use std::io;
use std::panic::Location;
use std::rc::Rc;
use std::time::Duration;

use rich::{ColorSystem, Console, Style};
use rich_interact::{
    Backend, BackendKind, Button, Event, Key, KeyCode, Modifiers, MouseKind, Releases, Session,
    SessionOptions,
};

use crate::design::Role;
use crate::inspect::{Handled, Inspector, Names, NodeTiming, Probe, TraceEntry, Traced};
use crate::node::{Axis, FrameState, Node, with_node};
use crate::notify::{Corner, Level, Note};
use crate::place::{Offset, Origin};
use crate::reactive::{Memo, NodeId, Proxy, Runtime, Signal, signal};
use crate::screen::{PaintStats, PaintStrategy, Painter, Rect, Screen};
use crate::sizing::Size;
use crate::widget::{Used, WidgetEvent};

mod keymap;
pub(crate) use keymap::parse_keys_file;

/// The theme style a pop-up's title is drawn in: the palette's, the
/// help's, a modal's or pop-up's panel, a [confirm](Ctx::confirm) dialog's.
/// The theme's `title` when it does not name it.
pub(crate) const POPUP_TITLE: &str = "popup.title";

/// What a key or click handler can do.
///
/// ```
/// use intuituive::prelude::*;
///
/// let app = App::new(|| {
///     label("home")
///         .on_key("o", |cx| cx.push(|| label("pushed").on_key("esc", |cx| cx.pop())))
///         .on_key("q", |cx| cx.quit())
/// });
/// let mut driver = app.driver(10, 1);
/// driver.press("o");
/// assert_eq!(driver.screen().plain()[0].trim_end(), "pushed");
/// driver.press("esc");
/// assert_eq!(driver.screen().plain()[0].trim_end(), "home");
/// driver.press("q");
/// assert!(driver.is_done());
/// ```
pub struct Ctx {
    quit: bool,
    focus: Option<FocusMove>,
    /// How many of `nav`'s moves were asked for before `focus`: those run
    /// first, then the focus moves, then the rest (a `focus(x)` before a
    /// `modal(..)` is on the screen below it, where the modal gives the
    /// focus back).
    focus_after: usize,
    proxy: Proxy,
    nav: Vec<Nav>,
    theme: Option<Theme>,
    toasts: Vec<(Note, Duration)>,
    animations: Vec<(Signal<f64>, f64, Duration, Easing)>,
    copies: Vec<String>,
    announcements: Vec<crate::a11y::Announcement>,
    /// Where the mouse event being handled happened, on the screen.
    pub(crate) pointer: Option<(u16, u16)>,
    /// What the app ends with: a value, or an error.
    exit: Option<Box<dyn std::any::Any>>,
    error: Option<io::Error>,
    /// Lines to print above an inline app.
    printed: Vec<String>,
    /// Programs to give the terminal to, in turn.
    handoffs: Vec<Handoff>,
    /// One-shot timers made with [`Ctx::after`].
    afters: Vec<After>,
    /// Repeating timers made with [`Ctx::every`] and [`Ctx::fixed_step`].
    tickers: Vec<Ticker>,
    /// In a timer's function: the ticks it stands for.
    ticks: u64,
    /// In a key binding: the key that fired it.
    key: Option<Key>,
    /// Which key releases the terminal reports.
    releases: Releases,
    /// Screens open when the handler was called.
    layers: usize,
    /// The handler passed its key on ([`pass_key`](Ctx::pass_key)).
    pub(crate) passed: bool,
    /// A new keymap, or a reload of the keys file.
    keymap: Option<keymap::Request>,
    /// A node is maximized on the top screen.
    maximized: bool,
    /// The mode showing, unless it is [`DEFAULT_MODE`].
    mode: Option<Rc<str>>,
    /// Screenshots asked for ([`Ctx::screenshot`]).
    screenshots: Vec<Option<std::path::PathBuf>>,
    /// A subtitle for the screen the handler ran on ([`Ctx::set_subtitle`]).
    subtitle: Option<String>,
    /// Bells rung ([`Ctx::bell`]).
    bells: u32,
    /// The toasts shown are dismissed ([`Ctx::dismiss_toasts`]).
    dismiss_toasts: bool,
}

impl std::fmt::Debug for Ctx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ctx")
            .field("quit", &self.quit)
            .finish_non_exhaustive()
    }
}

/// The user's editor: `$VISUAL` (a program and its arguments), else
/// `$EDITOR`, else `vi` (Notepad on Windows).
fn editor_command() -> std::process::Command {
    let visual = std::env::var("VISUAL")
        .ok()
        .filter(|v| !v.trim().is_empty());
    match visual {
        Some(line) => {
            let mut words = line.split_whitespace();
            let mut command = std::process::Command::new(words.next().unwrap_or("vi"));
            command.args(words);
            command
        }
        None => crate::open::editor(),
    }
}

/// A one-shot timer waiting to be put on the app's clock: how long it
/// waits, what it runs, and where it was made.
pub(crate) struct After {
    pub timer: Timer,
    pub run: Box<dyn FnOnce(&mut Ctx)>,
    pub at: &'static Location<'static>,
}

/// A one-shot timer on the app's clock: its handle (when it is due), and
/// what it runs.
struct Timeout {
    timer: Timer,
    run: Box<dyn FnOnce(&mut Ctx)>,
    at: &'static Location<'static>,
}

/// What [`handoff_then`](Ctx::handoff_then) runs once the program is done.
type HandedBack = Box<dyn FnOnce(io::Result<Option<i32>>, &mut Ctx)>;

/// A program the app gives the terminal to ([`Ctx::handoff`]): what a loop
/// of your own takes with [`Driver::take_handoff`], runs with the terminal
/// as it was before the app, and gives back with
/// [`Driver::handed_back`].
pub struct Handoff {
    /// The program, its arguments, its directory and environment.
    pub command: std::process::Command,
    then: Option<HandedBack>,
}

impl std::fmt::Debug for Handoff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handoff")
            .field("command", &self.command)
            .finish_non_exhaustive()
    }
}

/// How a [modal](Ctx::modal_with) or a [pop-up](Ctx::popup_with) looks
/// over the screen below it: a shadow, and a backdrop. Styles are console
/// styles or theme style names (`"on grey11"`, `"dim"`, `"muted"`).
///
/// Left alone, each is the theme's: in the design language's themes a
/// pop-up casts the `shadow` role's shadow and a modal also dims what is
/// behind it with the `backdrop` role; the 16-colour presets (`dark`,
/// `light`, `mono`) draw neither. [`no_shadow`](Self::no_shadow),
/// [`no_backdrop`](Self::no_backdrop) and [`plain`](Self::plain) turn
/// them off.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::ModalOptions;
///
/// let app = App::new(|| {
///     label("below").on_key("o", |cx| {
///         let look = ModalOptions::new().shadow("on grey11").backdrop("dim");
///         cx.modal_with(Size::Fixed(8), Size::Fixed(3), look, || label("hi").panel(""))
///     })
/// });
/// let mut driver = app.driver(20, 6);
/// driver.press("o");
/// assert!(driver.screen().plain()[2].contains("hi"));
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use = "options do nothing until they are passed to what takes them"]
pub struct ModalOptions {
    shadow: Lift,
    backdrop: Lift,
    input_guard: Option<Duration>,
}

/// A modal's shadow or backdrop: the theme's, none, or a style.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Lift {
    /// What the theme gives a box of its kind.
    #[default]
    Theme,
    /// None.
    Off,
    /// This style.
    Style(String),
}

impl Lift {
    /// The style to restyle the screen below in: `name` is the theme's
    /// role for it, used where the theme lifts its boxes and `wanted`
    /// says this kind of box takes one.
    fn style(&self, console: &Console, lifted: bool, name: &str) -> Option<Style> {
        match self {
            Lift::Off => None,
            Lift::Style(style) => Some(crate::widget::theme_style(console, style, style)),
            Lift::Theme if lifted => crate::widget::named_style(console, name),
            Lift::Theme => None,
        }
    }
}

impl ModalOptions {
    /// The default: the theme's shadow, and for a modal its backdrop.
    pub fn new() -> ModalOptions {
        ModalOptions::default()
    }

    /// Neither a shadow nor a backdrop, whatever the theme gives.
    pub fn plain() -> ModalOptions {
        ModalOptions::default().no_shadow().no_backdrop()
    }

    /// A shadow right and down of the box, restyling the screen below in
    /// `style`: ratatui's `Shadow::overlay().style(..)`.
    pub fn shadow(mut self, style: &str) -> ModalOptions {
        self.shadow = Lift::Style(style.to_string());
        self
    }

    /// No shadow, in a theme that gives one.
    pub fn no_shadow(mut self) -> ModalOptions {
        self.shadow = Lift::Off;
        self
    }

    /// The whole screen below restyled in `style` while the box is open
    /// (`"dim"`).
    pub fn backdrop(mut self, style: &str) -> ModalOptions {
        self.backdrop = Lift::Style(style.to_string());
        self
    }

    /// No backdrop, in a theme that gives a modal one.
    pub fn no_backdrop(mut self) -> ModalOptions {
        self.backdrop = Lift::Off;
        self
    }

    /// Take no keys and no pastes for `wait` after the box opens, nor
    /// before it is first drawn: what was typed for the screen below (a
    /// reply being written when a question pops up) is dropped instead of
    /// answering it. Mouse presses still reach it. A timer made while the
    /// box is built ([`after`](crate::after)`(wait, ..)`) fires as it
    /// starts taking keys, to say so.
    ///
    /// ```
    /// use std::cell::Cell;
    /// use std::rc::Rc;
    /// use std::time::Duration;
    ///
    /// use intuituive::prelude::*;
    /// use intuituive::ModalOptions;
    ///
    /// let answered = Rc::new(Cell::new(false));
    /// let yes = answered.clone();
    /// let app = App::new(move || {
    ///     let yes = yes.clone();
    ///     label("below").on_key("o", move |cx| {
    ///         let yes = yes.clone();
    ///         let guard = ModalOptions::new().input_guard(Duration::from_millis(500));
    ///         cx.modal_with(Size::Fixed(8), Size::Fixed(3), guard, move || {
    ///             label("sure?").panel("").on_key("y", move |cx| {
    ///                 yes.set(true);
    ///                 cx.pop();
    ///             })
    ///         })
    ///     })
    /// });
    /// let mut driver = app.driver(20, 6);
    /// // Typed on as the box opens: dropped.
    /// driver.press("o y");
    /// assert!(!answered.get());
    /// driver.advance(Duration::from_millis(500));
    /// driver.press("y");
    /// assert!(answered.get());
    /// ```
    ///
    /// It waits as long again when a box over it closes.
    pub fn input_guard(mut self, wait: Duration) -> ModalOptions {
        self.input_guard = Some(wait);
        self
    }
}

/// What a [pop-up](Ctx::popup) is placed next to: a node (by its
/// [`id`](crate::Node::id)) or a rectangle of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Anchor {
    /// Next to this node, by its [`id`](crate::Node::id).
    Node(NodeId),
    /// Next to this rectangle of the screen.
    Rect(Rect),
}

impl From<NodeId> for Anchor {
    fn from(id: NodeId) -> Anchor {
        Anchor::Node(id)
    }
}

impl From<Rect> for Anchor {
    fn from(rect: Rect) -> Anchor {
        Anchor::Rect(rect)
    }
}

/// How an [animation](Ctx::animate) moves between its two values: the
/// standard easings (easings.net's, as Textual names them), each in, out
/// and in-out. `EaseIn`, `EaseOut` and `EaseInOut` are the cubic ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Easing {
    /// The same speed throughout.
    Linear,
    /// Cubic, slow at the start.
    EaseIn,
    /// Cubic, slow at the end.
    EaseOut,
    #[default]
    /// Cubic, slow at both ends (the default).
    EaseInOut,
    /// Sine, slow at the start.
    InSine,
    /// Sine, slow at the end.
    OutSine,
    /// Sine, slow at both ends.
    InOutSine,
    /// Quadratic, slow at the start.
    InQuad,
    /// Quadratic, slow at the end.
    OutQuad,
    /// Quadratic, slow at both ends.
    InOutQuad,
    /// Cubic, slow at the start.
    InCubic,
    /// Cubic, slow at the end.
    OutCubic,
    /// Cubic, slow at both ends.
    InOutCubic,
    /// Quartic, slow at the start.
    InQuart,
    /// Quartic, slow at the end.
    OutQuart,
    /// Quartic, slow at both ends.
    InOutQuart,
    /// Quintic, slow at the start.
    InQuint,
    /// Quintic, slow at the end.
    OutQuint,
    /// Quintic, slow at both ends.
    InOutQuint,
    /// Exponential, slow at the start.
    InExpo,
    /// Exponential, slow at the end.
    OutExpo,
    /// Exponential, slow at both ends.
    InOutExpo,
    /// Circular, slow at the start.
    InCirc,
    /// Circular, slow at the end.
    OutCirc,
    /// Circular, slow at both ends.
    InOutCirc,
    /// Overshooting a little, at the start.
    InBack,
    /// Overshooting a little, at the end.
    OutBack,
    /// Overshooting a little, at both ends.
    InOutBack,
    /// Springing, at the start.
    InElastic,
    /// Springing, at the end.
    OutElastic,
    /// Springing, at both ends.
    InOutElastic,
    /// Bouncing, at the start.
    InBounce,
    /// Bouncing, at the end.
    OutBounce,
    /// Bouncing, at both ends.
    InOutBounce,
}

/// easings.net's `easeOutBounce`.
fn out_bounce(x: f64) -> f64 {
    const N: f64 = 7.5625;
    const D: f64 = 2.75;
    if x < 1.0 / D {
        N * x * x
    } else if x < 2.0 / D {
        let x = x - 1.5 / D;
        N * x * x + 0.75
    } else if x < 2.5 / D {
        let x = x - 2.25 / D;
        N * x * x + 0.9375
    } else {
        let x = x - 2.625 / D;
        N * x * x + 0.984375
    }
}

impl Easing {
    /// The share of the way at time `t` (0 to 1): 0 at 0 and 1 at 1, as
    /// Textual's `_easing.py` computes it (back and elastic go past both
    /// ends between).
    pub fn at(self, t: f64) -> f64 {
        use std::f64::consts::PI;
        let x = t.clamp(0.0, 1.0);
        // Back's and elastic's constants.
        const C1: f64 = 1.70158;
        const C2: f64 = C1 * 1.525;
        const C3: f64 = C1 + 1.0;
        const C4: f64 = 2.0 * PI / 3.0;
        const C5: f64 = 2.0 * PI / 4.5;
        let half = x < 0.5;
        // An in-out made of an in for the first half and an out after.
        let in_out = |n: i32| {
            if half {
                2f64.powi(n - 1) * x.powi(n)
            } else {
                1.0 - (-2.0 * x + 2.0).powi(n) / 2.0
            }
        };
        let ends = x == 0.0 || x == 1.0;
        match self {
            Easing::Linear => x,
            Easing::EaseIn | Easing::InCubic => x * x * x,
            Easing::EaseOut | Easing::OutCubic => 1.0 - (1.0 - x).powi(3),
            Easing::EaseInOut | Easing::InOutCubic => in_out(3),
            Easing::InSine => 1.0 - (x * PI / 2.0).cos(),
            Easing::OutSine => (x * PI / 2.0).sin(),
            Easing::InOutSine => -((x * PI).cos() - 1.0) / 2.0,
            Easing::InQuad => x * x,
            Easing::OutQuad => 1.0 - (1.0 - x).powi(2),
            Easing::InOutQuad => in_out(2),
            Easing::InQuart => x.powi(4),
            Easing::OutQuart => 1.0 - (1.0 - x).powi(4),
            Easing::InOutQuart => in_out(4),
            Easing::InQuint => x.powi(5),
            Easing::OutQuint => 1.0 - (1.0 - x).powi(5),
            Easing::InOutQuint => in_out(5),
            Easing::InExpo if x == 0.0 => 0.0,
            Easing::InExpo => 2f64.powf(10.0 * x - 10.0),
            Easing::OutExpo if x == 1.0 => 1.0,
            Easing::OutExpo => 1.0 - 2f64.powf(-10.0 * x),
            Easing::InOutExpo if ends => x,
            Easing::InOutExpo if half => 2f64.powf(20.0 * x - 10.0) / 2.0,
            Easing::InOutExpo => (2.0 - 2f64.powf(-20.0 * x + 10.0)) / 2.0,
            Easing::InCirc => 1.0 - (1.0 - x * x).sqrt(),
            Easing::OutCirc => (1.0 - (x - 1.0).powi(2)).sqrt(),
            Easing::InOutCirc if half => (1.0 - (1.0 - (2.0 * x).powi(2)).sqrt()) / 2.0,
            Easing::InOutCirc => ((1.0 - (-2.0 * x + 2.0).powi(2)).sqrt() + 1.0) / 2.0,
            Easing::InBack => C3 * x.powi(3) - C1 * x * x,
            Easing::OutBack => 1.0 + C3 * (x - 1.0).powi(3) + C1 * (x - 1.0).powi(2),
            Easing::InOutBack if half => (2.0 * x).powi(2) * ((C2 + 1.0) * 2.0 * x - C2) / 2.0,
            Easing::InOutBack => {
                ((2.0 * x - 2.0).powi(2) * ((C2 + 1.0) * (x * 2.0 - 2.0) + C2) + 2.0) / 2.0
            }
            Easing::InElastic if ends => x,
            Easing::InElastic => -2f64.powf(10.0 * x - 10.0) * ((x * 10.0 - 10.75) * C4).sin(),
            Easing::OutElastic if ends => x,
            Easing::OutElastic => 2f64.powf(-10.0 * x) * ((x * 10.0 - 0.75) * C4).sin() + 1.0,
            Easing::InOutElastic if ends => x,
            Easing::InOutElastic if half => {
                -(2f64.powf(20.0 * x - 10.0) * ((20.0 * x - 11.125) * C5).sin()) / 2.0
            }
            Easing::InOutElastic => {
                2f64.powf(-20.0 * x + 10.0) * ((20.0 * x - 11.125) * C5).sin() / 2.0 + 1.0
            }
            Easing::InBounce => 1.0 - out_bounce(1.0 - x),
            Easing::OutBounce => out_bounce(x),
            Easing::InOutBounce if half => (1.0 - out_bounce(1.0 - 2.0 * x)) / 2.0,
            Easing::InOutBounce => (1.0 + out_bounce(2.0 * x - 1.0)) / 2.0,
        }
    }

    /// Every easing, in the order declared.
    pub const ALL: &'static [Easing] = &[
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
        Easing::InSine,
        Easing::OutSine,
        Easing::InOutSine,
        Easing::InQuad,
        Easing::OutQuad,
        Easing::InOutQuad,
        Easing::InCubic,
        Easing::OutCubic,
        Easing::InOutCubic,
        Easing::InQuart,
        Easing::OutQuart,
        Easing::InOutQuart,
        Easing::InQuint,
        Easing::OutQuint,
        Easing::InOutQuint,
        Easing::InExpo,
        Easing::OutExpo,
        Easing::InOutExpo,
        Easing::InCirc,
        Easing::OutCirc,
        Easing::InOutCirc,
        Easing::InBack,
        Easing::OutBack,
        Easing::InOutBack,
        Easing::InElastic,
        Easing::OutElastic,
        Easing::InOutElastic,
        Easing::InBounce,
        Easing::OutBounce,
        Easing::InOutBounce,
    ];
}

enum FocusMove {
    Next,
    Previous,
    To(NodeId),
    /// The first focusable node inside a container, now or once built.
    Within(NodeId),
    /// The neighbouring node (or focus scope) on a side.
    Toward(crate::focus::Direction),
    /// The next focus scope (`true`) or the previous one.
    Scope(bool),
}

type Build = Box<dyn FnOnce() -> Node>;

/// Where a [pop-up](Ctx::popup) goes, next to its anchor. It flips to the
/// other side when there is no room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Placement {
    /// Under the anchor.
    Below,
    /// Over the anchor.
    Above,
    /// To the right of the anchor.
    Right,
    /// To the left of the anchor.
    Left,
}

impl Layer {
    /// Whether it is a pop-up: Esc that nothing used, or a press outside
    /// it, closes it.
    fn is_popup(&self) -> bool {
        self.anchor.is_some() || self.origin.is_some()
    }
}

/// A change to the stack of screens.
enum Nav {
    Push(Build),
    Modal(Size, Size, ModalOptions, Build),
    Popup(Anchor, Placement, Size, Size, ModalOptions, Build),
    /// A pop-up placed from a point of the screen.
    PopupAt(Origin, Offset, ModalOptions, Build),
    Pop,
    Replace(Build),
    /// The command palette, or the help, from the focused node's bindings.
    Palette,
    /// A palette of one provider's hits, under a prompt.
    PaletteOf(Rc<dyn crate::commands::Provider>, String),
    Help(crate::help::HelpOptions),
    /// Run binding `index` of node `id` (a key sequence's, if `true`), as
    /// its key would.
    Run(NodeId, usize, bool),
    /// Maximize a node, or (`None`) the nearest maximizable ancestor of
    /// the focus.
    Maximize(Option<NodeId>),
    Minimize,
    /// What the top screen just opened hands its result to.
    Then(OnClose),
    /// Close the top screen, handing it a value.
    Dismiss(Box<dyn std::any::Any>),
    /// Show another mode's stack of screens.
    SwitchMode(String),
    /// Run an action by name ([`Ctx::run_action`]).
    RunAction(String),
}

/// What a screen opened with [`Ctx::push_for`] calls when it closes: the
/// value it was [dismissed](Ctx::dismiss) with, or `None`.
type OnClose = Box<dyn FnOnce(Option<Box<dyn std::any::Any>>, &mut Ctx)>;

/// A named stack of screens ([`App::mode`]): built on first use, kept while
/// another shows.
struct Mode {
    name: String,
    build: Option<Build>,
    /// Its screens while another mode shows.
    stash: Option<Vec<Layer>>,
}

/// `name` with its first letter in upper case: a provider's name as a
/// palette's prompt.
fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The mode an app starts in ([`Ctx::mode`]).
pub const DEFAULT_MODE: &str = "default";

/// A typed result callback as the stack keeps it.
fn on_close<T: 'static>(then: impl FnOnce(Option<T>, &mut Ctx) + 'static) -> OnClose {
    Box::new(move |value, cx| {
        let value = value
            .and_then(|value| value.downcast::<T>().ok())
            .map(|value| *value);
        then(value, cx)
    })
}

/// Whether a screen is open over the first one, as a binding's condition
/// reads it ([`Ctx::is_modal`] in a handler).
pub(crate) fn over_first() -> bool {
    Runtime::current().layers.get() > 1
}

impl Ctx {
    pub(crate) fn new(proxy: Proxy) -> Ctx {
        Ctx {
            quit: false,
            toasts: Vec::new(),
            animations: Vec::new(),
            copies: Vec::new(),
            announcements: Vec::new(),
            pointer: None,
            focus: None,
            focus_after: 0,
            proxy,
            nav: Vec::new(),
            theme: None,
            exit: None,
            error: None,
            printed: Vec::new(),
            handoffs: Vec::new(),
            afters: Vec::new(),
            tickers: Vec::new(),
            ticks: 0,
            key: None,
            releases: Releases::None,
            layers: 1,
            passed: false,
            keymap: None,
            maximized: false,
            mode: None,
            screenshots: Vec::new(),
            subtitle: None,
            bells: 0,
            dismiss_toasts: false,
        }
    }

    /// Pass the key this binding was run for on, as if it had not taken
    /// it: to the next binding of the key on the same node, then up to the
    /// nodes above, as Bubble Tea passes a message on to a child. What the
    /// handler did stands. Nothing outside a key binding.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let (said, editing) = (signal(String::new()), signal(false));
    ///     column([text!("{said}")
    ///         .bind("esc", "Stop editing", move |cx| {
    ///             if !editing.get_untracked() {
    ///                 cx.pass_key();
    ///             }
    ///             editing.set(false);
    ///         })
    ///         .focusable()])
    ///     .bind("esc", "Reset", move |_| said.set("reset".into()))
    /// });
    /// let mut driver = app.driver(10, 1);
    /// driver.press("esc");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "reset");
    /// ```
    pub fn pass_key(&mut self) {
        self.passed = true;
    }

    /// The app's clock: the time since it started, as this turn began
    /// (stepped by the headless driver in a test).
    pub fn now(&self) -> Duration {
        Runtime::current().now.get()
    }

    /// Whether the handler runs on a screen, modal or pop-up opened over
    /// the first screen (one [`pop`](Self::pop) would close): a component
    /// that closes itself on Esc, such as a
    /// [`fuzzy_list`](crate::finder::fuzzy_list), leaves Esc to the app on
    /// the first screen.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let said = signal(String::new());
    ///     text!("{said}").on_key("m", move |cx| {
    ///         said.set(format!("modal: {}", cx.is_modal()));
    ///         cx.modal(Size::Fixed(10), Size::Fixed(3), move || {
    ///             label("over").on_key("m", move |cx| said.set(format!("modal: {}", cx.is_modal())))
    ///         });
    ///     })
    /// });
    /// let mut driver = app.driver(20, 5);
    /// driver.press("m");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "modal: false");
    /// driver.press("m");
    /// assert!(driver.screen().plain()[0].starts_with("modal: true"));
    /// ```
    pub fn is_modal(&self) -> bool {
        self.layers > 1
    }

    /// Run `then` once, `wait` from now on the app's clock: [`after`] from
    /// a handler.
    #[track_caller]
    pub fn after(&mut self, wait: Duration, then: impl FnOnce(&mut Ctx) + 'static) -> Timer {
        let timer = Timer::once(wait);
        self.afters.push(After {
            timer,
            run: Box::new(then),
            at: Location::caller(),
        });
        timer
    }

    /// Call `tick` every `interval` from now: [`every`] from a handler,
    /// so a timer starts when it is wanted (a game's tick when play
    /// starts) rather than with the app. It belongs to the screen the
    /// handler runs on, and stops when that screen closes.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use std::time::Duration;
    ///
    /// let app = App::new(|| {
    ///     let ticks = signal(0);
    ///     text!("{ticks}").on_key("space", move |cx| {
    ///         cx.every(Duration::from_millis(100), move |_| ticks.update(|t| *t += 1));
    ///     })
    /// });
    /// let mut driver = app.driver(5, 1);
    /// driver.advance(Duration::from_secs(1));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "0");
    /// driver.press("space");
    /// driver.advance(Duration::from_millis(300));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "3");
    /// ```
    #[track_caller]
    pub fn every(&mut self, interval: Duration, tick: impl FnMut(&mut Ctx) + 'static) -> Timer {
        let ticker = Ticker::every(interval, tick, Location::caller());
        let timer = ticker.timer;
        self.tickers.push(ticker);
        timer
    }

    /// [`fixed_step`] from a handler, as [`every`](Self::every) is
    /// [`every`].
    #[track_caller]
    pub fn fixed_step(
        &mut self,
        period: Duration,
        step: impl FnMut(&mut Ctx, u64) + 'static,
    ) -> Timer {
        let ticker = Ticker::steps(period, step, Location::caller());
        let timer = ticker.timer;
        self.tickers.push(ticker);
        timer
    }

    /// In a timer's function: how many of its ticks went by unrun since it
    /// last ran, because the loop fell behind (an [`every`] runs once
    /// however many are due). 0 when it is on time, and outside a timer.
    pub fn missed_ticks(&self) -> u64 {
        self.ticks.saturating_sub(1)
    }

    /// In a key binding (pressed, repeating or let go): the key that fired
    /// it, as it came, so one binding of `"w up"` tells `w` from ↑. The
    /// command palette runs a binding with its first key. `None` outside
    /// a key binding.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let last = signal(String::new());
    ///     text!("{last}").bind("w up", "Walk", move |cx| {
    ///         last.set(cx.key().map(|k| k.to_string()).unwrap_or_default())
    ///     })
    /// });
    /// let mut driver = app.driver(5, 1);
    /// driver.press("up");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "up");
    /// driver.press("w");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "w");
    /// ```
    pub fn key(&self) -> Option<Key> {
        self.key
    }

    /// Which key releases the terminal reports: none, every key's but the
    /// text keys' (the kitty keyboard protocol), or every key's (with
    /// [`App::all_keys`], or the Windows console). Releases the app makes
    /// up ([`App::synthesize_releases`], [`App::synthesize_releases_with`])
    /// are not counted.
    pub fn releases_reported(&self) -> Releases {
        self.releases
    }

    /// Whether one of `keys` (key names, as [`on_key`](crate::Node::on_key)
    /// takes) is held down: see [`held_keys`]. `"w"` is held while W is,
    /// with or without Shift.
    ///
    /// # Panics
    /// On a name that is not a key.
    pub fn is_held(&self, keys: &str) -> bool {
        let held = self.held_keys();
        crate::node::parse_keys(keys)
            .into_iter()
            .any(|key| held.contains(&plain_key(key)))
    }

    /// The keys held down: [`held_keys`], read once.
    pub fn held_keys(&self) -> Vec<Key> {
        Runtime::try_current()
            .and_then(|runtime| runtime.held_keys.get())
            .map(|held| held.get_untracked())
            .unwrap_or_default()
    }

    /// Give the terminal to `command` (an editor, a pager, a shell) once
    /// this handler returns: the app leaves the alternate screen and raw
    /// mode, runs it and waits for it, then takes the terminal back and
    /// draws everything again. Yazi's Enter on a file. Under the headless
    /// driver the program is recorded, not run. A loop of your own takes it
    /// with [`Driver::take_handoff`].
    ///
    /// ```
    /// use intuituive::interact::headless::{Headless, Script};
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     label("notes.txt")
    ///         .on_key("enter", |cx| cx.handoff(std::process::Command::new("vi")))
    ///         .on_key("q", |cx| cx.quit())
    /// });
    /// let mut backend = Headless::new(Script::new().keys("enter q"), 20, 2);
    /// let record = backend.record();
    /// app.run_on(&mut backend).unwrap();
    /// assert_eq!(record.borrow().handoffs, ["vi"]);
    /// ```
    pub fn handoff(&mut self, command: std::process::Command) {
        self.handoffs.push(Handoff {
            command,
            then: None,
        });
    }

    /// [`handoff`](Self::handoff), then run `then` with how the program
    /// ended (its exit code, `None` when a signal ended it, or why it could
    /// not run), back on the app's thread with the terminal the app's again.
    pub fn handoff_then(
        &mut self,
        command: std::process::Command,
        then: impl FnOnce(io::Result<Option<i32>>, &mut Ctx) + 'static,
    ) {
        self.handoffs.push(Handoff {
            command,
            then: Some(Box::new(then)),
        });
    }

    /// Edit `text` in the user's editor (`$VISUAL`, else `$EDITOR`, else
    /// `vi`; Notepad on Windows): it goes in a temporary file, the editor
    /// gets the terminal on it as with [`handoff_then`](Self::handoff_then),
    /// and `done` gets the file's text once the editor ends (or why it
    /// could not run), back on the app's thread. The file is removed (and
    /// on SIGTERM, SIGHUP or SIGQUIT). It is made new in a directory of
    /// this process's own, under the system's temporary directory, with a
    /// name no one can guess and, on Unix, only the user's permissions. A
    /// commit message, a note, a list of names to rename, a command to
    /// change before it runs (Bubble Tea's `tea.ExecProcess`).
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let note = signal(String::from("draft"));
    ///     text!("{note}").on_key("e", move |cx| {
    ///         cx.edit_text(&note.get_untracked(), move |edited, _| {
    ///             if let Ok(edited) = edited {
    ///                 note.set(edited.trim_end().to_string());
    ///             }
    ///         })
    ///     })
    /// });
    /// let mut driver = app.driver(10, 1);
    /// driver.press("e");
    /// let handoff = driver.take_handoff().expect("the editor takes the terminal");
    /// // The editor's last argument is the file: edit it as a user would.
    /// let file = handoff.command.get_args().last().unwrap().to_owned();
    /// assert_eq!(std::fs::read_to_string(&file).unwrap(), "draft");
    /// std::fs::write(&file, "final\n").unwrap();
    /// driver.handed_back(handoff, Ok(Some(0)));
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "final");
    /// ```
    pub fn edit_text(
        &mut self,
        text: &str,
        done: impl FnOnce(io::Result<String>, &mut Ctx) + 'static,
    ) {
        self.edit_text_as(text, "txt", done);
    }

    /// [`edit_text`](Self::edit_text) in a file ending `.extension`, so the
    /// editor knows what it is editing (`"md"`, `"toml"`, `"sh"`).
    pub fn edit_text_as(
        &mut self,
        text: &str,
        extension: &str,
        done: impl FnOnce(io::Result<String>, &mut Ctx) + 'static,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        // The extension is a name's end, never a path.
        let extension: String = extension
            .trim_start_matches('.')
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        // In this process's private temporary directory, made new.
        let file = match crate::temp::dir() {
            Ok(dir) => dir.join(format!("edit-{n}.{extension}")),
            Err(error) => return done(Err(error), self),
        };
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .and_then(|mut out| io::Write::write_all(&mut out, text.as_bytes()));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&file);
            crate::temp::tidy();
            return done(Err(error), self);
        }
        let mut editor = editor_command();
        editor.arg(&file);
        self.handoff_then(editor, move |ended, cx| {
            let edited = ended.and_then(|_| std::fs::read_to_string(&file));
            let _ = std::fs::remove_file(&file);
            crate::temp::tidy();
            done(edited, cx);
        });
    }

    /// Open a screen built by `build` over the current one, which is kept
    /// (its state, its focus) until this one is [popped](Self::pop). Like
    /// `App::new`'s closure, `build` may create signals and call
    /// [`every`]; the screen's timers stop when it closes.
    pub fn push(&mut self, build: impl FnOnce() -> Node + 'static) {
        self.nav.push(Nav::Push(Box::new(build)));
    }

    /// Open a modal: `build`'s node in a box `width` x `height` centred
    /// over the current screen, which stays visible below it. Sizes are
    /// cells ([`Size::Fixed`]), a share of the screen ([`Size::Percent`]),
    /// the content's ([`Size::Auto`]), or the whole screen
    /// ([`Size::Flex`]). Wrap the node in a [`panel`](crate::Node::panel)
    /// for a border, and bind Esc to [`pop`](Self::pop) to close it.
    pub fn modal(&mut self, width: Size, height: Size, build: impl FnOnce() -> Node + 'static) {
        self.modal_with(width, height, ModalOptions::default(), build);
    }

    /// A [`modal`](Self::modal) with a shadow or a backdrop, as `options`
    /// says.
    pub fn modal_with(
        &mut self,
        width: Size,
        height: Size,
        options: ModalOptions,
        build: impl FnOnce() -> Node + 'static,
    ) {
        self.nav
            .push(Nav::Modal(width, height, options, Box::new(build)));
    }

    /// Open a pop-up: `build`'s node in a box `width` x `height` next to the
    /// node `anchor` (a dropdown under a field, a menu beside a button),
    /// flipped to the other side when it would leave the screen. It takes
    /// the keys like a modal; Esc that nothing used, or a press outside it,
    /// closes it.
    pub fn popup(
        &mut self,
        anchor: impl Into<Anchor>,
        placement: Placement,
        width: Size,
        height: Size,
        build: impl FnOnce() -> Node + 'static,
    ) {
        self.popup_with(
            anchor,
            placement,
            width,
            height,
            ModalOptions::default(),
            build,
        );
    }

    /// A [`popup`](Self::popup) with a shadow or a backdrop, as `options`
    /// says.
    pub fn popup_with(
        &mut self,
        anchor: impl Into<Anchor>,
        placement: Placement,
        width: Size,
        height: Size,
        options: ModalOptions,
        build: impl FnOnce() -> Node + 'static,
    ) {
        self.nav.push(Nav::Popup(
            anchor.into(),
            placement,
            width,
            height,
            options,
            Box::new(build),
        ));
    }

    /// Open a pop-up placed from a point of the screen rather than next to
    /// a node: `origin` (a corner, an edge's middle, the centre, or below a
    /// rectangle), moved and sized by `offset`, and kept on the screen
    /// however large or far the offset (moved back inside, made smaller).
    /// It takes the keys like a modal; Esc that nothing used, or a press
    /// outside it, closes it. Yazi's input is at the top centre:
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::{Offset, Origin};
    ///
    /// let app = App::new(|| {
    ///     label("files").on_key("r", |cx| {
    ///         let name = signal("notes.txt".to_string());
    ///         cx.popup_at(Origin::TopCenter, Offset::new(0, 2, 20, 3), move || {
    ///             input(name).panel("Rename:")
    ///         })
    ///     })
    /// });
    /// let mut driver = app.driver(40, 8);
    /// driver.press("r");
    /// let top: String = driver.screen().plain()[2].chars().skip(10).take(20).collect();
    /// assert_eq!(top, "╭─ Rename: ────────╮");
    /// ```
    pub fn popup_at(
        &mut self,
        origin: Origin,
        offset: Offset,
        build: impl FnOnce() -> Node + 'static,
    ) {
        self.popup_at_with(origin, offset, ModalOptions::default(), build);
    }

    /// A [`popup_at`](Self::popup_at) with a shadow or a backdrop, as
    /// `options` says.
    pub fn popup_at_with(
        &mut self,
        origin: Origin,
        offset: Offset,
        options: ModalOptions,
        build: impl FnOnce() -> Node + 'static,
    ) {
        self.nav
            .push(Nav::PopupAt(origin, offset, options, Box::new(build)));
    }

    /// Open the command palette: every binding made with
    /// [`bind`](crate::Node::bind) (with a description) on the focused node
    /// and its ancestors, searched by name; the one picked runs as its key
    /// would. [`App::palette_key`] opens it from a key.
    pub fn palette(&mut self) {
        self.nav.push(Nav::Palette);
    }

    /// Open a palette of `provider`'s hits alone, as the palette's *Theme*
    /// command opens one of [`Themes`](crate::Themes): what it
    /// [discovers](crate::Provider::discover) at first, then what it finds
    /// as you type. The hit chosen runs once the palette closes.
    pub fn palette_of(&mut self, provider: impl crate::commands::Provider) {
        let prompt = match provider.name() {
            "" => "Command".to_string(),
            name => capitalized(name),
        };
        self.nav.push(Nav::PaletteOf(Rc::new(provider), prompt));
    }

    /// Open a palette of `actions` of your own over the current screen:
    /// [`action_overlay`](crate::action_overlay) in a modal titled
    /// `Actions`. It lists what `actions` returns as it changes, and runs
    /// `run` with the id of the one chosen, if it is still available.
    pub fn action_palette(
        &mut self,
        actions: impl Fn() -> Vec<crate::actions::Action> + 'static,
        run: impl FnMut(&str, &mut Ctx) + 'static,
    ) {
        self.modal(Size::Percent(60), Size::Percent(60), move || {
            crate::actions::action_overlay(actions, run).panel("Actions")
        });
    }

    /// The old name of [`palette`](Self::palette).
    #[deprecated(since = "0.0.3", note = "renamed to `palette`, to pair with `help`")]
    pub fn command_palette(&mut self) {
        self.palette();
    }

    /// Open the help: the same bindings, with their keys, searchable.
    /// [`App::help_key`] opens it from a key. Only bindings that apply now
    /// are listed ([`bind_when`](crate::Node::bind_when)); a row too long
    /// for the help wraps.
    pub fn help(&mut self) {
        self.help_with(crate::help::HelpOptions::new());
    }

    /// [`help`](Self::help) shown the way `options` say: its title, its
    /// key notation, its layout.
    pub fn help_with(&mut self, options: crate::help::HelpOptions) {
        self.nav.push(Nav::Help(options));
    }

    /// Put `text` on the clipboard, where the terminal lets an app (OSC 52)
    /// or the system's clipboard is reachable; a toast says so once it is
    /// there. A loop of your own gets it from
    /// [`Driver::take_copies`](crate::Driver::take_copies).
    pub fn copy(&mut self, text: impl Into<String>) {
        self.copies.push(text.into());
    }

    /// Show `markup` in a toast for three seconds, at the bottom right (or
    /// in the corner [`App::toasts_at`] names).
    pub fn toast(&mut self, markup: impl Into<String>) {
        self.toast_for(markup, Duration::from_secs(3));
    }

    /// Show `markup` in a toast for `duration`.
    pub fn toast_for(&mut self, markup: impl Into<String>, duration: Duration) {
        self.toasts.push((Note::plain(markup.into()), duration));
    }

    /// Show a notification for five seconds: a box with `title` (markup)
    /// on its top edge and `body` (markup, wrapped) inside, its border and
    /// title in the `level`'s style (the theme's `notify.info`,
    /// `notify.warn` or `notify.error`, else `accent`, `warn` or `bad`). It
    /// stacks with the toasts, in the corner [`App::toasts_at`] names, and
    /// is announced as `Warning: title: body`.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::{Corner, Level};
    ///
    /// let app = App::new(|| {
    ///     label("files").on_key("d", |cx| cx.notify(Level::Warn, "Trash", "3 files moved"))
    /// })
    /// .toasts_at(Corner::TopRight);
    /// let mut driver = app.driver(40, 6);
    /// driver.press("d");
    /// let rows = driver.screen().plain();
    /// assert!(rows[0].ends_with("╭─ Trash ───────╮ "));
    /// assert!(rows[1].ends_with("│ 3 files moved │ "));
    /// ```
    pub fn notify(&mut self, level: Level, title: impl Into<String>, body: impl Into<String>) {
        self.notify_for(level, title, body, Duration::from_secs(5));
    }

    /// [`notify`](Self::notify), shown for `duration`.
    pub fn notify_for(
        &mut self,
        level: Level,
        title: impl Into<String>,
        body: impl Into<String>,
        duration: Duration,
    ) {
        let note = Note::notice(level, title.into(), body.into());
        self.toasts.push((note, duration));
    }

    /// Show `notification`: [`notify`](Self::notify) with buttons under its
    /// body. A click on a button runs its action and dismisses the
    /// notification; a click anywhere else on it dismisses it too, as a
    /// click on any toast does.
    pub fn notify_with(&mut self, notification: crate::notify::Notification) {
        self.toasts.push(notification.into_note());
    }

    /// Dismiss every toast and notification shown now: what a key bound
    /// to close them calls.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     label("hi")
    ///         .on_key("t", |cx| cx.toast("Copied"))
    ///         .on_key("x", |cx| cx.dismiss_toasts())
    /// });
    /// let mut driver = app.driver(30, 5);
    /// driver.press("t");
    /// assert!(driver.find_text("Copied").is_some());
    /// driver.press("x");
    /// assert!(driver.find_text("Copied").is_none());
    /// ```
    pub fn dismiss_toasts(&mut self) {
        self.dismiss_toasts = true;
    }

    /// Say `text` to assistive technology (a screen reader through the
    /// app's [`Announcer`](crate::a11y::Announcer), a browser's live
    /// region) without showing anything: when it is idle, or at once if
    /// `urgent`. Toasts are announced already.
    pub fn announce(&mut self, text: impl Into<String>, urgent: bool) {
        self.announcements.push(crate::a11y::Announcement {
            text: text.into(),
            urgent,
        });
    }

    /// Move `value` to `to` over `duration`, eased: the signal is set on
    /// every frame until it gets there, so whatever reads it moves. A new
    /// animation of the same signal takes over from where it is.
    pub fn animate(&mut self, value: Signal<f64>, to: f64, duration: Duration, easing: Easing) {
        self.animations.push((value, to, duration, easing));
    }

    /// Where the mouse event being handled happened, on the screen: for a
    /// context menu or a pop-up at the pointer. `None` outside a mouse
    /// handler.
    pub fn pointer(&self) -> Option<(u16, u16)> {
        self.pointer
    }

    /// Close the top screen or modal, going back to the one below with the
    /// focus it had. Does nothing on the first screen.
    pub fn pop(&mut self) {
        self.nav.push(Nav::Pop);
    }

    /// Draw the nearest [maximizable](crate::Node::maximizable) node on
    /// the focus's path (the focused node itself, or a pane round it) over
    /// the whole screen, keeping its state and its focus. The rest of the
    /// tree keeps its state but does not draw; [`minimize`](Self::minimize)
    /// or Esc that nothing used restores it. Nothing when no node on the
    /// path is maximizable.
    pub fn maximize(&mut self) {
        self.nav.push(Nav::Maximize(None));
    }

    /// [`maximize`](Self::maximize) node `id`, maximizable or not.
    pub fn maximize_node(&mut self, id: NodeId) {
        self.nav.push(Nav::Maximize(Some(id)));
    }

    /// Restore the maximized node, if any: the layout is back, with the
    /// focus where it was.
    pub fn minimize(&mut self) {
        self.nav.push(Nav::Minimize);
    }

    /// Whether a node is maximized on the top screen (as it was when the
    /// handler was called).
    pub fn is_maximized(&self) -> bool {
        self.maximized
    }

    /// [`push`](Self::push) a screen that hands back a value: `then` is
    /// called with what the screen [dismisses](Self::dismiss) itself with,
    /// or `None` when it is popped otherwise (Esc on a pop-up, `cx.pop()`)
    /// or dismissed with a value of another type. A
    /// [`replace`](Self::replace) of the screen hands the call on to the
    /// screen that takes its place.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let picked = signal(0u32);
    ///     text!("picked {picked}").on_key("p", move |cx| {
    ///         cx.push_for::<u32>(
    ///             || label("pick").on_key("7", |cx| cx.dismiss(7u32)),
    ///             move |value, _| picked.set(value.unwrap_or(0)),
    ///         )
    ///     })
    /// });
    /// let mut driver = app.driver(10, 1);
    /// driver.press("p 7");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "picked 7");
    /// ```
    pub fn push_for<T: 'static>(
        &mut self,
        build: impl FnOnce() -> Node + 'static,
        then: impl FnOnce(Option<T>, &mut Ctx) + 'static,
    ) {
        self.nav.push(Nav::Push(Box::new(build)));
        self.nav.push(Nav::Then(on_close(then)));
    }

    /// A [`modal`](Self::modal) that hands back a value, as
    /// [`push_for`](Self::push_for) does.
    pub fn modal_for<T: 'static>(
        &mut self,
        width: Size,
        height: Size,
        build: impl FnOnce() -> Node + 'static,
        then: impl FnOnce(Option<T>, &mut Ctx) + 'static,
    ) {
        self.modal(width, height, build);
        self.nav.push(Nav::Then(on_close(then)));
    }

    /// Close the top screen as [`pop`](Self::pop) does, handing `value`
    /// to what opened it with [`push_for`](Self::push_for) or
    /// [`modal_for`](Self::modal_for). On a screen opened otherwise it is a
    /// plain pop.
    pub fn dismiss<T: 'static>(&mut self, value: T) {
        self.nav.push(Nav::Dismiss(Box::new(value)));
    }

    /// Show the stack of screens of mode `name` (an [`App::mode`], or
    /// [`DEFAULT_MODE`] for the one the app started with), building its
    /// first screen on first use. The stack left keeps its screens, their
    /// state and their focus, and comes back as it was; its timers do not
    /// fire while another mode shows (one that came due fires once on the
    /// way back, then goes on in step). An unknown name does nothing.
    pub fn switch_mode(&mut self, name: &str) {
        self.nav.push(Nav::SwitchMode(name.to_string()));
    }

    /// The mode showing when the handler was called ([`DEFAULT_MODE`] until
    /// a [`switch_mode`](Self::switch_mode)).
    pub fn mode(&self) -> String {
        self.mode.as_deref().unwrap_or(DEFAULT_MODE).to_string()
    }

    /// Save the screen as an SVG picture to `path` once the next frame is
    /// drawn, as Textual's `save_screenshot` does. A failure is a toast.
    /// The command palette's *Screenshot* does the same into the
    /// [screenshot directory](App::screenshot_dir).
    pub fn screenshot(&mut self, path: impl Into<std::path::PathBuf>) {
        self.screenshots.push(Some(path.into()));
    }

    /// A screenshot into the [screenshot directory](App::screenshot_dir),
    /// as the palette's *Screenshot* takes it.
    pub(crate) fn screenshot_to_dir(&mut self) {
        self.screenshots.push(None);
    }

    /// Set the subtitle a [`header`](crate::header) shows under the app's
    /// [title](App::title) while the screen this handler ran on is on top
    /// (each screen has its own, as Textual's `Screen.sub_title`).
    pub fn set_subtitle(&mut self, subtitle: impl Into<String>) {
        self.subtitle = Some(subtitle.into());
    }

    /// Show the [`key_panel`](crate::key_panel)s if they are hidden, or
    /// hide them.
    pub fn toggle_key_panel(&mut self) {
        if let Some(shown) = Runtime::current().key_panel.get() {
            shown.update(|on| *on = !*on);
        }
    }

    /// Replace the top screen with the one `build` makes.
    pub fn replace(&mut self, build: impl FnOnce() -> Node + 'static) {
        self.nav.push(Nav::Replace(Box::new(build)));
    }

    /// Switch the app to `theme`; everything is drawn again in it.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = Some(theme);
    }

    /// Switch the app to the built-in theme `name` ([`Theme::named`]):
    /// `nord`, `gruvbox`, `textual-light`, …; `false`, and no change, for a
    /// name it does not know.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     label("[accent]hi[/]").on_key("t", |cx| assert!(cx.set_theme_named("dracula")))
    /// });
    /// let mut driver = app.driver(4, 1);
    /// driver.press("t");
    /// let styled = intuituive::testing::styled(&driver);
    /// assert!(styled.contains("[#ff79c6]hi[/]"), "{styled}");
    /// ```
    pub fn set_theme_named(&mut self, name: &str) -> bool {
        match Theme::named(name) {
            Some(theme) => {
                self.set_theme(theme);
                true
            }
            None => false,
        }
    }

    /// End the app after this event.
    pub fn quit(&mut self) {
        self.quit = true;
    }

    /// Ring the terminal's bell (BEL), as Textual's `App.bell` does. A loop
    /// of your own counts them with [`Driver::take_bells`].
    pub fn bell(&mut self) {
        self.bells = self.bells.saturating_add(1);
    }

    /// Run the action called `name`, as a clickable span of markup
    /// (`[@click=name]…[/]`) does: the binding of the focused node or one
    /// above it whose [id](crate::Node::binding_id) or description is
    /// `name`, else one of the app's own: `quit`, `bell`, `help` and
    /// `palette` (each also with an `app.` before it, as Textual names
    /// them). An action not found, or one that cannot run now, does
    /// nothing.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let n = signal(0);
    ///     text!("{n}")
    ///         .bind("+", "Add one", move |_| n.update(|n| *n += 1))
    ///         .on_key("a", |cx| cx.run_action("Add one"))
    /// });
    /// let mut driver = app.driver(5, 1);
    /// driver.press("a");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "1");
    /// ```
    pub fn run_action(&mut self, name: &str) {
        self.nav.push(Nav::RunAction(name.to_string()));
    }

    /// End the app after this event with `value`, which
    /// [`App::run_for`] returns (and [`Driver::take_exit`] gives a loop of
    /// your own): the choice a picker was opened for.
    pub fn quit_with<T: 'static>(&mut self, value: T) {
        self.exit = Some(Box::new(value));
        self.quit = true;
    }

    /// End the app after this event with `error`, which [`App::run`] (and
    /// its kin) then returns, once the terminal is given back. An
    /// [`io::Error`] keeps its kind; anything else is
    /// [`io::ErrorKind::Other`].
    pub fn fail(&mut self, error: impl Into<Box<dyn std::error::Error + Send + Sync>>) {
        let error = match error.into().downcast::<io::Error>() {
            Ok(error) => *error,
            Err(other) => io::Error::other(other),
        };
        self.error = Some(error);
        self.quit = true;
    }

    /// Print console `markup` above the app: inline, into the terminal's
    /// scrollback above the app's rows, which move down (ratatui's
    /// `insert_before`); full-screen, once the app ends and the terminal
    /// is back. A loop of your own takes them with
    /// [`Driver::take_printed`].
    pub fn print_above(&mut self, markup: impl Into<String>) {
        self.printed.push(markup.into());
    }

    /// Move the focus to the next focusable node.
    pub fn focus_next(&mut self) {
        self.move_focus_to(FocusMove::Next);
    }

    /// Move the focus to the previous focusable node.
    pub fn focus_previous(&mut self) {
        self.move_focus_to(FocusMove::Previous);
    }

    /// Ask for a focus move, after the screens opened or closed so far.
    fn move_focus_to(&mut self, to: FocusMove) {
        self.focus = Some(to);
        self.focus_after = self.nav.len();
    }

    /// Focus the node with `id`.
    pub fn focus(&mut self, id: NodeId) {
        self.move_focus_to(FocusMove::To(id));
    }

    /// Focus the first node inside the node with `id` that takes the focus
    /// (the node itself, if it does and holds none): now, or once it is
    /// built and laid out, when it is a page a [`switch`](crate::switch)
    /// shows from the next frame, a [`keyed`](crate::keyed) child about to
    /// be rebuilt, or a search box shown by a signal. A
    /// [focus scope](crate::Node::focus_scope) gives the focus back to the
    /// node inside it that had it last. Moving the focus again before then
    /// (a key, a click, [`focus`](Self::focus)) drops the wait.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let page = signal(0usize);
    ///     let pages = switch(move || page.get(), |page| match page {
    ///         0 => label("start").focusable().name("start"),
    ///         _ => column([label("title"), label("field").focusable().name("field")]),
    ///     });
    ///     let id = pages.id();
    ///     pages.on_key("n", move |cx| {
    ///         page.set(1);
    ///         cx.focus_within(id);
    ///     })
    /// });
    /// let mut driver = app.driver(10, 2);
    /// driver.press("n");
    /// driver.assert_focused("field");
    /// ```
    pub fn focus_within(&mut self, id: NodeId) {
        self.move_focus_to(FocusMove::Within(id));
    }

    /// Move the focus to the neighbour on the `direction` side of the
    /// focused node, by where they were drawn last: the nearest focusable
    /// node wholly on that side, the one sharing more of its edge first
    /// (see [`neighbour`](crate::focus::neighbour)). With the focus inside a
    /// [focus scope](crate::Node::focus_scope), it moves between scopes
    /// instead, each giving the focus back to the node inside it that had
    /// it last: panes on a dashboard, tiles of a map, a grid of cards.
    /// Nothing on that side: the focus stays.
    /// [`Node::bind_directional_focus`](crate::Node::bind_directional_focus)
    /// binds keys to it.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::focus::Direction;
    ///
    /// let app = App::new(|| {
    ///     column([
    ///         row([label("a").focusable().name("a"), label("b").focusable().name("b")]),
    ///         label("c").focusable().name("c"),
    ///     ])
    ///     .on_key("ctrl+right", |cx| cx.focus_direction(Direction::Right))
    ///     .on_key("ctrl+down", |cx| cx.focus_direction(Direction::Down))
    /// });
    /// let mut driver = app.driver(10, 2);
    /// driver.press("ctrl+right");
    /// driver.assert_focused("b");
    /// driver.press("ctrl+down");
    /// driver.assert_focused("c");
    /// ```
    pub fn focus_direction(&mut self, direction: crate::focus::Direction) {
        self.move_focus_to(FocusMove::Toward(direction));
    }

    /// Move the focus to the next [focus scope](crate::Node::focus_scope)
    /// in the tree, after the one that has it (the first, from outside
    /// any): to the node inside it that had the focus last, else its first
    /// focusable node. After the last scope, the first. Slumber's and
    /// lazygit's Tab between panes, where Tab inside a pane moves between
    /// its fields.
    pub fn focus_next_scope(&mut self) {
        self.move_focus_to(FocusMove::Scope(true));
    }

    /// [`focus_next_scope`](Self::focus_next_scope) the other way round.
    pub fn focus_previous_scope(&mut self) {
        self.move_focus_to(FocusMove::Scope(false));
    }

    /// A handle for other threads (see [`Proxy`]).
    pub fn proxy(&self) -> Proxy {
        self.proxy.clone()
    }
}

/// `screen` as an SVG titled `title`, with `ground`'s colours as the
/// terminal's own where the theme paints them.
pub(crate) fn svg_of(screen: &Screen, ground: Option<&Style>, title: &str) -> String {
    let mut theme = rich::terminal_theme::SVG_EXPORT_THEME;
    if let Some(ground) = ground {
        if let Some(rgb) = ground.bgcolor().and_then(rich::Color::get_truecolor) {
            theme.background = rgb;
        }
        if let Some(rgb) = ground.color().and_then(rich::Color::get_truecolor) {
            theme.foreground = rgb;
        }
    }
    screen.to_svg(
        &rich_ext::frame::SvgOptions::default()
            .title(title)
            .theme(&theme),
    )
}

/// Why a theme file could not be used ([`Theme::with_config`],
/// [`Theme::load`]): it could not be read (an `io::Error` is the
/// [`source`](std::error::Error::source)), or it is not rich's theme format
/// (rich's error is). The message names the file, when there is one.
///
/// ```
/// use std::error::Error;
/// use intuituive::Theme;
///
/// let error = Theme::dark().with_config("[styles]\nbad = not-a-colour\n").unwrap_err();
/// assert_eq!(error.to_string(), "not a theme file");
/// assert!(error.source().is_some());
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub struct ThemeError {
    path: Option<std::path::PathBuf>,
    source: Box<dyn std::error::Error + Send + Sync + 'static>,
}

impl ThemeError {
    /// The file it was read from, for [`Theme::load`].
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }
}

impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let unread = self.source.is::<io::Error>();
        match (&self.path, unread) {
            (Some(path), true) => write!(f, "the theme file {} could not be read", path.display()),
            (Some(path), false) => write!(f, "{} is not a theme file", path.display()),
            (None, _) => f.write_str("not a theme file"),
        }
    }
}

impl std::error::Error for ThemeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.source)
    }
}

/// The app's look: the styles of the parts the framework draws (borders,
/// the focused border, panel titles), and named styles for markup.
///
/// The default is the design language's dark theme
/// ([`tide_dark`](Self::tide_dark)); [`tide_light`](Self::tide_light) is
/// its light one, and each has a form for 256 colours, for 16 and for
/// none, which the app picks by what its console shows
/// ([`for_colors`](Self::for_colors)).
///
/// Every named style works in console markup: `[accent]…[/]`. Every
/// built-in theme defines the [roles](crate::design::Role) (`primary`,
/// `muted`, `success`, `surface`, `selection`, …), which is what app code
/// names. The older names stay as other names for them: `good` is
/// `success`, `warn` is `warning`, `bad` is `error` in bold and
/// `selected` is `selection` (a [`list`](crate::list)'s selected row).
/// The framework's own are `border`, `border.focused` and `title`, and one
/// per component part (`button.primary`, `tabs.selected`, `tooltip`, …),
/// so an app restyles by name and switches themes at run time with
/// [`Ctx::set_theme`].
///
/// ```
/// use intuituive::prelude::*;
///
/// let theme = Theme::light().style("brand", rich::Style::parse("bold magenta").unwrap());
/// assert!(theme.styles.iter().any(|(name, _)| name == "brand"));
/// let app = App::new(|| label("[brand]intuiTUIve[/]")).theme(theme);
/// # drop(app);
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Theme {
    /// A border's style, where no node sets one.
    pub border: Style,
    /// The focused node's border.
    pub border_focused: Style,
    /// A panel's title.
    pub title: Style,
    /// Named styles for markup, in addition to rich's defaults.
    pub styles: Vec<(String, Style)>,
    /// What it sets besides styles: the painted ground, the selection's
    /// bar, the default paddings.
    pub(crate) look: crate::design::Look,
    /// Its forms for consoles of fewer colours.
    forms: Option<std::sync::Arc<Forms>>,
}

/// A theme's forms for consoles that show fewer colours than it is
/// written in.
#[derive(Debug)]
struct Forms {
    /// For 256 colours.
    eight_bit: Theme,
    /// For the terminal's 16.
    standard: Theme,
    /// For none.
    none: Theme,
    /// The true-colour theme as it was built: what an app changed since
    /// (a style added, a border restyled) is the difference from this,
    /// and goes over whichever form is drawn.
    base: Theme,
}

impl Default for Theme {
    /// The design language's dark theme: [`Theme::tide_dark`].
    fn default() -> Self {
        Theme::tide_dark()
    }
}

/// The environment variable naming the theme a headless
/// [`driver`](App::driver) draws an app in when its code sets none: a
/// [built-in theme's name](Theme::named). A test suite written against
/// one look pins it with this (`INTUITUIVE_TEST_THEME=dark` is the
/// 16-colour preset every release before 0.1.1 drew in), and keeps its
/// expectations when the default look changes. An app run on a terminal
/// never reads it.
pub const TEST_THEME_VAR: &str = "INTUITUIVE_TEST_THEME";

/// The environment variable naming the theme an app run on a terminal
/// draws in when its code sets none: a [built-in theme's name](Theme::named)
/// (`INTUITUIVE_THEME=tide-light` on a light terminal).
pub const THEME_VAR: &str = "INTUITUIVE_THEME";

/// The environment variable saying how many colours the terminal shows,
/// for an app run on a terminal without a [console](App::console) of its
/// own: `truecolor`, `256`, `16` or `none`. Without it true colour is
/// assumed unless the environment says less (a `TERM` of 16 colours,
/// Apple's Terminal).
pub const COLORS_VAR: &str = "INTUITUIVE_COLORS";

fn style(definition: &str) -> Style {
    Style::parse(definition).expect("a built-in style parses")
}

/// Whether the background is dark: by the colour the terminal answered
/// (`asked`) when it did, else by `COLORFGBG`'s value, else unknown.
fn dark_from(asked: Option<(u8, u8, u8)>, colorfgbg: Option<&str>) -> Option<bool> {
    match asked {
        Some(colour) => Some(dark_colour(colour)),
        None => colorfgbg.and_then(dark_of_colorfgbg),
    }
}

/// Whether an 8-bit colour is darker than mid grey, by its luma.
fn dark_colour((r, g, b): (u8, u8, u8)) -> bool {
    let luma = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
    luma < 127.5
}

/// Whether a `COLORFGBG` value (`fg;bg` or `fg;default;bg`, colour
/// numbers of the 16) names a dark background: white (7) and the bright
/// colours but bright black are light.
fn dark_of_colorfgbg(value: &str) -> Option<bool> {
    let background: u8 = value.rsplit(';').next()?.trim().parse().ok()?;
    match background {
        0..=6 | 8 => Some(true),
        7 | 9..=15 => Some(false),
        _ => None,
    }
}

impl Theme {
    /// This theme with borders drawn in `style`.
    #[must_use]
    pub fn border(mut self, style: Style) -> Theme {
        self.border = style;
        self
    }

    /// This theme with the focused border drawn in `style`.
    #[must_use]
    pub fn border_focused(mut self, style: Style) -> Theme {
        self.border_focused = style;
        self
    }

    /// This theme with panel titles drawn in `style`.
    #[must_use]
    pub fn title(mut self, style: Style) -> Theme {
        self.title = style;
        self
    }

    /// This theme with `styles` as its named styles, in place of its own
    /// ([`style`](Self::style) adds one).
    #[must_use]
    pub fn styles(mut self, styles: Vec<(String, Style)>) -> Theme {
        self.styles = styles;
        self
    }

    fn preset(border: &str, focused: &str, names: &[(&str, &str)]) -> Theme {
        Theme {
            border: style(border),
            border_focused: style(focused),
            title: style("bold"),
            styles: names
                .iter()
                .copied()
                // The preset's own first: a later style of a name wins
                // only where it is looked up through the console.
                .chain(
                    Theme::PRESET_PARTS
                        .iter()
                        .copied()
                        .filter(|(part, _)| !names.iter().any(|(name, _)| name == part)),
                )
                .map(|(name, definition)| (name.to_string(), style(definition)))
                .collect(),
            look: crate::design::Look::CLASSIC,
            forms: None,
        }
    }

    /// The styles of `roles` this theme does not name yet, added: the
    /// presets' way to the roles, their own faces kept (a selected row
    /// stays as `selected` has it).
    fn with_roles_under(mut self, roles: &crate::design::Roles) -> Theme {
        let own = |theme: &Theme, name: &str| {
            theme
                .styles
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, style)| style.clone())
        };
        for (role, older) in [
            (Role::Selection, "selected"),
            (Role::SelectionBlur, "selected"),
            (Role::Success, "good"),
            (Role::Warning, "warn"),
            (Role::Error, "bad"),
        ] {
            if let Some(style) = own(&self, older) {
                self.styles.push((role.name().to_string(), style));
            }
        }
        // (Not `shadow`: a preset leaves it to a panel's own shadow kind,
        // and a theme over it may name it.)
        for role in Role::ALL.into_iter().filter(|role| *role != Role::Shadow) {
            if own(&self, role.name()).is_none() {
                let style = match role {
                    Role::Border => self.border.clone(),
                    Role::Focus => self.border_focused.clone(),
                    _ => style(&roles.definition(role)),
                };
                self.styles.push((role.name().to_string(), style));
            }
        }
        self
    }

    /// The design language's dark theme, "Tide": the default. Grounds
    /// that step up from the page (`background`, `surface`, `panel`,
    /// `boost`), blue for the focus, links and the one main action, amber
    /// for keys, and a selection that is a tinted ground under a bar,
    /// never reverse video. A full-screen app paints its `background`
    /// under everything ([`ground`](Self::ground) turns that off).
    ///
    /// It has a form for each colour depth, and the app draws in the one
    /// its console shows ([`for_colors`](Self::for_colors)): the 256
    /// colours of an xterm palette, each role an entry chosen for it; the
    /// terminal's 16, where the grounds are the terminal's own; and none,
    /// which is [`mono`](Self::mono).
    ///
    /// ```
    /// use intuituive::design::{Role, contrast};
    /// use intuituive::Theme;
    ///
    /// let theme = Theme::tide_dark();
    /// let text = theme.role(Role::Text);
    /// let page = theme.role(Role::Background);
    /// let ratio = contrast(text.color().unwrap(), page.bgcolor().unwrap()).unwrap();
    /// assert!(ratio > 7.0);
    /// ```
    pub fn tide_dark() -> Theme {
        Theme::tide(true)
    }

    /// The design language's light theme: the same roles as
    /// [`tide_dark`](Self::tide_dark), designed for a light ground rather
    /// than inverted, with its own forms for 256 and 16 colours.
    pub fn tide_light() -> Theme {
        Theme::tide(false)
    }

    fn tide(dark: bool) -> Theme {
        use crate::design::{Look, Roles};
        let look = Look {
            dark: Some(dark),
            ansi: Some(false),
            ..Look::TIDE
        };
        let build = |roles: &Roles| {
            Theme::from_palette_only(&crate::Palette::of_roles(roles, dark)).with_roles(roles, look)
        };
        let mut theme = build(&Roles::tide(dark));
        let mut eight_bit = build(&Roles::tide_256(dark));
        for (_, style) in &mut eight_bit.styles {
            *style = crate::design::style_256(style);
        }
        eight_bit.border = crate::design::style_256(&eight_bit.border);
        eight_bit.border_focused = crate::design::style_256(&eight_bit.border_focused);
        // In 16 colours there is no ground to paint: the terminal's own.
        let sixteen = Look {
            ground: false,
            ansi: Some(true),
            ..look
        };
        let ansi = crate::Palette::named(if dark { "ansi-dark" } else { "ansi-light" })
            .expect("a built-in palette");
        let standard = Theme::from_palette_only(&ansi).with_roles(&Roles::tide_16(dark), sixteen);
        let mut none = Theme::mono();
        none.look = Look {
            dark: Some(dark),
            ..none.look
        };
        let base = theme.clone();
        theme.forms = Some(std::sync::Arc::new(Forms {
            eight_bit,
            standard,
            none,
            base,
        }));
        theme
    }

    /// The styles of `roles` over this theme's, and its borders from
    /// them.
    fn with_roles(mut self, roles: &crate::design::Roles, look: crate::design::Look) -> Theme {
        for (name, definition) in roles.styles() {
            self.styles.retain(|(n, _)| *n != name);
            self.styles.push((name, style(&definition)));
        }
        self.border = style(&roles.definition(Role::Border));
        self.border_focused = style(&roles.definition(Role::Focus));
        // An unfocused panel's title is text, not the border's quiet
        // colour; the focused one takes the focus colour with the border.
        self.title = style("bold").combine(&style(&roles.definition(Role::Text)));
        let focused = style("bold").combine(&style(&roles.definition(Role::Focus)));
        self.styles
            .retain(|(n, _)| n != "title.focused" && n != POPUP_TITLE);
        self.styles
            .push(("title.focused".to_string(), focused.clone()));
        self.styles.push((POPUP_TITLE.to_string(), focused));
        self.look = look;
        self
    }

    /// The form of this theme for a console that shows `colors`: itself
    /// for true colour, or where it has no other form (a theme
    /// [from a palette](Self::from_palette), a preset); for the design
    /// language's themes, their 256-colour form, their 16-colour form, or
    /// [`mono`](Self::mono) for a console without colour. An app picks
    /// the form itself, from its [console](App::console).
    ///
    /// ```
    /// use intuituive::design::Role;
    /// use intuituive::Theme;
    /// use rich::ColorSystem;
    ///
    /// let theme = Theme::tide_dark();
    /// let page = |theme: &Theme| theme.role(Role::Background).bgcolor().cloned();
    /// assert_eq!(page(&theme).unwrap().name, "#0f131a");
    /// let low = theme.for_colors(Some(ColorSystem::EightBit));
    /// assert_eq!(page(&low).unwrap().name, "color(233)");
    /// // In 16 colours the page is the terminal's own background.
    /// assert!(page(&theme.for_colors(Some(ColorSystem::Standard))).is_none());
    /// ```
    #[must_use]
    pub fn for_colors(&self, colors: Option<ColorSystem>) -> Theme {
        let Some(forms) = &self.forms else {
            return self.clone();
        };
        let mut form = match colors {
            Some(ColorSystem::EightBit) => forms.eight_bit.clone(),
            Some(ColorSystem::Standard | ColorSystem::Windows) => forms.standard.clone(),
            None => forms.none.clone(),
            // True colour, and whatever a later rich adds above it.
            Some(_) => return self.clone(),
        };
        // What the app made of the theme since it was built goes over the
        // form: styles it added or changed ([`style`](Self::style), a
        // theme file), ones it took away, and the border and title.
        let base = &forms.base;
        let named = |theme: &Theme, name: &str| {
            theme
                .styles
                .iter()
                .rev()
                .find(|(n, _)| n == name)
                .map(|(_, style)| style.clone())
        };
        for (name, style) in &self.styles {
            if named(base, name).as_ref() != Some(style) {
                form.styles.retain(|(n, _)| n != name);
                form.styles.push((name.clone(), style.clone()));
            }
        }
        for (name, _) in &base.styles {
            if named(self, name).is_none() {
                form.styles.retain(|(n, _)| n != name);
            }
        }
        if self.border != base.border {
            form.border = self.border.clone();
        }
        if self.border_focused != base.border_focused {
            form.border_focused = self.border_focused.clone();
        }
        if self.title != base.title {
            form.title = self.title.clone();
        }
        form
    }

    /// The style of `role`: the theme's style of the role's
    /// [name](crate::design::Role::name) (none set, in a theme made by
    /// hand that leaves it out).
    pub fn role(&self, role: Role) -> Style {
        match role {
            Role::Border if !self.styles.iter().any(|(n, _)| n == "border") => self.border.clone(),
            _ => self.named_style(role.name(), role.name()),
        }
    }

    /// This theme painting its `screen` style's colours under every cell
    /// of a full-screen app (`true`), or leaving the terminal's own
    /// (`false`). The design language's themes and the themes
    /// [from a palette](Self::from_palette) paint; the presets and the
    /// 16-colour forms do not. An [inline](App::inline) app never does.
    #[must_use]
    pub fn ground(mut self, paint: bool) -> Theme {
        self.look.ground = paint;
        if let Some(forms) = &mut self.forms {
            let mut changed = Forms {
                eight_bit: forms.eight_bit.clone(),
                standard: forms.standard.clone(),
                none: forms.none.clone(),
                base: forms.base.clone(),
            };
            changed.eight_bit.look.ground = paint;
            *forms = std::sync::Arc::new(changed);
        }
        self
    }

    /// The colours painted under every cell: the `screen` style's, when
    /// the theme paints its ground.
    pub(crate) fn painted_ground(&self) -> Option<Style> {
        if !self.look.ground {
            return None;
        }
        let screen = self.styles.iter().find(|(n, _)| n == "screen")?.1.clone();
        (screen.color().is_some() || screen.bgcolor().is_some()).then_some(screen)
    }

    // roles-guard: begin (the 16-colour presets are tables of colours)
    // roles-guard: begin (the 16-colour presets are tables of colours)
    /// What the built-in components' parts are drawn in by the presets:
    /// the values their code fell back on before it named roles, so the
    /// presets draw as they always did.
    const PRESET_PARTS: [(&'static str, &'static str); 31] = [
        ("hint.typed", "dim black on yellow"),
        ("selected.range", "on grey30"),
        ("highlight", "bold black on yellow"),
        ("find.match", "black on yellow"),
        ("find.current", "bold black on bright_yellow"),
        ("status_bar.gauge", "black on green"),
        ("status_bar.gauge.rest", "white on bright_black"),
        ("marker.selected", "on yellow"),
        ("marker.visual", "on cyan"),
        ("marker.unset", "on red"),
        ("inspector.selected", "reverse magenta"),
        ("inspector.cursor", "reverse yellow"),
        ("inspector.flash", "on dark_green"),
        ("completion", "on grey23"),
        ("text_area.search", "black on yellow"),
        ("text_area.search.current", "bold black on bright_yellow"),
        ("progress.bar", "magenta"),
        ("progress.track", "grey23"),
        ("scrollbar", "bright_black"),
        ("scrollbar.thumb", "white"),
        ("scrollbar.arrow", "bright_black"),
        ("tabs.divider", "bright_black"),
        ("split.divider", "bright_black"),
        ("menu.separator", "bright_black"),
        ("key_hints.disabled", "bright_black"),
        ("diff.cursor", "bold bright_cyan"),
        ("steps.done", "green"),
        ("steps.failed", "bold red"),
        ("input.error", "red"),
        ("panel.shadow", "grey35"),
        ("shadow.dim", "on grey15"),
    ];

    /// For dark terminals: the 16-colour preset, the default before the
    /// design language's ([`tide_dark`](Self::tide_dark)).
    pub fn dark() -> Theme {
        Theme::preset(
            "blue",
            "bright_cyan",
            &[
                ("accent", "bright_cyan"),
                ("muted", "dim"),
                ("good", "green"),
                ("warn", "yellow"),
                ("bad", "bold red"),
                ("selected", "reverse"),
                // The stock buttons' faces; with the focus, `bold reverse`
                // over them unless `button.focus` says otherwise.
                ("button", "white on grey30"),
                ("button.primary", "black on cyan"),
                ("button.danger", "white on red3"),
                ("button.success", "black on green3"),
                ("button.warning", "black on yellow"),
            ],
        )
        .with_roles_under(&crate::design::Roles::tide_16(true))
    }

    /// Whether its colours are all the terminal's own (none truecolour),
    /// as a stylesheet's `:ansi` reads it: the dark, light and mono
    /// presets, and a palette's theme from terminal colours.
    pub(crate) fn is_ansi(&self) -> bool {
        if let Some(ansi) = self.look.ansi {
            return ansi;
        }
        let ansi = |color: Option<&rich::Color>| {
            color.is_none_or(|c| c.kind != rich::color::ColorType::Truecolor)
        };
        [&self.border, &self.border_focused, &self.title]
            .into_iter()
            .chain(self.styles.iter().map(|(_, style)| style))
            .all(|style| ansi(style.color()) && ansi(style.bgcolor()))
    }

    /// Whether it is for a dark terminal, as a stylesheet's `:dark` and
    /// `:light` read it: by the background its `screen` style (a theme
    /// [from a palette](Self::from_palette)) or its `button` style gives,
    /// dark when neither says.
    pub(crate) fn is_dark(&self) -> bool {
        if let Some(dark) = self.look.dark {
            return dark;
        }
        let ground = |name: &str| {
            self.styles
                .iter()
                .find(|(n, _)| n == name)
                .and_then(|(_, style)| style.bgcolor())
                .and_then(rich::Color::get_truecolor)
        };
        match ground("screen").or_else(|| ground("button")) {
            Some(rgb) => {
                let luma = 0.299 * f64::from(rgb.red)
                    + 0.587 * f64::from(rgb.green)
                    + 0.114 * f64::from(rgb.blue);
                luma < 128.0
            }
            None => true,
        }
    }

    /// For light terminals.
    pub fn light() -> Theme {
        Theme::preset(
            "grey50",
            "blue",
            &[
                ("accent", "blue"),
                ("muted", "grey42"),
                ("good", "green4"),
                ("warn", "dark_orange3"),
                ("bad", "bold red3"),
                ("selected", "reverse"),
                ("button", "black on grey82"),
                ("button.primary", "white on blue"),
                ("button.danger", "white on red3"),
                ("button.success", "white on green4"),
                ("button.warning", "black on dark_orange"),
            ],
        )
        .with_roles_under(&crate::design::Roles::tide_16(false))
    }

    /// Without colour: emphasis only.
    pub fn mono() -> Theme {
        Theme::preset(
            "dim",
            "bold",
            &[
                ("accent", "bold"),
                ("muted", "dim"),
                ("good", "bold"),
                ("warn", "underline"),
                ("bad", "bold reverse"),
                ("selected", "reverse"),
                ("button", "reverse"),
                ("button.focus", "bold underline"),
                ("button.primary", "bold reverse"),
                ("button.danger", "bold reverse"),
                ("button.success", "bold reverse"),
                ("button.warning", "bold reverse"),
            ],
        )
        .with_roles_under(&crate::design::Roles::mono())
    }
    // roles-guard: end

    /// A theme generated from `palette`'s semantic colours, as Textual's
    /// `ColorSystem` generates them (see [`Palette`](crate::Palette)).
    ///
    /// Every generated colour is a named style, by Textual's name: a
    /// foreground (`primary`, `primary-lighten-2`, `text-primary`,
    /// `primary-muted`, `text-muted`, `border`, …) or, for the grounds,
    /// a background (`background`, `surface`, `panel`, `boost`, their
    /// shades, `primary-background`, `surface-active`, …). So they work in
    /// markup (`[primary-muted]…[/]`, `[text on surface]`) and as `$name`
    /// in a stylesheet (`background: $surface;`). The names the presets
    /// have come from the palette too, so an app written for them follows:
    /// `accent` is the accent colour, `muted` is `text-muted`, `good`,
    /// `warn` and `bad` are `text-success`, `text-warning` and bold
    /// `text-error`, `selected` is the block cursor (bold text on
    /// `block-cursor-background`), the buttons sit on the panel, primary
    /// and error colours, `border.focused` is `border` and `border` the
    /// foreground at 38%. `screen` is the foreground on the background:
    /// `.style("screen")` on the root paints the whole screen in it.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::Palette;
    /// use rich::Color;
    ///
    /// let palette = Palette::new(Color::parse("#0178D4").unwrap())
    ///     .accent(Color::parse("#ffa62b").unwrap())
    ///     .dark(true);
    /// let app = App::new(|| label("[primary-muted]hi[/] [accent]there[/]"))
    ///     .theme(Theme::from_palette(palette));
    /// let mut driver = app.driver(10, 1);
    /// driver.settle();
    /// let styled = intuituive::testing::styled(&driver);
    /// assert!(styled.contains("[#0c304c]hi[/]"), "{styled}");
    /// ```
    pub fn from_palette(palette: crate::Palette) -> Theme {
        let theme = Theme::from_palette_only(&palette);
        let dark = palette.is_dark();
        match palette.roles() {
            // The design language's look, in the palette's colours.
            Some(roles) => theme.with_roles(
                &roles,
                crate::design::Look {
                    dark: Some(dark),
                    ansi: Some(false),
                    ..crate::design::Look::TIDE
                },
            ),
            // Terminal colours have no shades to step the grounds with:
            // the presets' look.
            None => {
                let mut theme = theme.with_roles_under(&crate::design::Roles::tide_16(dark));
                theme.look.dark = Some(dark);
                theme
            }
        }
    }

    /// The palette's generated colours as styles, with the presets' names
    /// from them.
    fn from_palette_only(palette: &crate::Palette) -> Theme {
        let solid = palette.solid();
        let color = |name: &str| -> String {
            solid
                .iter()
                .find(|(n, _, _)| n == name)
                .map(|(_, c, dim)| if *dim { format!("dim {c}") } else { c.clone() })
                .expect("a generated colour")
        };
        let mut styles: Vec<(String, Style)> = solid
            .iter()
            .map(|(name, c, dim)| {
                let definition = if crate::palette::is_ground(name) {
                    format!("on {c}")
                } else if *dim {
                    format!("dim {c}")
                } else {
                    c.clone()
                };
                (name.clone(), style(&definition))
            })
            .collect();
        let ansi = palette.colors().iter().all(|(_, c)| !c.starts_with('#'));
        let preset = if palette.is_dark() {
            Theme::dark()
        } else {
            Theme::light()
        };
        let mut named = vec![
            ("muted".to_string(), color("text-muted")),
            ("good".to_string(), color("text-success")),
            ("warn".to_string(), color("text-warning")),
            ("bad".to_string(), format!("bold {}", color("text-error"))),
            (
                "screen".to_string(),
                format!("{} on {}", color("foreground"), color("background")),
            ),
        ];
        if ansi {
            // Terminal colours have no shades to build faces from: the
            // presets' faces, which use terminal colours too.
            for name in [
                "selected",
                "button",
                "button.primary",
                "button.danger",
                "button.success",
                "button.warning",
            ] {
                if let Some((_, s)) = preset.styles.iter().find(|(n, _)| n == name) {
                    styles.push((name.to_string(), s.clone()));
                }
            }
        } else {
            let on = |name: &str| {
                format!(
                    "{} on {}",
                    crate::palette::contrast_on(&color(name)),
                    color(name)
                )
            };
            named.extend([
                (
                    "selected".to_string(),
                    format!(
                        "bold {} on {}",
                        color("text"),
                        color("block-cursor-background")
                    ),
                ),
                (
                    "button".to_string(),
                    format!("{} on {}", color("text"), color("panel-lighten-1")),
                ),
                ("button.primary".to_string(), on("primary")),
                ("button.danger".to_string(), on("error")),
                ("button.success".to_string(), on("success")),
                ("button.warning".to_string(), on("warning")),
                (
                    "tooltip".to_string(),
                    format!("{} on {}", color("text"), color("panel")),
                ),
            ]);
        }
        let mut theme = Theme {
            border: style(&color("foreground-disabled")),
            border_focused: style(&color("border")),
            title: style("bold"),
            styles: Vec::new(),
            look: crate::design::Look::CLASSIC,
            forms: None,
        };
        for (name, definition) in named {
            styles.retain(|(n, _)| *n != name);
            styles.push((name, style(&definition)));
        }
        theme.styles = styles;
        theme
    }

    /// The built-in theme `name`: `tide-dark` or `tide-light` (the design
    /// language's, the default and its light one), `dark`, `light` or
    /// `mono` (the 16-colour presets), or one of Textual's themes made
    /// [from its palette](Self::from_palette) (`textual-dark`, `nord`,
    /// `gruvbox`, `dracula`, `tokyo-night`, …; see
    /// [`Palette::named`](crate::Palette::named)).
    ///
    /// ```
    /// use intuituive::Theme;
    ///
    /// assert!(Theme::named("nord").is_some());
    /// assert!(Theme::named("no-such-theme").is_none());
    /// assert_eq!(
    ///     Theme::builtin_names()[..5],
    ///     ["tide-dark", "tide-light", "dark", "light", "mono"]
    /// );
    /// ```
    pub fn named(name: &str) -> Option<Theme> {
        match name {
            "tide-dark" => Some(Theme::tide_dark()),
            "tide-light" => Some(Theme::tide_light()),
            "dark" => Some(Theme::dark()),
            "light" => Some(Theme::light()),
            "mono" => Some(Theme::mono()),
            _ => crate::Palette::named(name).map(Theme::from_palette),
        }
    }

    /// The theme a user asked for by `name` in a setting or a flag: a
    /// [built-in theme's name](Self::named), or `auto`, the design
    /// language's theme for the terminal's background
    /// ([`terminal_is_dark`](Self::terminal_is_dark): `tide-light` on a
    /// light one, `tide-dark` otherwise). `None` for a name no theme has.
    ///
    /// ```
    /// use intuituive::Theme;
    ///
    /// assert!(Theme::chosen("auto").is_some());
    /// assert!(Theme::chosen("tide-light").is_some());
    /// assert!(Theme::chosen("no-such-theme").is_none());
    /// ```
    pub fn chosen(name: &str) -> Option<Theme> {
        match name.trim() {
            "auto" => Some(Theme::auto_for(Theme::terminal_is_dark())),
            name => Theme::named(name),
        }
    }

    /// Whether [`chosen`](Self::chosen) knows `name`, without asking the
    /// terminal anything: for checking a setting as it is read.
    pub fn is_choice(name: &str) -> bool {
        name.trim() == "auto" || Theme::named(name.trim()).is_some()
    }

    /// `auto`'s theme for a background that is dark, light or unknown:
    /// the light theme only on a background known to be light.
    fn auto_for(dark: Option<bool>) -> Theme {
        if dark == Some(false) {
            Theme::tide_light()
        } else {
            Theme::tide_dark()
        }
    }

    /// Whether the terminal's background is dark, where the terminal says.
    /// For an app that owns the terminal, before it runs:
    ///
    /// 1. the terminal is asked for its background colour (`OSC 11`,
    ///    through [`rich_interact::terminal_background`]) when standard
    ///    input and output are a terminal, and given a fifth of a second
    ///    to answer; a colour darker than mid grey is dark;
    /// 2. else the `COLORFGBG` variable some terminals set (`15;0`, the
    ///    text's and the background's colour numbers);
    /// 3. else `None`: nothing says, and [`chosen`](Self::chosen)'s `auto`
    ///    then takes the dark theme.
    pub fn terminal_is_dark() -> Option<bool> {
        dark_from(
            rich_interact::terminal_background(),
            std::env::var("COLORFGBG").ok().as_deref(),
        )
    }

    /// The names [`named`](Self::named) knows: the design language's
    /// themes, the presets, then Textual's themes in Textual's order.
    pub fn builtin_names() -> Vec<&'static str> {
        let mut names = vec!["tide-dark", "tide-light", "dark", "light", "mono"];
        names.extend(crate::Palette::names());
        names
    }

    /// Every built-in theme with its name, for a theme picker.
    pub fn builtin() -> Vec<(&'static str, Theme)> {
        Theme::builtin_names()
            .into_iter()
            .filter_map(|name| Some((name, Theme::named(name)?)))
            .collect()
    }

    /// Add (or replace) the named style `name`, for markup: `[name]…[/]`.
    #[must_use]
    pub fn style(mut self, name: &str, style: Style) -> Theme {
        self.styles.retain(|(n, _)| n != name);
        self.styles.push((name.to_string(), style));
        self
    }

    /// This theme with the styles of a theme file's contents over it: rich's
    /// theme format, a `[styles]` section of `name = style` lines. `border`,
    /// `border.focused` and `title` set the framework's parts; other names
    /// are added (or replaced) for markup.
    ///
    /// ```
    /// use intuituive::Theme;
    ///
    /// let theme = Theme::dark()
    ///     .with_config("[styles]\naccent = bold magenta\nborder = green\n")
    ///     .unwrap();
    /// assert_eq!(theme.border, rich::Style::parse("green").unwrap());
    /// assert!(Theme::dark().with_config("[styles]\nbad = not-a-colour\n").is_err());
    /// ```
    ///
    /// # Errors
    /// A [`ThemeError`] when the text is not a theme file, with rich's own
    /// error as its source.
    pub fn with_config(mut self, config: &str) -> Result<Theme, ThemeError> {
        let parsed = rich::Theme::from_file(config, false).map_err(|e| ThemeError {
            path: None,
            source: Box::new(e),
        })?;
        let mut names: Vec<&str> = parsed.names().collect();
        names.sort_unstable();
        for name in names {
            let style = parsed.get(name).cloned().unwrap_or_default();
            match name {
                "border" => self.border = style,
                "border.focused" => self.border_focused = style,
                "title" => self.title = style,
                _ => self = self.style(name, style),
            }
        }
        Ok(self)
    }

    /// The dark theme with a theme file's styles over it (see
    /// [`with_config`](Self::with_config)).
    ///
    /// # Errors
    /// A [`ThemeError`] when the file cannot be read (the `io::Error` its
    /// source) or is not a theme (rich's error its source).
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Theme, ThemeError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| ThemeError {
            path: Some(path.to_path_buf()),
            source: Box::new(e),
        })?;
        Theme::dark().with_config(&text).map_err(|mut e| {
            e.path = Some(path.to_path_buf());
            e
        })
    }

    /// The named style `name`, or `fallback` when the theme has none.
    pub(crate) fn named_style(&self, name: &str, fallback: &str) -> Style {
        let find = |name: &str| {
            self.styles
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, style)| style.clone())
        };
        find(name)
            // A role's name, in this theme or at its last resort; else a
            // definition.
            .or_else(|| find(fallback))
            .or_else(|| crate::design::last_resort(fallback).map(style))
            .or_else(|| Style::parse(fallback).ok())
            .unwrap_or_default()
    }

    /// The style for a node in [error](crate::Node::error_when): the
    /// theme's style named `name` (`error`, or `border.error` for a
    /// panel's border), else its `bad` style, else bold red.
    pub(crate) fn error_style(&self, name: &str) -> Style {
        self.styles
            .iter()
            .find(|(n, _)| n == name)
            .or_else(|| self.styles.iter().find(|(n, _)| n == "bad"))
            .map(|(_, style)| style.clone())
            .unwrap_or_else(|| self.named_style("error", "error"))
    }

    /// A panel's title's style: the theme's `title`, or, with the focus
    /// inside the panel, its `title.focused` where it names one (the
    /// design language's: the focus colour, as the border).
    pub(crate) fn title_style(&self, focused: bool) -> Style {
        focused
            .then(|| self.styles.iter().find(|(n, _)| n == "title.focused"))
            .flatten()
            .map_or_else(|| self.title.clone(), |(_, style)| style.clone())
    }

    pub(crate) fn border_style(&self, focused: bool) -> Style {
        if focused {
            self.border_focused.clone()
        } else {
            self.border.clone()
        }
    }

    /// The theme as rich styles, for the console's markup.
    fn rich(&self) -> rich::Theme {
        let own = [
            ("border".to_string(), self.border.clone()),
            ("border.focused".to_string(), self.border_focused.clone()),
            ("title".to_string(), self.title.clone()),
        ];
        rich::Theme::from_styles(own.into_iter().chain(self.styles.iter().cloned()), false)
            .expect("styles are already parsed")
    }
}

/// A timer on the app's clock, made by [`every`], [`after`],
/// [`fixed_step`] or their [`Ctx`] forms: a handle to pause it, resume it,
/// change its period and cancel it, from a handler or anywhere else on
/// the app's thread. Clones are the same timer. Dropping the handle leaves
/// the timer running.
///
/// ```
/// use intuituive::prelude::*;
/// use std::time::Duration;
///
/// let app = App::new(|| {
///     let ticks = signal(0);
///     let timer = every(Duration::from_millis(100), move |_| ticks.update(|t| *t += 1));
///     text!("{ticks}")
///         .on_key("p", move |_| match timer.is_paused() {
///             true => timer.resume(),
///             false => timer.pause(),
///         })
///         .on_key("f", move |_| timer.set_period(Duration::from_millis(50)))
/// });
/// let mut driver = app.driver(5, 1);
/// driver.advance(Duration::from_millis(300));
/// assert_eq!(driver.screen().plain()[0].trim_end(), "3");
/// driver.press("p");
/// driver.advance(Duration::from_secs(1));
/// assert_eq!(driver.screen().plain()[0].trim_end(), "3");
/// driver.press("p f");
/// driver.advance(Duration::from_millis(200));
/// assert_eq!(driver.screen().plain()[0].trim_end(), "7");
/// ```
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Timer {
    runtime: u32,
    index: u32,
    /// Which timer of those the entry has held: a handle to one that has
    /// ended finds a newer one there, or none, and does nothing.
    generation: u32,
}

/// The state behind every [`Timer`] of an app, in its runtime: entries
/// are reused once their timer ends, so an app making a timer a key
/// press keeps a few.
#[derive(Default)]
pub(crate) struct TimerTable {
    entries: Vec<(u32, Option<TimerData>)>,
    free: Vec<u32>,
}

#[derive(Clone, Copy)]
struct TimerData {
    period: Duration,
    /// When it is due next, on the app's clock.
    next: Duration,
    /// Paused: how long it had left.
    paused: Option<Duration>,
    /// A [`fixed_step`]'s most ticks for one call; `None`, all that are due.
    max_catch_up: Option<u64>,
}

/// The Kitty graphics protocol's "delete every placement and free its
/// image", quietly: what a session writes if the app ends without
/// releasing its images (a panic, a signal).
const KITTY_DELETE_ALL: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

/// The shortest period: a zero one would never move the timer on (and
/// spin the loop).
const SHORTEST_PERIOD: Duration = Duration::from_millis(1);

impl Timer {
    /// A timer in the current app, due `wait` from now on its clock and
    /// every `period` after.
    fn make(wait: Duration, period: Duration) -> Timer {
        let runtime = Runtime::current_for("a timer");
        let now = runtime.now.get();
        let data = TimerData {
            period,
            next: now + wait,
            paused: None,
            max_catch_up: None,
        };
        let mut table = runtime.timers.borrow_mut();
        let index = match table.free.pop() {
            Some(index) => index,
            None => {
                table.entries.push((0, None));
                (table.entries.len() - 1) as u32
            }
        };
        let entry = &mut table.entries[index as usize];
        entry.0 = entry.0.wrapping_add(1);
        entry.1 = Some(data);
        Timer {
            runtime: runtime.id,
            index,
            generation: entry.0,
        }
    }

    /// A repeating timer, due a period from now.
    fn new(period: Duration) -> Timer {
        let period = period.max(SHORTEST_PERIOD);
        Timer::make(period, period)
    }

    /// A one-shot timer: [`after`]'s wait may be zero.
    fn once(wait: Duration) -> Timer {
        Timer::make(wait, wait)
    }

    /// Run `f` on its state and the app's clock; `None` once it has ended
    /// (or its app has).
    fn with<R>(&self, f: impl FnOnce(&mut TimerData, Duration) -> R) -> Option<R> {
        let runtime = Runtime::try_get(self.runtime)?;
        let now = runtime.now.get();
        let mut table = runtime.timers.borrow_mut();
        match table.entries.get_mut(self.index as usize) {
            Some((generation, Some(data))) if *generation == self.generation => Some(f(data, now)),
            _ => None,
        }
    }

    /// Let its state go: the handle reads as cancelled from now on.
    fn release(&self) {
        let Some(runtime) = Runtime::try_get(self.runtime) else {
            return;
        };
        let mut table = runtime.timers.borrow_mut();
        let ended = match table.entries.get_mut(self.index as usize) {
            Some((generation, data)) if *generation == self.generation && data.is_some() => {
                *data = None;
                true
            }
            _ => false,
        };
        if ended {
            table.free.push(self.index);
        }
    }

    /// Stop it: it does not fire until [`resume`](Self::resume)d, and
    /// keeps the time it had left.
    pub fn pause(&self) {
        self.with(|timer, now| {
            if timer.paused.is_none() {
                timer.paused = Some(timer.next.saturating_sub(now));
            }
        });
    }

    /// Start it again after [`pause`](Self::pause): it is due when the
    /// time it had left has passed. Time spent paused is not caught up.
    pub fn resume(&self) {
        self.with(|timer, now| {
            if let Some(left) = timer.paused.take() {
                timer.next = now + left;
            }
        });
    }

    /// Whether it is paused.
    pub fn is_paused(&self) -> bool {
        self.with(|timer, _| timer.paused.is_some())
            .unwrap_or(false)
    }

    /// Fire every `period` from now on (one millisecond at least): the
    /// next tick falls `period` after the last one (or after the timer
    /// started), at once if that is already past. Paused, it waits
    /// `period` once resumed. For a one-shot timer ([`after`]), the wait
    /// from when it started.
    pub fn set_period(&self, period: Duration) {
        self.with(|timer, _| {
            let last = timer.next.saturating_sub(timer.period);
            // A one-shot timer's wait may be zero.
            timer.period = match timer.period.is_zero() {
                true => period,
                false => period.max(SHORTEST_PERIOD),
            };
            timer.next = last + timer.period;
            if timer.paused.is_some() {
                timer.paused = Some(timer.period);
            }
        });
    }

    /// Its period (a one-shot timer's wait); zero once it has ended.
    pub fn period(&self) -> Duration {
        self.with(|timer, _| timer.period).unwrap_or_default()
    }

    /// Start its period again from now: the next tick is `period` away.
    pub fn reset(&self) {
        self.with(|timer, now| match timer.paused {
            Some(_) => timer.paused = Some(timer.period),
            None => timer.next = now + timer.period,
        });
    }

    /// Stop it for good: it never fires again, and the app lets it go.
    pub fn cancel(&self) {
        self.release();
    }

    /// Whether it has ended: [`cancel`](Self::cancel)led, made by
    /// [`after`] and fired, or on a screen that closed.
    pub fn is_cancelled(&self) -> bool {
        self.with(|_, _| ()).is_none()
    }

    /// For a [`fixed_step`]: hand its function at most `ticks` ticks a
    /// call, dropping the rest, so after a long stall (a suspended
    /// process, a machine asleep) the app does not run hours of steps at
    /// once. By default every tick due is handed over.
    #[must_use]
    pub fn max_catch_up(self, ticks: u64) -> Timer {
        self.with(|timer, _| timer.max_catch_up = Some(ticks.max(1)));
        self
    }

    /// How long until it is due, if it is waiting to fire.
    fn left(&self, now: Duration) -> Option<Duration> {
        self.with(|timer, _| {
            timer
                .paused
                .is_none()
                .then(|| timer.next.saturating_sub(now))
        })
        .flatten()
    }

    /// When it is due next.
    fn next(&self) -> Option<Duration> {
        self.with(|timer, _| timer.next)
    }

    /// Due `period` from `now`, as a screen's timers are when it opens.
    fn start_at(&self, now: Duration) {
        self.with(|timer, _| timer.next = now + timer.period);
    }

    /// How many ticks are due at `now` (all of them, and the most a fixed
    /// step takes), the timer moved on past them in step: 0 when it is not
    /// due (or paused, or has ended).
    fn take_due(&self, now: Duration) -> (u64, u64) {
        self.with(|timer, _| {
            if timer.paused.is_some() || now < timer.next {
                return (0, 0);
            }
            let period = timer.period.as_nanos().max(1);
            let due = 1 + (now - timer.next).as_nanos() / period;
            let due = u64::try_from(due).unwrap_or(u64::MAX);
            let by = timer.period.as_nanos().saturating_mul(u128::from(due));
            timer.next += Duration::from_nanos(u64::try_from(by).unwrap_or(u64::MAX));
            (due, timer.max_catch_up.unwrap_or(u64::MAX))
        })
        .unwrap_or((0, 0))
    }
}

impl std::fmt::Debug for Timer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Timer")
            .field("period", &self.period())
            .field("paused", &self.is_paused())
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// A [`fixed_step`]'s function: told how many steps are due.
type StepFn = Box<dyn FnMut(&mut Ctx, u64)>;

/// What a repeating timer runs.
enum Tick {
    /// [`every`]: once however many ticks are due.
    Every(Box<dyn FnMut(&mut Ctx)>),
    /// [`fixed_step`]: told how many.
    Steps(StepFn),
}

/// A repeating timer of a screen: its handle, what it runs, and where it
/// was made, for the inspector's trace.
struct Ticker {
    timer: Timer,
    tick: Tick,
    at: &'static Location<'static>,
}

impl Ticker {
    fn every(
        interval: Duration,
        tick: impl FnMut(&mut Ctx) + 'static,
        at: &'static Location<'static>,
    ) -> Ticker {
        Ticker {
            timer: Timer::new(interval),
            tick: Tick::Every(Box::new(tick)),
            at,
        }
    }

    fn steps(
        period: Duration,
        step: impl FnMut(&mut Ctx, u64) + 'static,
        at: &'static Location<'static>,
    ) -> Ticker {
        Ticker {
            timer: Timer::new(period),
            tick: Tick::Steps(Box::new(step)),
            at,
        }
    }
}

/// An animation running (see [`Ctx::animate`]).
struct Animation {
    value: Signal<f64>,
    from: f64,
    to: f64,
    start: Duration,
    duration: Duration,
    easing: Easing,
}

/// One screen of the stack.
struct Layer {
    root: Node,
    focus: Option<NodeId>,
    controlled_scopes: Vec<(NodeId, Option<NodeId>)>,
    /// A modal's width and height; `None` for a full screen.
    modal: Option<(Size, Size)>,
    /// A modal's shadow and backdrop.
    look: ModalOptions,
    /// When a modal with an [input guard](ModalOptions::input_guard)
    /// starts taking keys, on the app's clock.
    takes_keys_at: Option<Duration>,
    /// Where a modal was last drawn.
    drawn: Option<Rect>,
    /// For a pop-up: what it is next to, and on which side.
    anchor: Option<(Anchor, Placement)>,
    /// For a pop-up placed from a point of the screen: where.
    origin: Option<(Origin, Offset)>,
    timers: Vec<Ticker>,
    /// Its [watches](crate::watch), stopped when it closes.
    watches: Vec<usize>,
    /// Its focusable nodes, in Tab order, at the last frame: where the
    /// focus goes when the focused node leaves the tree.
    order: Vec<NodeId>,
    /// The focus went to the first focusable node because no node asked
    /// for it; an `autofocus` node built later takes it over.
    fallback: bool,
    /// The node drawn over the whole screen instead of the root
    /// ([`Ctx::maximize`]).
    maximized: Option<NodeId>,
    /// What it hands its result to when it closes ([`Ctx::push_for`]).
    on_close: Option<OnClose>,
    /// What a [`header`](crate::header) shows under the title while it is
    /// on top ([`Ctx::set_subtitle`]).
    subtitle: Option<String>,
}

thread_local! {
    /// Timers [`every`] made while an app is being built.
    static BUILDING: std::cell::RefCell<Option<Vec<Ticker>>> = const { std::cell::RefCell::new(None) };
    /// Watches [`watch`](crate::watch) made while a screen is being built.
    static WATCHES: std::cell::RefCell<Option<Vec<usize>>> = const { std::cell::RefCell::new(None) };
}

/// Note a watch made while a screen is built, so it stops with the screen.
pub(crate) fn building_watch(id: usize) {
    WATCHES.with(|watches| {
        if let Some(watches) = watches.borrow_mut().as_mut() {
            watches.push(id);
        }
    });
}

/// Call `tick` every `interval` while the app runs: a clock, a poll, an
/// animation. Call it inside [`App::new`]'s closure (or a screen's, see
/// [`Ctx::push`]), next to the signals the timer writes:
///
/// ```
/// use intuituive::prelude::*;
/// use std::time::Duration;
///
/// let app = App::new(|| {
///     let seconds = signal(0);
///     every(Duration::from_secs(1), move |_| seconds.update(|s| *s += 1));
///     text!("up {seconds}s")
/// });
/// ```
///
/// It returns the [`Timer`], to pause, resume, speed up or cancel it
/// later. Fallen behind (a slow frame, a suspended process), it runs once
/// and goes on in step; [`Ctx::missed_ticks`] tells `tick` how many it
/// skipped, and [`fixed_step`] runs every one. From a handler, use
/// [`Ctx::every`].
///
/// # Panics
/// Outside `App::new`'s closure or a screen's.
#[track_caller]
pub fn every(interval: Duration, tick: impl FnMut(&mut Ctx) + 'static) -> Timer {
    building_ticker("every()", Ticker::every(interval, tick, Location::caller()))
}

/// Run `step` on a fixed timestep of `period` while the app runs, told how
/// many steps are due: one each period in time, more after the loop fell
/// behind (a slow frame, a stall), so a game or a simulation keeps to the
/// clock instead of slowing down with the frame rate. Exact under a
/// [`Driver`]: [`advance`](Driver::advance) steps to each tick, so `step`
/// is called once a period with 1; one [`update`](Driver::update) far ahead
/// calls it once with all the steps owed. [`Timer::max_catch_up`] caps
/// them. Call it where [`every`] is called; [`Ctx::fixed_step`] from a
/// handler.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::fixed_step;
/// use std::time::Duration;
///
/// let app = App::new(|| {
///     let (frames, calls) = (signal(0u64), signal(0u64));
///     fixed_step(Duration::from_millis(10), move |_, steps| {
///         frames.update(|f| *f += steps);
///         calls.update(|c| *c += 1);
///     });
///     text!("{frames} in {calls}")
/// });
/// let mut driver = app.driver(12, 1);
/// driver.advance(Duration::from_millis(50));
/// assert_eq!(driver.screen().plain()[0].trim_end(), "5 in 5");
/// // A stall: one turn of the loop a quarter of a second later.
/// driver.update(Duration::from_millis(300));
/// driver.settle();
/// assert_eq!(driver.screen().plain()[0].trim_end(), "30 in 6");
/// ```
///
/// # Panics
/// Outside `App::new`'s closure or a screen's.
#[track_caller]
pub fn fixed_step(period: Duration, step: impl FnMut(&mut Ctx, u64) + 'static) -> Timer {
    building_ticker(
        "fixed_step()",
        Ticker::steps(period, step, Location::caller()),
    )
}

/// Put `ticker` on the screen being built; its handle.
fn building_ticker(what: &str, ticker: Ticker) -> Timer {
    let timer = ticker.timer;
    BUILDING.with(|building| {
        building
            .borrow_mut()
            .as_mut()
            .unwrap_or_else(|| panic!("{what} is called inside App::new's closure or a screen's"))
            .push(ticker)
    });
    timer
}

/// Call `then` once, `wait` from now on the app's clock (the time a
/// [`Driver`] is given, so a test steps it exactly): clear a message after
/// a while, retry later, give up on something slow. Call it while the app
/// is built or running: in [`App::new`]'s closure, a handler, a watch.
/// [`Ctx::after`] does the same from a handler's `cx`.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::after;
/// use std::time::Duration;
///
/// let app = App::new(|| {
///     let message = signal("Saved");
///     after(Duration::from_secs(2), move |_| message.set(""));
///     text!("{message}")
/// });
/// let mut driver = app.driver(10, 1);
/// driver.advance(Duration::from_millis(1900));
/// assert_eq!(driver.screen().plain()[0].trim_end(), "Saved");
/// driver.advance(Duration::from_millis(100));
/// assert_eq!(driver.screen().plain()[0].trim_end(), "");
/// ```
///
/// It returns the [`Timer`]: [`cancel`](Timer::cancel) it to call
/// nothing, [`pause`](Timer::pause) it to hold the wait.
///
/// # Panics
/// Outside a running or building app.
#[track_caller]
pub fn after(wait: Duration, then: impl FnOnce(&mut Ctx) + 'static) -> Timer {
    let at = Location::caller();
    let runtime = Runtime::current_for("after()");
    let timer = Timer::once(wait);
    runtime.afters.borrow_mut().push(After {
        timer,
        run: Box::new(then),
        at,
    });
    timer
}

/// How many times a second `source` is written, counted over each second
/// of the app's clock (and 0 for the first): a frame-rate meter. Each
/// write counts, an equal value too, as [`on_write`](crate::on_write)
/// sees them. Call it inside [`App::new`]'s closure (or a screen's), as
/// [`every`].
///
/// ```
/// use intuituive::prelude::*;
/// use std::time::Duration;
///
/// let app = App::new(|| {
///     let frame = signal(());
///     every(Duration::from_millis(100), move |_| frame.update(|_| {}));
///     let fps = rate(frame);
///     text!("{fps} fps")
/// });
/// let mut driver = app.driver(10, 1);
/// for tenth in 1..=10 {
///     driver.update(Duration::from_millis(100 * tenth));
/// }
/// driver.render();
/// assert_eq!(driver.screen().plain()[0].trim_end(), "10 fps");
/// ```
///
/// # Panics
/// Outside `App::new`'s closure or a screen's, or for a signal of another
/// app.
#[track_caller]
pub fn rate<T: 'static>(source: Signal<T>) -> Signal<u32> {
    let shown = signal(0u32);
    let count = crate::reactive::count_writes(source);
    every(Duration::from_secs(1), move |_| shown.set(count.replace(0)));
    shown
}

/// Counters from the last frame, for tests, benchmarks and a performance
/// overlay: what drew, how long each stage took, and what the painter
/// wrote, counted as notcurses counts a render. The `total_` fields run
/// across every frame since the app started.
///
/// The times are measured on the real clock (natively; on wasm32 they
/// read zero). [`write`](Self::write) is the time the terminal took the
/// frame's bytes, which only [`App::run`] and [`App::run_on`] see: a
/// [`Driver`] hands its bytes back and leaves it at zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameStats {
    /// Nodes that drew.
    pub drawn: usize,
    /// Bytes written to the terminal.
    pub bytes: usize,
    /// Time the widgets took to draw into the screen: the frame's build.
    pub draw: Duration,
    /// Time the painter took to turn what changed into bytes: the encode.
    pub paint: Duration,
    /// Time writing the frame to the terminal took.
    pub write: Duration,
    /// What the painter did: cells compared, written and elided, and its
    /// bytes by kind (moves, styles, text, other).
    pub painted: PaintStats,
    /// Bytes written over every frame.
    pub total_bytes: u64,
    /// [`draw`](Self::draw) over every frame.
    pub total_draw: Duration,
    /// [`paint`](Self::paint) over every frame.
    pub total_paint: Duration,
    /// [`write`](Self::write) over every frame.
    pub total_write: Duration,
    /// Frames drawn since the app started, this one included: ratatui's
    /// `Frame::count`.
    pub frames: u64,
    /// Frames not drawn to keep to [`App::max_fps`]: each turn of the
    /// loop that had something to draw and left it for the next frame,
    /// which then drew what all of them changed.
    pub skipped: u64,
}

/// [`FrameStats`] that stay readable after the app has run (and while a
/// [`Driver`] runs it): [`App::stats_handle`]. Clones read the same
/// counters.
///
/// ```
/// use intuituive::interact::headless::{Headless, Script};
/// use intuituive::prelude::*;
///
/// let app = App::new(|| {
///     let n = signal(0);
///     text!("{n}")
///         .on_key("+", move |_| n.update(|n| *n += 1))
///         .on_key("q", |cx| cx.quit())
/// });
/// let stats = app.stats_handle();
/// app.run_on(&mut Headless::new(Script::new().keys("+ + q"), 5, 1)).unwrap();
/// assert_eq!(stats.get().frames, 3);
/// ```
#[derive(Clone, Debug, Default)]
pub struct StatsHandle(Rc<std::cell::Cell<FrameStats>>);

impl StatsHandle {
    /// The counters as the last frame left them.
    pub fn get(&self) -> FrameStats {
        self.0.get()
    }

    fn update(&self, f: impl FnOnce(&mut FrameStats)) {
        let mut stats = self.0.get();
        f(&mut stats);
        self.0.set(stats);
    }
}

/// An intuiTUIve app.
///
/// ```
/// use intuituive::prelude::*;
///
/// let app = App::new(|| {
///     let count = signal(0);
///     column([
///         text!("[b]Count:[/] {count}"),
///         label("[dim]+ adds one · q quits"),
///     ])
///     .on_key("+", move |_| count.update(|c| *c += 1))
///     .on_key("q", |cx| cx.quit())
/// });
/// let screen = app.render_with(&["+", "+", "q"], 30, 2).unwrap();
/// assert_eq!(screen[0].trim_end(), "Count: 2");
/// ```
pub struct App {
    runtime: Rc<Runtime>,
    /// The screens, the first at the bottom; never empty.
    layers: Vec<Layer>,
    /// The stack changed: everything draws again.
    restack: bool,
    /// Where floats were painted last frame.
    floats_drawn: Vec<Rect>,
    /// Nodes left dirty by their own drawing, and for how many frames in a
    /// row: one that keeps at it is quietened (see `Driver::render`).
    restless: HashMap<NodeId, u32>,
    /// The backend's clock at the top of this turn of the loop.
    now: Duration,
    focus_path: Signal<Vec<NodeId>>,
    /// The nodes under the mouse pointer, outermost first.
    hover_path: Signal<Vec<NodeId>>,
    /// The node that captured the mouse (a drag in progress).
    capture: Option<(NodeId, (i32, i32))>,
    /// Pointer movement reports: (wanted by a widget, turned on).
    motion: (bool, bool),
    /// Toasts showing, with when each goes, and the corner they stack in.
    toasts: Vec<(Note, Duration)>,
    /// The id the last toast shown was given.
    toast_ids: u64,
    /// Where the toasts were last drawn, for clicks on them.
    toast_hits: Vec<crate::notify::Drawn>,
    toast_corner: Corner,
    /// The widest a notification grows.
    notify_width: Size,
    /// Animations running: the signal, from, to, start, length, easing.
    animations: Vec<Animation>,
    /// One-shot timers ([`after`]), with when each is due.
    timeouts: Vec<Timeout>,
    /// Terminal graphics placed on the cells ([`App::graphics`]), and the
    /// placements the last frame drew.
    graphics: Option<std::sync::Arc<dyn rich_ext::frame::PlacementSource>>,
    placements: Vec<rich_ext::frame::Placement>,
    /// Keys that open the command palette and the help, if any.
    palette_key: Vec<Key>,
    /// Maximizes the focused pane, or restores it ([`App::maximize_key`]).
    maximize_key: Vec<Key>,
    /// The named stacks of screens ([`App::mode`]), the first app's among
    /// them, and the one showing.
    modes: Vec<Mode>,
    mode: Rc<str>,
    /// Screenshots to write after the next frame: a path, or `None` for a
    /// new file in `screenshot_dir`.
    screenshots: Vec<Option<std::path::PathBuf>>,
    screenshot_dir: Option<std::path::PathBuf>,
    /// The command palette's providers ([`App::provider`]) and system
    /// commands ([`App::system_commands`]).
    providers: Vec<Rc<dyn crate::commands::Provider>>,
    system_commands: crate::commands::SystemCommands,
    /// The app's title ([`App::title`]).
    title: Option<String>,
    help_key: Vec<Key>,
    /// Read keys as a legacy terminal sends them, even where the kitty
    /// keyboard protocol could be on.
    legacy_keys: bool,
    /// Synchronized output forced on or off; `None` detects it.
    synchronized_output: Option<bool>,
    /// Selecting text with the mouse (on unless turned off): where the
    /// press was and where the drag is now.
    selectable: bool,
    selection: Option<((u16, u16), (u16, u16))>,
    /// A drag is selecting.
    selecting: bool,
    /// Where the mouse event being routed happened.
    pointer: Option<(u16, u16)>,
    /// Whether [`run`](Self::run) captures the mouse; `None` is the rule
    /// (full-screen yes, inline no).
    mouse: Option<bool>,
    /// What the app ended with, a value or an error, and lines printed
    /// above it not yet written.
    exit: Option<Box<dyn std::any::Any>>,
    error: Option<io::Error>,
    printed: Vec<String>,
    /// Where the pointer last was, for widgets that ask.
    last_pointer: Option<(u16, u16)>,
    /// The tooltip waiting for the pointer to rest, or showing.
    tip: Option<Tip>,
    /// A press on a draggable node, or the drag it became.
    drag: Option<Drag>,
    /// The node last told it has the focus, on whichever screen.
    focused: Option<NodeId>,
    /// Focus, hover and resize events waiting to be told to their widgets.
    lifecycle: Vec<(NodeId, WidgetEvent)>,
    /// Nodes with [`on_focus`](crate::Node::on_focus) or
    /// [`on_blur`](crate::Node::on_blur) handlers the focus came into
    /// (`true`) or left, waiting to be told with the lifecycle events.
    focus_events: Vec<(NodeId, bool)>,
    /// Whether text selected with the mouse can be copied, and what was
    /// copied since the loop last asked.
    clipboard: bool,
    copies: Vec<String>,
    /// Bells rung since the loop last asked.
    bells: u32,
    theme: Theme,
    console: Option<Console>,
    /// The console the last frame used, for components handling events.
    last_console: Option<Console>,
    stats: StatsHandle,
    /// The bytes the frame before sent: [`Driver::render`] starts this
    /// frame's count at zero before it draws, and the inspector shows
    /// the last one.
    bytes_before: usize,
    /// How frames become bytes; `None` takes `RICH_PAINT_STRATEGY`, or
    /// the default.
    paint_strategy: Option<PaintStrategy>,
    terminal_scroll: Option<bool>,
    /// The shortest time between two frames [`run_on`](Self::run_on)
    /// draws ([`max_fps`](Self::max_fps)).
    frame_time: Option<Duration>,
    /// Hand each frame's plain text to the backend (the headless driver
    /// records it); off in a real terminal, where nobody reads it.
    text_frames: bool,
    caret_shown: bool,
    /// The caret shape last set on the terminal's cursor (DECSCUSR), to
    /// put back when the app ends.
    caret_shape: Option<rich_interact::caret::CaretShape>,
    /// The theme changed: a new console, and everything draws again.
    restyled: bool,
    /// Rows of an inline region; `None` for the alternate screen.
    inline: Option<u16>,
    wait_for_tasks: bool,
    /// `Some` when the inspector can be shown (F12 toggles it).
    inspector: Option<Inspector>,
    /// The theme set in code, before any theme file's styles.
    theme_base: Theme,
    /// The terminal's colours as the environment gives them, for a run on
    /// a terminal without a console of its own.
    colors: Option<Option<ColorSystem>>,
    /// Whether code chose the theme ([`App::theme`]).
    theme_set: bool,
    theme_file: Option<ThemeFile>,
    /// The user keymap ([`App::keymap`], [`App::keymap_file`]).
    keymap: keymap::KeymapState,
    sheet: Option<SheetSource>,
    /// For assistive technology: whether to draw for it, or write lines
    /// for it (linear mode), where announcements go, those not yet taken,
    /// those linear mode has still to write, and whether a screen just
    /// opened.
    accessible: bool,
    linear: bool,
    announcer: Option<Box<dyn crate::a11y::Announcer>>,
    announcements: Vec<crate::a11y::Announcement>,
    unwritten: Vec<String>,
    opened: bool,
    /// Accessible: where the cursor was parked by the last frame.
    caret_at: Option<(u16, u16)>,
    /// Draw a frame even if no node is dirty (the inspector has news).
    poke: bool,
    /// The stylesheet generation the last frame matched nodes against.
    sheet_drawn: Option<u64>,
    /// Programs handlers asked to give the terminal to, not yet run.
    handoffs: Vec<Handoff>,
    /// A key sequence under way, the which-key pop-up's delay (`None`:
    /// off), and where it was last drawn.
    pending: Option<crate::sequence::Pending>,
    which_key: Option<Duration>,
    which_key_at: Option<Rect>,
    /// While the inspector traces: the node that took the event being
    /// routed, and how.
    used: crate::inspect::Used,
    /// Ask the terminal to report every key ([`all_keys`](Self::all_keys)).
    all_keys: bool,
    /// Which key releases the backend reports.
    releases: Releases,
    /// Releases made up for keys whose release is not reported, after
    /// this long without a press or repeat
    /// ([`synthesize_releases_with`](Self::synthesize_releases_with)).
    synthesize: Option<Holds>,
    /// The keys held down, and what [`held_keys`] reads.
    held: Vec<Held>,
    held_keys: Signal<Vec<Key>>,
    /// The key being routed is held already: the terminal's repeat.
    repeating_key: bool,
    /// Bindings repeating under the app's control ([`Node::repeat`]).
    repeats: Vec<Repeat>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("screens", &self.layers.len())
            .finish_non_exhaustive()
    }
}

/// A key held down: as a [plain key](plain_key), when it was last pressed
/// or repeated, whether it has repeated, and whether its release will be
/// reported.
struct Held {
    key: Key,
    last: Duration,
    repeated: bool,
    reported: bool,
}

impl Held {
    /// When its made-up release is due under `holds`.
    fn due(&self, holds: Holds) -> Duration {
        match self.repeated {
            true => self.last + holds.repeat,
            false => self.last + holds.first,
        }
    }
}

/// How long a key whose release is not reported stays held
/// ([`App::synthesize_releases_with`]): `first` after it is pressed,
/// `repeat` after each of the terminal's repeats. Pick `first` longer than
/// the keyboard's repeat delay (often 400 to 500 ms) and `repeat` longer
/// than the gap between repeats (often 30 to 50 ms): a held key then
/// stays held, and is let go about `repeat` after it is.
///
/// ```
/// use intuituive::Holds;
/// use std::time::Duration;
///
/// let holds = Holds::new(Duration::from_millis(400), Duration::from_millis(120));
/// assert_eq!(holds.first, Duration::from_millis(400));
/// assert_eq!(Holds::same(Duration::from_millis(300)).repeat, Duration::from_millis(300));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Holds {
    /// How long a key stays held after it is pressed.
    pub first: Duration,
    /// How long a key stays held after each repeat.
    pub repeat: Duration,
}

impl Holds {
    /// `first` after a press, `repeat` after each repeat.
    pub fn new(first: Duration, repeat: Duration) -> Holds {
        Holds { first, repeat }
    }

    /// `hold` after a press and after each repeat alike.
    pub fn same(hold: Duration) -> Holds {
        Holds::new(hold, hold)
    }
}

/// A binding repeating while its key is held ([`Node::repeat`]): the
/// plain key, the key as pressed (told to the handler), the binding, the
/// screen it is on, and when it fires next and how often.
struct Repeat {
    key: Key,
    pressed: Key,
    node: NodeId,
    index: usize,
    depth: usize,
    next: Duration,
    rate: Duration,
}

/// `key` as [`held_keys`] and releases name it: without modifiers, a
/// letter in lower case (Shift with `w` is `W`, and is let go as either),
/// Shift+Tab as Tab.
///
/// ```
/// use intuituive::interact::Key;
/// use intuituive::plain_key;
///
/// let k = |name| Key::parse(name).unwrap();
/// assert_eq!(plain_key(k("W")), k("w"));
/// assert_eq!(plain_key(k("ctrl+up")), k("up"));
/// assert_eq!(plain_key(k("shift+tab")), k("tab"));
/// ```
pub fn plain_key(key: Key) -> Key {
    let code = match key.code {
        KeyCode::Char(c) if c.is_alphabetic() => {
            KeyCode::Char(c.to_lowercase().next().unwrap_or(c))
        }
        KeyCode::BackTab => KeyCode::Tab,
        code => code,
    };
    Key::with(code, Modifiers::NONE)
}

/// The keys held down in the current app, as [plain keys](plain_key), in
/// the order they went down: a game moves while `w` is in it. A key is
/// held from its press until its release, which the terminal reports
/// (see [`Ctx::releases_reported`]) or the app makes up
/// ([`App::synthesize_releases`], [`App::synthesize_releases_with`]). A
/// key whose release will come neither
/// way is never in it: on a terminal without releases, and with none made
/// up, it stays empty. Nodes that read it draw again as keys go down and
/// up.
///
/// ```
/// use intuituive::interact::{Event, Key, Releases};
/// use intuituive::prelude::*;
/// use intuituive::held_keys;
///
/// let app = App::new(|| {
///     let held = held_keys();
///     text(move || held.get().iter().map(|k| k.to_string()).collect::<Vec<_>>().join(" "))
/// });
/// let mut driver = app.driver(10, 1);
/// driver.set_releases(Releases::All);
/// driver.press("w shift+d");
/// assert_eq!(driver.screen().plain()[0].trim_end(), "w d");
/// driver.send(Event::KeyUp(Key::parse("w").unwrap()));
/// assert_eq!(driver.screen().plain()[0].trim_end(), "d");
/// ```
///
/// # Panics
/// Outside a running or building app.
pub fn held_keys() -> Memo<Vec<Key>> {
    let runtime = Runtime::current_for("held_keys()");
    let signal = runtime.held_keys.get().expect("an app keeps its held keys");
    Memo::of(signal)
}

/// A theme file the app reloads when it changes.
/// The app's stylesheet, and the file it comes from when it is read live.
struct SheetSource {
    sheet: crate::Stylesheet,
    /// A new number each time it changes, so nodes match it again.
    generation: u64,
    file: Option<ThemeFile>,
    /// With `@media` rules: the generation and media key the number nodes
    /// match against was made for, and that number. A viewport that
    /// crosses a rule's bounds makes a new one.
    media: Option<(u64, Vec<bool>, u64)>,
}

impl SheetSource {
    fn new(sheet: crate::Stylesheet, file: Option<ThemeFile>) -> SheetSource {
        SheetSource {
            sheet,
            generation: sheet_generation(),
            file,
            media: None,
        }
    }

    /// The number nodes match against at `viewport`: the sheet's
    /// generation, or one for the `@media` blocks that hold there.
    fn generation_at(&mut self, viewport: (u16, u16)) -> u64 {
        if !self.sheet.has_media() {
            return self.generation;
        }
        let key = self.sheet.media_key(viewport);
        match &self.media {
            Some((base, held, generation)) if *base == self.generation && *held == key => {
                *generation
            }
            _ => {
                let generation = sheet_generation();
                self.media = Some((self.generation, key, generation));
                generation
            }
        }
    }
}

/// A number no stylesheet had before.
fn sheet_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

struct ThemeFile {
    path: std::path::PathBuf,
    /// The modification time and length last read.
    stamp: Option<(std::time::SystemTime, u64)>,
    /// The last contents that parsed.
    good: Option<String>,
    /// The contents last read, parsed or not.
    read: Option<String>,
    error: Option<String>,
}

/// An app dropped without [`Driver::finish`] (a test that stops early, a
/// driver let go) closes its runtime all the same: `latest` threads asleep
/// on its clock wake and end, and its signals go.
impl Drop for App {
    fn drop(&mut self) {
        self.runtime.close();
    }
}

impl App {
    /// Build the app: `build` runs once, creates the app's signals and
    /// returns the root node.
    pub fn new(build: impl FnOnce() -> Node) -> App {
        let runtime = Runtime::new();
        BUILDING.with(|building| *building.borrow_mut() = Some(Vec::new()));
        WATCHES.with(|watches| *watches.borrow_mut() = Some(Vec::new()));
        let (root, focus_path, hover_path, held_keys) = runtime.enter(|| {
            // The trace says when the focus moves and the pointer acts.
            let focus_path = signal(Vec::new()).untraced();
            let hover_path = signal(Vec::new()).untraced();
            // And what is held, by the keys themselves.
            let held_keys = signal(Vec::<Key>::new()).untraced();
            Runtime::current().held_keys.set(Some(held_keys));
            Runtime::current().focus.set(Some(focus_path));
            // Made now, so a node closure reading it later makes nothing.
            crate::reactive::viewport();
            (build(), focus_path, hover_path, held_keys)
        });
        let timers = BUILDING
            .with(|building| building.borrow_mut().take())
            .unwrap_or_default();
        let watches = WATCHES
            .with(|watches| watches.borrow_mut().take())
            .unwrap_or_default();
        let (accessible, linear) = crate::a11y::from_env();
        App {
            runtime,
            layers: vec![Layer {
                root,
                focus: None,
                controlled_scopes: Vec::new(),
                modal: None,
                look: ModalOptions::default(),
                takes_keys_at: None,
                drawn: None,
                anchor: None,
                origin: None,
                timers,
                watches,
                order: Vec::new(),
                fallback: false,
                maximized: None,
                on_close: None,
                subtitle: None,
            }],
            restack: false,
            floats_drawn: Vec::new(),
            restless: HashMap::new(),
            now: Duration::ZERO,
            focus_path,
            hover_path,
            capture: None,
            motion: (false, false),
            last_pointer: None,
            tip: None,
            drag: None,
            focused: None,
            lifecycle: Vec::new(),
            focus_events: Vec::new(),
            clipboard: false,
            copies: Vec::new(),
            bells: 0,
            toasts: Vec::new(),
            toast_ids: 0,
            toast_hits: Vec::new(),
            toast_corner: Corner::default(),
            notify_width: Size::Fixed(crate::notify::NOTICE_WIDTH),
            animations: Vec::new(),
            timeouts: Vec::new(),
            graphics: None,
            placements: Vec::new(),
            palette_key: Vec::new(),
            maximize_key: Vec::new(),
            modes: vec![Mode {
                name: DEFAULT_MODE.to_string(),
                build: None,
                stash: None,
            }],
            mode: Rc::from(DEFAULT_MODE),
            screenshots: Vec::new(),
            screenshot_dir: None,
            providers: Vec::new(),
            system_commands: crate::commands::SystemCommands::default(),
            title: None,
            help_key: Vec::new(),
            legacy_keys: false,
            synchronized_output: None,
            selectable: true,
            selection: None,
            selecting: false,
            pointer: None,
            mouse: None,
            exit: None,
            error: None,
            printed: Vec::new(),
            theme: Theme::default(),
            theme_set: false,
            colors: None,
            console: None,
            last_console: None,
            stats: StatsHandle::default(),
            bytes_before: 0,
            paint_strategy: None,
            terminal_scroll: None,
            frame_time: None,
            text_frames: true,
            caret_shown: false,
            caret_shape: None,
            restyled: false,
            inline: None,
            wait_for_tasks: false,
            inspector: std::env::var("INTUITUIVE_INSPECT")
                .ok()
                .filter(|v| !v.is_empty() && v != "0")
                .map(|_| Inspector::new(true)),
            theme_base: Theme::default(),
            theme_file: None,
            keymap: Default::default(),
            sheet: None,
            accessible,
            linear,
            announcer: None,
            announcements: Vec::new(),
            unwritten: Vec::new(),
            opened: false,
            caret_at: None,
            poke: false,
            sheet_drawn: None,
            handoffs: Vec::new(),
            pending: None,
            which_key: None,
            which_key_at: None,
            used: None,
            all_keys: false,
            releases: Releases::None,
            synthesize: None,
            held: Vec::new(),
            held_keys,
            repeating_key: false,
            repeats: Vec::new(),
        }
    }

    /// [`new`](Self::new), with a `build` that can fail: a sound card that
    /// is not there, a file that does not open. The error is returned here,
    /// before anything runs, so the terminal is never taken: `main` reports
    /// it as any other, with `?`. Signals, watches and tasks `build` made
    /// before it failed are dropped with the app; `latest` threads, which
    /// start when the app runs, never start.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let opened = App::try_new(|| {
    ///     let text = std::fs::read_to_string("/no/such/file")?;
    ///     Ok::<_, std::io::Error>(label(text))
    /// });
    /// assert!(opened.is_err());
    /// let app = App::try_new(|| Ok::<_, std::io::Error>(label("fine"))).unwrap();
    /// assert_eq!(app.render_with(&["ctrl+c"], 4, 1).unwrap()[0], "fine");
    /// ```
    pub fn try_new<E>(build: impl FnOnce() -> Result<Node, E>) -> Result<App, E> {
        let mut failed = None;
        let app = App::new(|| match build() {
            Ok(root) => root,
            Err(error) => {
                failed = Some(error);
                crate::node::label("")
            }
        });
        match failed {
            Some(error) => {
                app.runtime.close();
                Err(error)
            }
            None => Ok(app),
        }
    }

    /// Dock the [inspector](crate::inspect) on the right: the node tree,
    /// what drew in the last frame, the focus and the frame's cost, a
    /// selected node's layout and states, each node's timings and a trace
    /// of what happened. F12 shows and hides it; Shift+F12 gives it the
    /// keys. Setting `INTUITUIVE_INSPECT=1` turns it on for any app
    /// without a code change.
    #[must_use]
    pub fn inspector(mut self, on: bool) -> App {
        self.inspector = on.then(|| Inspector::new(true));
        self
    }

    /// Load styles from a theme file, and load them again whenever it
    /// changes while the app runs: edit a colour, save, and the app redraws
    /// in it. The file is rich's theme format, a `[styles]` section of
    /// `name = style` lines; `border`, `border.focused` and `title` restyle
    /// the framework's parts, and every name works in markup. Its styles go
    /// over the app's [theme](Self::theme). A file that does not parse (or
    /// is missing) leaves the last good styles in place; the inspector
    /// shows why.
    ///
    /// ```text
    /// [styles]
    /// accent = bold magenta
    /// border.focused = bright_green
    /// ```
    #[must_use]
    pub fn theme_file(mut self, path: impl Into<std::path::PathBuf>) -> App {
        self.theme_file = Some(ThemeFile {
            path: path.into(),
            stamp: None,
            good: None,
            read: None,
            error: None,
        });
        self
    }

    /// Style and lay out the app's nodes with a stylesheet: a CSS subset
    /// (see [`Stylesheet`](crate::Stylesheet)). Builders in code win over
    /// it, as an inline style beats CSS. A sheet that does not parse is
    /// reported in a toast, and the app runs without it; what a sheet
    /// skipped ([`Stylesheet::warnings`](crate::Stylesheet::warnings)) is
    /// reported in a toast too, and the rest applies.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     column([label("Status").name("bar"), label("body")]).on_key("q", |cx| cx.quit())
    /// })
    /// .stylesheet("#bar { dock: bottom; size: 1; }");
    /// let screen = app.render_with(&["q"], 10, 3).unwrap();
    /// assert_eq!(screen[2].trim_end(), "Status");
    /// ```
    #[must_use]
    pub fn stylesheet(mut self, css: &str) -> App {
        match crate::Stylesheet::parse(css) {
            Ok(sheet) => {
                self.sheet_warnings(&sheet);
                self.sheet = Some(SheetSource::new(sheet, None));
            }
            Err(error) => self.sheet_error(&error.to_string()),
        }
        self
    }

    /// [`stylesheet`](Self::stylesheet) from a file, read again whenever it
    /// changes while the app runs. A change that does not parse is
    /// reported in a toast, and the last good sheet stays.
    #[must_use]
    pub fn stylesheet_file(mut self, path: impl Into<std::path::PathBuf>) -> App {
        self.sheet = Some(SheetSource::new(
            crate::Stylesheet::default(),
            Some(ThemeFile {
                path: path.into(),
                stamp: None,
                good: None,
                read: None,
                error: None,
            }),
        ));
        self.reload_sheet();
        self
    }

    /// Say in a toast that the stylesheet does not parse.
    fn sheet_error(&mut self, error: &str) {
        let markup = format!("[bad]stylesheet:[/] {}", rich::markup::escape(error));
        self.push_toast(Note::plain(markup), self.now + Duration::from_secs(6));
    }

    /// Say in a toast what a stylesheet skipped, if anything: the first
    /// warning, and how many more.
    fn sheet_warnings(&mut self, sheet: &crate::Stylesheet) {
        let Some(first) = sheet.warnings().first() else {
            return;
        };
        let more = match sheet.warnings().len() - 1 {
            0 => String::new(),
            1 => " (and 1 more)".to_string(),
            n => format!(" (and {n} more)"),
        };
        let markup = format!(
            "[warn]stylesheet:[/] {}{more}",
            rich::markup::escape(&first.to_string())
        );
        self.push_toast(Note::plain(markup), self.now + Duration::from_secs(6));
    }

    /// Show a toast until `until`, and announce it.
    fn push_toast(&mut self, mut note: Note, until: Duration) {
        let text = note.spoken();
        self.toast_ids += 1;
        note.id = self.toast_ids;
        let record = note.record(self.now);
        crate::notify::history_of(&self.runtime).update(|history| {
            history.push(record);
            let over = history.len().saturating_sub(crate::notify::HISTORY);
            history.drain(..over);
        });
        self.toasts.push((note, until));
        // The toasts shown move a box away from their corner: what was
        // under them draws again, as when one goes, or a wider one moved
        // stays drawn beside the new one.
        self.restack |= self.toasts.len() > 1;
        self.poke = true;
        self.announce(
            crate::a11y::Announcement {
                text,
                urgent: false,
            },
            true,
        );
    }

    /// Hand `announcement` to the announcer and keep it for
    /// [`Driver::take_announcements`] (the last 64). In linear mode it is
    /// also written, if `write`: a live node's change and a screen opening
    /// are not, as their lines say the same.
    fn announce(&mut self, announcement: crate::a11y::Announcement, write: bool) {
        if let Some(announcer) = &mut self.announcer {
            announcer.announce(&announcement);
        }
        if self.linear && write && !announcement.text.is_empty() {
            self.unwritten.push(announcement.text.clone());
        }
        if self.announcements.len() >= 64 {
            self.announcements.remove(0);
        }
        self.announcements.push(announcement);
    }

    /// Draw for assistive technology: the terminal's cursor on what has the
    /// focus (its caret, else its selected item, else its corner), boxes
    /// as blanks, no colour, a `>` on selected items, no animation. The
    /// cursor is hidden while a frame is written and shown once it is back
    /// on the focus; a frame that changes nothing does not move it. On by
    /// default when `INTUITUIVE_ACCESSIBLE` is set (to anything but `0`;
    /// `linear` turns on [linear mode](Self::linear) instead), or rs-rich's
    /// `RICH_A11Y` names `screen-reader`.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let picked = signal(1usize);
    ///     list(|| vec!["one".into(), "two".into()], picked).on_key("q", |cx| cx.quit())
    /// })
    /// .accessible(true);
    /// let screen = app.render_with(&["q"], 10, 2).unwrap();
    /// assert_eq!(screen[1].trim_end(), "> two");
    /// ```
    #[must_use]
    pub fn accessible(mut self, on: bool) -> App {
        self.accessible = on;
        self
    }

    /// Linear mode, for screen reader users: no screen is drawn. The
    /// accessibility tree is written as lines of plain text, in reading
    /// order ([`AccessNode::describe`](crate::a11y::AccessNode::describe)),
    /// and after each event only the lines of what changed, like a
    /// transcript, which a screen reader reads as it arrives. The focus
    /// moving is written as `→ ` and the line of what has it; toasts and
    /// [`Ctx::announce`] as their text. There is no cursor addressing, no
    /// alternate screen, no mouse, no colour and no synchronized output;
    /// keys work as usual. On by default when `INTUITUIVE_ACCESSIBLE` is
    /// `linear`.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let picked = signal(0usize);
    ///     list(|| vec!["one".into(), "two".into()], picked)
    ///         .label("Numbers")
    ///         .on_key("q", |cx| cx.quit())
    /// })
    /// .linear(true);
    /// let mut driver = app.driver(20, 4);
    /// driver.update(std::time::Duration::ZERO);
    /// let out = driver.render().unwrap();
    /// assert_eq!(out, "→ Numbers, list, 1 of 2: one, selected\r\n");
    /// ```
    #[must_use]
    pub fn linear(mut self, on: bool) -> App {
        self.linear = on;
        self
    }

    /// Whether frames are drawn as text for assistive technology: no boxes,
    /// no colour, markers on selected items, no animation.
    fn text_mode(&self) -> bool {
        self.accessible || self.linear
    }

    /// Where announcements go as they happen: toasts, a screen or dialog
    /// opening, [live](crate::Node::live) nodes changing, and
    /// [`Ctx::announce`]. [`Driver::take_announcements`] has them too.
    #[must_use]
    pub fn announcer(mut self, announcer: impl crate::a11y::Announcer + 'static) -> App {
        self.announcer = Some(Box::new(announcer));
        self
    }

    /// Read the stylesheet file again if it changed since it was last read.
    fn reload_sheet(&mut self) {
        let Some(SheetSource {
            file: Some(file), ..
        }) = &mut self.sheet
        else {
            return;
        };
        let stamp = std::fs::metadata(&file.path)
            .ok()
            .map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len()));
        if stamp == file.stamp && (stamp.is_some() || file.error.is_some()) {
            // As for the theme file: a fresh file is looked at, in case a
            // same-length edit landed within one tick.
            let fresh = stamp.is_some_and(|(modified, _)| {
                modified
                    .elapsed()
                    .map_or(true, |age| age < Duration::from_secs(2))
            });
            if !fresh {
                return;
            }
            let now = std::fs::read_to_string(&file.path).ok();
            if now.is_none() || now == file.read {
                return;
            }
        }
        file.stamp = stamp;
        let read = std::fs::read_to_string(&file.path).map_err(|e| e.to_string());
        file.read = read.as_ref().ok().cloned();
        let parsed = read.and_then(|text| {
            crate::Stylesheet::parse(&text)
                .map(|sheet| (sheet, text))
                .map_err(|e| e.to_string())
        });
        match parsed {
            Ok((sheet, text)) => {
                file.good = Some(text);
                file.error = None;
                self.sheet_warnings(&sheet);
                let source = self.sheet.as_mut().expect("a stylesheet");
                source.sheet = sheet;
                source.generation = sheet_generation();
                self.restack = true;
            }
            Err(error) => {
                let repeated = file.error.as_ref() == Some(&error);
                file.error = Some(error.clone());
                if !repeated {
                    self.sheet_error(&error);
                }
            }
        }
    }

    /// Call `tick` every `interval` (a clock, a poll, an animation).
    #[track_caller]
    #[must_use]
    pub fn every(mut self, interval: Duration, tick: impl FnMut(&mut Ctx) + 'static) -> App {
        let at = Location::caller();
        let ticker = self.runtime.enter(|| Ticker::every(interval, tick, at));
        self.layers[0].timers.push(ticker);
        self
    }

    /// Run inline: in `height` rows below the cursor (fewer if the
    /// terminal is shorter), rather than on the alternate screen. What the
    /// app last showed stays in the scrollback when it ends, like a
    /// command's output. The mouse is left to the terminal, so its
    /// scrollback and selection keep working (see [`mouse`](Self::mouse)).
    /// [`Ctx::print_above`] prints lines into the scrollback above it.
    #[must_use]
    pub fn inline(mut self, height: u16) -> App {
        self.inline = Some(height.max(1));
        self
    }

    /// Whether [`run`](Self::run) captures the mouse: `Some(true)` even
    /// inline (clicks, the wheel and hover reach the app, and the
    /// terminal's own selection needs Shift), `Some(false)` never, even
    /// full-screen (the terminal keeps its selection and scrollback).
    /// `None`, the default, captures it full-screen and leaves it to the
    /// terminal inline.
    #[must_use]
    pub fn mouse(mut self, capture: Option<bool>) -> App {
        self.mouse = capture;
        self
    }

    /// Whether the app captures the mouse, by [`mouse`](Self::mouse) and
    /// the rule.
    fn captures_mouse(&self) -> bool {
        self.mouse.unwrap_or(self.inline.is_none() && !self.linear)
    }

    /// The terminal options [`run_with`](Self::run_with) starts its
    /// session with on `backend`: the alternate screen unless inline or
    /// linear, the mouse as [`mouse`](Self::mouse) says, bracketed paste,
    /// the keyboard and synchronized output as set. For a loop of your own
    /// that starts its own [`Session`].
    pub fn session_options(&self, backend: BackendKind) -> SessionOptions {
        // Linear, lines are written where the terminal's cursor is.
        let full = self.inline.is_none() && !self.linear;
        SessionOptions::default()
            .alternate_screen(full)
            .mouse(self.captures_mouse())
            .bracketed_paste(true)
            .legacy_keys(self.legacy_keys)
            .all_keys(self.all_keys)
            .backend(backend)
            // Linear, lines are appended as they come: nothing to hold.
            .synchronized_output(if self.linear {
                Some(false)
            } else {
                self.synchronized_output
            })
    }

    /// Before each event, wait for the [tasks](crate::spawn) in flight to
    /// deliver their results. For tests, which then see a task's result on
    /// the next frame however fast the machine is; off by default. It also
    /// puts [`latest`](crate::latest) threads that keep a beat with
    /// [`Latest::sleep`](crate::Latest::sleep) (and
    /// [`latest_every`](crate::latest_every)) on the app's clock, and
    /// waits each turn until those due have sent their values and sleep
    /// again: a thread-fed app is the same frame by frame on every run.
    /// A `latest` thread that waits on something else (a pipe) holds each
    /// turn up to 5 seconds.
    #[must_use]
    pub fn wait_for_tasks(mut self, on: bool) -> App {
        self.wait_for_tasks = on;
        self
    }

    /// Use `theme` (see [`Theme`]).
    #[must_use]
    pub fn theme(mut self, theme: Theme) -> App {
        self.theme_base = theme;
        self.theme_set = true;
        self.retheme_now();
        self
    }

    /// Render with `console` (its colour system and options) instead of
    /// one detected from the terminal. A theme with a form for the
    /// console's colours ([`Theme::for_colors`]) draws in that form.
    #[must_use]
    pub fn console(mut self, console: Console) -> App {
        self.console = Some(console);
        self.retheme_now();
        self
    }

    /// The colours the app's console shows: its own console's, else true
    /// colour.
    fn color_system(&self) -> Option<ColorSystem> {
        match &self.console {
            Some(console) if console.no_color() => None,
            Some(console) => console.color_system(),
            None => self.colors.unwrap_or(Some(ColorSystem::Truecolor)),
        }
    }

    /// What the environment says of the terminal's colours, where it says
    /// the terminal shows fewer than true colour: [`COLORS_VAR`] first
    /// (`truecolor`, `256`, `16` or `none`), then `COLORTERM` (true
    /// colour), a `TERM` known for 16 colours, and Apple's Terminal (256).
    /// `None` leaves true colour, as before: a terminal is not taken for a
    /// lesser one on a guess.
    fn colors_from_env() -> Option<Option<ColorSystem>> {
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        if let Some(asked) = var(COLORS_VAR) {
            return match asked.trim().to_ascii_lowercase().as_str() {
                "truecolor" | "24bit" => Some(Some(ColorSystem::Truecolor)),
                "256" => Some(Some(ColorSystem::EightBit)),
                "16" => Some(Some(ColorSystem::Standard)),
                "none" | "0" => Some(None),
                _ => None,
            };
        }
        if var("COLORTERM").is_some_and(|value| value == "truecolor" || value == "24bit") {
            return None;
        }
        let term = var("TERM").unwrap_or_default();
        if [
            "linux",
            "ansi",
            "vt100",
            "xterm-color",
            "xterm-16color",
            "screen",
            "rxvt",
        ]
        .contains(&term.as_str())
        {
            return Some(Some(ColorSystem::Standard));
        }
        if var("TERM_PROGRAM").is_some_and(|value| value == "Apple_Terminal") {
            return Some(Some(ColorSystem::EightBit));
        }
        None
    }

    /// The theme the app draws in: the theme in code, in the form for the
    /// console's colours, with the theme file's last good styles over it.
    fn retheme_now(&mut self) {
        let base = self.theme_base.for_colors(self.color_system());
        let good = self.theme_file.as_ref().and_then(|file| file.good.clone());
        self.theme = match good {
            Some(text) => base.clone().with_config(&text).unwrap_or(base),
            None => base,
        };
        self.runtime.look.set(self.theme.look);
    }

    /// A headless driver's theme, when code set none and
    /// [`TEST_THEME_VAR`] names one.
    fn pin_test_theme(&mut self) {
        if self.theme_set {
            return;
        }
        if let Some(theme) = std::env::var(TEST_THEME_VAR)
            .ok()
            .and_then(|name| Theme::named(name.trim()))
        {
            self.theme_base = theme;
            self.retheme_now();
        }
    }

    /// The colours painted under every cell of the app: the theme's
    /// ground, for a full-screen app that draws cells.
    fn painted_ground(&self) -> Option<Style> {
        if self.inline.is_some() || self.text_mode() {
            return None;
        }
        self.theme.painted_ground()
    }

    /// Whether to hand each frame's plain text to the backend, as the
    /// headless driver records it (on by default; [`run`](Self::run) turns
    /// it off).
    #[must_use]
    pub fn text_frames(mut self, on: bool) -> App {
        self.text_frames = on;
        self
    }

    /// A handle other threads use to change the app's state.
    pub fn proxy(&self) -> Proxy {
        self.runtime.proxy()
    }

    /// Counters from the last frame.
    pub fn stats(&self) -> FrameStats {
        self.stats.get()
    }

    /// The app's [`FrameStats`], readable after it has run: [`run`](Self::run)
    /// and [`run_on`](Self::run_on) take the app, so take this first.
    pub fn stats_handle(&self) -> StatsHandle {
        self.stats.clone()
    }

    /// Draw at most `fps` frames a second when the app runs its own loop
    /// ([`run`](Self::run), [`run_on`](Self::run_on)): what changes in
    /// between waits, and the next frame draws it all, so an app fed
    /// faster than it can draw (a game at 60 Hz, a thread sending frames)
    /// shows the newest state at a steady rate instead of falling behind.
    /// Input and timers are still handled as they come. Frames held back
    /// are counted in [`FrameStats::skipped`]. 0 draws as often as there
    /// is something to draw, the default. A [`Driver`] draws whenever it
    /// is asked to.
    ///
    /// ```
    /// use intuituive::interact::headless::{Headless, Script};
    /// use intuituive::prelude::*;
    /// use std::time::Duration;
    ///
    /// let app = App::new(|| {
    ///     let n = signal(0);
    ///     every(Duration::from_millis(10), move |_| n.update(|n| *n += 1));
    ///     text!("{n}").on_key("q", |cx| cx.quit())
    /// })
    /// .max_fps(20);
    /// let stats = app.stats_handle();
    /// let script = Script::new().wait(Duration::from_secs(1)).keys("q");
    /// app.run_on(&mut Headless::new(script, 5, 1)).unwrap();
    /// // A hundred ticks, twenty-odd frames.
    /// assert!(stats.get().frames <= 22, "{:?}", stats.get());
    /// ```
    #[must_use]
    pub fn max_fps(mut self, fps: u32) -> App {
        self.frame_time = (fps > 0).then(|| Duration::from_secs(1) / fps);
        self
    }

    /// How each frame's changes become bytes (see [`PaintStrategy`]):
    /// [`Best`](PaintStrategy::Best) by default, or what the
    /// `RICH_PAINT_STRATEGY` environment variable names (`cells`, `rows`,
    /// `full`, `scroll` or `best`) when the app does not choose. `best`
    /// scrolls rows that moved and otherwise paints cells; scrolling is off
    /// on Windows, under tmux, inline and over a picture, and
    /// [`terminal_scroll`](App::terminal_scroll) overrides it. Every
    /// strategy shows the same screen; [`FrameStats::painted`] says which
    /// one each frame used and what it wrote.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::screen::PaintStrategy;
    ///
    /// let app = App::new(|| label("hello")).paint_strategy(PaintStrategy::Cells);
    /// let mut driver = app.driver(10, 1);
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "hello");
    /// ```
    #[must_use]
    pub fn paint_strategy(mut self, strategy: PaintStrategy) -> App {
        self.paint_strategy = Some(strategy);
        self
    }

    /// Whether [`PaintStrategy::Scroll`] and [`PaintStrategy::Best`] may
    /// move rows with the terminal's own scrolling. Unset, it is on, but
    /// off on Windows (whose consoles have been seen to scroll the wrong
    /// rows) and under tmux; set, it holds wherever the app runs.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| label("hello")).terminal_scroll(false);
    /// let mut driver = app.driver(10, 1);
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "hello");
    /// ```
    #[must_use]
    pub fn terminal_scroll(mut self, on: bool) -> App {
        self.terminal_scroll = Some(on);
        self
    }

    /// Stack toasts and [notifications](Ctx::notify) in `corner`, newest
    /// nearest it: [`Corner::BottomRight`] by default, Yazi's
    /// [`Corner::TopRight`].
    #[must_use]
    pub fn toasts_at(mut self, corner: Corner) -> App {
        self.toast_corner = corner;
        self
    }

    /// Draw terminal graphics (Kitty, iTerm2 and Sixel images) beside the
    /// cells: after each frame's cells are written, `source` finds the
    /// [placements](rich_ext::frame::Placement) on the screen's cells, and
    /// those that are new, moved, on another animation frame or wiped by
    /// cells written over them are drawn again (rs-rich-ext's
    /// `rich_ext::frame::plan`, as its `Surface::graphics` does);
    /// an overlay that went away has its cells repainted. The cells under a
    /// placement are what a terminal without graphics shows, so the frame
    /// stays exact either way. When the app ends, `source` releases what
    /// the terminal holds. Choosing a protocol the terminal supports is the
    /// source's.
    #[must_use]
    pub fn graphics(mut self, source: std::sync::Arc<dyn rich_ext::frame::PlacementSource>) -> App {
        self.graphics = Some(source);
        self
    }

    /// The widest a [notification](Ctx::notify) grows: 48 cells by
    /// default, or a share of the screen ([`Size::Percent`]); never wider
    /// than the screen. A notification is as wide as its body's longest
    /// line and its title within that, and wraps beyond it.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::{Corner, Level};
    ///
    /// let error = "Failed to rename notes.txt: permission denied (os error 13)";
    /// let app = App::new(move || label("").on_key("e", move |cx| cx.notify(Level::Error, "Rename", error)))
    ///     .toasts_at(Corner::TopRight)
    ///     .notify_width(Size::Percent(90));
    /// let mut driver = app.driver(80, 6);
    /// driver.press("e");
    /// // One line: the box's body row, then its bottom edge.
    /// assert!(driver.screen().plain()[1].contains(error));
    /// assert!(driver.screen().plain()[2].contains("╰───"));
    /// ```
    #[must_use]
    pub fn notify_width(mut self, width: Size) -> App {
        self.notify_width = width;
        self
    }

    /// Show the which-key pop-up while a [key
    /// sequence](crate::Node::bind_sequence) is under way: what can follow
    /// the keys pressed so far, with their descriptions, in up to three
    /// columns in a box at the bottom of the screen (Yazi's). It shows at
    /// once; [`which_key_delay`](Self::which_key_delay) waits first. Off by
    /// default. Its keys are in the theme's `which_key.key` style (else
    /// `accent`), the two cells after them in `which_key.sep`, and the
    /// descriptions in `which_key.desc`; a description too long for its
    /// column ends in `…`, two cells short of the next column's keys.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     label("files")
    ///         .bind_sequence("g g", "Go to the top", |_| {})
    ///         .bind_sequence("g h", "Go home", |_| {})
    /// })
    /// .which_key(true);
    /// let mut driver = app.driver(44, 6);
    /// driver.press("g");
    /// let rows = driver.screen().plain();
    /// assert!(rows[3].contains("g  Go to the top") && rows[3].contains("h  Go home"));
    /// ```
    #[must_use]
    pub fn which_key(mut self, on: bool) -> App {
        self.which_key = on.then_some(Duration::ZERO);
        self
    }

    /// Turn the [which-key](Self::which_key) pop-up on, shown once a
    /// sequence has waited `delay` for its next key (which-key.nvim's
    /// habit: a sequence typed quickly shows nothing).
    #[must_use]
    pub fn which_key_delay(mut self, delay: Duration) -> App {
        self.which_key = Some(delay);
        self
    }

    /// Open the [command palette](Ctx::command_palette) with `keys` (say
    /// `"ctrl+p"`), when no binding of the app used them.
    #[must_use]
    pub fn palette_key(mut self, keys: &str) -> App {
        self.palette_key = crate::node::parse_keys(keys);
        self
    }

    /// Add a mode: a stack of screens of its own, whose first screen
    /// `build` makes the first time [`Ctx::switch_mode`] shows it, as
    /// Textual's `App.MODES` do (a dashboard, its settings, its help, each
    /// with its own history). The app starts in [`DEFAULT_MODE`], the
    /// stack `App::new`'s closure built.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| label("home").on_key("s", |cx| cx.switch_mode("settings")))
    ///     .mode("settings", || {
    ///         label("settings").on_key("h", |cx| cx.switch_mode(intuituive::DEFAULT_MODE))
    ///     });
    /// let mut driver = app.driver(10, 1);
    /// driver.press("s");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "settings");
    /// driver.press("h");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "home");
    /// ```
    #[must_use]
    pub fn mode(mut self, name: &str, build: impl FnOnce() -> Node + 'static) -> App {
        self.modes
            .retain(|mode| mode.name != name || name == DEFAULT_MODE);
        if name != DEFAULT_MODE {
            self.modes.push(Mode {
                name: name.to_string(),
                build: Some(Box::new(build)),
                stash: None,
            });
        }
        self
    }

    /// Where the command palette's *Screenshot* puts its files
    /// (`screenshot-1.svg`, then the next free number): the current
    /// directory unless set.
    #[must_use]
    pub fn screenshot_dir(mut self, dir: impl Into<std::path::PathBuf>) -> App {
        self.screenshot_dir = Some(dir.into());
        self
    }

    /// Add `provider`'s hits to the command palette: it is searched as the
    /// query changes, and its hits are merged in by score as they come
    /// (see [`Provider`](crate::Provider)).
    #[must_use]
    pub fn provider(mut self, provider: impl crate::commands::Provider) -> App {
        self.providers.push(Rc::new(provider));
        self
    }

    /// The commands the palette offers on its own (all of
    /// [`SystemCommands`](crate::SystemCommands) unless set).
    #[must_use]
    pub fn system_commands(mut self, commands: crate::commands::SystemCommands) -> App {
        self.system_commands = commands;
        self
    }

    /// The app's title: a screenshot's window title, and what a
    /// [`header`](crate::header) shows.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> App {
        self.title = Some(title.into());
        self
    }

    /// Maximize the focused pane (the nearest
    /// [maximizable](crate::Node::maximizable) node on the focus's path)
    /// with `keys` (say `"ctrl+m"`), or restore it, when no binding of the
    /// app used them. Off unless set; Esc that nothing used restores too.
    #[must_use]
    pub fn maximize_key(mut self, keys: &str) -> App {
        self.maximize_key = crate::node::parse_keys(keys);
        self
    }

    /// Open the [help](Ctx::help) with `keys` (say `"f1"`), when no binding
    /// of the app used them.
    #[must_use]
    pub fn help_key(mut self, keys: &str) -> App {
        self.help_key = crate::node::parse_keys(keys);
        self
    }

    /// Have [`run`](Self::run) ask a terminal with the kitty keyboard
    /// protocol to report every key (its flag 8, see
    /// [`SessionOptions::all_keys`]): text keys report their release too,
    /// so [`held_keys`] and [`Node::on_key_up`] work for `w` and Space,
    /// and a modifier on its own is a key (`shift`, `ctrl`), as a game
    /// wants. Off by default. [`Ctx::releases_reported`] says what the
    /// terminal does.
    #[must_use]
    pub fn all_keys(mut self, on: bool) -> App {
        self.all_keys = on;
        self
    }

    /// Make up the release of a key whose release the terminal does not
    /// report, once `hold` passes without the key being pressed or
    /// repeated again: [`held_keys`], [`Node::on_key_up`] and
    /// [`Node::repeat`] then work on every terminal, approximately. Pick
    /// `hold` longer than the terminal's repeat delay (often 500 ms, set
    /// by the system), or a held key is let go before its repeats come,
    /// and pressed again when they do. `None` (the default) makes none up.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::held_keys;
    /// use std::time::Duration;
    ///
    /// let app = App::new(|| {
    ///     let held = held_keys();
    ///     text(move || format!("{} held", held.get().len()))
    /// })
    /// .synthesize_releases(Some(Duration::from_millis(600)));
    /// let mut driver = app.driver(10, 1);
    /// driver.press("w");
    /// driver.advance(Duration::from_millis(599));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "1 held");
    /// driver.advance(Duration::from_millis(1));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "0 held");
    /// ```
    ///
    /// To hold a key longer after its press than after its repeats, use
    /// [`synthesize_releases_with`](Self::synthesize_releases_with):
    /// `Some(hold)` here is [`Holds::same(hold)`](Holds::same).
    #[must_use]
    pub fn synthesize_releases(mut self, hold: Option<Duration>) -> App {
        self.synthesize = hold.map(Holds::same);
        self
    }

    /// Make up the release of a key whose release the terminal does not
    /// report, as [`synthesize_releases`](Self::synthesize_releases) does,
    /// with one hold after the press and another after each repeat: the
    /// key stays held across the keyboard's repeat delay, and is let go
    /// soon after its last repeat. A key whose release is reported is
    /// never let go by a timeout.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::{held_keys, Holds};
    /// use std::time::Duration;
    ///
    /// let ms = Duration::from_millis;
    /// let app = App::new(|| {
    ///     let held = held_keys();
    ///     text(move || format!("{} held", held.get().len()))
    /// })
    /// .synthesize_releases_with(Holds::new(ms(400), ms(120)));
    /// let mut driver = app.driver(10, 1);
    /// driver.press("w");
    /// driver.advance(ms(300));
    /// driver.press("w"); // the terminal's first repeat
    /// driver.advance(ms(119));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "1 held");
    /// driver.advance(ms(1));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "0 held");
    /// ```
    #[must_use]
    pub fn synthesize_releases_with(mut self, holds: Holds) -> App {
        self.synthesize = Some(holds);
        self
    }

    /// Whether [`run`](Self::run) reads keys as a legacy terminal sends
    /// them (off by default). Off, a terminal with the kitty keyboard
    /// protocol has it turned on: Tab and Ctrl+I are told apart, and widgets
    /// get [`WidgetEvent::KeyUp`].
    #[must_use]
    pub fn legacy_keys(mut self, on: bool) -> App {
        self.legacy_keys = on;
        self
    }

    /// Whether [`run`](Self::run) writes each frame as one synchronized
    /// update (DEC private mode 2026), which the terminal shows whole:
    /// `Some(true)` always, `Some(false)` never. `None`, the default, leaves
    /// it to `RICH_SYNC_OUTPUT` (`0` off, `1` on) and then to the terminal,
    /// asked at start-up with the kitty keyboard query (not asked with
    /// [`legacy_keys`](Self::legacy_keys)). See
    /// [`SessionOptions::synchronized_output`].
    #[must_use]
    pub fn synchronized_output(mut self, on: Option<bool>) -> App {
        self.synchronized_output = on;
        self
    }

    /// Whether a drag with the mouse that no node uses selects text, which
    /// is copied to the clipboard when the button is released (on by
    /// default). With the mouse captured, the terminal cannot select by
    /// itself.
    #[must_use]
    pub fn selectable(mut self, on: bool) -> App {
        self.selectable = on;
        self
    }

    /// Below `width` x `height` cells, show `message` (console markup)
    /// centred instead of the app, as a fixed-layout app or a game does on
    /// a terminal too small for it. Meanwhile keys go nowhere but `q`,
    /// which quits (as Ctrl+C does anyway); the app keeps its state, its timers run, and it
    /// comes back as it was once the terminal is big enough. Pop-ups and
    /// modals open over it as ever.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| label("board")).min_size(20, 5, "Terminal must be at least 20 x 5!");
    /// let mut driver = app.driver(40, 5);
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "board");
    /// driver.resize(12, 5);
    /// driver.settle();
    /// let shown = driver.screen().plain().join("\n");
    /// assert!(shown.contains("Terminal") && !shown.contains("board"));
    /// driver.resize(20, 5);
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "board");
    /// ```
    #[must_use]
    pub fn min_size(self, width: u16, height: u16, message: impl Into<String>) -> App {
        let message = message.into();
        self.min_size_with(width, height, move || {
            crate::node::label(message.clone()).text_align(crate::TextAlign::Center)
        })
    }

    /// [`min_size`](Self::min_size) with a message in several forms,
    /// longest first: the longest that fits the terminal's width is shown,
    /// on one line, centred (diskonaut's `Terminal window is too small`,
    /// then `Window too small`, then `!!!`). None fits: the last, cut.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| label("map")).min_size_forms(
    ///     50,
    ///     15,
    ///     ["Terminal window is too small", "Too small", "!"],
    /// );
    /// let mut driver = app.driver(30, 5);
    /// driver.settle();
    /// assert!(driver.screen().plain().join("").contains("Terminal window is too small"));
    /// driver.resize(12, 5);
    /// driver.settle();
    /// assert!(driver.screen().plain().join("").contains("Too small"));
    /// ```
    #[must_use]
    pub fn min_size_forms<S: Into<String>>(
        self,
        width: u16,
        height: u16,
        forms: impl IntoIterator<Item = S>,
    ) -> App {
        let forms: Vec<String> = forms.into_iter().map(Into::into).collect();
        self.min_size_with(width, height, move || {
            let forms = forms.clone();
            crate::node::fit_text(move || forms.clone())
        })
    }

    /// [`min_size`](Self::min_size) with a node of its own: what `too_small`
    /// builds is shown centred, at its own size, below `width` x `height`
    /// (a boxed message in the app's colours, a tip under it). It is built
    /// when the terminal is first too small, and kept; it may read signals
    /// ([`viewport`](crate::viewport) among them). Keys go nowhere but `q`,
    /// as with `min_size`, and to the node's own bindings.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| label("board")).min_size_with(30, 10, || {
    ///     label("Too small!").panel("").border(Border::Plain)
    /// });
    /// let mut driver = app.driver(16, 5);
    /// driver.settle();
    /// let rows = driver.screen().plain();
    /// assert_eq!(rows[1], "  ┌──────────┐  ");
    /// assert_eq!(rows[2], "  │Too small!│  ");
    /// ```
    #[must_use]
    pub fn min_size_with(
        mut self,
        width: u16,
        height: u16,
        too_small: impl Fn() -> Node + 'static,
    ) -> App {
        use crate::node::{column, label, row, switch};
        let runtime = self.runtime.clone();
        let root = runtime.enter(|| {
            let app = std::mem::replace(&mut self.layers[0].root, label(""));
            let app = std::cell::RefCell::new(Some(app));
            let viewport = crate::reactive::viewport();
            let small = move || {
                let (w, h) = viewport.get();
                (w, h) != (0, 0) && (w < width || h < height)
            };
            switch(small, move |small| match small {
                true => column([row([too_small().auto()])
                    .justify(crate::Justify::Center)
                    .auto()])
                .justify(crate::Justify::Center)
                .on_key("q", |cx| cx.quit()),
                false => app.borrow_mut().take().unwrap_or_else(|| label("")),
            })
        });
        self.layers[0].root = root;
        self
    }

    /// Run in the terminal, on the alternate screen (or
    /// [inline](Self::inline)), until a handler calls [`Ctx::quit`] or
    /// Ctrl+C is pressed. The terminal is driven with crossterm; see
    /// [`run_with`](Self::run_with) for the others.
    pub fn run(self) -> io::Result<()> {
        self.run_with(BackendKind::default())
    }

    /// [`run`](Self::run), with the terminal driven by `backend`: crossterm
    /// (what `run` uses), or termion or termwiz with this crate's features
    /// of those names.
    ///
    /// ```no_run
    /// use intuituive::interact::BackendKind;
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| label("hello").on_key("q", |cx| cx.quit()));
    /// app.run_with(BackendKind::Crossterm)?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn run_with(self, backend: BackendKind) -> io::Result<()> {
        self.run_terminal(backend).map(|_| ())
    }

    /// [`run`](Self::run), returning the value a handler ended the app with
    /// ([`Ctx::quit_with`]): `None` when it ended otherwise, or with a value
    /// that is not a `T`.
    ///
    /// ```no_run
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let selected = signal(0usize);
    ///     let items = || vec!["red".to_string(), "green".into(), "blue".into()];
    ///     list(items, selected).on_key("enter", move |cx| cx.quit_with(selected.get()))
    /// });
    /// let picked: Option<usize> = app.run_for()?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn run_for<T: 'static>(self) -> io::Result<Option<T>> {
        let exit = self.run_terminal(BackendKind::default())?;
        Ok(exit.and_then(|value| value.downcast::<T>().ok().map(|value| *value)))
    }

    /// Run in a terminal session on `backend`; what the app ended with.
    ///
    /// The terminal is given back on every way out as rs-rich-interact's
    /// session promises (raw mode, the alternate screen, the mouse, the
    /// caret's shape, …); an app with [graphics](Self::graphics) also has
    /// its Kitty images deleted then.
    fn run_terminal(self, backend: BackendKind) -> io::Result<Option<Box<dyn std::any::Any>>> {
        let mut session = Session::start(self.session_options(backend))?;
        if self.linear {
            // The cursor stays at the end of what was written.
            session.write("\x1b[?25h")?;
        }
        let mut app = self;
        app.text_frames = false;
        // The terminal's colours, and the user's theme, from the
        // environment.
        if app.console.is_none() {
            app.colors = App::colors_from_env();
        }
        if !app.theme_set
            && let Some(theme) = std::env::var(THEME_VAR)
                .ok()
                .and_then(|name| Theme::named(name.trim()))
        {
            app.theme_base = theme;
        }
        app.retheme_now();
        // Images placed with the Kitty protocol stay on the terminal after
        // the app unless deleted: on a panic or a terminating signal, the
        // session deletes them as it gives the terminal back. Sixel and
        // iTerm2 images are cells, which the alternate screen takes away.
        let graphics = app.graphics.is_some();
        if graphics {
            rich_interact::set_restore_sequence(KITTY_DELETE_ALL);
        }
        let ended = app.run_loop(&mut session, false);
        // A finish that ran released them itself (or kept an inline
        // frame's on purpose).
        if graphics {
            rich_interact::set_restore_sequence("");
        }
        // Lines printed above a full-screen app go to the terminal once it
        // is back.
        drop(session);
        if !ended.printed.is_empty() {
            use std::io::Write;
            let mut out = io::stdout().lock();
            for row in &ended.printed {
                let _ = writeln!(out, "{row}\x1b[0m");
            }
            let _ = out.flush();
        }
        ended.result
    }

    /// Run on `backend`: a terminal session, or the headless driver. The
    /// app owns the loop: it waits for events, runs timers and draws. To
    /// own the loop yourself, use [`driver`](Self::driver), which this is
    /// built on.
    ///
    /// On a backend that [can suspend](Backend::can_suspend) (a terminal
    /// on Unix), Ctrl+Z that no binding on the focused path uses suspends
    /// the app as the shell expects, and `fg` draws it again.
    pub fn run_on(self, backend: &mut impl Backend) -> io::Result<()> {
        self.run_on_for::<()>(backend).map(|_| ())
    }

    /// [`run_on`](Self::run_on), returning the value a handler ended the
    /// app with ([`Ctx::quit_with`]), if it is a `T`. Lines printed above a
    /// full-screen app ([`Ctx::print_above`]) are written to `backend`
    /// after the app's last frame.
    ///
    /// ```
    /// use intuituive::interact::headless::{Headless, Script};
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| label("pick").on_key("y", |cx| cx.quit_with("yes")));
    /// let mut backend = Headless::new(Script::new().keys("y"), 10, 1);
    /// assert_eq!(app.run_on_for::<&str>(&mut backend).unwrap(), Some("yes"));
    /// ```
    pub fn run_on_for<T: 'static>(mut self, backend: &mut impl Backend) -> io::Result<Option<T>> {
        self.pin_test_theme();
        let ended = self.run_loop(backend, true);
        let exit = ended.result?;
        Ok(exit.and_then(|value| value.downcast::<T>().ok().map(|value| *value)))
    }

    /// The loop of [`run_on`](Self::run_on): what the app ended with, and
    /// the lines printed above a full-screen app, written to `backend`
    /// after the last frame when `write_printed` (else for the caller to
    /// write once the terminal is back).
    fn run_loop(self, backend: &mut impl Backend, write_printed: bool) -> Ended {
        let (width, height) = backend.size();
        let inline = self.inline.is_some();
        let text_frames = self.text_frames;
        let linear = self.linear;
        let frame_time = self.frame_time;
        let mut last_frame: Option<Duration> = None;
        let mut driver = self.driver_on(width, height);
        driver.set_cell_pixels(backend.cell_pixels());
        driver.set_clipboard(backend.clipboard().is_ok());
        driver.set_releases(backend.releases_reported());
        // A value from another thread ends the wait on the terminal.
        if let Some(waker) = backend.waker() {
            driver.set_waker(move || waker.wake());
        }
        // A frame as one synchronized update, where the backend writes
        // them; linear lines as they are, since they are appended and
        // there is no frame to hold. Nothing for output that is empty.
        fn put(backend: &mut impl Backend, linear: bool, out: &str) -> io::Result<()> {
            if out.is_empty() {
                return Ok(());
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if linear {
                    backend.write(out)
                } else {
                    backend.write_frame(out)
                }
            }));
            if !matches!(&result, Ok(Ok(()))) && !linear && backend.alternate_screen() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = backend.write("\x1b[?2026l\x1b[?7h");
                }));
            }
            match result {
                Ok(result) => result,
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        // Text a handler copied, or the mouse selected, onto the clipboard:
        // after every step that runs handlers (timers, tasks and watches in
        // `update`, lifecycle events in `render`, input in `event`), so a
        // copy is neither late nor lost to a quit.
        fn copy_all(driver: &mut Driver, backend: &mut impl Backend) {
            for text in driver.take_copies() {
                if backend.copy(&text).is_ok() {
                    driver.copied(&text);
                }
            }
            for _ in 0..driver.take_bells() {
                let _ = backend.write("\x07");
            }
        }
        // Programs handlers gave the terminal to: run each with the
        // terminal as it was, then draw everything again.
        fn hand_off(
            driver: &mut Driver,
            backend: &mut impl Backend,
            linear: bool,
            inline: bool,
        ) -> io::Result<()> {
            while let Some(mut handoff) = driver.take_handoff() {
                put(backend, linear, &driver.suspend())?;
                let result = backend.handoff(&mut handoff.command);
                if linear {
                    backend.write("\x1b[?25h")?;
                }
                let (columns, rows) = backend.size();
                if inline {
                    driver.set_origin(backend.origin());
                }
                driver.set_cell_pixels(backend.cell_pixels());
                driver.resize(columns, rows);
                driver.handed_back(handoff, result);
            }
            Ok(())
        }
        // One event read from the backend, handled (without drawing):
        // Ctrl+Z suspends unless the app binds it, a resume after SIGTSTP
        // draws everything, and what handlers asked for (copies, programs
        // to run) is done.
        fn deliver(
            driver: &mut Driver,
            backend: &mut impl Backend,
            event: Event,
            linear: bool,
            inline: bool,
        ) -> io::Result<()> {
            match &event {
                // Raw mode turns off the terminal's own Ctrl+Z, so it
                // arrives as a key: suspend as the terminal would have,
                // unless the app binds it. On `fg` everything draws
                // again (inline, in a new region below the shell's
                // lines).
                Event::Key(key)
                    if *key == Key::ctrl('z')
                        && backend.can_suspend()
                        && !driver.app.binds(*key) =>
                {
                    put(backend, linear, &driver.suspend())?;
                    backend.suspend()?;
                    if linear {
                        // The session hides the cursor on the way back;
                        // linear mode reads from where it is.
                        backend.write("\x1b[?25h")?;
                    }
                    let (columns, rows) = backend.size();
                    if inline {
                        driver.set_origin(backend.origin());
                    }
                    driver.set_cell_pixels(backend.cell_pixels());
                    driver.resize(columns, rows);
                    return Ok(());
                }
                // Back from a suspend started outside (SIGTSTP): what
                // is on the screen is the shell's, so the resize this
                // is draws everything, in a new region when inline.
                Event::Resize { .. } if backend.take_resumed() => {
                    let _ = driver.suspend();
                    if linear {
                        backend.write("\x1b[?25h")?;
                    }
                }
                _ => {}
            }
            if inline {
                driver.set_origin(backend.origin());
            }
            driver.set_cell_pixels(backend.cell_pixels());
            driver.event(event);
            copy_all(driver, backend);
            hand_off(driver, backend, linear, inline)
        }
        let result = (|| -> io::Result<()> {
            loop {
                driver.update(backend.elapsed());
                copy_all(&mut driver, backend);
                hand_off(&mut driver, backend, linear, inline)?;
                if driver.is_done() {
                    return Ok(());
                }
                // Keeping to `max_fps`: a frame too soon after the last
                // waits, and the wait ends when it may be drawn.
                let now = backend.elapsed();
                let hold = match (frame_time, last_frame) {
                    (Some(frame), Some(last)) if driver.needs_render() => {
                        Some(last + frame).filter(|&due| due > now)
                    }
                    _ => None,
                };
                if hold.is_some() {
                    driver.app.stats.update(|stats| stats.skipped += 1);
                } else if let Some(out) = driver.try_render()? {
                    last_frame = Some(now);
                    let started = crate::clock::Instant::now();
                    put(backend, linear, &out)?;
                    driver.output_written();
                    let took = started.elapsed();
                    driver.app.stats.update(|stats| {
                        stats.write += took;
                        stats.total_write += took;
                    });
                    if text_frames {
                        backend.painted(&driver.screen().plain().join("\n"));
                    }
                }
                copy_all(&mut driver, backend);
                let wait = match hold {
                    // Until the frame may draw, or something is due first.
                    Some(due) => {
                        let now = backend.elapsed();
                        driver.next_due(now).min(due.saturating_sub(now))
                    }
                    None => driver.timeout(backend.elapsed()),
                };
                let Some(event) = backend.read(Some(wait))? else {
                    continue;
                };
                deliver(&mut driver, backend, event, linear, inline)?;
                // Everything else already waiting goes in before the next
                // frame: keys typed while a frame was slow are handled
                // together, as they came, not one a frame.
                for _ in 1..DRAIN_EVENTS {
                    if driver.is_done() {
                        break;
                    }
                    let Some(event) = backend.read(Some(Duration::ZERO))? else {
                        break;
                    };
                    deliver(&mut driver, backend, event, linear, inline)?;
                }
                if driver.is_done() {
                    return Ok(());
                }
            }
        })();
        // What the app ended with: an error from a handler wins over the
        // loop's own end.
        let failed = driver.take_error();
        let exit = driver.app.exit.take();
        // Inline, `finish` prints what is left above the region itself.
        let printed = if inline {
            Vec::new()
        } else {
            driver.take_printed()
        };
        let rows = driver.printed_rows(&printed);
        // A preflight failure before the first frame owns no output yet.
        // The restoration is written even when the last repaint fails
        // (premeasured cells inline): that error is returned after it.
        let cleanup = if driver.started {
            let (mut output, repaint) = driver.finish_output_parts();
            let written = put(backend, linear, output.as_str());
            if written.is_ok() {
                output.output_written();
            }
            if !inline && !linear && (repaint.is_err() || written.is_err()) {
                let _ = backend.write("\x1b[?2026l\x1b[?7h\x1b[0m\x1b[?25h");
            }
            repaint.and(written)
        } else {
            drop(driver);
            Ok(())
        };
        let result = result.and(cleanup);
        let mut printed = Vec::new();
        if write_printed {
            let text: String = rows.iter().map(|row| format!("{row}\x1b[0m\r\n")).collect();
            if !text.is_empty() {
                let _ = backend.write(&text);
            }
        } else {
            printed = rows;
        }
        let result = match failed {
            Some(error) => Err(error),
            None => result.map(|()| exit),
        };
        Ended { result, printed }
    }

    /// Drive the app from a loop of your own, in a terminal `width` x
    /// `height` cells: you read events (from crossterm, termion, a socket,
    /// a test), and the [`Driver`] turns each into a frame's worth of
    /// bytes. [`run`](Self::run) and [`run_on`](Self::run_on) are this,
    /// with the loop written for you.
    ///
    /// ```
    /// use std::time::Duration;
    /// use intuituive::interact::{Event, Key};
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let count = signal(0);
    ///     text!("count {count}")
    ///         .on_key("+", move |_| count.update(|n| *n += 1))
    ///         .on_key("q", |cx| cx.quit())
    /// });
    /// let mut driver = app.driver(20, 2);
    /// let mut out = String::new();
    /// for key in ["+", "+", "q"] {
    ///     driver.update(Duration::ZERO);
    ///     out += &driver.render().unwrap_or_default();
    ///     driver.event(Event::Key(Key::parse(key).unwrap()));
    ///     if driver.is_done() {
    ///         break;
    ///     }
    /// }
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "count 2");
    /// out += &driver.finish();
    /// assert!(out.contains("count"));
    /// ```
    pub fn driver(mut self, width: u16, height: u16) -> Driver {
        self.pin_test_theme();
        self.driver_on(width, height)
    }

    /// [`driver`](Self::driver), in the theme the app has.
    fn driver_on(mut self, width: u16, height: u16) -> Driver {
        self.sync_tracer();
        self.retheme_now();
        let console = self.console_for(self.columns(width));
        self.last_console = Some(console.clone());
        let mut painter = Painter::new(None);
        if self.inline.is_some() {
            painter = painter.inline();
        }
        painter.set_strategy(
            self.paint_strategy
                .or_else(PaintStrategy::from_env)
                .unwrap_or_default(),
        );
        // tmux redraws a scrolled region itself, so moving rows there saves
        // little; until the benchmark says otherwise, it paints instead.
        if std::env::var_os("TMUX").is_some() {
            painter.set_scroll(false);
        }
        if let Some(on) = self.terminal_scroll {
            painter.set_scroll(on);
        }
        // Accessible: no colour, so no meaning rests on it.
        painter.set_color_system(if self.text_mode() {
            None
        } else {
            console.color_system()
        });
        painter.set_ground(self.painted_ground().as_ref());
        let screen = Screen::new(self.columns(width), self.region(height));
        self.set_viewport(screen.area(), height);
        // Focus what can be focused before the first frame (keyed children
        // appear only once drawn; `keep_focus` catches them after it).
        self.focus_first();
        // `latest` threads start with the app, on its clock in a test.
        self.runtime.start_threads(self.wait_for_tasks);
        Driver {
            app: self,
            painter,
            console,
            screen,
            rows: height,
            cell_pixels: None,
            first: true,
            started: false,
            origin: 0,
            shifted: 0,
            done: false,
            written: Vec::new(),
            written_focus: None,
            damage_log: std::collections::VecDeque::new(),
        }
    }

    /// Run headless at `width` x `height`, pressing `keys` (key names,
    /// one per step, or several separated by spaces), and return the last
    /// screen's rows as plain text. The app need not quit: once the keys
    /// are pressed, it settles (watches set off by the first frames run,
    /// a [`RectHandle`](crate::RectHandle)'s readers load) and the screen
    /// is read. Keys after a quit are dropped; a handed-off program is
    /// taken to have ended with 0. An error the app
    /// [failed](Ctx::fail) with is returned.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let n = signal(0);
    ///     text!("{n}").on_key("+", move |_| n.update(|n| *n += 1))
    /// });
    /// assert_eq!(app.render_with(&["+ +"], 5, 1).unwrap()[0].trim_end(), "2");
    /// ```
    pub fn render_with(self, keys: &[&str], width: u16, height: u16) -> io::Result<Vec<String>> {
        let mut driver = self.driver(width, height);
        let hand_back = |driver: &mut Driver| {
            while let Some(handoff) = driver.take_handoff() {
                driver.handed_back(handoff, Ok(Some(0)));
                driver.settle();
            }
        };
        driver.settle();
        hand_back(&mut driver);
        for key in keys {
            driver.press(key);
            hand_back(&mut driver);
        }
        driver.settle();
        if let Some(error) = driver.take_error() {
            return Err(error);
        }
        Ok(driver.screen().plain())
    }

    fn console_for(&mut self, width: u16) -> Console {
        let mut console = match &self.console {
            Some(console) => console.clone(),
            None => Console::builder()
                .width(width as usize)
                .color_system(self.colors.unwrap_or(Some(ColorSystem::Truecolor)))
                .force_terminal(true)
                .build(),
        };
        console.push_theme(self.theme.rich(), true);
        console
    }

    /// The rows the app draws in: the terminal's, or the inline region's.
    fn region(&self, rows: u16) -> u16 {
        self.inline.map_or(rows, |height| height.min(rows))
    }

    /// Tell nodes the app's [`viewport`](crate::viewport()): `screen` (its
    /// columns less the inspector's, while shown) and, in linear mode,
    /// which lays out as tall as its content, the terminal's `rows`.
    fn set_viewport(&self, screen: Rect, rows: u16) {
        let panel = self.panel_width(screen.width).unwrap_or(0);
        let height = if self.linear { rows } else { screen.height };
        self.runtime
            .viewport()
            .set((screen.width.saturating_sub(panel), height));
    }

    /// The columns the inspector's panel takes from a screen `columns`
    /// wide: none while it is closed, or the screen too narrow, or in
    /// linear mode, which draws nothing for it to sit beside.
    fn panel_width(&self, columns: u16) -> Option<u16> {
        if self.linear {
            return None;
        }
        self.inspector
            .as_ref()
            .and_then(|inspector| inspector.width(columns))
    }

    /// Trace while the inspector is open and its trace not paused; off,
    /// the runtime notes nothing.
    fn sync_tracer(&self) {
        let on = !self.linear && self.inspector.as_ref().is_some_and(Inspector::tracing);
        // A log console takes the trace while no inspector shows it.
        #[cfg(feature = "tracing")]
        let on = on || crate::log::console_tracing();
        self.runtime.tracer.set_on(on);
    }

    /// Whether the inspector's trace, shown, has news: draw a frame.
    fn trace_news(&self) -> bool {
        self.inspector.as_ref().is_some_and(|inspector| {
            inspector.open && inspector.shown && inspector.pane == crate::inspect::Pane::Trace
        }) && self.runtime.tracer.has_pending()
    }

    /// The node that took the event being routed, and how, for the
    /// inspector's trace.
    fn note_used(&mut self, id: NodeId, how: &'static str) {
        if self.used.is_none() && self.runtime.tracer.on() {
            self.used = Some((id, how));
        }
    }

    /// Whether `event` is the inspector's: F12 and Shift+F12, and every key
    /// and paste while it has the keys. The mouse is sorted in
    /// [`inspector_mouse`](Self::inspector_mouse).
    fn inspector_owns(&self, event: &Event) -> bool {
        let Some(inspector) = self.inspector.as_ref().filter(|_| !self.linear) else {
            return false;
        };
        let keys = inspector.open && (inspector.keys || inspector.pick.is_some());
        match event {
            Event::Key(key) => key.code == KeyCode::F(12) || keys,
            Event::KeyUp(_) | Event::Paste(_) => keys,
            _ => false,
        }
    }

    /// A key while the inspector has the keys.
    fn inspector_key(&mut self, key: Key) {
        let layers = &self.layers;
        let focus = layers.last().and_then(|layer| layer.focus);
        let Some(inspector) = self.inspector.as_mut() else {
            return;
        };
        let hit = |x: u16, y: u16| node_at(layers, x, y);
        let rect = |id: NodeId| node_rect(layers, id);
        let probe = Probe {
            focus,
            area: inspector.area,
            hit: &hit,
            rect: &rect,
        };
        let handled = inspector.key(key, &probe);
        self.after_inspector(handled);
    }

    /// Offer `mouse` to the inspector, while it is shown: picking, or on its
    /// panel. Whether it was the inspector's.
    fn inspector_mouse(&mut self, mouse: rich_interact::Mouse) -> bool {
        if self.linear {
            return false;
        }
        let layers = &self.layers;
        let focus = layers.last().and_then(|layer| layer.focus);
        let Some(inspector) = self.inspector.as_mut().filter(|i| i.open && i.shown) else {
            return false;
        };
        let hit = |x: u16, y: u16| node_at(layers, x, y);
        let rect = |id: NodeId| node_rect(layers, id);
        let probe = Probe {
            focus,
            area: inspector.area,
            hit: &hit,
            rect: &rect,
        };
        let panel = inspector.panel;
        let handled = inspector.mouse(mouse, panel, &probe);
        self.after_inspector(handled);
        handled.used
    }

    /// What the inspector asked for after an event.
    fn after_inspector(&mut self, handled: Handled) {
        if handled.redraw {
            self.poke = true;
        }
        if handled.motion {
            // Picking follows the pointer.
            self.motion.0 = true;
        }
        if handled.retrace {
            self.sync_tracer();
        }
    }

    /// Note `mouse` in the inspector's trace (not the pointer moving), with
    /// the node under it; its number, to say later who took it.
    fn trace_mouse(&self, mouse: rich_interact::Mouse) -> Option<u64> {
        if !self.runtime.tracer.on() || mouse.kind == MouseKind::Moved {
            return None;
        }
        let target = node_at(&self.layers, mouse.column, mouse.row);
        self.runtime.tracer.push(Traced::Mouse {
            mouse,
            target,
            used: None,
        })
    }

    /// The columns the app lays out in. Linear mode draws nothing, so a
    /// terminal that reports no size (a new pseudo-terminal) still gets
    /// 80.
    fn columns(&self, columns: u16) -> u16 {
        if self.linear && columns == 0 {
            80
        } else {
            columns
        }
    }

    /// Linear mode: the rows to lay out in, as many as the top screen's
    /// content wants (at least the terminal's, at most [`LINEAR_ROWS`]),
    /// so every node has a place to be read from however few rows the
    /// terminal has.
    fn linear_rows(&self, console: &Console, columns: u16, rows: u16) -> u16 {
        let root = &self.top().root;
        let wanted = self
            .runtime
            .enter(|| root.measure(console, Axis::Vertical, columns, 0));
        wanted.clamp(rows.clamp(1, LINEAR_ROWS), LINEAR_ROWS)
    }

    fn top(&self) -> &Layer {
        self.layers.last().expect("an app always has a screen")
    }

    fn top_mut(&mut self) -> &mut Layer {
        self.layers.last_mut().expect("an app always has a screen")
    }

    fn focus(&self) -> Option<NodeId> {
        self.top().focus
    }

    /// Wait (a while at most) until every task in flight has sent its
    /// result.
    fn settle_tasks(&self) {
        let deadline = crate::clock::Instant::now() + Duration::from_secs(10);
        while self.runtime.tasks.load(std::sync::atomic::Ordering::SeqCst) > 0
            && crate::clock::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The accessibility tree of the top screen (see
    /// [`Driver::accessibility`]).
    fn accessibility(&self, screen: &Screen) -> Vec<crate::a11y::AccessNode> {
        use crate::a11y::{AccessNode, Role, screen_text};
        let focus = self.focus();
        let top = self.top();
        let text_mode = self.text_mode();
        let hidden = self.hidden_rects();
        // A layer's text leaves out the layers over it.
        let covered = crate::node::covered(&top.root);
        let mut out = Vec::new();
        let mut included: Vec<NodeId> = Vec::new();
        // Nodes whose insides are left out: hidden ones, and ones named by
        // what they show, which says what is inside already (a live row).
        let mut closed: Vec<NodeId> = Vec::new();
        crate::node::walk_screen(&top.root, &mut |node, path, shift, clip| {
            let id = node.id();
            if node.is_access_hidden() || path.iter().any(|id| closed.contains(id)) {
                closed.push(id);
                return;
            }
            let mut role = node.access_role();
            if id == top.root.id() && top.modal.is_some() {
                role = Role::Dialog;
            }
            let label = node.access_label();
            if role == Role::Group && label.is_none() {
                return;
            }
            let rect = crate::node::translate(node.rect(), shift).intersection(clip);
            if rect.is_empty() {
                return;
            }
            let depth = path[..path.len() - 1]
                .iter()
                .filter(|id| included.contains(id))
                .count();
            let shown = || match covered.get(&id) {
                Some(over) => screen_text(screen, rect, &[&hidden[..], &over[..]].concat()),
                None => screen_text(screen, rect, &hidden),
            };
            let named_by_text = label.is_none()
                && match role {
                    Role::Text
                    | Role::Button
                    | Role::TextBox
                    | Role::Status
                    | Role::Cell
                    | Role::ListItem
                    | Role::Tab
                    | Role::MenuItem
                    | Role::TreeItem
                    | Role::CheckBox
                    | Role::Switch => true,
                    // A dialog that is one line of text says it.
                    Role::Dialog => !node.has_children(),
                    _ => false,
                };
            let name = match label {
                Some(label) => label,
                None if named_by_text => {
                    closed.push(id);
                    shown()
                }
                None => String::new(),
            };
            // A multi-line text box's value is its caret's line, as an
            // item's is the selected one.
            let value = if let Some(value) = node.access_value() {
                Some(value)
            } else if role.has_items() || (role == Role::TextBox && node.cursor().is_some()) {
                node.cursor().map(|at| {
                    let inner = crate::node::translate(node.inner.get(), shift);
                    let item = Rect::new(
                        inner.x.saturating_add(at.x),
                        inner.y.saturating_add(at.y),
                        at.width,
                        at.height,
                    );
                    let text = screen_text(screen, item.intersection(rect), &hidden);
                    // In text mode, without the marker on the selection.
                    match text.strip_prefix('>').filter(|_| text_mode) {
                        Some(rest) => rest.trim_start().to_string(),
                        None => text,
                    }
                })
            } else if role == Role::TextBox {
                Some(shown())
            } else {
                None
            };
            included.push(id);
            out.push(AccessNode {
                depth,
                id,
                role,
                name,
                value,
                focused: focus == Some(id),
                disabled: node.disabled(),
                state: node.access_state(),
                rect,
                error: node.error(),
            });
        });
        out
    }

    /// Where the top screen's [hidden](crate::Node::access_hidden) nodes
    /// are, on the screen.
    fn hidden_rects(&self) -> Vec<Rect> {
        let mut out = Vec::new();
        crate::node::walk_screen(&self.top().root, &mut |node, _, shift, clip| {
            if node.is_access_hidden() {
                out.push(crate::node::translate(node.rect(), shift).intersection(clip));
            }
        });
        out
    }

    /// Show the focused component's text caret, or keep the cursor hidden.
    /// Accessible, the cursor goes on whatever has the focus.
    fn caret(&mut self, painter: &mut Painter) -> String {
        let accessible = self.accessible;
        let mut shape = None;
        let caret = self.focus().and_then(|id| {
            let mut caret = None;
            // Inside a scroll, a node's coordinates are its own: move the
            // caret onto the screen, and hide it when scrolled out of view.
            crate::node::walk_screen(&self.top().root, &mut |node, _, shift, clip| {
                if node.id() == id {
                    shape = node.wanted_caret_shape();
                    let point = node.caret.get().or_else(|| {
                        accessible.then(|| {
                            let inner = node.inner.get();
                            let at = node.cursor().unwrap_or_default();
                            (inner.x.saturating_add(at.x), inner.y.saturating_add(at.y))
                        })
                    });
                    caret = point.and_then(|(x, y)| {
                        let at = crate::node::translate(Rect::new(x, y, 1, 1), shift);
                        clip.contains(at.x, at.y).then_some((at.x, at.y))
                    });
                }
            });
            caret
        });
        // Accessible, a cursor already shown where it goes stays put: a
        // screen reader following it reads nothing new.
        let parked = accessible && self.caret_shown && caret == self.caret_at;
        let mut out = match caret {
            Some(_) if parked => String::new(),
            Some((x, y)) => format!("{}\x1b[?25h", painter.move_to(x, y)),
            None if self.caret_shown => "\x1b[?25l".to_string(),
            None => String::new(),
        };
        // The focused widget's caret shape, set once it changes; a widget
        // with none puts back the user's.
        if caret.is_some() && shape != self.caret_shape {
            out.push_str(shape.map_or(rich_interact::caret::RESET, |s| s.sequence()));
            self.caret_shape = shape;
        }
        self.caret_shown = caret.is_some();
        self.caret_at = caret;
        out
    }

    /// Draw what changed; returns the damage.
    fn frame(&mut self, console: &Console, screen: &mut Screen, full: bool) -> Vec<Rect> {
        self.check_keymap();
        crate::a11y::set_text_mode(self.text_mode());
        // What the inspector drew over the app comes off first, so the
        // app's cells are its own again before anything draws.
        let restored = match &mut self.inspector {
            Some(inspector) => inspector.restore(screen),
            None => Vec::new(),
        };
        let whole = screen.area();
        // The inspector, when shown, takes the right of the screen.
        let panel = self
            .panel_width(whole.width)
            .map(|w| Rect::new(whole.right() - w, whole.y, w, whole.height));
        // Only while it is shown is the frame timed.
        let started = panel.map(|_| crate::clock::Instant::now());
        let area = match panel {
            Some(panel) => Rect::new(whole.x, whole.y, whole.width - panel.width, whole.height),
            None => whole,
        };
        // Draw from the topmost full screen up: the modals over it, each
        // drawn again whenever what is below it changed under it.
        let base = self
            .layers
            .iter()
            .rposition(|layer| layer.modal.is_none())
            .unwrap_or(0);
        let runtime = self.runtime.clone();
        let rects: Vec<Rect> = runtime.enter(|| {
            self.layers[base..]
                .iter()
                .enumerate()
                .map(|(i, layer)| match (layer.modal, layer.anchor) {
                    (None, _) => area,
                    (Some(_), _) if layer.origin.is_some() => {
                        let (origin, offset) = layer.origin.expect("a placed pop-up");
                        crate::place::place(console, Some(&layer.root), area, origin, offset)
                    }
                    (Some((width, height)), Some((anchor, placement))) => {
                        // The anchor is on a screen below this one.
                        let below = &self.layers[..base + i];
                        let at = match anchor {
                            Anchor::Rect(rect) => rect,
                            Anchor::Node(id) => below
                                .iter()
                                .rev()
                                .find_map(|layer| anchor_rect(&layer.root, id))
                                .unwrap_or_default(),
                        };
                        popup_rect(console, &layer.root, area, at, placement, width, height)
                    }
                    (Some((width, height)), None) => {
                        modal_rect(console, &layer.root, area, width, height)
                    }
                })
                .collect()
        });
        // A modal that moved or changed size uncovered cells only the
        // screens below can draw: everything draws again.
        let moved = self.layers[base..]
            .iter()
            .zip(&rects)
            .any(|(layer, rect)| layer.modal.is_some() && layer.drawn.is_some_and(|d| d != *rect));
        // A maximized node that left the tree: the layout is back.
        for layer in &mut self.layers[base..] {
            if let Some(id) = layer.maximized {
                let mut found = false;
                with_node(&layer.root, id, &mut |_| found = true);
                if !found {
                    layer.maximized = None;
                    self.restack = true;
                }
            }
        }
        let mut full = full || moved || std::mem::take(&mut self.restack);
        // The stylesheet as it applies at this size: crossing an `@media`
        // rule's bounds matches every node again and draws everything.
        let viewport = self.runtime.viewport().get_untracked();
        let generation = self
            .sheet
            .as_mut()
            .map(|source| source.generation_at(viewport));
        if generation != self.sheet_drawn {
            full = true;
            self.sheet_drawn = generation;
        }
        // `$name` in the stylesheet: the theme's style of that name.
        let theme = &self.theme;
        let vars = |name: &str| -> Option<Style> {
            match name {
                "border" => Some(theme.border.clone()),
                "border-focused" | "border.focused" => Some(theme.border_focused.clone()),
                "title" => Some(theme.title.clone()),
                _ => theme
                    .styles
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, style)| style.clone()),
            }
        };
        let mut frame = FrameState {
            console,
            runtime: &self.runtime,
            dirty: self.runtime.take_dirty(),
            damage: Vec::new(),
            composing: 0,
            focus_path: self.focus_path,
            hover_path: self.hover_path,
            wants_hover: std::cell::Cell::new(false),
            watchers: &self.runtime.watchers,
            pointer: self.last_pointer,
            shift: (0, 0),
            resized: Vec::new(),
            theme: &self.theme,
            drawn: 0,
            drawn_ids: panel.map(|_| Vec::new()),
            sheet: self.sheet.as_ref().map(|source| crate::node::SheetCx {
                sheet: &source.sheet,
                generation: generation.unwrap_or(source.generation),
                vars: &vars,
                viewport,
                dark: self.theme.is_dark(),
                ansi: self.theme.is_ansi(),
                nocolor: console.color_system().is_none() || console.no_color(),
                inline: self.inline.is_some(),
            }),
            chain: Vec::new(),
            inks: Vec::new(),
            announcements: Vec::new(),
            hidden: 0,
            hidden_rects: Vec::new(),
            timings: panel.map(|_| Vec::new()),
            time_stack: Vec::new(),
            scoped: Vec::new(),
        };
        if full {
            // A screen opened or closed: nothing on screen can be trusted.
            screen.clear(whole);
            frame.damage.push(whole);
        }
        let mut floats_now: Vec<(NodeId, Rect)> = Vec::new();
        runtime.enter(|| {
            for (layer, rect) in self.layers[base..].iter_mut().zip(&rects) {
                // A modal's backdrop and shadow restyle what is below it,
                // where it was drawn this frame (all of it in a full one).
                // A pop-up (a box next to something) is lifted by its
                // shadow alone; a modal also dims what is behind it.
                let lifted = self.theme.look.lifted;
                let popup = layer.anchor.is_some() || layer.origin.is_some();
                let backdrop = layer
                    .look
                    .backdrop
                    .style(console, lifted && !popup, "backdrop")
                    .filter(|style| !style.is_null());
                let shadow = layer
                    .look
                    .shadow
                    .style(console, lifted, "shadow")
                    .filter(|style| !style.is_null());
                let page = (self.theme.painted_ground().as_ref())
                    .and_then(Style::bgcolor)
                    .and_then(rich::Color::get_truecolor);
                if layer.modal.is_some() && (backdrop.is_some() || shadow.is_some()) {
                    let damaged: Vec<Rect> = if full {
                        vec![area]
                    } else {
                        frame
                            .damage
                            .iter()
                            .map(|d| d.intersection(area))
                            .filter(|d| !d.is_empty())
                            .collect()
                    };
                    if let Some(backdrop) = backdrop {
                        for part in &damaged {
                            restyle_rect(screen, *part, &backdrop);
                        }
                    }
                    if let Some(shadow) = shadow {
                        // How far the theme's shadow reaches: one cell
                        // right and one row down.
                        let (across, down) = self.theme.look.shadow;
                        let strips = [
                            Rect::new(
                                rect.right(),
                                rect.y.saturating_add(down),
                                across,
                                rect.height,
                            ),
                            Rect::new(
                                rect.x.saturating_add(across),
                                rect.bottom(),
                                rect.width.saturating_sub(across),
                                down,
                            ),
                        ];
                        for strip in strips {
                            let strip = strip.intersection(area);
                            cast_shadow(screen, strip, Some(&damaged), &shadow, page);
                        }
                    }
                }
                let force = match layer.modal {
                    None => full,
                    Some(_) => {
                        let under = frame
                            .damage
                            .iter()
                            .any(|d| !d.intersection(*rect).is_empty());
                        if under {
                            screen.clear(*rect);
                            frame.damage.push(*rect);
                        }
                        full || under
                    }
                };
                if let Some(sheet) = &frame.sheet {
                    layer.root.resolve(sheet, &mut frame.chain);
                }
                // A maximized node draws in the root's place, over its
                // whole rectangle.
                let mut painted = Vec::new();
                match layer.maximized {
                    Some(id) => with_node(&layer.root, id, &mut |node| {
                        node.draw(&mut frame, *rect, screen, force);
                        painted = crate::float::paint(&runtime, node, screen, area);
                    }),
                    None => {
                        layer.root.draw(&mut frame, *rect, screen, force);
                        painted = crate::float::paint(&runtime, &layer.root, screen, area);
                    }
                }
                layer.drawn = Some(*rect);
                // What the screen's widgets draw over their neighbours.
                for (id, at) in painted {
                    frame.damage.push(at);
                    floats_now.push((id, at));
                }
            }
            // A float whose node is not shown goes.
            if !runtime.floats.borrow().is_empty() {
                let painted: std::collections::HashSet<NodeId> =
                    floats_now.iter().map(|(id, _)| *id).collect();
                runtime
                    .floats
                    .borrow_mut()
                    .retain(|id, _| painted.contains(id));
            }
            // Where nodes with a rect handle are on the screen now.
            if crate::place::any_handles() {
                // Nowhere on the screen: whatever a full screen covers,
                // and whatever is hidden.
                for layer in &self.layers[..base] {
                    clear_rect_handles(&layer.root);
                }
                for layer in &self.layers[base..] {
                    layer.root.walk_all(&mut |node, _, hidden| {
                        if hidden {
                            clear_rect_handles(node);
                        }
                    });
                }
                for layer in &self.layers[base..] {
                    crate::node::walk_screen(&layer.root, &mut |node, _, shift, clip| {
                        if let Some(handle) = *node.rect_slot.borrow() {
                            let rect =
                                crate::node::translate(node.rect(), shift).intersection(clip);
                            let rect = (!rect.is_empty()).then_some(rect);
                            if handle.get_untracked() != rect {
                                handle.set(rect);
                            }
                        }
                    });
                }
            }
        });
        let took = started.map(|start| start.elapsed()).unwrap_or_default();
        self.stats.update(|stats| stats.drawn = frame.drawn);
        // A drag: its source dimmed, the drop target under the pointer lit.
        if let Some(drag) = self.drag.as_ref().filter(|drag| drag.active) {
            let root = &self.top().root;
            if let Some(rect) = anchor_rect(root, drag.source) {
                restyle_rect(screen, rect, &style("dim"));
                frame.damage.push(rect);
            }
            if let Some(rect) = drag.target.and_then(|id| anchor_rect(root, id)) {
                restyle_rect(
                    screen,
                    rect,
                    &self.theme.named_style("drop.target", "reverse"),
                );
                frame.damage.push(rect);
            }
        }
        // Toasts, newest nearest their corner, over everything. Linear,
        // they are written as lines instead, and nothing covers the nodes
        // whose names are read from the screen.
        if !self.linear {
            let notes: Vec<&Note> = self.toasts.iter().map(|(note, _)| note).collect();
            let corner = self.toast_corner;
            let widest = crate::place::resolve(self.notify_width, area.width, &|| area.width);
            let look = (&self.theme, corner, widest);
            // A toast's shadow falls on what was drawn this frame: the
            // cells kept from the last one have theirs already.
            let redrawn = (!full).then_some(frame.damage.as_slice());
            let drawn = crate::notify::draw(
                console,
                screen,
                area,
                &notes,
                look,
                (&self.toast_hits, redrawn),
            );
            frame.damage.extend(drawn.iter().map(|d| d.changed));
            self.toast_hits = drawn;
        }
        // The which-key pop-up, once its delay is over.
        self.which_key_at = None;
        let shown = self.layers.len();
        let due = match (&self.which_key, &self.pending) {
            (Some(delay), Some(pending)) => {
                pending.depth == shown && self.now >= pending.since + *delay
            }
            _ => false,
        };
        if due && !self.linear {
            let mut entries = Vec::new();
            if let (Some(pending), Some(top)) = (&self.pending, self.layers.last()) {
                with_node(&top.root, pending.node, &mut |node| {
                    entries = crate::sequence::continuations(node, &pending.keys);
                });
            }
            let drawn =
                crate::sequence::draw_which_key(console, screen, area, &entries, &self.theme);
            if let Some(rect) = drawn {
                frame.damage.push(rect);
            }
            self.which_key_at = drawn;
        }
        if let Some(pending) = self.pending.as_mut().filter(|_| due) {
            pending.shown = true;
        }
        // A tooltip, over the toasts too.
        if let Some(tip) = self.tip.as_ref().filter(|tip| tip.shown && !self.linear) {
            let look = self.theme.named_style("tooltip", "reverse");
            frame
                .damage
                .push(draw_tip(console, screen, area, tip, &look));
        }
        if frame.wants_hover.get() {
            self.motion.0 = true;
        }
        let live = std::mem::take(&mut frame.announcements);
        for id in std::mem::take(&mut frame.resized) {
            let mut size = (0, 0);
            for layer in &self.layers[base..] {
                with_node(&layer.root, id, &mut |node| {
                    let rect = node.rect();
                    size = (rect.width, rect.height);
                });
            }
            self.lifecycle.push((
                id,
                WidgetEvent::Resize {
                    width: size.0,
                    height: size.1,
                },
            ));
        }
        let mut damage = frame.damage;
        // While the inspector is open its trace takes in what happened,
        // whether its panel is shown or the terminal is too narrow for it.
        if let Some(inspector) = self.inspector.as_mut().filter(|i| i.open) {
            inspector.shown = panel.is_some();
            if panel.is_some() {
                inspector.frames += 1;
            } else {
                // No room for the panel: the keys are the app's.
                inspector.keys = false;
                inspector.pick = None;
            }
            let (events, gone) = self.runtime.tracer.take();
            if !events.is_empty() {
                // Named from every screen on the stack, and those that
                // closed since: an event may be about any of them.
                let names = Names::of(self.layers.iter().map(|layer| &layer.root)).with(&gone);
                inspector.take_trace(events, &names);
            }
        }
        if let (Some(panel), Some(drawn)) = (panel, frame.drawn_ids) {
            let theme = self.theme_status();
            let looks = crate::inspect::Looks {
                selected: self.theme.named_style("inspector.selected", "selection"),
                cursor: self.theme.named_style("inspector.cursor", "reverse"),
                flash: self.theme.named_style("inspector.flash", "underline"),
            };
            let focus_path = self.focus_path.get_untracked();
            let hover = self.hover_path.get_untracked();
            let viewport = self.runtime.viewport().get_untracked();
            let all = &self.layers;
            let shown: Vec<(&Node, bool)> = all[base..]
                .iter()
                .map(|layer| (&layer.root, layer.modal.is_some()))
                .collect();
            let rect = |id: NodeId| node_rect(all, id);
            // A frame drawn for the inspector alone (its selection moving)
            // is not the app's: its numbers stay those of the app's last.
            let fresh = full || !drawn.is_empty() || !frame.dirty.is_empty() || !damage.is_empty();
            let inspector = self.inspector.as_mut().expect("a panel means an inspector");
            inspector.area = area;
            inspector.panel = panel;
            if fresh {
                inspector.record(frame.timings.as_deref().unwrap_or_default(), took);
            }
            let report = crate::inspect::Report {
                layers: shown,
                fresh,
                drawn: &drawn,
                dirty: &frame.dirty,
                damage: &damage,
                focus: all.last().and_then(|layer| layer.focus),
                focus_path: &focus_path,
                maximized: all.last().and_then(|layer| layer.maximized),
                hover: &hover,
                stats: FrameStats {
                    bytes: self.bytes_before,
                    ..self.stats.get()
                },
                frame: inspector.frames,
                theme,
                viewport,
                rect: &rect,
            };
            // The node pane reads conditions (`class_when`, `disabled_when`),
            // which may read signals: in the app, subscribing nobody.
            let runtime = self.runtime.clone();
            let lines = runtime.enter(|| {
                runtime.untracked(|| inspector.render(console, &report, panel.width, panel.height))
            });
            screen.write_lines(panel, &lines);
            // Over the app: the redraw flash, the selected node's outline,
            // the picking cursor. They come off at the next frame.
            let over = inspector.overlay(screen, area, &damage, self.now, &looks, &rect);
            damage.push(panel);
            damage.extend(over);
        }
        damage.extend(restored);
        for announcement in live {
            self.announce(announcement, false);
        }
        // A screen or dialog that opened says what it shows, once drawn.
        if std::mem::take(&mut self.opened) && !self.top().is_popup() {
            let rect = self.top().drawn.unwrap_or(whole);
            let hidden = self.hidden_rects();
            let mut text = crate::a11y::screen_text(screen, rect, &hidden);
            if text.chars().count() > 200 {
                text = text.chars().take(200).collect::<String>() + "…";
            }
            let text = match self.top().modal {
                Some(_) => format!("Dialog: {text}"),
                None => text,
            };
            self.announce(crate::a11y::Announcement { text, urgent: true }, false);
        }
        // A float that shrank or went uncovered cells only their owners
        // can draw: everything draws again.
        let now: Vec<Rect> = floats_now.into_iter().map(|(_, at)| at).collect();
        let old = std::mem::replace(&mut self.floats_drawn, now);
        if !full
            && old
                .iter()
                .any(|r| !crate::float::covered(*r, &self.floats_drawn))
        {
            damage.extend(self.frame(console, screen, true));
        }
        self.write_screenshots(screen);
        damage
    }

    /// Send the trace no inspector shows to a log console.
    #[cfg(feature = "tracing")]
    fn send_console_trace(&self) {
        if crate::log::console_tracing() && !self.inspector.as_ref().is_some_and(Inspector::tracing)
        {
            let (events, gone) = self.runtime.tracer.take();
            if !events.is_empty() {
                let names = Names::of(self.layers.iter().map(|layer| &layer.root)).with(&gone);
                crate::log::send_trace(crate::inspect::described(&events, &names));
            }
        }
    }

    /// Write the screenshots asked for since the last frame: `screen` as an
    /// SVG, to the path asked, or (`None`) to a new file in the
    /// [screenshot directory](App::screenshot_dir), toasting its name.
    fn write_screenshots(&mut self, screen: &Screen) {
        if self.screenshots.is_empty() {
            return;
        }
        let title = self
            .title
            .clone()
            .unwrap_or_else(|| "intuiTUIve".to_string());
        let svg = svg_of(screen, self.painted_ground().as_ref(), &title);
        for path in std::mem::take(&mut self.screenshots) {
            let told = path.is_none();
            let path = path.unwrap_or_else(|| {
                let dir = self
                    .screenshot_dir
                    .clone()
                    .unwrap_or_else(|| std::path::PathBuf::from("."));
                (1u32..)
                    .map(|n| dir.join(format!("screenshot-{n}.svg")))
                    .find(|path| !path.exists())
                    .expect("a free file name")
            });
            let shown = rich::markup::escape(&path.display().to_string());
            let note = match std::fs::write(&path, &svg) {
                Ok(()) if told => Some(Note::plain(format!("Saved {shown}"))),
                Ok(()) => None,
                Err(error) => Some(Note::notice(
                    Level::Error,
                    "Screenshot".to_string(),
                    format!("{shown}: {}", rich::markup::escape(&error.to_string())),
                )),
            };
            if let Some(note) = note {
                self.push_toast(note, self.now + Duration::from_secs(3));
                // Drawn in the next frame.
                self.poke = true;
            }
        }
    }

    /// Put the one-shot timers [`after`] made since the last turn on the
    /// app's clock, from now.
    fn take_afters(&mut self) {
        let made = std::mem::take(&mut *self.runtime.afters.borrow_mut());
        for after in made {
            self.timeouts.push(Timeout {
                timer: after.timer,
                run: after.run,
                at: after.at,
            });
        }
    }

    fn ctx(&self) -> Ctx {
        let mut cx = Ctx::new(self.runtime.proxy());
        cx.pointer = self.pointer;
        cx.layers = self.layers.len();
        cx.releases = self.releases;
        cx.maximized = self.top().maximized.is_some();
        cx.mode = (*self.mode != *DEFAULT_MODE).then(|| self.mode.clone());
        cx
    }

    /// Apply what a handler asked for; whether to quit.
    fn apply(&mut self, cx: Ctx) -> bool {
        let mut quit = cx.quit;
        for after in cx.afters {
            self.timeouts.push(Timeout {
                timer: after.timer,
                run: after.run,
                at: after.at,
            });
        }
        // Timers a handler started: on the screen it ran on.
        if !cx.tickers.is_empty() {
            let layer = cx.layers.clamp(1, self.layers.len()) - 1;
            self.layers[layer].timers.extend(cx.tickers);
        }
        self.take_afters();
        if let Some(exit) = cx.exit {
            self.exit = Some(exit);
        }
        if let Some(error) = cx.error {
            self.error = Some(error);
        }
        if self.linear {
            // Linear, they are lines like any other.
            for markup in cx.printed {
                let plain = rich::Text::from_markup(&markup)
                    .map(|text| text.plain().to_string())
                    .unwrap_or(markup);
                self.unwritten.extend(plain.lines().map(str::to_string));
            }
        } else {
            self.printed.extend(cx.printed);
        }
        self.copies.extend(cx.copies);
        self.bells = self.bells.saturating_add(cx.bells);
        self.handoffs.extend(cx.handoffs);
        if let Some(subtitle) = cx.subtitle {
            let layer = cx.layers.clamp(1, self.layers.len()) - 1;
            self.layers[layer].subtitle = Some(subtitle);
        }
        if !cx.screenshots.is_empty() {
            self.screenshots.extend(cx.screenshots);
            self.poke = true;
        }
        if cx.dismiss_toasts && !self.toasts.is_empty() {
            self.toasts.clear();
            self.restack = true;
            self.poke = true;
        }
        for (note, duration) in cx.toasts {
            self.push_toast(note, self.now + duration);
        }
        for announcement in cx.announcements {
            self.announce(announcement, true);
        }
        for (value, to, duration, easing) in cx.animations {
            // A new animation of a signal replaces the one running.
            self.animations.retain(|a| a.value != value);
            let from = self.runtime.enter(|| value.get_untracked());
            // Accessible: no motion, the value goes straight to its end.
            let duration = if self.text_mode() {
                Duration::ZERO
            } else {
                duration
            };
            self.animations.push(Animation {
                value,
                from,
                to,
                start: self.now,
                duration,
                easing,
            });
        }
        // The screens opened or closed before the focus move, then the
        // move, then the rest: a `focus(x)` before `modal(..)` moves the
        // focus on the screen below, where closing the modal returns it.
        let mut navs = cx.nav;
        let later = navs.split_off(cx.focus_after.min(navs.len()));
        for nav in navs {
            quit |= self.navigate(nav);
        }
        if let Some(request) = cx.keymap {
            self.keymap_request(request);
        }
        if let Some(theme) = cx.theme {
            self.theme_base = theme;
            self.retheme();
        }
        if cx.focus.is_some() {
            // A focus move drops a wait for a container to be built.
            self.runtime.focus_later.set(None);
        }
        match cx.focus {
            Some(FocusMove::Next) => self.move_focus(true),
            Some(FocusMove::Previous) => self.move_focus(false),
            Some(FocusMove::To(id)) => self.set_focus(Some(id)),
            Some(FocusMove::Within(id)) => {
                // After the next frame, once what the handler changed (a
                // switch's page, a node shown) is laid out.
                self.runtime.focus_later.set(Some(id));
                let root = self.top().root.id;
                self.runtime.mark_dirty(root);
            }
            Some(FocusMove::Toward(direction)) => self.focus_toward(direction),
            Some(FocusMove::Scope(forward)) => self.focus_scope_step(forward),
            None => {}
        }
        for nav in later {
            quit |= self.navigate(nav);
        }
        quit
    }

    /// Whether to quit (a command run from the palette may quit).
    fn navigate(&mut self, nav: Nav) -> bool {
        let what = match &nav {
            Nav::Push(_) => Some("screen opened"),
            Nav::Modal(..) => Some("modal opened"),
            Nav::Popup(..) | Nav::PopupAt(..) => Some("pop-up opened"),
            Nav::Pop => (self.layers.len() > 1).then_some("screen closed"),
            Nav::Replace(_) => Some("screen replaced"),
            Nav::Palette | Nav::PaletteOf(..) => Some("command palette opened"),
            Nav::Help(_) => Some("help opened"),
            Nav::Dismiss(_) => (self.layers.len() > 1).then_some("screen closed"),
            Nav::SwitchMode(_) => Some("mode switched"),
            Nav::Run(..) | Nav::RunAction(_) | Nav::Maximize(_) | Nav::Minimize | Nav::Then(_) => {
                None
            }
        };
        if let Some(what) = what {
            self.runtime.tracer.push(Traced::Screen(what));
        }
        match nav {
            Nav::Push(build) => self.open(build, None),
            Nav::Modal(width, height, look, build) => {
                self.open(build, Some((width, height)));
                let now = self.now;
                let top = self.top_mut();
                top.takes_keys_at = look.input_guard.map(|wait| now + wait);
                top.look = look;
            }
            Nav::Popup(anchor, placement, width, height, look, build) => {
                self.open(build, Some((width, height)));
                let now = self.now;
                let top = self.top_mut();
                top.anchor = Some((anchor, placement));
                top.takes_keys_at = look.input_guard.map(|wait| now + wait);
                top.look = look;
            }
            Nav::Pop | Nav::Dismiss(_) => {
                if self.layers.len() > 1 {
                    let then = self.close();
                    let focus = self.focus();
                    self.set_focus(focus);
                    if let Some(then) = then {
                        let value = match nav {
                            Nav::Dismiss(value) => Some(value),
                            _ => None,
                        };
                        let mut cx = self.ctx();
                        let runtime = self.runtime.clone();
                        runtime.enter(|| then(value, &mut cx));
                        return self.apply(cx);
                    }
                }
            }
            Nav::Then(then) => {
                if self.layers.len() > 1 {
                    self.top_mut().on_close = Some(then);
                }
            }
            Nav::SwitchMode(name) => self.switch_mode(&name),
            Nav::Replace(build) => {
                let (modal, anchor) = (self.top().modal, self.top().anchor);
                let origin = self.top().origin;
                let look = self.top().look.clone();
                if self.layers.len() > 1 {
                    // The result goes to the screen taking its place.
                    let then = self.close();
                    self.open(build, modal);
                    self.top_mut().on_close = then;
                    self.top_mut().anchor = anchor;
                    self.top_mut().origin = origin;
                    self.top_mut().look = look;
                } else {
                    // The first screen: its timers go with it.
                    let old = self.layers.pop().expect("an app always has a screen");
                    self.runtime.tracer.farewell(&old.root);
                    old.root.forget(&self.runtime);
                    for watch in old.watches {
                        self.runtime.drop_watch(watch);
                    }
                    self.open(build, None);
                }
            }
            Nav::Palette => self.open_palette(),
            Nav::PaletteOf(provider, prompt) => self.open_palette_of(provider, prompt),
            Nav::Help(options) => self.open_help(options),
            Nav::PopupAt(origin, offset, look, build) => {
                self.open(build, Some((offset.w, offset.h)));
                let now = self.now;
                let top = self.top_mut();
                top.origin = Some((origin, offset));
                top.takes_keys_at = look.input_guard.map(|wait| now + wait);
                top.look = look;
            }
            Nav::Run(id, index, sequence) => return self.run_binding(id, index, sequence),
            Nav::RunAction(name) => return self.run_action(&name),
            Nav::Maximize(id) => self.maximize(id),
            Nav::Minimize => self.minimize(),
        }
        false
    }

    /// A left press or release over a toast: a release runs the button
    /// under it, if any, and dismisses the toast. `None` when the event is
    /// not one, or not over a toast; else whether to quit.
    fn toast_mouse(&mut self, mouse: rich_interact::Mouse) -> Option<bool> {
        let up = match mouse.kind {
            MouseKind::Down(Button::Left) => false,
            MouseKind::Up(Button::Left) => true,
            _ => return None,
        };
        let inside = |rect: &Rect| {
            (rect.x..rect.right()).contains(&mouse.column)
                && (rect.y..rect.bottom()).contains(&mouse.row)
        };
        let hit = self.toast_hits.iter().find(|drawn| inside(&drawn.rect))?;
        let id = hit.id;
        let action = hit
            .actions
            .iter()
            .find(|(rect, _)| inside(rect))
            .map(|(_, i)| *i);
        // A toast that went since it was drawn: the click is the nodes'.
        let at = self.toasts.iter().position(|(note, _)| note.id == id)?;
        if !up {
            return Some(false);
        }
        Some(self.run_toast(at, action))
    }

    /// Dismiss the toast at `at` in the stack, running its button `action`
    /// first, if any. Whether to quit.
    fn run_toast(&mut self, at: usize, action: Option<usize>) -> bool {
        let (note, _) = self.toasts.remove(at);
        self.toast_hits.retain(|drawn| drawn.id != note.id);
        self.restack = true;
        self.poke = true;
        let Some(run) = action
            .and_then(|i| note.actions.get(i))
            .map(|(_, run)| run.clone())
        else {
            return false;
        };
        let mut cx = self.ctx();
        let runtime = self.runtime.clone();
        runtime.enter(|| (run.borrow_mut())(&mut cx));
        self.apply(cx)
    }

    /// Alt+1 to Alt+9: the newest toast with buttons runs that button,
    /// unless a node on the focus path binds the key. `None` when the key
    /// is not one of them; else whether to quit.
    fn toast_key(&mut self, key: Key) -> Option<bool> {
        let KeyCode::Char(c @ '1'..='9') = key.code else {
            return None;
        };
        if !key.modifiers.alt || key.modifiers.ctrl || key.modifiers.shift {
            return None;
        }
        let i = c as usize - '1' as usize;
        let at = self
            .toasts
            .iter()
            .rposition(|(note, _)| !note.actions.is_empty())?;
        if i >= self.toasts[at].0.actions.len() || self.binds(key) {
            return None;
        }
        Some(self.run_toast(at, Some(i)))
    }

    /// Run the action `name` ([`Ctx::run_action`]): a binding on the focus
    /// path by id or description, else one of the app's own. Whether to
    /// quit.
    fn run_action(&mut self, name: &str) -> bool {
        let mut found = None;
        for id in self.focus_ids() {
            with_node(&self.top().root, id, &mut |node| {
                if found.is_some() {
                    return;
                }
                let keys = node.keys.borrow();
                let at = keys.iter().position(|bound| {
                    (bound.id.as_deref() == Some(name) || bound.description == name)
                        && bound.active()
                });
                found = at.map(|index| (node.id, index));
            });
            if found.is_some() {
                break;
            }
        }
        if let Some((id, index)) = found {
            return self.run_binding(id, index, false);
        }
        match name.strip_prefix("app.").unwrap_or(name) {
            "quit" => return true,
            "bell" => self.bells = self.bells.saturating_add(1),
            "help" => self.open_help(crate::help::HelpOptions::new()),
            "palette" | "command_palette" => self.open_palette(),
            _ => {}
        }
        false
    }

    /// Maximize node `target`, or with `None` the nearest
    /// [maximizable](crate::Node::maximizable) node on the focus's path,
    /// on the top screen. Nothing when there is none.
    fn maximize(&mut self, target: Option<NodeId>) {
        let id = match target {
            Some(id) => (!self.path_to(id).is_empty()).then_some(id),
            None => {
                let path = self.focus().map(|f| self.path_to(f)).unwrap_or_default();
                let root = &self.top().root;
                path.iter().rev().copied().find(|&id| {
                    let mut can = false;
                    with_node(root, id, &mut |node| can = node.can_maximize());
                    can
                })
            }
        };
        let Some(id) = id else { return };
        if self.top().maximized == Some(id) {
            return;
        }
        let top = self.top_mut();
        top.maximized = Some(id);
        // Nothing of the rest of the tree is shown or clicked: it keeps its
        // state, and draws afresh on restore.
        top.root.hide();
        self.restack = true;
        self.announce(
            crate::a11y::Announcement {
                text: "maximized".into(),
                urgent: false,
            },
            true,
        );
        // The focus stays inside it, or goes to its first focusable node.
        let inside = self.focus().is_some_and(|f| self.path_to(f).contains(&id));
        if !inside {
            self.focus_inside(id);
        }
    }

    /// Restore the maximized node of the top screen, if any.
    fn minimize(&mut self) {
        if self.top_mut().maximized.take().is_some() {
            self.restack = true;
            self.announce(
                crate::a11y::Announcement {
                    text: "restored".into(),
                    urgent: false,
                },
                true,
            );
        }
    }

    /// The described bindings of the focused node and its ancestors,
    /// innermost first, each with its node and index; the
    /// [unlisted](crate::Node::unlisted) ones too for the `palette`.
    fn bindings(&self, palette: bool) -> Vec<(NodeId, usize, rich_interact::keymap::Binding)> {
        self.bindings_of(&self.focus_ids(), palette)
    }

    /// The focused node and its ancestors, innermost first (the root, with
    /// nothing focused).
    fn focus_ids(&self) -> Vec<NodeId> {
        let path = self
            .focus()
            .map(|id| self.path_to(id))
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| vec![self.top().root.id()]);
        path.into_iter().rev().collect()
    }

    /// The focus path's nodes, innermost first, then every other node of
    /// the top screen in tree order.
    fn all_ids(&self) -> Vec<NodeId> {
        let mut ids = self.focus_ids();
        let path = ids.clone();
        self.top().root.walk(&mut |node, _| {
            if !path.contains(&node.id) {
                ids.push(node.id);
            }
        });
        ids
    }

    /// The described bindings of the nodes `ids`, in that order, that
    /// apply now (some perhaps [unavailable](crate::Node::bind_unless)).
    fn bindings_of(
        &self,
        ids: &[NodeId],
        palette: bool,
    ) -> Vec<(NodeId, usize, rich_interact::keymap::Binding)> {
        self.candidates_of(ids, palette)
            .into_iter()
            .filter_map(|listed| {
                let binding = crate::reactive::untracked(|| listed.now())?;
                Some((listed.node, listed.index, binding))
            })
            .collect()
    }

    /// The described bindings of the nodes `ids`, in that order, whether
    /// or not they apply now, each with what decides it: what the help and
    /// the palette list, read again as they are drawn.
    fn candidates_of(&self, ids: &[NodeId], palette: bool) -> Vec<crate::actions::Listed> {
        self.remap_nodes(ids);
        use crate::actions::Listed;
        let mut out = Vec::new();
        for &id in ids {
            with_node(&self.top().root, id, &mut |node| {
                let name = node.group_name();
                for (index, bound) in node.keys.borrow().iter().enumerate() {
                    // A keymap's `none` unbinds it: neither listed nor run.
                    if bound.description.is_empty()
                        || bound.keys.is_empty()
                        || (bound.hidden && !palette)
                    {
                        continue;
                    }
                    let binding = rich_interact::keymap::Binding::new(
                        bound.section.clone().unwrap_or_else(|| name.clone()),
                        format!("{id}:{index}"),
                        bound.shown.clone().unwrap_or_else(|| bound.keys.clone()),
                        bound.description.clone(),
                    );
                    out.push(Listed {
                        node: id,
                        index,
                        sequence: false,
                        binding,
                        when: bound.when.clone(),
                        unavailable: bound.unavailable.clone(),
                    });
                }
                // Release bindings, for the help to read; the palette
                // cannot let a key go.
                for (index, bound) in node.releases.borrow().iter().enumerate() {
                    if palette || bound.description.is_empty() {
                        continue;
                    }
                    let binding = rich_interact::keymap::Binding::new(
                        bound.section.clone().unwrap_or_else(|| name.clone()),
                        format!("{id}:r{index}"),
                        bound.keys.clone(),
                        format!("{} (on release)", bound.description),
                    );
                    out.push(Listed {
                        node: id,
                        index,
                        sequence: false,
                        binding,
                        when: bound.when.clone(),
                        unavailable: bound.unavailable.clone(),
                    });
                }
                for (index, bound) in node.sequences.borrow().iter().enumerate() {
                    if bound.description.is_empty()
                        || bound.keys.is_empty()
                        || (bound.hidden && !palette)
                    {
                        continue;
                    }
                    let binding = rich_interact::keymap::Binding::sequence(
                        bound.section.clone().unwrap_or_else(|| name.clone()),
                        format!("{id}:s{index}"),
                        bound.keys.clone(),
                        bound.description.clone(),
                    );
                    out.push(Listed {
                        node: id,
                        index,
                        sequence: true,
                        binding,
                        when: bound.when.clone(),
                        unavailable: bound.unavailable.clone(),
                    });
                }
            });
        }
        out
    }

    /// What a [`key_hints`](crate::widgets::key_hints) footer shows: the
    /// described bindings (not sequences) of the focused node and its
    /// ancestors, innermost first, each keys once. Nothing without one.
    /// Those whose condition does not hold come too, marked disabled, for
    /// a footer that greys them.
    /// What a [`header`](crate::header) shows: the app's title and the
    /// top screen's subtitle.
    fn refresh_heading(&self) {
        let Some(heading) = self.runtime.heading.get() else {
            return;
        };
        let now = (
            self.title.clone().unwrap_or_default(),
            self.top().subtitle.clone().unwrap_or_default(),
        );
        self.runtime.enter(|| {
            if heading.with_untracked(|old| *old != now) {
                heading.set(now);
            }
        });
    }

    fn refresh_hints(&self) {
        let Some(hints) = self.runtime.hints.get() else {
            return;
        };
        let path = self
            .focus()
            .map(|id| self.path_to(id))
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| vec![self.top().root.id()]);
        self.remap_nodes(&path);
        let mut shown: Vec<crate::help::Hint> = Vec::new();
        for &id in path.iter().rev() {
            with_node(&self.top().root, id, &mut |node| {
                let name = node.group_name();
                for bound in node.keys.borrow().iter() {
                    // One a keymap unbound has no key to show.
                    if bound.description.is_empty() || bound.hidden || bound.keys.is_empty() {
                        continue;
                    }
                    let keys = bound.shown.clone().unwrap_or_else(|| bound.keys.clone());
                    let disabled = !bound.active();
                    // Each keys once: the innermost that applies wins.
                    match shown.iter_mut().find(|hint| hint.keys == keys) {
                        Some(hint) if hint.disabled && !disabled => {
                            hint.description = bound.description.clone();
                            hint.disabled = false;
                        }
                        Some(_) => {}
                        None => shown.push(crate::help::Hint {
                            keys,
                            description: bound.description.clone(),
                            disabled,
                            section: bound.section.clone().unwrap_or_else(|| name.clone()),
                        }),
                    }
                }
            });
        }
        self.runtime.enter(|| {
            if hints.with_untracked(|old| *old != shown) {
                hints.set(shown);
            }
        });
    }

    /// The help over the top screen, as `options` say.
    fn open_help(&mut self, options: crate::help::HelpOptions) {
        // What it lists is read again as it is drawn: a binding comes,
        // goes or becomes unavailable while it is open.
        let ids = match options.all_panes {
            true => self.all_ids(),
            false => self.focus_ids(),
        };
        let listed = self.candidates_of(&ids, false);
        self.open(
            Box::new(move || {
                let format = options.key_format;
                let help = rich_interact::overlay::Help::from_bindings(Vec::new())
                    .wrap(true)
                    .flat(options.filter_first)
                    .filter_key(options.filter_key)
                    .key_format(move |binding| format.keys(&binding.keys, binding.sequence));
                let help = crate::actions::LiveHelp::new(
                    help,
                    Box::new(move || crate::actions::listed_now(&listed)),
                );
                crate::node::component(help, |_, cx| cx.pop())
                    .on_cancel(|cx| cx.pop())
                    .panel(&options.title)
            }),
            Some((Size::Percent(70), Size::Percent(70))),
        );
    }

    /// The command palette over the top screen: the focused path's
    /// bindings and the system commands, read again as it is drawn (the
    /// focus stays on a command by its id as the list changes), and the
    /// app's providers.
    fn open_palette(&mut self) {
        let listed = self.candidates_of(&self.focus_ids(), true);
        let system = self.system_commands.clone();
        let maximized = self.top().maximized.is_some();
        let live = move || {
            let mut hits: Vec<crate::commands::Hit> = Vec::new();
            for item in &listed {
                let Some(binding) = item.now() else { continue };
                let (id, index, sequence) = (item.node, item.index, item.sequence);
                let mut hit = crate::commands::Hit::new(
                    binding.id(),
                    binding.description.clone(),
                    move |cx| cx.nav.push(Nav::Run(id, index, sequence)),
                )
                .group(binding.context.clone());
                hit.keys = binding.keys.clone();
                hit.sequence = binding.sequence;
                hit.unavailable = binding.unavailable.clone();
                hits.push(hit);
            }
            hits.extend(system.hits(maximized));
            hits
        };
        self.open_hits("Command", Box::new(live), self.providers.clone());
    }

    /// A palette of `provider` alone.
    fn open_palette_of(&mut self, provider: Rc<dyn crate::commands::Provider>, prompt: String) {
        self.open_hits(&prompt, Box::new(Vec::new), vec![provider]);
    }

    fn open_hits(
        &mut self,
        prompt: &str,
        live: Box<dyn Fn() -> Vec<crate::commands::Hit>>,
        providers: Vec<Rc<dyn crate::commands::Provider>>,
    ) {
        let prompt = prompt.to_string();
        self.open(
            Box::new(move || {
                let palette = crate::commands::ProviderPalette::new(&prompt, live, providers);
                crate::node::component(palette, move |hit: crate::commands::Hit, cx| {
                    cx.pop();
                    hit.run(cx);
                })
                .on_cancel(|cx| cx.pop())
                .panel("Commands")
            }),
            Some((Size::Percent(60), Size::Percent(60))),
        );
    }

    /// Run binding `index` of node `id` (its key sequence `index`, if
    /// `sequence`) on the top screen; whether to quit.
    fn run_binding(&mut self, id: NodeId, index: usize, sequence: bool) -> bool {
        self.run_binding_with(id, index, sequence, None)
    }

    /// [`run_binding`](Self::run_binding), telling it `key` (else its
    /// first key).
    fn run_binding_with(
        &mut self,
        id: NodeId,
        index: usize,
        sequence: bool,
        key: Option<Key>,
    ) -> bool {
        let mut cx = self.ctx();
        let runtime = self.runtime.clone();
        runtime.enter(|| {
            with_node(&self.top().root, id, &mut |node| {
                let mut list = match sequence {
                    true => node.sequences.borrow_mut(),
                    false => node.keys.borrow_mut(),
                };
                // One that stopped applying, or became unavailable, since
                // it was listed (in the palette, say) does not run.
                // One a keymap unbound has no key to run as.
                if let Some(bound) = list.get_mut(index).filter(|bound| bound.active())
                    && let Some(key) = key.or_else(|| bound.keys.first().copied())
                {
                    // As its first key would, unless told the key.
                    cx.key = Some(key);
                    (bound.handler)(&mut cx, key);
                }
            });
        });
        self.note_used(id, "on_key");
        self.apply(cx)
    }

    /// Build a screen and put it on top, focusing its first focusable node.
    fn open(&mut self, build: Build, modal: Option<(Size, Size)>) {
        BUILDING.with(|building| *building.borrow_mut() = Some(Vec::new()));
        WATCHES.with(|watches| *watches.borrow_mut() = Some(Vec::new()));
        let runtime = self.runtime.clone();
        let mut root = runtime.enter(build);
        // A modal or a pop-up is lifted: the level's ground under it,
        // where the theme has one.
        if modal.is_some() {
            root = root.based_on(crate::design::Elevation::Popup.style());
        }
        // A modal's or pop-up's panel titles itself in the theme's
        // `popup.title`, unless code said otherwise.
        if modal.is_some() {
            root.widget_mut(|panel: &mut crate::builtin::Panel| {
                panel
                    .code
                    .title_style
                    .get_or_insert_with(|| POPUP_TITLE.to_string());
            });
        }
        let timers = BUILDING
            .with(|building| building.borrow_mut().take())
            .unwrap_or_default();
        let watches = WATCHES
            .with(|watches| watches.borrow_mut().take())
            .unwrap_or_default();
        // A screen's timers start counting when it opens.
        for ticker in &timers {
            ticker.timer.start_at(self.now);
        }
        self.pending = None;
        self.layers.push(Layer {
            root,
            focus: None,
            controlled_scopes: Vec::new(),
            modal,
            look: ModalOptions::default(),
            takes_keys_at: None,
            drawn: None,
            anchor: None,
            origin: None,
            timers,
            watches,
            order: Vec::new(),
            fallback: false,
            maximized: None,
            on_close: None,
            subtitle: None,
        });
        self.restack = true;
        self.runtime.layers.set(self.layers.len());
        // Once drawn, what opened is announced.
        self.opened = true;
        self.set_focus(None);
        self.focus_first();
    }

    /// Show mode `name`'s stack, keeping the one showing.
    fn switch_mode(&mut self, name: &str) {
        if *name == *self.mode {
            return;
        }
        let Some(to) = self.modes.iter().position(|mode| mode.name == name) else {
            return;
        };
        let from = self
            .modes
            .iter()
            .position(|mode| *mode.name == *self.mode)
            .expect("the mode showing is listed");
        self.pending = None;
        self.hide_tip();
        let showing = std::mem::take(&mut self.layers);
        self.modes[from].stash = Some(showing);
        self.mode = Rc::from(name);
        match self.modes[to].stash.take() {
            Some(layers) => {
                self.layers = layers;
                self.restack = true;
                self.runtime.layers.set(self.layers.len());
                let focus = self.focus();
                self.set_focus(focus);
            }
            None => {
                let build = self.modes[to]
                    .build
                    .take()
                    .expect("a mode not yet shown has its builder");
                self.open(build, None);
            }
        }
    }

    /// Take the top screen off, forgetting its subscriptions; what it hands
    /// its result to, if anything.
    fn close(&mut self) -> Option<OnClose> {
        self.pending = None;
        let mut layer = self.layers.pop().expect("an app always has a screen");
        let then = layer.on_close.take();
        for ticker in &layer.timers {
            ticker.timer.release();
        }
        self.runtime.tracer.farewell(&layer.root);
        layer.root.forget(&self.runtime);
        for watch in layer.watches {
            self.runtime.drop_watch(watch);
        }
        self.restack = true;
        self.runtime.layers.set(self.layers.len());
        // A box with an input guard, uncovered, waits again: the keys
        // answering what was over it are not for it.
        let now = self.now;
        if let Some(top) = self.layers.last_mut() {
            top.takes_keys_at = top.look.input_guard.map(|wait| now + wait);
        }
        then
    }

    /// The theme in code with the theme file's last good styles over it.
    fn retheme(&mut self) {
        // `$name` in the stylesheet means the new theme's styles now.
        if let Some(source) = &mut self.sheet {
            source.generation = sheet_generation();
        }
        self.retheme_now();
        self.restyled = true;
    }

    /// Read the theme file again if it changed since it was last read.
    fn reload_theme(&mut self) {
        let Some(file) = &mut self.theme_file else {
            return;
        };
        let stamp = std::fs::metadata(&file.path)
            .ok()
            .map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len()));
        if stamp == file.stamp && (stamp.is_some() || file.error.is_some()) {
            // A file system with coarse timestamps can hide a same-length
            // edit made within one tick: while the file is that fresh, look
            // at what it says.
            let fresh = stamp.is_some_and(|(modified, _)| {
                modified
                    .elapsed()
                    .map_or(true, |age| age < Duration::from_secs(2))
            });
            if !fresh {
                return;
            }
            let now = std::fs::read_to_string(&file.path).ok();
            if now.is_none() || now == file.read {
                return;
            }
        }
        file.stamp = stamp;
        let read = std::fs::read_to_string(&file.path).map_err(|e| e.to_string());
        file.read = read.as_ref().ok().cloned();
        match read.and_then(|text| {
            self.theme_base
                .clone()
                .with_config(&text)
                .map(|_| text)
                .map_err(|e| {
                    // rich's own message, as the inspector showed it.
                    std::error::Error::source(&e).map_or_else(|| e.to_string(), |s| s.to_string())
                })
        }) {
            Ok(text) => {
                file.good = Some(text);
                file.error = None;
                self.retheme();
            }
            Err(error) => {
                file.error = Some(error);
                self.poke = true;
            }
        }
    }

    /// The theme file's state, for the inspector.
    fn theme_status(&self) -> Option<String> {
        let file = self.theme_file.as_ref()?;
        let name = file.path.file_name().map_or_else(
            || file.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Some(match &file.error {
            Some(error) => format!("{name}: {error}"),
            None => format!("{name}: loaded"),
        })
    }

    /// The path from the root to the focused node.
    fn path_to(&self, target: NodeId) -> Vec<NodeId> {
        let mut found = Vec::new();
        self.top().root.walk(&mut |node, path| {
            if node.id == target {
                found = path.to_vec();
            }
        });
        found
    }

    fn controlled_scopes(&self) -> Vec<NodeId> {
        if !self.top().root.has_controlled_modal() {
            return Vec::new();
        }
        let maximized = self.top().maximized;
        let ancestors = maximized.map(|id| self.path_to(id)).unwrap_or_default();
        let mut known = std::collections::HashSet::new();
        let mut selected = Vec::new();
        self.top().root.walk_accessible(&mut |node, path| {
            // Rectangles are unavailable before layout and for text-only scopes.
            // Maximize defines the visible subtree; its modal ancestors still apply.
            if maximized.is_some_and(|id| !path.contains(&id)) && !ancestors.contains(&node.id()) {
                return;
            }
            if node.is_controlled_modal() {
                known.insert(node.id());
                selected = path
                    .iter()
                    .filter(|id| known.contains(id))
                    .copied()
                    .collect();
            }
        });
        selected
    }

    fn controlled_scope(&self) -> Option<NodeId> {
        self.controlled_scopes().last().copied()
    }

    /// The Tab order: nodes that can take the focus, less those
    /// [hidden](crate::Node::access_hidden) from assistive technology.
    fn focusable(&self) -> Vec<NodeId> {
        let mut ids = Vec::new();
        // While a node is maximized, only what is inside it.
        let maximized = self.top().maximized;
        let controlled = self.controlled_scope();
        self.top().root.walk_accessible(&mut |node, path| {
            if controlled.is_some_and(|m| !path.contains(&m))
                || maximized.is_some_and(|m| !path.contains(&m))
            {
                return;
            }
            // A wrapper whose focus passes inside is not a stop of its own.
            if node.takes_focus() && node.focus_target().is_none() {
                ids.push(node.id);
            }
        });
        ids
    }

    /// Keep a focused node, so keys always have a path to the root. When
    /// the focused node left the tree (a keyed row that was removed), the
    /// focus goes to the node after it in the last frame's Tab order, or
    /// the one before it if it was last; with nothing focused, to the
    /// first focusable node.
    fn keep_focus(&mut self) {
        let scopes = self.controlled_scopes();
        if let Some(&scope) = scopes.last() {
            self.confine_pointer(scope);
        }
        let previous = self.top().controlled_scopes.clone();
        let common = previous
            .iter()
            .map(|(id, _)| *id)
            .zip(&scopes)
            .take_while(|(a, b)| a == *b)
            .count();
        if common != previous.len() || common != scopes.len() {
            let restore = previous.get(common).and_then(|(_, saved)| *saved);
            self.top_mut().controlled_scopes.truncate(common);
            for &scope in &scopes[common..] {
                let saved = self.focus();
                self.top_mut().controlled_scopes.push((scope, saved));
            }
            if let Some(saved) = restore.filter(|id| self.focusable().contains(id)) {
                self.set_focus(Some(saved));
            }
            if !scopes.is_empty()
                && !self
                    .focus()
                    .is_some_and(|id| self.focusable().contains(&id))
            {
                self.set_focus(self.focusable().first().copied());
            }
        }
        // A container asked to take the focus, once it is built.
        if let Some(id) = self.runtime.focus_later.get() {
            self.focus_inside(id);
        }
        let ids = self.focusable();
        if let Some(id) = self.focus() {
            // A node that was disabled lets the focus go as one that left.
            let mut disabled = false;
            with_node(&self.top().root, id, &mut |node| disabled = node.disabled());
            if disabled || self.path_to(id).is_empty() {
                let order = &self.top().order;
                let next = order.iter().position(|o| *o == id).and_then(|at| {
                    order[at + 1..]
                        .iter()
                        .chain(order[..at].iter().rev())
                        .find(|o| ids.contains(o))
                        .copied()
                });
                self.set_focus(next);
            }
        }
        // A wrapper given the focus hands it to what it holds, once that
        // is built (a `switch`'s list).
        if let Some(id) = self.focus() {
            let mut target = None;
            with_node(&self.top().root, id, &mut |node| {
                target = node.focus_target()
            });
            if target.is_some() {
                let fallback = self.top().fallback;
                self.set_focus(target);
                self.top_mut().fallback = fallback;
            }
        }
        if self.focus().is_none() {
            self.focus_first();
        } else if self.top().fallback {
            // An `autofocus` node that a lazy `each` or `switch` built
            // after the first frame still takes the focus, as long as
            // only the fallback has held it.
            if let Some(id) = self.autofocused() {
                self.set_focus(Some(id));
            }
        }
        // A node focused before it was laid out (by a watch as the app
        // starts, inside a page a `switch` builds) had no path then: the
        // focus path follows it once it has one.
        if let Some(id) = self.focus() {
            let path = self.path_to(id);
            let shown = self.runtime.enter(|| self.focus_path.get_untracked());
            if path != shown {
                let fallback = self.top().fallback;
                self.set_focus(Some(id));
                self.top_mut().fallback = fallback;
            }
        }
        self.top_mut().order = ids;
    }

    /// Nodes still dirty after a frame were made dirty by their own
    /// drawing (they wrote a signal they read). Once is fine (a scroll
    /// that moved to keep the focus in view); a node that does it frame
    /// after frame would draw forever, so its own writes stop drawing it
    /// again, and a toast says which node it is.
    fn calm_restless(&mut self) {
        let dirty = self.runtime.dirty_now();
        self.restless.retain(|id, _| dirty.contains(id));
        for id in dirty {
            let frames = self.restless.entry(id).or_insert(0);
            *frames += 1;
            if *frames < RESTLESS_FRAMES {
                continue;
            }
            self.restless.remove(&id);
            self.runtime.quiet(id);
            let mut what = String::from("a node");
            for layer in &self.layers {
                with_node(&layer.root, id, &mut |node| what = node.describe());
            }
            let what = rich::markup::escape(&what);
            self.toasts.push((
                Note::plain(format!(
                    "[bold red]{what} draws itself again and again[/]: it writes a \
                     signal it reads while it draws. Write it in a handler or a watch."
                )),
                self.now + Duration::from_secs(8),
            ));
            self.restack = true;
        }
    }

    /// Focus the screen's first node that asked for it with
    /// [`autofocus`](crate::Node::autofocus), else its first focusable one.
    fn focus_first(&mut self) {
        let chosen = self.autofocused();
        if let Some(first) = chosen.or_else(|| self.focusable().first().copied()) {
            self.set_focus(Some(first));
            self.top_mut().fallback = chosen.is_none();
        }
    }

    /// The screen's first node that asked for the focus and is neither
    /// [disabled](crate::Node::disabled_when) nor
    /// [hidden](crate::Node::access_hidden) from assistive technology.
    fn autofocused(&self) -> Option<NodeId> {
        let mut chosen = None;
        let allowed = (self.top().maximized.is_some() || self.controlled_scope().is_some())
            .then(|| self.focusable());
        self.top().root.walk_accessible(&mut |node, _| {
            if node.autofocus && chosen.is_none() && !node.disabled() {
                let target = node.focus_target().unwrap_or(node.id);
                if allowed.as_ref().is_none_or(|ids| ids.contains(&target)) {
                    chosen = Some(target);
                }
            }
        });
        chosen
    }

    /// The focus scopes of the top screen that hold a node taking the
    /// focus, in tree order.
    fn focus_scopes(&self) -> Vec<NodeId> {
        let mut scopes = Vec::new();
        self.top().root.walk_accessible(&mut |node, _| {
            if node.is_focus_scope() {
                scopes.push(node.id);
            }
        });
        scopes.retain(|&scope| self.first_inside(scope).is_some());
        scopes
    }

    /// The innermost focus scope on the focus path.
    fn focused_scope(&self, scopes: &[NodeId]) -> Option<NodeId> {
        let path = self.focus().map(|id| self.path_to(id)).unwrap_or_default();
        path.iter().rev().find(|id| scopes.contains(id)).copied()
    }

    /// The focus scopes scope cycling visits, in tree order: those shown
    /// with a node inside that takes the focus, and those hidden that
    /// [reveal](crate::Node::focus_scope_reveal) themselves, each with
    /// what shows it.
    fn scope_ring(&self) -> Vec<(NodeId, Option<crate::node::Reveal>)> {
        let mut ring = Vec::new();
        self.top().root.walk_hidden(&mut |node, hidden| {
            if !node.is_focus_scope() {
                return;
            }
            match (hidden, node.scope_reveal()) {
                (true, Some(reveal)) => ring.push((node.id, Some(reveal))),
                (true, None) => {}
                (false, _) => ring.push((node.id, None)),
            }
        });
        ring.retain(|(scope, reveal)| reveal.is_some() || self.first_inside(*scope).is_some());
        ring
    }

    /// Focus the next focus scope (or the previous one), showing a hidden
    /// one that reveals itself.
    fn focus_scope_step(&mut self, forward: bool) {
        let ring = self.scope_ring();
        if ring.is_empty() {
            return;
        }
        let scopes: Vec<NodeId> = ring.iter().map(|(id, _)| *id).collect();
        let at = self
            .focused_scope(&scopes)
            .and_then(|scope| scopes.iter().position(|s| *s == scope));
        let n = scopes.len();
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        if let Some(reveal) = ring[next].1.clone() {
            let mut cx = self.ctx();
            let runtime = self.runtime.clone();
            runtime.enter(|| reveal(&mut cx));
            self.apply(cx);
            // Focused once the frame after shows it.
            let root = self.top().root.id;
            self.runtime.mark_dirty(root);
        }
        self.focus_inside(scopes[next]);
    }

    /// Focus the neighbour on `direction`'s side: among the focus scopes
    /// when the focus is in one, else among the focusable nodes.
    fn focus_toward(&mut self, direction: crate::focus::Direction) {
        let scopes = self.focus_scopes();
        let (from, candidates, scoped) = match self.focused_scope(&scopes) {
            Some(scope) => (scope, scopes, true),
            None => match self.focus() {
                Some(id) => (id, self.focusable(), false),
                None => return,
            },
        };
        let mut rects = vec![Rect::default(); candidates.len()];
        let mut from_rect = None;
        crate::node::walk_screen(&self.top().root, &mut |node, _, shift, clip| {
            let rect = crate::node::translate(node.rect(), shift).intersection(clip);
            if node.id() == from {
                from_rect = Some(rect);
            }
            if let Some(i) = candidates.iter().position(|c| *c == node.id()) {
                rects[i] = rect;
            }
        });
        let Some(from_rect) = from_rect.filter(|r| !r.is_empty()) else {
            return;
        };
        let Some(i) = crate::focus::neighbour(&rects, from_rect, direction) else {
            return;
        };
        match scoped {
            true => self.focus_inside(candidates[i]),
            false => self.set_focus(Some(candidates[i])),
        }
    }

    /// Focus the first node inside `container` that takes the focus (a
    /// focus scope's last one first), or wait for it to be built: the
    /// wait is tried again after each frame.
    fn focus_inside(&mut self, container: NodeId) {
        match self.first_inside(container) {
            Some(id) => {
                self.runtime.focus_later.set(None);
                self.set_focus(Some(id));
            }
            None => self.runtime.focus_later.set(Some(container)),
        }
    }

    /// The node inside `container` (or `container` itself) that takes the
    /// focus first, in Tab order; a focus scope's last focused node, while
    /// it still takes it.
    fn first_inside(&self, container: NodeId) -> Option<NodeId> {
        let ids = self.focusable();
        let mut found = None;
        with_node(&self.top().root, container, &mut |node| {
            if let Some(last) = node.scope_last().filter(|last| ids.contains(last)) {
                let mut inside = false;
                node.walk_accessible(&mut |n, _| inside |= n.id == last);
                if inside {
                    found = Some(last);
                    return;
                }
            }
            node.walk_accessible(&mut |n, _| {
                if found.is_none() && ids.contains(&n.id) {
                    found = Some(n.id);
                }
            });
        });
        found
    }

    fn set_focus(&mut self, id: Option<NodeId>) {
        if let (Some(scope), Some(target)) = (self.controlled_scope(), id)
            && !self.path_to(target).contains(&scope)
        {
            return;
        }
        // Against the node last told, whichever screen it is on: opening a
        // modal takes the focus from the screen below, and closing it gives
        // the focus back.
        let old = self.focused;
        if old != id {
            self.lifecycle
                .extend(old.map(|old| (old, WidgetEvent::Focus(false))));
            self.lifecycle
                .extend(id.map(|id| (id, WidgetEvent::Focus(true))));
            self.focused = id;
            self.runtime.tracer.push(Traced::Focus(id));
        }
        let top = self.top_mut();
        top.focus = id;
        top.fallback = false;
        let path = id.map(|id| self.path_to(id)).unwrap_or_default();
        let runtime = self.runtime.clone();
        let before = runtime.enter(|| self.focus_path.get_untracked());
        if before != path {
            self.focus_moved(&before, &path, id);
        }
        runtime.enter(|| self.focus_path.set(path));
    }

    /// The focus went from the nodes on `before` to those on `after`: the
    /// focus scopes on `after` note `id`, and the nodes it came into or
    /// left with focus handlers wait to be told.
    fn focus_moved(&mut self, before: &[NodeId], after: &[NodeId], id: Option<NodeId>) {
        let mut events = Vec::new();
        for layer in &self.layers {
            layer.root.walk_all(&mut |node, _, _| {
                let (was, is) = (before.contains(&node.id), after.contains(&node.id));
                if let (true, Some(id)) = (is, id) {
                    node.note_scope_focus(id);
                }
                if was != is && !node.focus_handlers.borrow().is_empty() {
                    events.push((node.id, is));
                }
            });
        }
        // The nodes it left first, then those it came into, each outermost
        // first.
        events.sort_by_key(|&(_, came)| came);
        self.focus_events.extend(events);
    }

    /// Run the focus handlers of node `id`: those for the focus coming if
    /// `came`, else those for it leaving. Whether to quit.
    fn tell_focus(&mut self, id: NodeId, came: bool) -> bool {
        let mut cx = self.ctx();
        let mut ran = false;
        let runtime = self.runtime.clone();
        runtime.enter(|| {
            for layer in &self.layers {
                with_node(&layer.root, id, &mut |node| {
                    for (on, handler) in node.focus_handlers.borrow_mut().iter_mut() {
                        if *on == came {
                            handler(&mut cx);
                            ran = true;
                        }
                    }
                });
            }
        });
        ran && self.apply(cx)
    }

    fn move_focus(&mut self, forward: bool) {
        let ids = self.focusable();
        if ids.is_empty() {
            return;
        }
        let at = self
            .focus()
            .and_then(|f| ids.iter().position(|id| *id == f));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => ids.len() - 1,
            (Some(i), true) => (i + 1) % ids.len(),
            (Some(i), false) => (i + ids.len() - 1) % ids.len(),
        };
        self.set_focus(Some(ids[next]));
    }

    /// Route a key: from the focused node up through its ancestors to the
    /// root; Tab and Shift+Tab move the focus if no binding used them.
    /// Whether to quit.
    /// Whether a node on the path keys take binds `key`, or its widget
    /// [claims](crate::widget::Widget::claims_key) it.
    fn binds(&self, key: Key) -> bool {
        let mut bound = false;
        let path = self.key_path();
        self.remap_nodes(&path);
        for id in path {
            with_node(&self.top().root, id, &mut |node| {
                bound |= crate::node::pick_binding(key, &node.keys.borrow(), &[]).is_some()
                    || node
                        .sequences
                        .borrow()
                        .iter()
                        .any(|bound| crate::sequence::starts(bound.live_keys(), &[key]))
                    || node.body.borrow().widget.claims_key(key);
            });
        }
        bound
    }

    /// The nodes a key goes through, root first: to the focused node, or
    /// with nothing focused, to the node under the pointer, else down from
    /// the root through each node that holds one child (a panel round a
    /// pop-up's content, its padding), so the bindings of what a wrapper
    /// holds work too.
    fn key_path(&self) -> Vec<NodeId> {
        match self.focus().map(|id| self.path_to(id)) {
            Some(path)
                if !path.is_empty()
                    && self
                        .controlled_scope()
                        .is_none_or(|scope| path.contains(&scope)) =>
            {
                path
            }
            _ => {
                // An owner-controlled scope must receive its own keys even
                // when it contains no focusable child. Never use stale hover
                // outside the active scope in that case.
                if let Some(scope) = self.controlled_scope() {
                    let path = self.path_to(scope);
                    if !path.is_empty() {
                        return path;
                    }
                }
                let hovered = self.hover_path.get_untracked();
                if hovered.first() == Some(&self.top().root.id) {
                    return hovered;
                }
                let mut path = Vec::new();
                fn down(node: &Node, path: &mut Vec<NodeId>) {
                    path.push(node.id);
                    let body = node.body.borrow();
                    let shown: Vec<&Node> = body
                        .widget
                        .children()
                        .iter()
                        .filter(|child| !child.hidden())
                        .collect();
                    if let [only] = shown[..] {
                        down(only, path);
                    }
                }
                down(&self.top().root, &mut path);
                path
            }
        }
    }

    /// Whether the top screen is a modal whose [input
    /// guard](ModalOptions::input_guard) still holds: not drawn yet, or
    /// opened less than its wait ago.
    fn guarding(&self) -> bool {
        let top = self.top();
        top.takes_keys_at
            .is_some_and(|at| top.drawn.is_none() || self.now < at)
    }

    fn key(&mut self, key: Key) -> bool {
        self.remap_nodes(&self.key_path());
        self.repeating_key = self.press_held(key);
        self.hide_tip();
        if key.code == KeyCode::Escape && self.drag.as_ref().is_some_and(|drag| drag.active) {
            // Esc cancels a drag.
            self.drag = None;
            self.restack = true;
            return false;
        }
        if let (Some(inspector), false) = (&mut self.inspector, self.linear) {
            if key.code == KeyCode::F(12) {
                if !key.modifiers.shift {
                    // F12 shows and hides it; hidden, it gives the keys back.
                    let open = !inspector.open;
                    inspector.set_open(open);
                    self.restack = true;
                } else if inspector.open {
                    // Shift+F12 gives it the keys, or gives them back.
                    inspector.toggle_keys();
                    self.poke = true;
                } else {
                    inspector.set_open(true);
                    inspector.keys = true;
                    self.restack = true;
                }
                self.sync_tracer();
                return false;
            }
            if inspector.open && (inspector.keys || inspector.pick.is_some()) {
                // Every key is the inspector's while it has them.
                self.inspector_key(key);
                return false;
            }
        }
        // A modal with an input guard takes no key yet.
        if self.guarding() {
            return false;
        }
        // A focused node disabled since the last frame (nothing need have
        // drawn since) gives the focus up before the key is routed.
        // Alt+number: a button of the newest toast that has them.
        if let Some(quit) = self.toast_key(key) {
            return quit;
        }
        if let Some(id) = self.focus() {
            let mut disabled = false;
            with_node(&self.top().root, id, &mut |node| disabled = node.disabled());
            if disabled {
                self.keep_focus();
            }
        }
        // From the focused node up; with nothing focused, from the node
        // under the pointer, so a container that cannot take the focus
        // still gets keys while the mouse is over it.
        let path = self.key_path();
        // A key sequence under way takes a key that goes on with it; Esc
        // cancels it; any other key cancels it and is routed as usual.
        if let Some(pending) = self.pending.take() {
            self.which_key_changed();
            if let Some(quit) = self.continue_sequence(pending, key, &path) {
                return quit;
            }
            if key.code == KeyCode::Escape {
                return false;
            }
        }
        let focused = path.last().copied();
        // A focused text box takes the keys it uses that have no Ctrl or
        // Alt (characters, Enter, Esc, arrows, Home, End) before the
        // containers that preview keys do: a letter bound on the app goes
        // into a focused command line or input rather than to the binding.
        // Their Ctrl and Alt keys still win.
        let typed = !key.modifiers.ctrl && !key.modifiers.alt;
        let mut text_box = false;
        if let (true, Some(id)) = (typed, focused) {
            with_node(&self.top().root, id, &mut |node| {
                text_box = !node.disabled()
                    && node.body.borrow().widget.role() == crate::a11y::Role::TextBox;
            });
        }
        if text_box
            && let Some(quit) =
                self.give_to_widget(focused.expect("a focused text box"), &WidgetEvent::Key(key))
        {
            return quit;
        }
        // Containers that asked see the key first, outermost first: their
        // widgets, and nodes' own bindings ([`Node::previews_keys`]). A
        // disabled node sees none: neither its widget nor its handlers.
        for &id in &path[..path.len().saturating_sub(1)] {
            let mut previews = (false, false);
            with_node(&self.top().root, id, &mut |node| {
                if !node.disabled() {
                    previews = (node.body.borrow().widget.previews_keys(), node.previews);
                }
            });
            if previews.0
                && let Some(quit) = self.give_to_widget(id, &WidgetEvent::Preview(key))
            {
                return quit;
            }
            if previews.1
                && let Some(quit) = self.node_keys(id, key)
            {
                return quit;
            }
        }
        for &id in path.iter().rev() {
            // Disabled; or a container that saw the key first already.
            let mut skip = (false, false);
            with_node(&self.top().root, id, &mut |node| {
                skip = (node.disabled(), node.previews && Some(id) != focused);
            });
            if skip.0 {
                continue;
            }
            // A text box offered its typed key already.
            let offered = text_box && Some(id) == focused;
            if !offered && let Some(quit) = self.give_to_widget(id, &WidgetEvent::Key(key)) {
                return quit;
            }
            if !skip.1
                && let Some(quit) = self.node_keys(id, key)
            {
                return quit;
            }
        }
        if key == Key::new(KeyCode::F(1)) && self.show_focus_tip() {
            return false;
        }
        if key.matches_any(&self.palette_key) {
            return self.navigate(Nav::Palette);
        }
        if key.matches_any(&self.maximize_key) {
            if self.top().maximized.is_some() {
                self.minimize();
            } else {
                self.maximize(None);
            }
            return false;
        }
        if key.matches_any(&self.help_key) {
            return self.navigate(Nav::Help(crate::help::HelpOptions::new()));
        }
        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                self.runtime.focus_later.set(None);
                self.move_focus(key.code == KeyCode::Tab);
            }
            KeyCode::Escape if self.top().is_popup() => return self.navigate(Nav::Pop),
            KeyCode::Escape if self.top().maximized.is_some() => self.minimize(),
            _ => {}
        }
        false
    }

    /// Offer `key` to node `id`'s own handlers: its bindings, then the
    /// first key of its sequences (which starts one), then its
    /// [`on_any_key`](crate::Node::on_any_key). `Some` (whether to quit)
    /// when one took it.
    fn node_keys(&mut self, id: NodeId, key: Key) -> Option<bool> {
        let mut cx = self.ctx();
        let mut used = None;
        // A binding that repeats by itself, while the key's release will
        // come: its first press starts the repeat, and the terminal's own
        // repeats pass it by.
        let release_known = self.release_known(&key);
        let repeating = self.repeating_key;
        let mut repeat = None;
        let mut starts = false;
        // A binding ran and passed the key on: it goes on up.
        let mut passed = false;
        let runtime = self.runtime.clone();
        runtime.enter(|| {
            with_node(&self.top().root, id, &mut |node| {
                if node.disabled() {
                    return;
                }
                {
                    let mut keys = node.keys.borrow_mut();
                    // A binding that names the key before one it could be
                    // (a Tab from a legacy terminal: `tab`, then `ctrl+i`),
                    // then a modifier-blind one. One that does not apply
                    // now has no keys (another of the key may: two under
                    // different conditions). One that falls through (or
                    // passes the key on) hands it to the next that takes
                    // it, here or above.
                    let mut ran = Vec::new();
                    while let Some(index) = crate::node::pick_binding(key, &keys, &ran) {
                        let bound = &mut keys[index];
                        if let (Some(times), true) = (bound.repeat, release_known) {
                            if repeating {
                                used = Some("repeat");
                                return;
                            }
                            repeat = Some((index, times));
                        }
                        cx.key = Some(key);
                        (bound.handler)(&mut cx, key);
                        used = Some("on_key");
                        if !(bound.fall_through || std::mem::take(&mut cx.passed)) {
                            passed = false;
                            return;
                        }
                        passed = true;
                        ran.push(index);
                    }
                    if passed {
                        return;
                    }
                }
                let sequences = node.sequences.borrow();
                if sequences
                    .iter()
                    .any(|bound| crate::sequence::starts(bound.live_keys(), &[key]))
                {
                    starts = true;
                    return;
                }
                drop(sequences);
                if let Some(handler) = node.any_key.borrow_mut().as_mut()
                    && handler(&mut cx, key)
                {
                    used = Some("on_any_key");
                }
            });
        });
        if starts {
            self.pending = Some(crate::sequence::Pending {
                node: id,
                keys: vec![key],
                since: self.now,
                depth: self.layers.len(),
                shown: false,
            });
            self.which_key_changed();
            self.note_used(id, "sequence");
            return Some(false);
        }
        let how = used?;
        if let Some((index, (delay, rate))) = repeat {
            let plain = plain_key(key);
            self.repeats.retain(|r| r.key != plain);
            self.repeats.push(Repeat {
                key: plain,
                pressed: key,
                node: id,
                index,
                depth: self.layers.len(),
                next: self.now + delay,
                rate,
            });
        }
        self.note_used(id, how);
        let quit = self.apply(cx);
        if passed && !quit {
            // Done here; the key goes on to the nodes above.
            return None;
        }
        Some(quit)
    }

    /// Go on with the key sequence `pending` with `key`: run the sequence
    /// it ends, or wait for the next key. `None` when no sequence of the
    /// node goes on with it (or the node is no longer on the key's path).
    fn continue_sequence(
        &mut self,
        pending: crate::sequence::Pending,
        key: Key,
        path: &[NodeId],
    ) -> Option<bool> {
        if pending.depth != self.layers.len() || !path.contains(&pending.node) {
            return None;
        }
        let mut typed = pending.keys.clone();
        typed.push(key);
        let (mut exact, mut longer) = (None, false);
        with_node(&self.top().root, pending.node, &mut |node| {
            for (index, bound) in node.sequences.borrow().iter().enumerate() {
                if crate::sequence::starts(bound.live_keys(), &typed) {
                    if bound.keys.len() == typed.len() {
                        exact.get_or_insert(index);
                    } else {
                        longer = true;
                    }
                }
            }
        });
        if let Some(index) = exact {
            return Some(self.run_binding(pending.node, index, true));
        }
        if !longer {
            return None;
        }
        self.pending = Some(crate::sequence::Pending {
            keys: typed,
            since: self.now,
            shown: false,
            ..pending
        });
        self.which_key_changed();
        Some(false)
    }

    /// A key sequence started, went on or ended: the which-key pop-up
    /// changes.
    fn which_key_changed(&mut self) {
        if self.which_key.is_some() {
            self.restack = true;
        }
    }

    /// Route a key's release to the widgets a press goes to, focused node
    /// first, until one uses it. Bindings are for presses only. Whether to
    /// quit.
    fn key_up(&mut self, key: Key) -> bool {
        self.release_held(key);
        for id in self.key_path().into_iter().rev() {
            if let Some(quit) = self.give_to_widget(id, &WidgetEvent::KeyUp(key)) {
                return quit;
            }
            if let Some(quit) = self.node_releases(id, key) {
                return quit;
            }
        }
        false
    }

    /// Offer the release of `key` to node `id`'s release bindings
    /// ([`Node::on_key_up`]). `Some` (whether to quit) when one took it.
    fn node_releases(&mut self, id: NodeId, key: Key) -> Option<bool> {
        let mut cx = self.ctx();
        let mut ran = false;
        let runtime = self.runtime.clone();
        runtime.enter(|| {
            with_node(&self.top().root, id, &mut |node| {
                if node.disabled() {
                    return;
                }
                let mut releases = node.releases.borrow_mut();
                let found = releases.iter_mut().find(|bound| {
                    bound
                        .live_keys()
                        .iter()
                        .any(|own| match own.modifiers == Modifiers::NONE {
                            true => plain_key(*own) == plain_key(key),
                            false => key.matches(own),
                        })
                });
                if let Some(bound) = found {
                    cx.key = Some(key);
                    (bound.handler)(&mut cx, key);
                    ran = true;
                }
            });
        });
        if !ran {
            return None;
        }
        self.note_used(id, "on_key_up");
        Some(self.apply(cx))
    }

    /// Whether the release of `key` will come: reported, or made up.
    fn release_known(&self, key: &Key) -> bool {
        self.synthesize.is_some() || self.releases.reported(key)
    }

    /// Note `key` pressed (or repeated); whether it was held already.
    fn press_held(&mut self, key: Key) -> bool {
        // A key whose release will not come would be held for good.
        if !self.release_known(&key) {
            return false;
        }
        let plain = plain_key(key);
        let reported = self.releases.reported(&key);
        if let Some(held) = self.held.iter_mut().find(|held| held.key == plain) {
            held.last = self.now;
            held.repeated = true;
            return true;
        }
        self.held.push(Held {
            key: plain,
            last: self.now,
            repeated: false,
            reported,
        });
        self.publish_held();
        false
    }

    /// Note `key` let go: no longer held, and its repeats stop.
    fn release_held(&mut self, key: Key) {
        let plain = plain_key(key);
        self.repeats.retain(|repeat| repeat.key != plain);
        let before = self.held.len();
        self.held.retain(|held| held.key != plain);
        if self.held.len() != before {
            self.publish_held();
        }
    }

    fn publish_held(&self) {
        let keys: Vec<Key> = self.held.iter().map(|held| held.key).collect();
        self.runtime.enter(|| self.held_keys.set(keys));
    }

    /// Releases made up for keys held `hold` without a repeat, and the
    /// repeats due, at `now`. Whether to quit.
    fn held_due(&mut self, now: Duration) -> bool {
        if let Some(holds) = self.synthesize {
            let gone: Vec<Key> = self
                .held
                .iter()
                .filter(|held| !held.reported && now >= held.due(holds))
                .map(|held| held.key)
                .collect();
            for key in gone {
                if self.key_up(key) {
                    return true;
                }
            }
        }
        let depth = self.layers.len();
        self.repeats.retain(|repeat| repeat.depth == depth);
        let mut fire = Vec::new();
        for repeat in &mut self.repeats {
            while repeat.next <= now {
                fire.push((repeat.node, repeat.index, repeat.pressed));
                repeat.next += repeat.rate;
            }
        }
        for (node, index, key) in fire {
            if self.run_binding_with(node, index, false, Some(key)) {
                return true;
            }
        }
        false
    }

    /// When the next made-up release or repeat is due.
    fn held_next(&self) -> Option<Duration> {
        let releases = self.synthesize.and_then(|holds| {
            self.held
                .iter()
                .filter(|held| !held.reported)
                .map(|held| held.due(holds))
                .min()
        });
        let repeats = self.repeats.iter().map(|repeat| repeat.next).min();
        releases.into_iter().chain(repeats).min()
    }

    /// Offer `event` to the focused node's widget and then its
    /// ancestors' until one uses it. Whether to quit.
    fn bubble(&mut self, event: &WidgetEvent) -> bool {
        let path = self.focus().map(|id| self.path_to(id)).unwrap_or_default();
        for &id in path.iter().rev() {
            if let Some(quit) = self.give_to_widget(id, event) {
                return quit;
            }
        }
        false
    }

    /// Tell widgets the focus, hover and resize events waiting for them.
    /// Whether to quit.
    fn tell_lifecycle(&mut self) -> bool {
        // A handler may move the focus again: what that sets off waits for
        // the next turn, a few rounds at most.
        for _ in 0..4 {
            let events = std::mem::take(&mut self.lifecycle);
            let focus = std::mem::take(&mut self.focus_events);
            if events.is_empty() && focus.is_empty() {
                break;
            }
            for (id, event) in events {
                if let Some(true) = self.give_to_widget(id, &event) {
                    return true;
                }
            }
            for (id, came) in focus {
                if self.tell_focus(id, came) {
                    return true;
                }
            }
        }
        false
    }

    /// The tooltip of the deepest node in `path` that has one.
    fn tip_of(&self, path: &[NodeId]) -> Option<(NodeId, String)> {
        path.iter().rev().find_map(|&id| {
            let mut tip = None;
            with_node(&self.top().root, id, &mut |node| tip = node.tooltip.clone());
            tip.map(|markup| (id, markup))
        })
    }

    /// Hide the tooltip; what was under it draws again.
    fn hide_tip(&mut self) {
        if self.tip.take().is_some_and(|tip| tip.shown) {
            self.restack = true;
        }
    }

    /// Follow the pointer for tooltips: resting on a node with one starts
    /// its wait (moving on it starts the wait again), going to another node
    /// or pressing a button hides it.
    fn track_tip(&mut self, path: &[NodeId], mouse: rich_interact::Mouse) {
        let owner = match mouse.kind {
            MouseKind::Moved => self.tip_of(path),
            _ => None,
        };
        match (owner, &mut self.tip) {
            (Some((id, _)), Some(tip)) if tip.node == id && tip.shown => {}
            (Some((id, _)), Some(tip)) if tip.node == id => {
                tip.at = (mouse.column, mouse.row.saturating_add(1));
                tip.above = mouse.row;
                tip.since = self.now;
            }
            (owner, _) => {
                self.hide_tip();
                self.tip = owner.map(|(node, markup)| Tip {
                    node,
                    markup,
                    at: (mouse.column, mouse.row.saturating_add(1)),
                    above: mouse.row,
                    since: self.now,
                    shown: false,
                });
            }
        }
    }

    /// Show the focused node's tooltip (or its nearest ancestor's) below
    /// it, at once. Whether there was one.
    fn show_focus_tip(&mut self) -> bool {
        let path = self.focus().map(|id| self.path_to(id)).unwrap_or_default();
        let Some((node, markup)) = self.tip_of(&path) else {
            return false;
        };
        let Some(rect) = anchor_rect(&self.top().root, node) else {
            return false;
        };
        self.tip = Some(Tip {
            node,
            markup,
            at: (rect.x, rect.bottom()),
            above: rect.y,
            since: self.now,
            shown: true,
        });
        self.restack = true;
        true
    }

    /// Route a mouse event. Movement updates what is hovered; a captured
    /// mouse goes to the node that captured it; anything else goes to the
    /// deepest node under the pointer and bubbles up through its ancestors
    /// until one uses it. A press first focuses the deepest focusable node
    /// under the pointer. Whether to quit.
    fn mouse_event(&mut self, mouse: rich_interact::Mouse) -> Option<bool> {
        let scope = self.controlled_scope();
        if let Some(scope) = scope {
            self.confine_pointer(scope);
        }
        // A press ends a key sequence under way.
        if matches!(mouse.kind, MouseKind::Down(_)) && self.pending.take().is_some() {
            self.which_key_changed();
        }
        let mut hits = crate::node::hit_path(&self.top().root, mouse.column, mouse.row);
        if let Some(scope) = scope {
            // Rectangle admission alone is insufficient for transparent containers
            // and later siblings. No pointer action or hover may escape the subtree.
            if node_rect(&self.layers, scope)
                .is_some_and(|rect| rect.contains(mouse.column, mouse.row))
                && let Some(at) = hits.iter().position(|(id, _)| *id == scope)
            {
                hits.drain(..at);
            } else {
                hits.clear();
            }
        }
        let path: Vec<NodeId> = hits.iter().map(|(id, _)| *id).collect();
        let old = self.hover_path.get_untracked();
        self.last_pointer = Some((mouse.column, mouse.row));
        // Widgets that read the pointer draw again when it moves over them
        // or leaves them.
        for id in self.runtime.watchers.pointer.borrow().iter() {
            if old.contains(id) || path.contains(id) {
                self.runtime.mark_dirty(*id);
            }
        }
        if old != path {
            let left: Vec<NodeId> = old
                .iter()
                .filter(|id| !path.contains(id))
                .copied()
                .collect();
            let came: Vec<NodeId> = path
                .iter()
                .filter(|id| !old.contains(id))
                .copied()
                .collect();
            for id in left.iter().chain(&came) {
                if self.runtime.watchers.hover.borrow().contains(id) {
                    self.runtime.mark_dirty(*id);
                }
            }
            self.lifecycle
                .extend(left.into_iter().map(|id| (id, WidgetEvent::Hover(false))));
            self.lifecycle
                .extend(came.into_iter().map(|id| (id, WidgetEvent::Hover(true))));
            let runtime = self.runtime.clone();
            let hover = self.hover_path;
            let path = path.clone();
            runtime.enter(|| hover.set(path));
        }
        self.track_tip(&path, mouse);
        if let Some(quit) = self.drag_mouse(&path, mouse) {
            return Some(quit);
        }
        if let Some((id, shift)) = self.capture
            && matches!(mouse.kind, MouseKind::Drag(_) | MouseKind::Up(_))
        {
            if matches!(mouse.kind, MouseKind::Up(_)) {
                self.capture = None;
            }
            return Some(self.send_mouse(id, shift, mouse).unwrap_or(false));
        }
        if matches!(mouse.kind, MouseKind::Down(_))
            && self.top().is_popup()
            && !self
                .top()
                .drawn
                .is_some_and(|r| r.contains(mouse.column, mouse.row))
        {
            // A press outside a pop-up closes it.
            return Some(self.navigate(Nav::Pop));
        }
        if matches!(mouse.kind, MouseKind::Down(_)) {
            let focusable = path.iter().rev().copied().find(|id| {
                let mut yes = false;
                with_node(&self.top().root, *id, &mut |node| yes = node.takes_focus());
                yes
            });
            if let Some(id) = focusable {
                self.runtime.focus_later.set(None);
                self.set_focus(Some(id));
            }
        }
        for &(id, shift) in hits.iter().rev() {
            if let Some(quit) = self.send_mouse(id, shift, mouse) {
                return Some(quit);
            }
        }
        // A press that may start a drag is used: it starts no selection.
        (scope.is_some() || self.drag.is_some() && matches!(mouse.kind, MouseKind::Down(_)))
            .then_some(false)
    }

    /// Cancel pointer state owned outside a newly active controlled scope.
    fn confine_pointer(&mut self, scope: NodeId) {
        let old = self.hover_path.get_untracked();
        if !old.is_empty() && !old.contains(&scope) {
            for &id in &old {
                self.lifecycle.push((id, WidgetEvent::Hover(false)));
                if self.runtime.watchers.hover.borrow().contains(&id) {
                    self.runtime.mark_dirty(id);
                }
            }
            let runtime = self.runtime.clone();
            let hover = self.hover_path;
            runtime.enter(|| hover.set(Vec::new()));
        }
        if self
            .capture
            .is_some_and(|(id, _)| !self.path_to(id).contains(&scope))
        {
            self.capture = None;
        }
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| !self.path_to(drag.source).contains(&scope))
        {
            self.drag = None;
            self.restack = true;
        }
    }

    /// The deepest node in `path` with a value to drag.
    fn drag_source(&self, path: &[NodeId]) -> Option<(NodeId, std::rc::Rc<dyn std::any::Any>)> {
        path.iter().rev().find_map(|&id| {
            let mut value = None;
            with_node(&self.top().root, id, &mut |node| value = node.drag.clone());
            value.map(|value| (id, value))
        })
    }

    /// The deepest node in `path`, other than the drag's source, that takes
    /// what it carries.
    fn drop_target(&self, path: &[NodeId], drag: &Drag) -> Option<NodeId> {
        path.iter().rev().copied().find(|&id| {
            let mut takes = false;
            if id != drag.source {
                with_node(&self.top().root, id, &mut |node| {
                    takes = node
                        .drop
                        .as_ref()
                        .is_some_and(|drop| (drop.accepts)(&*drag.value));
                });
            }
            takes
        })
    }

    /// Drag-and-drop: a left press on a draggable node arms a drag, moving
    /// a cell starts it, letting go drops it on the target under the
    /// pointer. `Some` (whether to quit) when the event was the drag's.
    fn drag_mouse(&mut self, path: &[NodeId], mouse: rich_interact::Mouse) -> Option<bool> {
        if self.capture.is_some() {
            // A widget took the mouse: no drag.
            self.drag = None;
            return None;
        }
        let at = (mouse.column, mouse.row);
        match mouse.kind {
            MouseKind::Down(Button::Left) => {
                if self.drag.take().is_some_and(|drag| drag.active) {
                    self.restack = true;
                }
                self.drag = self.drag_source(path).map(|(source, value)| Drag {
                    source,
                    value,
                    from: at,
                    active: false,
                    target: None,
                });
                None
            }
            MouseKind::Drag(Button::Left) => {
                let drag = self.drag.as_ref()?;
                if !drag.active && at == drag.from {
                    return Some(false);
                }
                let target = self.drop_target(path, drag);
                let drag = self.drag.as_mut()?;
                if !drag.active || drag.target != target {
                    self.restack = true;
                }
                drag.active = true;
                drag.target = target;
                Some(false)
            }
            MouseKind::Up(Button::Left) => {
                if !self.drag.as_ref()?.active {
                    self.drag = None;
                    return None;
                }
                let drag = self.drag.take()?;
                self.restack = true;
                let Some(target) = self.drop_target(path, &drag) else {
                    return Some(false);
                };
                let mut cx = self.ctx();
                let runtime = self.runtime.clone();
                runtime.enter(|| {
                    with_node(&self.top().root, target, &mut |node| {
                        if let Some(drop) = &node.drop {
                            (drop.handler.borrow_mut())(&*drag.value, &mut cx);
                        }
                    });
                });
                self.note_used(target, "on_drop");
                Some(self.apply(cx))
            }
            _ => None,
        }
    }

    /// A drag selecting text: move its end, and on release copy what it
    /// covers. Whether the event was the selection's.
    fn select(&mut self, mouse: rich_interact::Mouse, screen: &Screen) -> bool {
        let Some((start, _)) = self.selection else {
            self.selecting = false;
            return false;
        };
        let at = (mouse.column, mouse.row);
        match mouse.kind {
            MouseKind::Drag(Button::Left) => {
                self.selection = Some((start, at));
                self.restack = true;
                true
            }
            MouseKind::Up(Button::Left) => {
                self.selecting = false;
                self.selection = Some((start, at));
                if start == at {
                    // A click, not a drag.
                    self.selection = None;
                    return true;
                }
                let text = selected_text(screen, start, at);
                if !text.is_empty() && self.clipboard {
                    self.copies.push(text);
                }
                self.restack = true;
                true
            }
            _ => false,
        }
    }

    /// Offer `mouse` (in screen coordinates) to node `id`, in its own
    /// coordinates: a component gets every button, a widget and an
    /// [`on_mouse`](crate::Node::on_mouse) handler every event, and an
    /// [`on_click`](crate::Node::on_click) handler a left press. `Some`
    /// (whether to quit) if one used it.
    fn send_mouse(
        &mut self,
        id: NodeId,
        shift: (i32, i32),
        mouse: rich_interact::Mouse,
    ) -> Option<bool> {
        // Relative to where its widget draws, inside a stylesheet's border
        // and padding.
        let mut rect = Rect::default();
        let mut disabled = false;
        with_node(&self.top().root, id, &mut |node| {
            rect = node.inner.get();
            disabled = node.disabled();
        });
        if disabled {
            return None;
        }
        // Into the node's coordinates (they differ inside a scroll), then
        // relative to its rectangle.
        let at = |value: u16, by: i32, from: u16| {
            let local = value as i32 + by - from as i32;
            // An outside release must not look like a click at the top-left.
            // Drags still clamp left/up to zero so sliders move toward their minimum.
            if local < 0 && matches!(mouse.kind, MouseKind::Up(_)) {
                u16::MAX
            } else {
                local.clamp(0, u16::MAX as i32) as u16
            }
        };
        // Keeping its modifiers: Shift+wheel scrolls across.
        let local = mouse
            .column(at(mouse.column, shift.0, rect.x))
            .row(at(mouse.row, shift.1, rect.y));
        if let Some(quit) = self.give_to_widget_at(id, shift, &WidgetEvent::Mouse(local)) {
            return Some(quit);
        }
        let mut cx = self.ctx();
        let mut used = false;
        let mut how = "on_mouse";
        let runtime = self.runtime.clone();
        runtime.enter(|| {
            with_node(&self.top().root, id, &mut |node| {
                if let Some(handler) = node.mouse.borrow_mut().as_mut() {
                    used = handler(&mut cx, local);
                }
                if !used
                    && mouse.kind == MouseKind::Down(Button::Left)
                    && let Some(handler) = node.click_at.borrow_mut().as_mut()
                {
                    used = handler(&mut cx, local.column, local.row);
                    if used {
                        how = "on_click_at";
                    }
                }
                if !used
                    && mouse.kind == MouseKind::Down(Button::Left)
                    && let Some(handler) = node.click.borrow_mut().as_mut()
                {
                    handler(&mut cx);
                    used = true;
                    how = "on_click";
                }
            });
        });
        if used {
            self.note_used(id, how);
        }
        used.then(|| self.apply(cx))
    }

    /// Offer `event` to node `id` if it is a [widget](crate::widget). `Some`
    /// (whether to quit) if it used it.
    fn give_to_widget(&mut self, id: NodeId, event: &WidgetEvent) -> Option<bool> {
        let shift = self.shift_of(id);
        self.give_to_widget_at(id, shift, event)
    }

    /// How far a node's coordinates are from the screen's: inside a
    /// scroll, by the scroll.
    fn shift_of(&self, id: NodeId) -> (i32, i32) {
        for layer in &self.layers {
            for (hit, at) in crate::node::shifts(&layer.root) {
                if hit == id {
                    return at;
                }
            }
        }
        (0, 0)
    }

    fn give_to_widget_at(
        &mut self,
        id: NodeId,
        shift: (i32, i32),
        event: &WidgetEvent,
    ) -> Option<bool> {
        let mut cx = self.ctx();
        let mut used = false;
        let mut redraw = false;
        let mut capture = None;
        let fallback;
        let console = match &self.last_console {
            Some(console) => console,
            None => {
                fallback = Console::builder().build();
                &fallback
            }
        };
        let focused = self.focus() == Some(id);
        let runtime = self.runtime.clone();
        runtime.enter(|| {
            let mut found = false;
            for layer in self.layers.iter().rev() {
                if found {
                    break;
                }
                with_node(&layer.root, id, &mut |node| {
                    found = true;
                    let rect = node.rect();
                    let mut ecx = crate::widget::EventCx {
                        ctx: &mut cx,
                        console,
                        size: (rect.width, rect.height),
                        rect: crate::node::translate(rect, (-shift.0, -shift.1)),
                        focused,
                        redraw: false,
                        capture: None,
                    };
                    used = node.body.borrow_mut().widget.event(&mut ecx, event) == Used::Yes;
                    redraw = ecx.redraw;
                    capture = ecx.capture;
                });
            }
        });
        if redraw {
            self.runtime.mark_dirty(id);
        }
        match capture {
            Some(true) => self.capture = Some((id, shift)),
            Some(false) if self.capture.is_some_and(|(c, _)| c == id) => self.capture = None,
            _ => {}
        }
        if used {
            self.note_used(id, "widget");
        }
        used.then(|| self.apply(cx))
    }
}

/// Before a frame's cells: the graphics `source` places on `screen`, and
/// the uploads of those that live in their cells (Kitty's placeholders)
/// the terminal does not hold yet. They go ahead of the cells that name
/// them, with no cursor move (a virtual placement needs none), so a
/// terminal that shows the frame part-written never finds a cell naming an
/// image it lacks. `placements` is what the last frame drew.
fn graphics_ahead(
    source: &dyn rich_ext::frame::PlacementSource,
    cell_pixels: Option<(u16, u16)>,
    placements: &[rich_ext::frame::Placement],
    screen: &Screen,
) -> (Vec<rich_ext::frame::Placement>, String) {
    let height = usize::from(screen.area().height);
    let next: Vec<_> = source
        .placements_from_screen(screen, cell_pixels)
        .into_iter()
        .filter(|p| p.row + p.rows <= height)
        .collect();
    // Whether an in-cell graphic is drawn does not depend on the cells
    // written: the plan after the cells draws the same ones, and skips them.
    let mut out = String::new();
    for placement in rich_ext::frame::plan_graphics(placements, &next, &[]).draw {
        if placement.graphic.in_cells() {
            out.push_str(&placement.graphic.draw(placement.frame));
        }
    }
    (next, out)
}

/// After a frame's cells: the graphics of `next` (from [`graphics_ahead`])
/// that moved, went away or had cells written under them, as rs-rich-ext's
/// `Surface` draws them, but for in-cell ones, drawn ahead. `placements`
/// is what the last frame drew, and becomes `next`.
fn draw_graphics(
    source: &dyn rich_ext::frame::PlacementSource,
    next: Vec<rich_ext::frame::Placement>,
    placements: &mut Vec<rich_ext::frame::Placement>,
    screen: &Screen,
    painter: &mut Painter,
) -> String {
    use rich_ext::frame::Change;
    let changes: Vec<Change> = painter
        .written()
        .iter()
        .flat_map(|rect| {
            (rect.y..rect.bottom()).map(move |row| Change {
                row: row as usize,
                columns: rect.x as usize..rect.right() as usize,
            })
        })
        .collect();
    let plan = rich_ext::frame::plan_graphics(placements, &next, &changes);
    let mut out = String::new();
    let repaint: Vec<Rect> = plan
        .repaint
        .iter()
        .map(|(row, columns)| {
            Rect::new(
                columns.start as u16,
                *row as u16,
                (columns.end - columns.start) as u16,
                1,
            )
        })
        .collect();
    if !repaint.is_empty() {
        out.push_str(&painter.repaint(screen, &repaint));
    }
    for placement in plan.draw.iter().filter(|p| !p.graphic.in_cells()) {
        out.push_str(&painter.move_to(placement.column as u16, placement.row as u16));
        out.push_str(&placement.graphic.draw(placement.frame));
    }
    out.push_str(&source.reconcile(&next));
    *placements = next;
    out
}

/// What [`App::run_on`]'s loop ended with: the app's value or an error,
/// and the rows printed above a full-screen app, left to write.
struct Ended {
    result: io::Result<Option<Box<dyn std::any::Any>>>,
    printed: Vec<String>,
}

impl Proxy {
    /// [`Ctx::print_above`] from any thread: print console `markup` above
    /// the app (inline, into the scrollback above it). Returns `false` if
    /// the app has finished.
    #[track_caller]
    pub fn print_above(&self, markup: impl Into<String>) -> bool {
        let markup = markup.into();
        self.run_with(move |cx| cx.print_above(markup))
    }
}

/// A running app driven by a loop of yours: made by [`App::driver`].
///
/// Each turn of the loop:
///
/// 1. [`update`](Self::update) with the time since the start: timers,
///    animations, results from other threads, watches, toasts;
/// 2. [`render`](Self::render), and write what it returns to the
///    terminal: only what changed, as escape sequences;
/// 3. wait at most [`timeout`](Self::timeout) for an event, and give it to
///    [`event`](Self::event);
///
/// until [`is_done`](Self::is_done). Then write [`finish`](Self::finish)'s
/// bytes, which leave the terminal as it was. Setting the terminal up
/// (raw mode, the alternate screen, mouse reporting) is yours, so is
/// copying [`take_copies`](Self::take_copies) to the clipboard.
///
/// [`screen`](Self::screen) is the frame as cells, for a loop that shows
/// it some other way (inside another program's frame, in a test).
///
/// ```
/// use intuituive::prelude::*;
///
/// let mut driver = App::new(|| label("ready")).driver(10, 2);
/// driver.settle();
/// assert_eq!(driver.screen().plain()[0].trim_end(), "ready");
/// ```
pub struct Driver {
    app: App,
    painter: Painter,
    console: Console,
    screen: Screen,
    /// The terminal's rows.
    rows: u16,
    cell_pixels: Option<(u16, u16)>,
    /// Draw everything next time.
    first: bool,
    /// The cursor was hidden by the first frame.
    started: bool,
    /// Inline: the terminal row the region starts on, and the rows lines
    /// printed above it moved it down since.
    origin: u16,
    shifted: u16,
    done: bool,
    /// Linear mode: each node's line as last written, a map for each
    /// screen on the stack, and what had the focus.
    written: Vec<HashMap<NodeId, String>>,
    written_focus: Option<NodeId>,
    /// The last frames' damage, by frame number: [`Driver::damage_since`].
    damage_log: std::collections::VecDeque<(u64, Vec<Rect>)>,
}

impl std::fmt::Debug for Driver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Driver")
            .field("app", &self.app)
            .field("rows", &self.rows)
            .finish_non_exhaustive()
    }
}

/// Final terminal output and the graphics resources it retires. Keep this
/// value until the output has been written successfully, in order.
#[must_use]
pub struct FinishOutput {
    output: String,
    written: usize,
    graphics: Option<std::sync::Arc<dyn rich_ext::frame::PlacementSource>>,
}

impl std::fmt::Debug for FinishOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FinishOutput").finish_non_exhaustive()
    }
}

impl FinishOutput {
    /// The complete output, for a sink that writes it atomically. Do not mix
    /// this with partial `write_to` attempts.
    pub fn as_str(&self) -> &str {
        &self.output
    }

    /// Confirm that all of `as_str()` was successfully written in order.
    /// Call this only after success, never for queued or failed output.
    pub fn output_written(&mut self) {
        self.written = self.output.len();
        if let Some(source) = self.graphics.take() {
            source.output_written();
        }
    }

    /// Write the remaining bytes and flush the sink. On failure this value
    /// retains its resources and remembers partial progress for a retry.
    pub fn write_to(&mut self, writer: &mut impl std::io::Write) -> std::io::Result<()> {
        while self.written < self.output.len() {
            match writer.write(&self.output.as_bytes()[self.written..]) {
                Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
                Ok(n) => self.written += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        writer.flush()?;
        self.output_written();
        Ok(())
    }
}

/// How many frames' damage a [`Driver`] keeps for
/// [`damage_since`](Driver::damage_since).
const DAMAGE_FRAMES: usize = 64;

/// How many frames in a row a node may leave itself dirty before its own
/// writes stop drawing it again.
const RESTLESS_FRAMES: u32 = 4;

/// The most rows linear mode lays out in.
const LINEAR_ROWS: u16 = 4096;

/// How many times a frame runs the watches its layout set off, and draws
/// what they changed, before it is sent.
const LAYOUT_ROUNDS: usize = 4;

/// The most events [`App::run_on`]'s loop handles between two frames: all
/// that are waiting, up to this many, so a flood (a paste without
/// bracketed paste, a stuck key) still draws now and then.
const DRAIN_EVENTS: usize = 64;

impl Driver {
    /// Set measured physical cell dimensions. A change repaints even when
    /// the terminal's columns and rows are unchanged. Zero dimensions are unknown.
    pub fn set_cell_pixels(&mut self, pixels: Option<(u16, u16)>) {
        let pixels = pixels.filter(|&(w, h)| w > 0 && h > 0);
        if self.cell_pixels != pixels {
            self.cell_pixels = pixels;
            self.app.runtime.cell_pixels().set(pixels);
            self.first = true;
            self.painter.invalidate();
        }
    }

    /// Bring the app up to `now` (the time since it started): run the
    /// timers that are due, move animations, deliver results from other
    /// threads and run the watches they set off, and drop toasts that are
    /// over.
    pub fn update(&mut self, now: Duration) {
        if self.done {
            return;
        }
        let app = &mut self.app;
        app.reload_theme();
        app.reload_sheet();
        app.reload_keymap_file(false);
        app.now = now;
        app.runtime.tracer.set_now(now);
        app.runtime.now.set(now);
        app.take_afters();
        if app.held_due(now) {
            self.done = true;
            return;
        }
        let app = &mut self.app;
        let mut cx = app.ctx();
        let runtime = app.runtime.clone();
        // One-shot timers that are due, in the order they fall due; and
        // those cancelled let go.
        app.timeouts.retain(|timeout| !timeout.timer.is_cancelled());
        let mut due = Vec::new();
        let mut i = 0;
        while i < app.timeouts.len() {
            let at = app.timeouts[i].timer.next().unwrap_or_default();
            if app.timeouts[i].timer.take_due(now).0 > 0 {
                due.push((at, app.timeouts.remove(i)));
            } else {
                i += 1;
            }
        }
        due.sort_by_key(|(at, _)| *at);
        runtime.enter(|| {
            for (_, timeout) in due {
                if runtime.tracer.on() {
                    runtime.tracer.push(Traced::Timer {
                        every: Duration::ZERO,
                        at: timeout.at,
                    });
                }
                timeout.timer.cancel();
                (timeout.run)(&mut cx);
            }
            for layer in &mut app.layers {
                layer.timers.retain(|ticker| !ticker.timer.is_cancelled());
                for ticker in &mut layer.timers {
                    // Once, however far behind (the clock jumped, the
                    // laptop slept), and on to the next tick in step; a
                    // fixed step is told how many are due.
                    let (ticks, most) = ticker.timer.take_due(now);
                    if ticks == 0 {
                        continue;
                    }
                    if runtime.tracer.on() {
                        runtime.tracer.push(Traced::Timer {
                            every: ticker.timer.period(),
                            at: ticker.at,
                        });
                    }
                    cx.ticks = ticks;
                    match &mut ticker.tick {
                        Tick::Every(tick) => tick(&mut cx),
                        Tick::Steps(step) => step(&mut cx, ticks.min(most)),
                    }
                    cx.ticks = 0;
                }
            }
            // Animations: each one's value for now; finished ones go.
            app.animations.retain(|a| {
                let t = if a.duration.is_zero() {
                    1.0
                } else {
                    now.saturating_sub(a.start).as_secs_f64() / a.duration.as_secs_f64()
                };
                a.value.set(a.from + (a.to - a.from) * a.easing.at(t));
                t < 1.0
            });
            // Waiting for tasks, `latest` threads keep to the app's clock:
            // those due run until they sleep again (or end).
            if app.wait_for_tasks {
                runtime.clock.advance(now);
                runtime.clock.settle();
            }
            // Results from other threads, then the watches they (or the
            // last event) set off. Waiting for tasks, this repeats until
            // none is in flight: a watch may start one, and its result may
            // start another.
            loop {
                if app.wait_for_tasks {
                    app.settle_tasks();
                }
                let delivered = runtime.run_inbox(&mut cx);
                let watched = runtime.run_watches(&mut cx);
                let busy = runtime.tasks.load(std::sync::atomic::Ordering::SeqCst) > 0;
                if !app.wait_for_tasks || !(delivered || watched || busy) {
                    break;
                }
            }
        });
        if app.apply(cx) {
            self.done = true;
            return;
        }
        // Toasts that are over: what was under them draws again.
        let shown = app.toasts.len();
        app.toasts.retain(|(_, until)| *until > now);
        if app.toasts.len() != shown {
            app.restack = true;
        }
        if let Some(tip) = app.tip.as_mut().filter(|tip| !tip.shown)
            && now >= tip.since + TOOLTIP_DELAY
        {
            tip.shown = true;
            app.restack = true;
        }
        // A key sequence that waited long enough shows its which-key.
        if let (Some(delay), Some(pending)) = (app.which_key, &app.pending)
            && !pending.shown
            && now >= pending.since + delay
        {
            app.restack = true;
        }
        // The inspector's redraw flash, over: it comes off the app.
        if app
            .inspector
            .as_ref()
            .and_then(Inspector::flash_ends)
            .is_some_and(|ends| now >= ends)
        {
            app.poke = true;
        }
        if app.restyled {
            app.restyled = false;
            self.painter.set_ground(app.painted_ground().as_ref());
            self.console = app.console_for(self.screen.area().width);
            app.last_console = Some(self.console.clone());
            self.first = true;
        }
    }

    /// Whether anything changed since the last frame.
    pub fn needs_render(&self) -> bool {
        self.first
            || (self.app.inline.is_some() && !self.app.printed.is_empty())
            || self.app.restack
            || self.app.poke
            || self.app.runtime.has_dirty()
            || !self.app.unwritten.is_empty()
            || self.app.trace_news()
    }

    /// Draw what changed and return the bytes that show it (they may be
    /// empty); `None` when nothing changed. Then tell widgets of focus,
    /// hover and size changes, now that they are laid out. Watches the
    /// layout set off (one reading a [`RectHandle`](crate::RectHandle):
    /// what loads once its pane has a width) run before it returns, and,
    /// in an app that [waits for its tasks](App::wait_for_tasks), the
    /// tasks they start finish, and what they change is drawn too: the
    /// frame returned is settled, and the next event finds it so.
    ///
    /// # Panics
    /// Panics for unsupported premeasured inline input; use [`try_render`](Self::try_render).
    /// A bare Driver returns bytes only: its caller owns terminal I/O and
    /// must restore enabled autowrap after output errors or writer panics.
    pub fn render(&mut self) -> Option<String> {
        self.try_render()
            .expect("premeasured painting requires fullscreen mode")
    }

    /// Fallible [`render`](Self::render). Unsupported inline input is
    /// rejected before changing Painter state or constructing terminal bytes.
    pub fn try_render(&mut self) -> io::Result<Option<String>> {
        // Inline rendering can settle over several rounds. A later round
        // can reject an import after earlier bytes were built but never
        // sent: restore the entire painter, not an unsent intermediate frame.
        // Fullscreen rendering has no unsupported cell mode or copy cost.
        let checkpoint = self.app.inline.is_some().then(|| {
            (
                self.painter.clone(),
                self.started,
                self.shifted,
                self.app.caret_shown,
                self.app.caret_shape,
                self.app.motion,
            )
        });
        let result = self.render_checked();
        if result.is_ok() && checkpoint.is_some() {
            // Only committed inline frames may renumber style IDs: the
            // rollback painter still refers to the pre-frame table.
            self.painter.compact(&mut self.screen);
        }
        if result.is_err()
            && let Some((painter, started, shifted, caret_shown, caret_shape, motion)) = checkpoint
        {
            self.painter = painter;
            self.started = started;
            self.shifted = shifted;
            self.app.caret_shown = caret_shown;
            self.app.caret_shape = caret_shape;
            self.app.motion = motion;
            // The screen contains the latest valid imported data; a retry
            // must redraw it even though its dirty work was already consumed.
            self.first = true;
        }
        result
    }

    fn render_checked(&mut self) -> io::Result<Option<String>> {
        // The frame's counters start again; the rounds below add to them.
        if !self.done && self.needs_render() {
            self.app.bytes_before = self.app.stats.get().bytes;
            self.app.stats.update(|stats| {
                stats.bytes = 0;
                stats.draw = Duration::ZERO;
                stats.paint = Duration::ZERO;
                stats.write = Duration::ZERO;
                stats.painted = PaintStats::default();
            });
        }
        let mut out = self.render_once()?;
        // A few rounds: a watch's result may lay out anew, and set off
        // another.
        for _ in 0..LAYOUT_ROUNDS {
            if self.done || !self.app.runtime.has_pending_watches() {
                break;
            }
            self.update(self.app.now);
            if let Some(more) = self.render_once()? {
                out.get_or_insert_with(String::new).push_str(&more);
            }
        }
        if let Some(out) = &out {
            self.app.stats.update(|stats| {
                stats.bytes = out.len();
                stats.total_bytes += out.len() as u64;
                // What was written besides the cells: the cursor, graphics,
                // lines printed above an inline region.
                stats.painted.other_bytes += out.len().saturating_sub(stats.painted.bytes());
            });
        }
        Ok(out)
    }

    /// [`render`](Self::render), once: what changed drawn, and the
    /// lifecycle events told.
    fn render_once(&mut self) -> io::Result<Option<String>> {
        if self.done {
            return Ok(None);
        }
        self.app.refresh_hints();
        self.app.refresh_heading();
        #[cfg(feature = "tracing")]
        self.app.send_console_trace();
        let out = if self.needs_render() {
            self.app.stats.update(|stats| stats.frames += 1);
            let full = self.first || (self.app.inline.is_some() && !self.app.printed.is_empty());
            let damage = self.prepare_paint(full);
            self.painter.check_screen(&self.screen)?;
            let mut out = String::new();
            if !self.started {
                self.started = true;
                // Linear, only text is written.
                if !self.app.linear {
                    out.push_str("\x1b[?25l");
                }
            }
            // Inline, lines printed above go into the scrollback before the
            // region draws again below them.
            if self.app.inline.is_some() && !self.app.printed.is_empty() {
                out.push_str(&self.print_inline());
            }
            out.push_str(&self.paint_prepared(damage)?);
            self.first = false;
            // A frame can leave nodes to draw again (a scroll that moved to
            // keep the focus in view, pointer readers inside it): once more,
            // so what is sent is settled.
            if self.app.runtime.has_dirty() {
                out.push_str(&self.paint(false)?);
            }
            self.app.calm_restless();
            // Keyed children exist once drawn: focus is chosen after a
            // frame, and chosen again if the focused node has gone.
            self.app.keep_focus();
            Some(out)
        } else {
            None
        };
        // Focus, hover and resize events, once what they are about is laid
        // out: a widget told it has the focus knows where it is.
        if self.app.tell_lifecycle() {
            self.done = true;
        }
        Ok(out)
    }

    /// How long the loop may wait for an event before calling
    /// [`update`](Self::update) again: not at all while a frame or a
    /// widget's event waits; else until the next timer, a frame's time
    /// while something animates, until the next toast goes or a tooltip
    /// shows, until the next [`latest`](crate::latest) thread asleep on
    /// the app's clock wakes (in an app that
    /// [waits for its tasks](App::wait_for_tasks)), and at most 50 ms
    /// (theme files are looked at by `update`). A value another thread
    /// sends ends the wait early when the loop has a
    /// [waker](Self::set_waker), as [`App::run`]'s has; without one, it
    /// waits for the timeout.
    pub fn timeout(&self, now: Duration) -> Duration {
        if self.needs_render() || !self.app.lifecycle.is_empty() {
            // Something is waiting to be drawn or told: no waiting.
            return Duration::ZERO;
        }
        self.next_due(now)
    }

    /// How long until the next thing due ([`timeout`](Self::timeout)
    /// without what waits to be drawn).
    fn next_due(&self, now: Duration) -> Duration {
        let app = &self.app;
        app.layers
            .iter()
            .flat_map(|layer| &layer.timers)
            .filter_map(|ticker| ticker.timer.left(now))
            .min()
            .unwrap_or(Duration::from_millis(50))
            .min(Duration::from_millis(50))
            .min(
                app.timeouts
                    .iter()
                    .filter_map(|timeout| timeout.timer.left(now))
                    .min()
                    .unwrap_or(Duration::MAX),
            )
            .min(if app.animations.is_empty() {
                Duration::MAX
            } else {
                Duration::from_millis(16)
            })
            .min(
                app.toasts
                    .iter()
                    .map(|(_, until)| until.saturating_sub(now))
                    .min()
                    .unwrap_or(Duration::MAX),
            )
            .min(
                app.tip
                    .as_ref()
                    .filter(|tip| !tip.shown)
                    .map(|tip| (tip.since + TOOLTIP_DELAY).saturating_sub(now))
                    .unwrap_or(Duration::MAX),
            )
            .min(match (app.which_key, &app.pending) {
                (Some(delay), Some(pending)) if !pending.shown => {
                    (pending.since + delay).saturating_sub(now)
                }
                _ => Duration::MAX,
            })
            .min(
                app.inspector
                    .as_ref()
                    .and_then(Inspector::flash_ends)
                    .map(|ends| ends.saturating_sub(now))
                    .unwrap_or(Duration::MAX),
            )
            .min(
                app.runtime
                    .clock
                    .next_due()
                    .map(|due| due.saturating_sub(now))
                    .unwrap_or(Duration::MAX),
            )
            .min(
                app.held_next()
                    .map(|due| due.saturating_sub(now))
                    .unwrap_or(Duration::MAX),
            )
    }

    /// Tell the app which key releases the terminal reports
    /// ([`Ctx::releases_reported`]): a loop of your own sets what its
    /// terminal does; [`App::run_on`] sets the backend's
    /// ([`Backend::releases_reported`]). A test sets it to stand for a
    /// terminal with the kitty keyboard protocol. None by default.
    pub fn set_releases(&mut self, releases: Releases) {
        self.app.releases = releases;
    }

    /// Have every [`Proxy`] send (a [`latest`](crate::latest) value, a
    /// task's result, [`Proxy::run`]) call `wake`, on the thread that
    /// sends: a loop of your own that waits on something (a socket, a
    /// channel, the terminal) ends that wait, so the value shows at once
    /// rather than at the next [`timeout`](Self::timeout).
    /// [`App::run_on`] sets the backend's
    /// [`Waker`](rich_interact::Waker) here, when it has one.
    ///
    /// ```
    /// use intuituive::interact::Waker;
    /// use intuituive::prelude::*;
    /// use std::time::Duration;
    ///
    /// let app = App::new(|| {
    ///     let status = signal("waiting");
    ///     text!("{status}")
    /// });
    /// let proxy = app.proxy();
    /// let mut driver = app.driver(10, 1);
    /// let waker = Waker::new();
    /// let wakes = waker.clone();
    /// driver.set_waker(move || wakes.wake());
    /// std::thread::spawn(move || proxy.run(|| {}));
    /// // The send ended the wait at once, not at its timeout.
    /// assert!(waker.wait(Duration::from_secs(10)));
    /// ```
    pub fn set_waker(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.app.runtime.wake.set(Some(std::sync::Arc::new(wake)));
    }

    /// Handle an event: a key pressed or let go, the mouse, pasted text, or
    /// the terminal's new size. Ctrl+C quits, unless a node on the focused
    /// path binds it ([`on_key`](crate::Node::on_key)); then the binding
    /// runs. It does not draw: a loop of your own takes every event
    /// waiting, then [`render`](Self::render)s once ([`App::run_on`]'s
    /// does). A test that wants the screen to show what an event did uses
    /// [`send`](Self::send).
    pub fn event(&mut self, event: Event) {
        if self.done {
            return;
        }
        // While the inspector is open, the trace says what came, and who
        // took it (the mouse is noted in `mouse`); not what was its own.
        let owned = self.app.inspector_owns(&event);
        let tracer = &self.app.runtime.tracer;
        let seq = match &event {
            _ if owned || !tracer.on() => None,
            Event::Key(key) => tracer.push(Traced::Key {
                key: *key,
                used: None,
            }),
            Event::Paste(text) => tracer.push(Traced::Paste {
                chars: text.chars().count(),
                used: None,
            }),
            Event::Resize { columns, rows } => tracer.push(Traced::Resize(*columns, *rows)),
            _ => None,
        };
        self.app.used = None;
        let quit = match event {
            Event::Key(key) if key == Key::ctrl('c') && !self.app.binds(key) => true,
            Event::Resize { columns, rows } => {
                self.resize(columns, rows);
                false
            }
            Event::Key(key) => self.app.key(key),
            // While the inspector has the keys, none reaches the app.
            Event::KeyUp(_) | Event::Paste(_) if owned => false,
            Event::KeyUp(key) => self.app.key_up(key),
            Event::Paste(_) if self.app.guarding() => false,
            Event::Paste(text) => self.app.bubble(&WidgetEvent::Paste(text)),
            Event::Mouse(mouse) => self.mouse(mouse),
            _ => false,
        };
        if let Some(seq) = seq {
            let used = self.app.used.take();
            self.app
                .runtime
                .tracer
                .amend(seq, |event| event.set_used(used));
        }
        if quit {
            self.done = true;
        }
    }

    /// The terminal is now `columns` x `rows`: everything draws again.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        self.rows = rows;
        self.console = self.app.console_for(self.app.columns(columns));
        self.app.last_console = Some(self.console.clone());
        self.screen = Screen::new(self.app.columns(columns), self.app.region(rows));
        self.app.set_viewport(self.screen.area(), rows);
        if let Some(inspector) = &mut self.app.inspector {
            inspector.forget_overlay();
        }
        self.painter.invalidate();
        self.first = true;
    }

    fn mouse(&mut self, mouse: rich_interact::Mouse) -> bool {
        // Inline, the region starts where the session began, or higher if
        // it had to scroll to fit.
        let top = if self.app.inline.is_some() {
            self.origin
                .saturating_add(self.shifted)
                .min(self.rows.saturating_sub(self.screen.area().height))
        } else {
            0
        };
        let Some(row) = mouse.row.checked_sub(top) else {
            return false;
        };
        let mouse = mouse.row(row);
        // Picking, or on the inspector's panel: the inspector's.
        if self.app.inspector_mouse(mouse) {
            return false;
        }
        // On a toast: its buttons, or a click that dismisses it.
        if let Some(quit) = self.app.toast_mouse(mouse) {
            return quit;
        }
        let seq = self.app.trace_mouse(mouse);
        self.app.used = None;
        let quit = self.route_mouse(mouse);
        if let Some(seq) = seq {
            let used = self.app.used.take();
            self.app
                .runtime
                .tracer
                .amend(seq, |event| event.set_used(used));
        }
        quit
    }

    /// Route a mouse event in the app's rows: to a selection being made,
    /// or to the nodes under it; a press nothing used may start a
    /// selection. Whether to quit.
    fn route_mouse(&mut self, mouse: rich_interact::Mouse) -> bool {
        let app = &mut self.app;
        let row = mouse.row;
        if app.selecting && app.select(mouse, &self.screen) {
            return false;
        }
        app.pointer = Some((mouse.column, row));
        let routed = app.mouse_event(mouse);
        app.pointer = None;
        match routed {
            Some(quit) => quit,
            // Nothing used a press: it may start a selection.
            None => {
                if app.selection.take().is_some() {
                    app.restack = true;
                }
                if app.selectable && mouse.kind == MouseKind::Down(Button::Left) {
                    let at = (mouse.column, row);
                    app.selection = Some((at, at));
                    app.selecting = true;
                }
                false
            }
        }
    }

    /// Whether the app quit (a handler called [`Ctx::quit`], or Ctrl+C).
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Bring the app up to date at the time of the last
    /// [`update`](Self::update) and draw until nothing is left to draw: a
    /// test's step between events, where the bytes do not matter. It does
    /// not advance the clock.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| text!("ready"));
    /// let mut driver = app.driver(10, 1);
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "ready");
    /// ```
    ///
    /// # Panics
    /// Panics for unsupported premeasured inline input; use [`try_settle`](Self::try_settle).
    pub fn settle(&mut self) {
        self.try_settle()
            .expect("premeasured painting requires fullscreen mode");
    }

    /// Fallible [`settle`](Self::settle), returning inline import errors.
    pub fn try_settle(&mut self) -> io::Result<()> {
        // A frame can leave work for the next (a watch set off by a
        // lifecycle event); a few rounds settle any sane app.
        for _ in 0..8 {
            if self.done {
                return Ok(());
            }
            self.update(self.app.now);
            let drew = self.try_render()?.is_some();
            if !drew && !self.needs_render() && self.app.lifecycle.is_empty() {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Move the app's clock on by `by`, a step at a time, and draw after
    /// each step: every timer, [`after`], animation and toast in between
    /// runs at its own time, as it would with a real clock. A step goes
    /// to the next thing due, 50 ms at most; in an app that
    /// [waits for its tasks](App::wait_for_tasks), a
    /// [`latest`](crate::latest) thread asleep on the app's clock
    /// ([`Latest::sleep`](crate::Latest::sleep),
    /// [`latest_every`](crate::latest_every)) is a thing due, so each of
    /// its values is seen. A test of something timed.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use std::time::Duration;
    ///
    /// let app = App::new(|| {
    ///     let ticks = signal(0);
    ///     every(Duration::from_millis(100), move |_| ticks.update(|t| *t += 1));
    ///     text!("{ticks}")
    /// });
    /// let mut driver = app.driver(5, 1);
    /// driver.advance(Duration::from_secs(1));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "10");
    /// ```
    pub fn advance(&mut self, by: Duration) {
        let end = self.app.now + by;
        self.settle();
        while !self.done && self.app.now < end {
            let step = self.timeout(self.app.now).max(Duration::from_millis(1));
            let next = (self.app.now + step).min(end);
            self.update(next);
            self.settle();
        }
    }

    /// [`event`](Self::event), then [`settle`](Self::settle), as
    /// [`press`](Self::press) does for keys: a test's step for a mouse
    /// event, a paste, a release or a resize, after which the screen shows
    /// what it did.
    ///
    /// ```
    /// use intuituive::interact::{Event, Mouse, MouseKind};
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let n = signal(0);
    ///     text!("{n}").on_mouse(move |_, mouse| {
    ///         n.update(|n| *n += 1);
    ///         mouse.kind == MouseKind::ScrollDown
    ///     })
    /// });
    /// let mut driver = app.driver(5, 1);
    /// driver.send(Event::Mouse(Mouse::new(MouseKind::ScrollDown, 0, 0)));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "1");
    /// ```
    pub fn send(&mut self, event: Event) {
        self.settle();
        self.event(event);
        self.settle();
    }

    /// Click the left button at `column`, `row` of the screen (a press and
    /// a release there), then [`settle`](Self::settle): a test's click.
    pub fn click(&mut self, column: u16, row: u16) {
        self.button(Button::Left, column, row);
    }

    /// Click `button` at `column`, `row` (a press and a release), then
    /// [`settle`](Self::settle).
    pub fn button(&mut self, button: Button, column: u16, row: u16) {
        self.settle();
        for kind in [MouseKind::Down(button), MouseKind::Up(button)] {
            if self.done {
                return;
            }
            self.event(Event::Mouse(rich_interact::Mouse::new(kind, column, row)));
        }
        self.settle();
    }

    /// Click the left button at pixel `x`, `y` of the screen (0-based) in
    /// cells of `cell` pixels (width, height), as a terminal reporting the
    /// mouse in pixels (SGR-Pixels, mode 1016) sends it, then
    /// [`settle`](Self::settle): each event's column and row are the cell
    /// the pixel is in, and its [`pixel`](rich_interact::Mouse::pixel)
    /// where in that cell (#819). Nothing for a cell size of 0.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let at = signal(String::new());
    ///     column([
    ///         label("here").on_mouse(move |_, mouse| {
    ///             let (x, y) = mouse.precise();
    ///             at.set(format!("{x:.2} {y:.2}"));
    ///             true
    ///         }),
    ///         text!("{at}"),
    ///     ])
    /// });
    /// let mut driver = app.driver(10, 2);
    /// // Cells of 10 by 20 pixels: pixel (25, 5) is a quarter of the way
    /// // down column 2 of row 0.
    /// driver.click_pixel(25, 5, (10, 20));
    /// assert_eq!(driver.screen().plain()[1].trim_end(), "2.50 0.25");
    /// ```
    pub fn click_pixel(&mut self, x: u32, y: u32, cell: (u16, u16)) {
        self.settle();
        for kind in [MouseKind::Down(Button::Left), MouseKind::Up(Button::Left)] {
            if self.done {
                return;
            }
            let Some(mouse) = rich_interact::Mouse::from_pixels(kind, x, y, cell) else {
                return;
            };
            self.event(Event::Mouse(mouse));
        }
        self.settle();
    }

    /// Click the first cell of the first place `text` shows on the screen
    /// (reading rows top to bottom), then [`settle`](Self::settle).
    /// Whether it was found.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let n = signal(0);
    ///     column([
    ///         text!("{n}"),
    ///         label("add one").on_click(move |_| n.update(|n| *n += 1)),
    ///     ])
    /// });
    /// let mut driver = app.driver(10, 2);
    /// assert!(driver.click_text("add one"));
    /// assert!(!driver.click_text("remove"));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "1");
    /// ```
    pub fn click_text(&mut self, text: &str) -> bool {
        self.settle();
        let Some((column, row)) = self.find_text(text) else {
            return false;
        };
        self.click(column, row);
        true
    }

    /// Where `text` first shows on the screen: the column and row of its
    /// first cell.
    pub fn find_text(&self, text: &str) -> Option<(u16, u16)> {
        self.screen()
            .plain()
            .iter()
            .enumerate()
            .find_map(|(row, line)| {
                let at = line.find(text)?;
                let column = rich::cells::cell_len(&line[..at]);
                Some((column as u16, row as u16))
            })
    }

    /// Turn the mouse wheel `steps` notches at `column`, `row`: down when
    /// positive, up when negative; then [`settle`](Self::settle).
    pub fn wheel(&mut self, column: u16, row: u16, steps: i32) {
        self.settle();
        let kind = if steps < 0 {
            MouseKind::ScrollUp
        } else {
            MouseKind::ScrollDown
        };
        for _ in 0..steps.unsigned_abs() {
            if self.done {
                return;
            }
            self.event(Event::Mouse(rich_interact::Mouse::new(kind, column, row)));
        }
        self.settle();
    }

    /// The node a test names: the one shown whose [name](crate::Node::name)
    /// is `name`, else the one whose accessible name is, as
    /// [`assert_focused`](Self::assert_focused) finds it. An error listing
    /// the named nodes when none or several match.
    fn named(&self, name: &str) -> Result<NodeId, String> {
        let mut given: Vec<NodeId> = Vec::new();
        let mut all: Vec<String> = Vec::new();
        for layer in shown_layers(&self.app.layers) {
            crate::node::walk_screen(&layer.root, &mut |node, _, _, _| {
                if let Some(own) = node.given_name() {
                    if own == name {
                        given.push(node.id());
                    }
                    all.push(own.to_string());
                }
            });
        }
        let listed = |all: &mut Vec<String>| {
            all.sort();
            all.dedup();
            if all.is_empty() {
                "no node is named".to_string()
            } else {
                format!("the named nodes are: {}", all.join(", "))
            }
        };
        match given[..] {
            [id] => return Ok(id),
            [] => {}
            _ => {
                return Err(format!(
                    "`{name}` names {} nodes shown; name one of them apart",
                    given.len()
                ));
            }
        }
        let access: Vec<NodeId> = self
            .accessibility()
            .into_iter()
            .filter(|node| node.name == name)
            .map(|node| node.id)
            .collect();
        match access[..] {
            [id] => Ok(id),
            [] => Err(format!(
                "no node shown is named `{name}`; {}",
                listed(&mut all)
            )),
            _ => Err(format!(
                "`{name}` is the accessible name of {} nodes shown; give the one meant a `.name(..)`; {}",
                access.len(),
                listed(&mut all)
            )),
        }
    }

    /// Where the node named `name` is on the screen (found as
    /// [`click_on`](Self::click_on) finds it); `None` when no node or
    /// several are named so, or it is not shown.
    pub fn rect_of(&self, name: &str) -> Option<Rect> {
        let id = self.named(name).ok()?;
        node_rect(&self.app.layers, id)
    }

    /// Where on the screen to point at the node named `name`: `offset`
    /// from its top left corner, or its centre.
    #[track_caller]
    fn point_at(&mut self, name: &str, offset: Option<(u16, u16)>) -> (u16, u16) {
        self.settle();
        let id = match self.named(name) {
            Ok(id) => id,
            Err(message) => panic!("{message}"),
        };
        let Some(rect) = node_rect(&self.app.layers, id) else {
            panic!("`{name}` is not shown on the screen");
        };
        match offset {
            Some((dx, dy)) => (
                rect.x.saturating_add(dx.min(rect.width.saturating_sub(1))),
                rect.y.saturating_add(dy.min(rect.height.saturating_sub(1))),
            ),
            None => (rect.x + rect.width / 2, rect.y + rect.height / 2),
        }
    }

    /// Click the centre of the node named `name` (its
    /// [`name`](crate::Node::name), else its accessible name), then
    /// [`settle`](Self::settle): a click that still lands when the layout
    /// moves. A sibling of [`click`](Self::click), which takes a cell.
    ///
    /// # Panics
    /// When no node shown is named `name`, or several are, listing the
    /// named nodes; or when it is not on the screen.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let n = signal(0);
    ///     column([
    ///         text!("{n}"),
    ///         label("add").name("add").on_click(move |_| n.update(|n| *n += 1)),
    ///     ])
    /// });
    /// let mut driver = app.driver(10, 2);
    /// driver.click_on("add");
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "1");
    /// ```
    #[track_caller]
    pub fn click_on(&mut self, name: &str) {
        let (column, row) = self.point_at(name, None);
        self.click(column, row);
    }

    /// Click the node named `name` at `offset` (column, row) from its top
    /// left corner, kept inside it.
    ///
    /// # Panics
    /// As [`click_on`](Self::click_on).
    #[track_caller]
    pub fn click_on_at(&mut self, name: &str, offset: (u16, u16)) {
        let (column, row) = self.point_at(name, Some(offset));
        self.click(column, row);
    }

    /// Click the centre of the node named `name` twice, at once: a double
    /// click.
    ///
    /// # Panics
    /// As [`click_on`](Self::click_on).
    #[track_caller]
    pub fn double_click_on(&mut self, name: &str) {
        let (column, row) = self.point_at(name, None);
        self.click(column, row);
        self.click(column, row);
    }

    /// Move the pointer to the centre of the node named `name`, then
    /// [`settle`](Self::settle): it is hovered, and its
    /// [tooltip](crate::Node::tooltip) shows once the delay has passed
    /// ([`advance`](Self::advance)).
    ///
    /// # Panics
    /// As [`click_on`](Self::click_on).
    #[track_caller]
    pub fn hover_on(&mut self, name: &str) {
        let (column, row) = self.point_at(name, None);
        self.send(Event::Mouse(rich_interact::Mouse::new(
            MouseKind::Moved,
            column,
            row,
        )));
    }

    /// Turn the mouse wheel `steps` notches over the node named `name`
    /// (down when positive), as [`wheel`](Self::wheel) does at a cell.
    ///
    /// # Panics
    /// As [`click_on`](Self::click_on).
    #[track_caller]
    pub fn scroll_on(&mut self, name: &str, steps: i32) {
        let (column, row) = self.point_at(name, None);
        self.wheel(column, row, steps);
    }

    /// Drag from the centre of the node named `name` by `by` (columns,
    /// rows) with the left button: a press there, a move a cell at a time,
    /// a release at the end; then [`settle`](Self::settle).
    ///
    /// # Panics
    /// As [`click_on`](Self::click_on).
    #[track_caller]
    pub fn drag_on(&mut self, name: &str, by: (i32, i32)) {
        let (column, row) = self.point_at(name, None);
        let area = self.screen.area();
        let end = (
            (column as i32 + by.0).clamp(0, area.width.saturating_sub(1) as i32),
            (row as i32 + by.1).clamp(0, area.height.saturating_sub(1) as i32),
        );
        let mouse = |kind, x: i32, y: i32| {
            Event::Mouse(rich_interact::Mouse::new(kind, x as u16, y as u16))
        };
        self.event(mouse(
            MouseKind::Down(Button::Left),
            column as i32,
            row as i32,
        ));
        let steps = (end.0 - column as i32)
            .abs()
            .max((end.1 - row as i32).abs());
        for step in 1..=steps {
            if self.done {
                return;
            }
            let x = column as i32 + (end.0 - column as i32) * step / steps;
            let y = row as i32 + (end.1 - row as i32) * step / steps;
            self.event(mouse(MouseKind::Drag(Button::Left), x, y));
            self.settle();
        }
        self.event(mouse(MouseKind::Up(Button::Left), end.0, end.1));
        self.settle();
    }

    /// Advance the app's clock a frame at a time until no
    /// [animation](Ctx::animate) runs and no [effect](crate::fx) waits for
    /// its next frame (at most 30 seconds of the app's time, so an endless
    /// effect does not hang a test).
    pub fn wait_for_animations(&mut self) {
        let end = self.app.now + Duration::from_secs(30);
        self.settle();
        while !self.done && self.app.now < end {
            let now = self.app.now;
            let busy = !self.app.animations.is_empty()
                || self.app.timeouts.iter().any(|timeout| {
                    timeout
                        .timer
                        .left(now)
                        .is_some_and(|left| left <= Duration::from_millis(50))
                });
            if !busy {
                break;
            }
            self.advance(Duration::from_millis(16));
        }
    }

    /// Press keys by name, separated by spaces (`"down down enter"`,
    /// `"ctrl+s"`; the space key is `space`), each followed by
    /// [`settle`](Self::settle). Keys after the app quits are dropped.
    ///
    /// # Panics
    /// On a name that is not a key.
    pub fn press(&mut self, keys: &str) {
        self.settle();
        for key in rich_interact::keymap::keys(keys) {
            if self.done {
                return;
            }
            self.event(Event::Key(key));
            self.settle();
        }
    }

    /// Run the binding called `name` (its description) that the focused
    /// node or one above it has, as the command palette does, a
    /// [unlisted](crate::Node::unlisted) one too, then [`settle`](Self::settle).
    /// Whether there was one.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let n = signal(0);
    ///     text!("{n}").bind_hidden("shift+up", "Add one", move |_| n.update(|n| *n += 1))
    /// });
    /// let mut driver = app.driver(5, 1);
    /// assert!(driver.run_named("Add one"));
    /// assert!(!driver.run_named("Add two"));
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "1");
    /// ```
    pub fn run_named(&mut self, name: &str) -> bool {
        self.settle();
        let found =
            self.app.bindings(true).into_iter().find(|(_, _, binding)| {
                binding.description == name && binding.unavailable.is_none()
            });
        let Some((id, index, binding)) = found else {
            return false;
        };
        if self.app.run_binding(id, index, binding.sequence) {
            self.done = true;
        }
        self.settle();
        true
    }

    /// Type `text`, one key a character, then [`settle`](Self::settle):
    /// what a test does to fill in a text box.
    ///
    /// ```
    /// use rich_interact::Input;
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let name = signal(String::new());
    ///     column([
    ///         component(Input::new("Name"), move |answer, _| name.set(answer)),
    ///         text!("Hello, {name}"),
    ///     ])
    /// });
    /// let mut driver = app.driver(30, 4);
    /// driver.type_text("Ada");
    /// driver.press("enter");
    /// assert!(driver.screen().plain().iter().any(|row| row.contains("Hello, Ada")));
    /// ```
    pub fn type_text(&mut self, text: &str) {
        self.settle();
        for c in text.chars() {
            if self.done {
                return;
            }
            self.event(Event::Key(Key::char(c)));
        }
        self.settle();
    }

    /// The node that has the focus on the top screen, if any.
    pub fn focused(&self) -> Option<NodeId> {
        self.app.focus()
    }

    /// The focused node's [name](crate::Node::name), else the name of the
    /// wrapper that handed it the focus ([`autofocus`](crate::Node::autofocus)
    /// on a `switch` round it), else its accessible name (its
    /// [label](crate::Node::label), the text it shows, a panel's title), if
    /// any.
    pub fn focused_name(&self) -> Option<String> {
        let id = self.focused()?;
        let mut name = None;
        with_node(&self.app.top().root, id, &mut |node| {
            name = node.given_name().map(str::to_string);
        });
        name.or_else(|| self.passed_from(id)).or_else(|| {
            self.accessibility()
                .into_iter()
                .find(|node| node.id == id)
                .map(|node| node.name)
                .filter(|name| !name.is_empty())
        })
    }

    /// The name of the wrapper (innermost first) whose
    /// [`autofocus`](crate::Node::autofocus) handed node `id` the focus.
    fn passed_from(&self, id: NodeId) -> Option<String> {
        let path = self.app.path_to(id);
        let mut name = None;
        for &at in path.iter().rev().skip(1) {
            with_node(&self.app.top().root, at, &mut |node| {
                if name.is_none() && node.focus_passes && node.focus_target() == Some(id) {
                    name = node.given_name().map(str::to_string);
                }
            });
            if name.is_some() {
                break;
            }
        }
        name
    }

    /// Assert that the focus is on the node called `name`: its
    /// [name](crate::Node::name), the name of the wrapper that handed it
    /// the focus, or its accessible name (see
    /// [`focused_name`](Self::focused_name)).
    ///
    /// # Panics
    /// When the focus is elsewhere, or nowhere, saying where it is.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     column([
    ///         label("Save").name("save").focusable(),
    ///         label("Quit").name("quit").focusable(),
    ///     ])
    /// });
    /// let mut driver = app.driver(10, 2);
    /// driver.settle();
    /// driver.assert_focused("save");
    /// driver.press("tab");
    /// driver.assert_focused("quit");
    /// ```
    #[track_caller]
    pub fn assert_focused(&self, name: &str) {
        if let Err(message) = self.check_focused(name) {
            panic!("{message}");
        }
    }

    /// [`assert_focused`](Self::assert_focused) as a result: the message
    /// it would panic with when the focus is not on `name`.
    pub fn check_focused(&self, name: &str) -> Result<(), String> {
        let Some(id) = self.focused() else {
            return Err(format!(
                "expected the focus on `{name}`, but nothing has the focus"
            ));
        };
        let mut given = None;
        with_node(&self.app.top().root, id, &mut |node| {
            given = node.given_name().map(str::to_string);
        });
        let tree = self.accessibility();
        let access = tree.iter().find(|node| node.id == id);
        if given.as_deref() == Some(name)
            || access.is_some_and(|node| node.name == name)
            || self.passed_from(id).as_deref() == Some(name)
        {
            return Ok(());
        }
        let what = match (given, access) {
            (Some(given), Some(node)) => format!("`{given}` ({})", node.describe()),
            (Some(given), None) => format!("`{given}`"),
            (None, Some(node)) if !node.describe().is_empty() => node.describe(),
            _ => format!("node {id}"),
        };
        Err(format!(
            "expected the focus on `{name}`, but it is on {what}"
        ))
    }

    /// The frame as drawn, cell by cell: what the app drew. The colours
    /// its theme paints under every cell are not in it (see
    /// [`ground`](Self::ground)).
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// The colours painted under every cell of the [screen](Self::screen):
    /// the theme's page and text colours, for a full-screen app in a theme
    /// that paints its ground (the design language's), else `None`, the
    /// terminal's own. Something that draws the screen itself (a renderer
    /// for a browser, a picture) puts these under each cell's style, as
    /// the terminal output does.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let driver = App::new(|| label("hi")).theme(Theme::tide_dark()).driver(4, 1);
    /// let ground = driver.ground().unwrap();
    /// assert_eq!(ground.bgcolor().unwrap().name, "#0f131a");
    /// assert!(App::new(|| label("hi")).theme(Theme::dark()).driver(4, 1).ground().is_none());
    /// ```
    pub fn ground(&self) -> Option<Style> {
        self.app.painted_ground()
    }

    /// The screen as an SVG picture titled `title`, on the theme's ground.
    pub fn to_svg(&self, title: &str) -> String {
        svg_of(&self.screen, self.ground().as_ref(), title)
    }

    /// Where the last frame left the terminal's cursor: on the focused text
    /// box's caret (in [accessible](App::accessible) mode, on whatever has
    /// the focus), or `None` while it is hidden. A renderer that draws the
    /// [screen](Self::screen) itself, such as a browser's DOM, draws the
    /// caret here.
    pub fn cursor(&self) -> Option<(u16, u16)> {
        self.app.caret_at
    }

    /// The last frame's numbers.
    pub fn stats(&self) -> FrameStats {
        self.app.stats.get()
    }

    /// The cells the frames after frame `frame` (a
    /// [`stats`](Self::stats)`().frames` read earlier) may have changed,
    /// as rectangles of the [screen](Self::screen); `None` when the driver
    /// no longer remembers back that far (it keeps the last 64 frames),
    /// and a caller compares everything. A renderer that draws the screen
    /// itself, such as a browser's DOM, looks only there.
    ///
    /// ```
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let n = signal(0);
    ///     column([label("still"), text!("{n}").on_key("+", move |_| n.update(|n| *n += 1))])
    /// });
    /// let mut driver = app.driver(10, 2);
    /// driver.settle();
    /// let seen = driver.stats().frames;
    /// driver.press("+");
    /// let damage = driver.damage_since(seen).unwrap();
    /// assert!(damage.iter().all(|rect| rect.y == 1));
    /// ```
    pub fn damage_since(&self, frame: u64) -> Option<Vec<Rect>> {
        // Linear mode writes lines, not cells.
        if self.app.linear {
            return None;
        }
        if frame >= self.app.stats.get().frames {
            return Some(Vec::new());
        }
        let oldest = self.damage_log.front().map_or(u64::MAX, |(n, _)| *n);
        if frame + 1 < oldest {
            return None;
        }
        Some(
            self.damage_log
                .iter()
                .filter(|(n, _)| *n > frame)
                .flat_map(|(_, rects)| rects.iter().copied())
                .collect(),
        )
    }

    /// The node selected in the [inspector](crate::inspect), if any.
    pub fn inspector_selected(&self) -> Option<NodeId> {
        self.app.inspector.as_ref().and_then(|i| i.selected)
    }

    /// The inspector's event trace, oldest first: what happened while it
    /// was open (nothing is traced while it is closed or its trace is
    /// paused), the last [`TRACE_LIMIT`](crate::inspect::TRACE_LIMIT)
    /// events at most. Events since the last frame are in it, numbered for
    /// the next. Empty without an inspector.
    ///
    /// ```
    /// use intuituive::inspect::TraceKind;
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     let count = signal(0);
    ///     text!("{count}").name("count").on_key("+", move |_| count.update(|n| *n += 1))
    /// })
    /// .inspector(true);
    /// let mut driver = app.driver(80, 10);
    /// driver.press("+");
    /// let trace = driver.inspector_trace();
    /// assert!(trace.iter().any(|e| e.kind == TraceKind::Key && e.text == "key + → count on_key"));
    /// assert!(trace.iter().any(|e| e.kind == TraceKind::Signal && e.text.contains("→ count")));
    /// ```
    pub fn inspector_trace(&self) -> Vec<TraceEntry> {
        let Some(inspector) = &self.app.inspector else {
            return Vec::new();
        };
        let tracer = &self.app.runtime.tracer;
        let pending = if tracer.has_pending() {
            tracer.peek(&self.names(), inspector.frames + 1)
        } else {
            Vec::new()
        };
        inspector.trace_entries(pending)
    }

    /// What the inspector measured of each node while it was open, in the
    /// order its timings pane shows them (by default, the most time first).
    /// Empty without an inspector.
    pub fn inspector_timings(&self) -> Vec<NodeTiming> {
        match &self.app.inspector {
            Some(inspector) => inspector.node_timings(&self.names()),
            None => Vec::new(),
        }
    }

    /// The nodes on every screen of the stack, named as the inspector
    /// names them.
    fn names(&self) -> Names {
        Names::of(self.app.layers.iter().map(|layer| &layer.root))
    }

    /// Whether text selected with the mouse can be put on the clipboard
    /// (off by default; [`run_on`](App::run_on) asks the backend). When it
    /// can, a selection shows a toast and waits in
    /// [`take_copies`](Self::take_copies).
    pub fn set_clipboard(&mut self, on: bool) {
        self.app.clipboard = on;
    }

    /// Text selected with the mouse, or [copied](Ctx::copy) by a handler,
    /// since the last call, for the loop to put on the clipboard (with OSC
    /// 52, or the system's); tell
    /// [`copied`](Self::copied) when it is there.
    pub fn take_copies(&mut self) -> Vec<String> {
        std::mem::take(&mut self.app.copies)
    }

    /// How many times the bell was rung ([`Ctx::bell`], the palette's
    /// *Bell*) since the last call, for the loop to write a BEL each.
    pub fn take_bells(&mut self) -> u32 {
        std::mem::take(&mut self.app.bells)
    }

    /// What the app shows, for assistive technology: the nodes on the top
    /// screen with a role other than layout (or a
    /// [label](crate::Node::label)), outermost first, each with its depth,
    /// its name, what is selected in it and its states; nodes
    /// [hidden](crate::Node::access_hidden) from assistive technology, and
    /// what is inside them, are left out. A screen reader bridge or a
    /// browser's DOM renders this.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use intuituive::a11y::Role;
    /// use intuituive::prelude::*;
    ///
    /// let app = App::new(|| {
    ///     column([
    ///         label("Files").label("Heading"),
    ///         list(|| vec!["a.txt".into(), "b.txt".into()], signal(1)),
    ///     ])
    /// });
    /// let mut driver = app.driver(20, 3);
    /// driver.update(Duration::ZERO);
    /// let _ = driver.render();
    /// let tree = driver.accessibility();
    /// assert_eq!((tree[0].role, tree[0].name.as_str()), (Role::Text, "Heading"));
    /// assert_eq!((tree[1].role, tree[1].value.as_deref()), (Role::List, Some("b.txt")));
    /// assert!(tree[1].focused);
    /// ```
    pub fn accessibility(&self) -> Vec<crate::a11y::AccessNode> {
        self.app.accessibility(&self.screen)
    }

    /// The announcements since the last call (the last 64): toasts, a
    /// screen or dialog opening, [live](crate::Node::live) nodes changing,
    /// [`Ctx::announce`]. A browser puts them in an ARIA live region.
    pub fn take_announcements(&mut self) -> Vec<crate::a11y::Announcement> {
        std::mem::take(&mut self.app.announcements)
    }

    /// Whether the app draws for assistive technology
    /// ([`App::accessible`]).
    pub fn is_accessible(&self) -> bool {
        self.app.accessible
    }

    /// Whether the app writes lines of text instead of drawing
    /// ([`App::linear`]): [`render`](Self::render) then returns them.
    pub fn is_linear(&self) -> bool {
        self.app.linear
    }

    /// `text` is on the clipboard: a toast says so.
    pub fn copied(&mut self, text: &str) {
        let n = text.chars().count();
        let until = self.app.now + Duration::from_secs(2);
        self.app.push_toast(
            Note::plain(format!(
                "Copied {n} character{}",
                if n == 1 { "" } else { "s" }
            )),
            until,
        );
        self.app.restack = true;
    }

    /// The terminal is about to be given back for a while (Ctrl+Z, a
    /// command run in it): the bytes that end the frame (inline, the cursor
    /// goes below the region). Once the terminal is back, call
    /// [`resize`](Self::resize) with its size, and the next
    /// [`render`](Self::render) draws everything again (inline, in a new
    /// region where the cursor is then).
    pub fn suspend(&mut self) -> String {
        let mut out = self.painter.finish();
        out.push_str("\x1b[0m\x1b[?25h");
        if self.app.caret_shape.take().is_some() {
            out.push_str(rich_interact::caret::RESET);
        }
        // The session deletes Kitty images on its way out (the restore
        // sequence `run` registers): released here too, so the source and
        // the last frame's placements forget them, and the first frame
        // back uploads and places them again.
        if let Some(source) = &self.app.graphics {
            out.push_str(&source.release(&[]));
            self.app.placements.clear();
        }
        self.painter.invalidate();
        self.first = true;
        self.started = false;
        // Back, an inline region starts where the cursor is then.
        self.shifted = 0;
        // The terminal's modes come back without pointer movement reports:
        // asked for again once drawn.
        self.app.motion.1 = false;
        self.app.caret_shown = false;
        out
    }

    /// The next program a handler asked to give the terminal to
    /// ([`Ctx::handoff`]), taken. A loop of your own writes
    /// [`suspend`](Self::suspend)'s bytes, runs the command with the
    /// terminal as it was before the app (out of raw mode, off the
    /// alternate screen: rs-rich-interact's [`Backend::handoff`]), takes the
    /// terminal back, calls [`resize`](Self::resize) with its size, then
    /// [`handed_back`](Self::handed_back). [`App::run`] does all this.
    pub fn take_handoff(&mut self) -> Option<Handoff> {
        (!self.app.handoffs.is_empty()).then(|| self.app.handoffs.remove(0))
    }

    /// `handoff`'s program ended with `result`: its
    /// [`handoff_then`](Ctx::handoff_then) runs, and everything draws
    /// again.
    pub fn handed_back(&mut self, handoff: Handoff, result: io::Result<Option<i32>>) {
        self.first = true;
        self.painter.invalidate();
        let Some(then) = handoff.then else {
            return;
        };
        let app = &mut self.app;
        let mut cx = app.ctx();
        let runtime = app.runtime.clone();
        runtime.enter(|| then(result, &mut cx));
        if app.apply(cx) {
            self.done = true;
        }
    }

    /// Inline: the terminal row the app's region starts on, for placing
    /// mouse events.
    pub fn set_origin(&mut self, row: u16) {
        self.origin = row;
    }

    /// The value a handler ended the app with ([`Ctx::quit_with`]), if it
    /// is a `T`; taken, so a second call returns `None`.
    pub fn take_exit<T: 'static>(&mut self) -> Option<T> {
        let value = self.app.exit.take()?;
        match value.downcast::<T>() {
            Ok(value) => Some(*value),
            Err(value) => {
                self.app.exit = Some(value);
                None
            }
        }
    }

    /// The error a handler ended the app with ([`Ctx::fail`]), taken.
    pub fn take_error(&mut self) -> Option<io::Error> {
        self.app.error.take()
    }

    /// The console markup handlers printed above the app
    /// ([`Ctx::print_above`]) that is waiting to be printed, taken: in a
    /// full-screen app, to print once the terminal is given back. Inline,
    /// [`render`](Self::render) writes them above the region itself, so
    /// none wait.
    pub fn take_printed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.app.printed)
    }

    /// `markup` lines as the terminal shows them: rendered at the app's
    /// width, wrapped, one string of text and escape sequences a row.
    fn printed_rows(&self, markup: &[String]) -> Vec<String> {
        let system = self.console.color_system();
        let width = self.screen.area().width.max(1) as usize;
        let options = self.console.options().update_width(width);
        let mut rows = Vec::new();
        for markup in markup {
            let text =
                rich::Text::from_markup(markup).unwrap_or_else(|_| rich::Text::new(markup.clone()));
            for line in self.console.render_lines(&text, &options, false) {
                let mut row = String::new();
                for segment in line {
                    let mut text = [segment];
                    rich_interact::paint::sanitize_line(&mut text);
                    let [segment] = text;
                    match &segment.style {
                        Some(style) => row.push_str(&style.render(&segment.text, system)),
                        None => row.push_str(&segment.text),
                    }
                }
                rows.push(row);
            }
        }
        rows
    }

    /// Inline: write the printed lines into the scrollback above the
    /// region, which then starts below them; the next paint draws it all.
    fn print_inline(&mut self) -> String {
        let markup = std::mem::take(&mut self.app.printed);
        let rows = self.printed_rows(&markup);
        // From the region's first row, cleared to the end of the screen,
        // the lines push the region down (scrolling the terminal when it
        // is at the bottom).
        let mut out = String::from("\x1b[?25l");
        out.push_str(&self.painter.move_to(0, 0));
        out.push_str("\x1b[0m\r\x1b[J");
        for row in &rows {
            out.push_str(row);
            out.push_str("\x1b[0m\r\n");
        }
        self.app.caret_shown = false;
        self.painter.invalidate();
        self.first = true;
        self.shifted = self
            .shifted
            .saturating_add(rows.len().min(u16::MAX as usize) as u16);
        out
    }

    /// Confirm that all previously returned frame output was written successfully
    /// in order. Manual drivers using bound image resources must call this after
    /// each successful write, never when bytes are queued or a write fails.
    pub fn output_written(&self) {
        if let Some(source) = &self.app.graphics {
            source.output_written();
        }
    }

    /// Finish while retaining graphics reservations until the final output is
    /// successfully written. Prefer this for manual loops using bound pictures.
    pub fn finish_output(self) -> FinishOutput {
        self.try_finish_output()
            .expect("premeasured painting requires fullscreen mode")
    }

    /// Fallible [`finish_output`](Self::finish_output), retaining graphics
    /// reservations until the returned output is confirmed written.
    pub fn try_finish_output(self) -> io::Result<FinishOutput> {
        let (output, repaint) = self.finish_output_parts();
        repaint.map(|()| output)
    }

    /// [`try_finish_output`](Self::try_finish_output) in its two parts: the
    /// output, which always leaves the terminal as it was, and whether the
    /// last repaint in it was made. On a failed repaint the output holds
    /// only the restoration, so it can still be written.
    fn finish_output_parts(self) -> (FinishOutput, io::Result<()>) {
        let graphics = self.app.graphics.clone();
        let (output, repaint) = self.finish_parts();
        let output = FinishOutput {
            output,
            written: 0,
            graphics,
        };
        (output, repaint)
    }

    /// Stop: the bytes that show the last change and leave the terminal
    /// as it was (styles reset, the cursor shown; inline, below the
    /// region, where the shell's prompt follows the app's last frame).
    ///
    /// # Panics
    /// Panics for unsupported premeasured inline input; use [`try_finish`](Self::try_finish).
    pub fn finish(self) -> String {
        self.try_finish()
            .expect("premeasured painting requires fullscreen mode")
    }

    /// Fallible [`finish`](Self::finish). Fullscreen cleanup includes
    /// enabled autowrap; custom loops must actually write and flush it.
    /// An error (the last inline frame holds premeasured cells) returns no
    /// bytes: a loop of yours then resets styles and shows the cursor
    /// itself, as [`App::run_on`] does before it returns the error.
    pub fn try_finish(self) -> io::Result<String> {
        let (out, repaint) = self.finish_parts();
        repaint.map(|()| out)
    }

    /// [`try_finish`](Self::try_finish) in its two parts: the bytes, and
    /// whether the last repaint in them was made. The repaint can fail
    /// (premeasured cells inline); the restoration after it cannot, so it
    /// is always there: on a failed repaint the bytes are the restoration
    /// alone, and the region keeps the last frame that was sent.
    fn finish_parts(mut self) -> (String, io::Result<()>) {
        if self.app.linear {
            // Nothing was drawn, so there is nothing to put back.
            self.app.runtime.close();
            return (String::new(), Ok(()));
        }
        // Inline, the last frame stays in the scrollback: show what the
        // last handler changed (and printed) before leaving.
        let repaint = self.finish_repaint();
        let restoration = self.restoration();
        match repaint {
            Ok(mut out) => {
                out.push_str(&restoration);
                (out, Ok(()))
            }
            Err(error) => (restoration, Err(error)),
        }
    }

    /// Inline, the last frame with what the last handler changed and
    /// printed; nothing fullscreen. On an error nothing it built was
    /// sent, so the painter's idea of the terminal still holds.
    fn finish_repaint(&mut self) -> io::Result<String> {
        if self.app.inline.is_some() && !self.app.printed.is_empty() {
            let damage = self.prepare_paint(true);
            self.painter.check_screen(&self.screen)?;
            // The lines and the frame go together or not at all: a frame
            // that fails after them leaves the painter where it was.
            let painter = self.painter.clone();
            let mut out = self.print_inline();
            match self.paint_prepared(damage) {
                Ok(frame) => out.push_str(&frame),
                Err(error) => {
                    self.painter = painter;
                    return Err(error);
                }
            }
            Ok(out)
        } else if self.app.inline.is_some() && (self.app.restack || self.app.runtime.has_dirty()) {
            self.paint(false)
        } else {
            Ok(String::new())
        }
    }

    /// The bytes that leave the terminal as it was, whatever the last
    /// repaint did: graphics released, the cursor below an inline region,
    /// styles reset, the cursor shown, the caret's shape and autowrap
    /// back. The runtime closes.
    fn restoration(&mut self) -> String {
        let mut out = String::new();
        if let Some(source) = &self.app.graphics {
            // Inline, the last frame stays, with its graphics.
            let retained = match self.app.inline {
                Some(_) => self.app.placements.clone(),
                None => Vec::new(),
            };
            out.push_str(&source.release(&retained));
        }
        out.push_str(&self.painter.finish());
        out.push_str("\x1b[0m\x1b[?25h");
        if self.app.caret_shape.take().is_some() {
            out.push_str(rich_interact::caret::RESET);
        }
        if self.app.inline.is_none() {
            out.push_str("\x1b[?7h");
        }
        self.app.runtime.close();
        out
    }

    /// Draw what changed: the bytes to send.
    fn prepare_paint(&mut self, mut full: bool) -> Vec<Rect> {
        let app = &mut self.app;
        app.poke = false;
        let screen = &mut self.screen;
        // The inspector may have opened or closed since the last frame.
        app.set_viewport(screen.area(), self.rows);
        if app.linear {
            let columns = screen.area().width;
            let rows = app.linear_rows(&self.console, columns, self.rows);
            if rows != screen.area().height {
                *screen = Screen::new(columns, rows);
                full = true;
            }
        }
        let started = crate::clock::Instant::now();
        let damage = app.frame(&self.console, screen, full);
        let drew = started.elapsed();
        app.stats.update(|stats| {
            stats.draw += drew;
            stats.total_draw += drew;
        });
        damage
    }

    fn paint(&mut self, full: bool) -> io::Result<String> {
        let damage = self.prepare_paint(full);
        self.paint_prepared(damage)
    }

    fn paint_prepared(&mut self, mut damage: Vec<Rect>) -> io::Result<String> {
        self.painter.check_screen(&self.screen)?;
        let app = &mut self.app;
        let screen = &mut self.screen;
        if app.linear {
            let out = self.lines();
            return Ok(out);
        }
        let started = crate::clock::Instant::now();
        if let Some((start, end)) = app.selection {
            let style = Style::parse("reverse").expect("a built-in style parses");
            for (x, y) in selected_cells(screen.area(), start, end) {
                screen.restyle(x, y, &style);
            }
            damage.push(screen.area());
        }
        // No scroll may move a picture: the terminal would move it, and the
        // pictures' plan would not know.
        let fixed: Vec<Rect> = app
            .placements
            .iter()
            .map(|p| Rect::new(p.column as u16, p.row as u16, p.cols as u16, p.rows as u16))
            .collect();
        self.painter.set_fixed(&fixed);
        // Kept for a renderer that draws the screen itself.
        let frame = app.stats.get().frames;
        if self.damage_log.len() == DAMAGE_FRAMES {
            self.damage_log.pop_front();
        }
        self.damage_log.push_back((frame, damage.clone()));
        let mut out = String::new();
        let mut ahead = String::new();
        let graphics = app.graphics.clone().map(|source| {
            let next;
            (next, ahead) = graphics_ahead(&*source, self.cell_pixels, &app.placements, screen);
            (source, next)
        });
        // The cells an opaque overlay (a video's frame) is drawn over again,
        // where one was drawn last time too: the terminal shows the picture,
        // so they are not written under it.
        let covered: Vec<Rect> = graphics.as_ref().map_or_else(Vec::new, |(_, next)| {
            let rect = |p: &rich_ext::frame::Placement| {
                Rect::new(p.column as u16, p.row as u16, p.cols as u16, p.rows as u16)
            };
            let before: Vec<Rect> = app
                .placements
                .iter()
                .filter(|p| !p.graphic.in_cells())
                .map(rect)
                .collect();
            next.iter()
                .filter(|p| !p.graphic.in_cells() && p.graphic.opaque())
                .flat_map(|p| before.iter().map(move |old| old.intersection(rect(p))))
                .filter(|r| !r.is_empty())
                .collect()
        });
        self.painter.set_covered(&covered);
        // Not ahead of a paint that starts by clearing the screen.
        if self.painter.starts_over(screen) {
            self.painter.try_paint_into(screen, &damage, &mut out)?;
            out.push_str(&ahead);
        } else {
            out.push_str(&ahead);
            self.painter.try_paint_into(screen, &damage, &mut out)?;
        }
        self.painter.set_covered(&[]);
        screen.forget_scrolls();
        let counts = self.painter.stats();
        // Accessible: the cursor is hidden while the frame is written, so a
        // screen reader following it reads none of the cells it passes, and
        // shown again once parked on the focus.
        if app.accessible && app.caret_shown && !out.is_empty() {
            out.insert_str(0, "\x1b[?25l");
            app.caret_shown = false;
        }
        if let Some((source, next)) = graphics {
            out.push_str(&draw_graphics(
                &*source,
                next,
                &mut app.placements,
                screen,
                &mut self.painter,
            ));
        }
        if app.motion.0 && !app.motion.1 && app.captures_mouse() {
            // A widget reads hover: report the pointer's movement too. The
            // session turns it off with the rest of the mouse on the way out.
            out.push_str("\x1b[?1003h");
            app.motion.1 = true;
        }
        out.push_str(&app.caret(&mut self.painter));
        // Styles no cell uses any more go, once they pile up: a picture
        // whose colours change every frame keeps a frame's worth.
        if self.app.inline.is_none() {
            self.painter.compact(&mut self.screen);
        }
        let took = started.elapsed();
        let app = &mut self.app;
        app.stats.update(|stats| {
            stats.paint += took;
            stats.total_paint += took;
            stats.painted.add(&counts);
        });
        Ok(out)
    }

    /// Linear mode: the lines of the nodes whose line changed since they
    /// were last written (all of them the first time), in reading order,
    /// the focus with `→ ` when it moved, then what was announced. Each
    /// ends with `\r\n`: the terminal is in raw mode. A screen that
    /// closes leaves the one below as it was last written, so going back
    /// says only what changed there, and where the focus is.
    fn lines(&mut self) -> String {
        let tree = self.app.accessibility(&self.screen);
        let screens = self.app.layers.len();
        self.written.resize_with(screens, HashMap::new);
        let before = &self.written[screens - 1];
        let focus = tree.iter().find(|node| node.focused).map(|node| node.id);
        let moved = focus != self.written_focus;
        let mut lines = Vec::new();
        let mut written = HashMap::new();
        for node in &tree {
            let line = node.describe();
            if !line.is_empty() {
                if node.focused && moved {
                    lines.push(format!("→ {line}"));
                } else if before.get(&node.id) != Some(&line) {
                    lines.push(line.clone());
                }
            }
            written.insert(node.id, line);
        }
        self.written[screens - 1] = written;
        self.written_focus = focus;
        lines.append(&mut self.app.unwritten);
        // Names, values and announcements are the app's text, so terminal
        // controls in them become visible symbols, as on the cell screen.
        lines
            .into_iter()
            .map(|line| {
                let mut line = [rich::Segment::new(line, None)];
                rich_interact::paint::sanitize_line(&mut line);
                format!("{}\r\n", line[0].text)
            })
            .collect()
    }
}

/// The cells between `start` and `end` in reading order: the rest of the
/// first row, the rows between, and the last row up to the end.
fn selected_cells(area: Rect, start: (u16, u16), end: (u16, u16)) -> Vec<(u16, u16)> {
    let (a, b) = if (start.1, start.0) <= (end.1, end.0) {
        (start, end)
    } else {
        (end, start)
    };
    let mut cells = Vec::new();
    for y in a.1..=b.1.min(area.bottom().saturating_sub(1)) {
        let from = if y == a.1 { a.0 } else { 0 };
        let to = if y == b.1 {
            b.0
        } else {
            area.right().saturating_sub(1)
        };
        for x in from..=to.min(area.right().saturating_sub(1)) {
            cells.push((x, y));
        }
    }
    cells
}

/// The text of the cells between `start` and `end`, rows joined by
/// newlines and each row's trailing spaces dropped.
fn selected_text(screen: &Screen, start: (u16, u16), end: (u16, u16)) -> String {
    let mut rows: Vec<String> = Vec::new();
    let mut row = None;
    for (x, y) in selected_cells(screen.area(), start, end) {
        if row != Some(y) {
            rows.push(String::new());
            row = Some(y);
        }
        let cell = screen.cell(x, y);
        if !cell.is_continuation() {
            rows.last_mut().expect("a row").push_str(cell.text());
        }
    }
    rows.iter()
        .map(|r| r.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

/// How long the pointer rests on a node before its tooltip shows.
const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

/// A node's tooltip, waiting or showing.
struct Tip {
    node: NodeId,
    markup: String,
    /// The box's top left, and the row its bottom goes above when there is
    /// no room below.
    at: (u16, u16),
    above: u16,
    /// When the pointer came to rest.
    since: Duration,
    shown: bool,
}

/// A drag from a [`draggable`](crate::Node::draggable) node.
struct Drag {
    source: NodeId,
    value: std::rc::Rc<dyn std::any::Any>,
    /// Where the press was: the drag starts once the pointer leaves it.
    from: (u16, u16),
    active: bool,
    /// The drop target under the pointer that takes the value.
    target: Option<NodeId>,
}

/// Lay `style` over every cell of `rect`.
/// Cast a shadow on the cells of `rect`: each a step darker than it
/// was, its own ground (else `page`, the theme's) mixed towards black,
/// so a shadow reads the same on the page, on a selected row and on a
/// backdrop. Where the theme's `shadow` is not a true colour (256 and
/// 16 colours) or the page's is not known, the cells are restyled in
/// it instead. Cast once on a cell: again, it would darken further.
pub(crate) fn cast_shadow(
    screen: &mut Screen,
    rect: Rect,
    parts: Option<&[Rect]>,
    shadow: &Style,
    page: Option<rich::ColorTriplet>,
) {
    // Only the cells of `rect` inside `parts` (all of it without), each
    // once however many parts hold it.
    let inside = |x: u16, y: u16| parts.is_none_or(|parts| parts.iter().any(|p| p.contains(x, y)));
    use rich::color::ColorType;
    let blends = shadow
        .bgcolor()
        .is_some_and(|c| c.kind == ColorType::Truecolor);
    let (true, Some(page)) = (blends, page) else {
        for row in rect.y..rect.bottom() {
            for column in (rect.x..rect.right()).filter(|x| inside(*x, row)) {
                screen.restyle(column, row, shadow);
            }
        }
        return;
    };
    let black = rich::ColorTriplet::new(0, 0, 0);
    for row in rect.y..rect.bottom() {
        for column in (rect.x..rect.right()).filter(|x| inside(*x, row)) {
            let Some(cell) = screen.get(column, row) else {
                continue;
            };
            let own = screen.style(cell.style).cloned();
            let pick = |get: fn(&Style) -> Option<&rich::Color>| {
                own.as_ref()
                    .and_then(get)
                    .and_then(rich::Color::get_truecolor)
            };
            let ground = crate::fx::mix(pick(Style::bgcolor).unwrap_or(page), black, 0.45);
            let ink = pick(Style::color).map(|ink| crate::fx::mix(ink, black, 0.3));
            let color = |c: rich::ColorTriplet| rich::Color::from_rgb(c.red, c.green, c.blue);
            let over = Style::from_color(ink.map(color), Some(color(ground)));
            screen.restyle(column, row, &over);
        }
    }
}

fn restyle_rect(screen: &mut Screen, rect: Rect, style: &Style) {
    for row in rect.y..rect.bottom() {
        for column in rect.x..rect.right() {
            screen.restyle(column, row, style);
        }
    }
}

/// Draw `tip` in `area`, by where it asked to be; where it went.
fn draw_tip(console: &Console, screen: &mut Screen, area: Rect, tip: &Tip, style: &Style) -> Rect {
    if area.width < 3 || area.height == 0 {
        return Rect::default();
    }
    let text = rich::Text::from_markup(&tip.markup)
        .unwrap_or_else(|_| rich::Text::new(tip.markup.clone()));
    let widest = text
        .split("\n", false, true)
        .iter()
        .map(|line| line.cell_len())
        .max()
        .unwrap_or(0) as u16;
    let inner = widest.clamp(1, area.width.saturating_sub(2).min(48));
    let options = console.options().update_width(inner as usize);
    let lines = console.render_lines(&text, &options, false);
    let height = (lines.len() as u16).clamp(1, area.height);
    let width = inner + 2;
    let y = if tip.at.1.saturating_add(height) <= area.bottom() {
        tip.at.1
    } else {
        tip.above.saturating_sub(height).max(area.y)
    };
    let x = tip.at.0.min(area.right().saturating_sub(width)).max(area.x);
    let rect = Rect::new(x, y, width, height);
    screen.clear(rect);
    screen.write_lines(
        Rect::new(x + 1, y, inner, height),
        &lines[..height as usize],
    );
    restyle_rect(screen, rect, style);
    rect
}

/// The screens drawn: the topmost full screen and the modals over it.
fn shown_layers(layers: &[Layer]) -> &[Layer] {
    let base = layers
        .iter()
        .rposition(|layer| layer.modal.is_none())
        .unwrap_or(0);
    &layers[base..]
}

/// The deepest node shown at `x`, `y`, on the topmost screen there (a
/// point outside a modal is on the screen below it).
fn node_at(layers: &[Layer], x: u16, y: u16) -> Option<NodeId> {
    shown_layers(layers).iter().rev().find_map(|layer| {
        crate::node::hit_path(&layer.root, x, y)
            .last()
            .map(|(id, _)| *id)
    })
}

/// Where node `id` is on the screen, on whichever screen drawn holds it.
fn node_rect(layers: &[Layer], id: NodeId) -> Option<Rect> {
    shown_layers(layers)
        .iter()
        .rev()
        .find_map(|layer| anchor_rect(&layer.root, id))
}

/// Where node `id` is on the screen, if it is in `root`'s tree and shown.
fn anchor_rect(root: &Node, id: NodeId) -> Option<Rect> {
    let mut found = None;
    crate::node::walk_screen(root, &mut |node, _, shift, clip| {
        if node.id() == id {
            found = Some(crate::node::translate(node.rect(), shift).intersection(clip));
        }
    });
    found.filter(|r| !r.is_empty())
}

/// Where a pop-up `width` x `height` goes: on the `placement` side of
/// `anchor`, or the other side when that has more room, kept inside
/// `area`.
fn popup_rect(
    console: &Console,
    root: &Node,
    area: Rect,
    anchor: Rect,
    placement: Placement,
    width: Size,
    height: Size,
) -> Rect {
    let resolve = |size: Size, total: u16, measure: &dyn Fn() -> u16| -> u16 {
        match size {
            Size::Fixed(n) => n,
            Size::Percent(p) => (total as u32 * p.min(100) as u32 / 100) as u16,
            Size::Ratio(a, b) => crate::sizing::ratio_of(total as u32, a, b) as u16,
            Size::Auto => measure(),
            Size::Flex(_) => total,
        }
        .min(total)
    };
    let w = resolve(width, area.width, &|| {
        root.measure(console, Axis::Horizontal, area.width, area.height)
    });
    let h = resolve(height, area.height, &|| {
        root.measure(console, Axis::Vertical, w, 0)
    });
    let (above, below) = (
        anchor.y.saturating_sub(area.y),
        area.bottom().saturating_sub(anchor.bottom()),
    );
    let (left, right) = (
        anchor.x.saturating_sub(area.x),
        area.right().saturating_sub(anchor.right()),
    );
    let (x, y) = match placement {
        Placement::Below | Placement::Above => {
            let down = match placement {
                Placement::Below => below >= h || below >= above,
                _ => !(above >= h || above >= below),
            };
            let y = if down {
                anchor.bottom()
            } else {
                anchor.y.saturating_sub(h)
            };
            (anchor.x, y)
        }
        Placement::Right | Placement::Left => {
            let to_right = match placement {
                Placement::Right => right >= w || right >= left,
                _ => !(left >= w || left >= right),
            };
            let x = if to_right {
                anchor.right()
            } else {
                anchor.x.saturating_sub(w)
            };
            (x, anchor.y)
        }
    };
    // Inside the area, sliding back from its right and bottom edges.
    let x = x.min(area.right().saturating_sub(w)).max(area.x);
    let y = y.min(area.bottom().saturating_sub(h)).max(area.y);
    Rect::new(x, y, w, h)
}

/// Where a modal `width` x `height` goes: centred in `area`.
fn modal_rect(console: &Console, root: &Node, area: Rect, width: Size, height: Size) -> Rect {
    let resolve = |size: Size, total: u16, measure: &dyn Fn() -> u16| -> u16 {
        match size {
            Size::Fixed(n) => n,
            Size::Percent(p) => (total as u32 * p.min(100) as u32 / 100) as u16,
            Size::Ratio(a, b) => crate::sizing::ratio_of(total as u32, a, b) as u16,
            Size::Auto => measure(),
            Size::Flex(_) => total,
        }
        .min(total)
    };
    let w = resolve(width, area.width, &|| {
        root.measure(console, Axis::Horizontal, area.width, area.height)
    });
    let h = resolve(height, area.height, &|| {
        root.measure(console, Axis::Vertical, w, 0)
    });
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

/// Set every rect handle in `node`, and in everything inside it, to `None`.
fn clear_rect_handles(node: &crate::node::Node) {
    if let Some(handle) = *node.rect_slot.borrow()
        && handle.get_untracked().is_some()
    {
        handle.set(None);
    }
    node.each_child(&mut |child| clear_rect_handles(child));
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rich_interact::{Event, Key, Mouse, MouseKind};

    use crate::prelude::*;
    use crate::widget::{Canvas, DrawCx, Widget, widget};

    #[test]
    fn colorfgbg_says_whether_the_background_is_dark() {
        use super::dark_of_colorfgbg as dark;
        assert_eq!(dark("15;0"), Some(true));
        assert_eq!(dark("0;15"), Some(false));
        assert_eq!(dark("0;default;7"), Some(false));
        assert_eq!(dark("7;default;8"), Some(true));
        assert_eq!(dark("15;default"), None);
        assert_eq!(dark(""), None);
        assert_eq!(dark("0;99"), None);
    }

    #[test]
    fn the_background_is_the_terminals_answer_then_colorfgbg_then_unknown() {
        use super::{Theme, dark_colour, dark_from};
        // The terminal's own answer wins over the variable.
        assert_eq!(dark_from(Some((246, 247, 249)), Some("15;0")), Some(false));
        assert_eq!(dark_from(Some((15, 19, 26)), Some("0;15")), Some(true));
        // No answer: the variable.
        assert_eq!(dark_from(None, Some("0;15")), Some(false));
        assert_eq!(dark_from(None, Some("15;0")), Some(true));
        // Neither, or a variable that does not read: unknown, which
        // `auto` takes as dark.
        assert_eq!(dark_from(None, None), None);
        assert_eq!(dark_from(None, Some("nonsense")), None);
        let ground = |theme: Theme| theme.role(crate::design::Role::Background);
        let dark = ground(Theme::tide_dark());
        assert_eq!(ground(Theme::auto_for(None)), dark);
        assert_eq!(ground(Theme::auto_for(Some(true))), dark);
        assert_eq!(
            ground(Theme::auto_for(Some(false))),
            ground(Theme::tide_light())
        );
        assert_ne!(ground(Theme::tide_light()), dark);
        assert!(Theme::is_choice("auto") && Theme::is_choice("nord"));
        assert!(!Theme::is_choice("no-such-theme"));
        // Mid grey is the line; a saturated blue is dark, yellow light.
        assert!(dark_colour((127, 127, 127)) && !dark_colour((128, 128, 128)));
        assert!(dark_colour((0, 0, 255)) && !dark_colour((255, 255, 0)));
    }

    #[cfg(feature = "art")]
    struct TransitionBackend {
        inner: rich_interact::headless::Headless,
        /// The cell size once the terminal is back.
        after: (u16, u16),
    }
    #[cfg_attr(docsrs, doc(cfg(feature = "art")))]
    #[cfg(feature = "art")]
    impl rich_interact::Backend for TransitionBackend {
        fn size(&self) -> (u16, u16) {
            self.inner.size()
        }
        fn cell_pixels(&self) -> Option<(u16, u16)> {
            self.inner.cell_pixels()
        }
        fn read(&mut self, timeout: Option<Duration>) -> std::io::Result<Option<Event>> {
            self.inner.read(timeout)
        }
        fn write(&mut self, text: &str) -> std::io::Result<()> {
            self.inner.write(text)
        }
        fn elapsed(&self) -> Duration {
            self.inner.elapsed()
        }
        fn handoff(&mut self, _: &mut std::process::Command) -> std::io::Result<Option<i32>> {
            self.inner.set_cell_pixels(Some(self.after));
            Ok(Some(0))
        }
        fn alternate_screen(&self) -> bool {
            self.inner.alternate_screen()
        }
        fn can_suspend(&self) -> bool {
            true
        }
        fn suspend(&mut self) -> std::io::Result<()> {
            self.inner.set_cell_pixels(Some(self.after));
            Ok(())
        }
    }

    #[cfg(feature = "art")]
    fn transition_run(handoff: bool) -> (String, Option<(u16, u16)>) {
        use rich_interact::headless::{Headless, Script};
        let callback = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = callback.clone();
        let picture = crate::Picture::from_rgba(4, 4, vec![255; 64]).unwrap();
        let app = App::new(move || {
            let shown = picture.clone();
            let seen = seen.clone();
            crate::picture_of(
                move || Some(shown.clone()),
                crate::ImageView::new()
                    .fit(crate::ImageFit::Stretch)
                    .pixels(crate::Pixels::Kitty),
            )
            .fixed(2)
            .on_key("h", move |cx| {
                let seen = seen.clone();
                cx.handoff_then(std::process::Command::new("test"), move |_, _| {
                    seen.set(crate::cell_pixels().get_untracked())
                });
            })
            .on_key("q", |cx| cx.quit())
        })
        .graphics(crate::image_graphics());
        let key = if handoff { "h" } else { "ctrl+z" };
        let script = Script::new()
            .keys(key)
            .wait(Duration::from_millis(100))
            .keys("q");
        let mut inner = Headless::new(script, 4, 2);
        inner.set_cell_pixels(Some((8, 16)));
        let record = inner.record();
        app.run_on(&mut TransitionBackend {
            inner,
            after: (12, 24),
        })
        .unwrap();
        let out = record.borrow().output();
        (out, callback.get())
    }

    #[cfg(feature = "art")]
    #[test]
    fn resumed_backend_refreshes_metrics_before_the_next_event() {
        let (out, _) = transition_run(false);
        assert!(out.contains("s=32,v=32"));
        assert!(
            out.contains("s=48,v=48"),
            "missing resized upload during wait"
        );
    }

    /// The session deletes Kitty images on a suspend, so the picture is
    /// uploaded again on return even when the cell size is unchanged.
    #[cfg(feature = "art")]
    #[test]
    fn a_suspend_uploads_the_pictures_again_on_return() {
        use rich_interact::headless::{Headless, Script};
        let picture = crate::Picture::from_rgba(4, 4, vec![255; 64]).unwrap();
        let app = App::new(move || {
            let shown = picture.clone();
            crate::picture_of(
                move || Some(shown.clone()),
                crate::ImageView::new()
                    .fit(crate::ImageFit::Stretch)
                    .pixels(crate::Pixels::Kitty),
            )
            .fixed(2)
            .on_key("q", |cx| cx.quit())
        })
        .graphics(crate::image_graphics());
        let script = Script::new()
            .keys("ctrl+z")
            .wait(Duration::from_millis(100))
            .keys("q");
        let mut inner = Headless::new(script, 4, 2);
        inner.set_cell_pixels(Some((8, 16)));
        let record = inner.record();
        // The same cell size after the suspend as before it.
        app.run_on(&mut TransitionBackend {
            inner,
            after: (8, 16),
        })
        .unwrap();
        let out = record.borrow().output();
        assert_eq!(out.matches("s=32,v=32").count(), 2, "{out:?}");
    }

    #[cfg(feature = "art")]
    #[test]
    fn handoff_refreshes_metrics_before_callback_and_redraw() {
        let (out, callback) = transition_run(true);
        assert_eq!(callback, Some((12, 24)));
        assert!(
            out.contains("s=48,v=48"),
            "missing resized upload during wait"
        );
    }

    struct Hoverable;

    impl Widget for Hoverable {
        fn draw(&mut self, cx: &mut DrawCx, _canvas: &mut Canvas) {
            cx.hovered();
            cx.pointer();
        }
    }

    /// The palette runs a binding by its node and place (`Nav::Run`), not
    /// by its key: before 0.0.22 that skipped the binding's condition, so
    /// a command that stopped applying after the palette listed it still
    /// ran. Now it is checked again.
    #[test]
    fn running_a_binding_checks_its_condition_again() {
        let flags = std::rc::Rc::new(std::cell::Cell::new(None));
        let set = flags.clone();
        let app = App::new(move || {
            let (on, ready, ran) = (signal(true), signal(true), signal(0));
            set.set(Some((on, ready, ran)));
            label("x")
                .bind_when(
                    move || on.get(),
                    "x",
                    "Delete",
                    move |_| ran.update(|n| *n += 1),
                )
                .bind_unless(
                    move || (!ready.get()).then(|| "busy".to_string()),
                    "y",
                    "Yank",
                    move |_| ran.update(|n| *n += 10),
                )
        });
        let mut driver = app.driver(10, 1);
        driver.settle();
        let (on, ready, ran) = flags.get().expect("the app was built");
        let root = driver.app.top().root.id();
        driver.app.run_binding(root, 0, false);
        driver.app.run_binding(root, 1, false);
        assert_eq!(ran.get_untracked(), 11);
        driver.app.runtime.enter(|| {
            on.set(false);
            ready.set(false);
        });
        driver.app.run_binding(root, 0, false);
        driver.app.run_binding(root, 1, false);
        assert_eq!(ran.get_untracked(), 11);
    }

    #[test]
    fn widgets_that_left_the_tree_stop_being_watched() {
        let rows = std::rc::Rc::new(std::cell::Cell::new(None));
        let set = rows.clone();
        let app = App::new(move || {
            let keys = signal((0..10).collect::<Vec<u32>>());
            set.set(Some(keys));
            each(move || keys.get(), |_| widget(Hoverable))
        });
        let mut driver = app.driver(10, 10);
        driver.update(Duration::ZERO);
        let _ = driver.render();
        let watched = |driver: &crate::Driver| {
            let watchers = &driver.app.runtime.watchers;
            (
                watchers.hover.borrow().len(),
                watchers.pointer.borrow().len(),
            )
        };
        assert_eq!(watched(&driver), (10, 10));
        let keys = rows.get().expect("the app was built");
        driver.app.runtime.enter(|| keys.set(vec![0, 1]));
        driver.event(Event::Mouse(Mouse::new(MouseKind::Moved, 0, 0)));
        driver.update(Duration::ZERO);
        let _ = driver.render();
        assert_eq!(watched(&driver), (2, 2));
        driver.event(Event::Key(Key::ctrl('c')));
    }
}
