//! The design language: the roles an app names instead of colours, the
//! spacing scale, the elevation levels, and the default theme built from
//! them ("Tide", [`Theme::tide_dark`](crate::Theme::tide_dark) and
//! [`Theme::tide_light`](crate::Theme::tide_light)).
//!
//! App code names a [`Role`], never a colour: in markup (`[muted]…[/]`,
//! `[key]q[/]`), in a node's style (`.style("surface")`,
//! `.fg("primary")`), in a stylesheet (`color: $muted;`) and through
//! [`Theme::role`](crate::Theme::role). Every built-in theme defines every
//! role, so an app written with them follows whichever theme is in use.
//!
//! ```
//! use intuituive::design::{Role, space};
//! use intuituive::prelude::*;
//!
//! let app = App::new(|| {
//!     column([
//!         label("[muted]No results.[/] [key]n[/] [muted]new[/]"),
//!         label("saved").fg(Role::Success.name()),
//!     ])
//!     .padding(space::SURFACE.0, space::SURFACE.1)
//!     .style(Role::Surface.name())
//! })
//! .theme(Theme::tide_dark());
//! let mut driver = app.driver(30, 4);
//! driver.settle();
//! assert!(intuituive::testing::styled(&driver).contains("on #171d28"));
//! ```

use rich::{Color, Style};

/// What a colour is for. Each is a style of the theme by its
/// [`name`](Role::name): a ground (a background), an ink (a text colour),
/// or both.
///
/// | Role | Use |
/// |---|---|
/// | `background` | The page: what everything sits on. |
/// | `surface` | Cards, fields, sidebars: one step up, no border. |
/// | `panel` | Bars, pop-ups and dialogs. |
/// | `boost` | Hover, chips, a default button. |
/// | `selection` | The selected row: a tinted ground, text at full strength, bold. |
/// | `selection-blur` | The selected row of a list without the focus. |
/// | `backdrop` | What is behind a modal, dimmed. |
/// | `shadow` | Under anything that floats. |
/// | `border` | A panel's outline. |
/// | `text` | Body text. |
/// | `muted` | Secondary text. |
/// | `faint` | Captions. |
/// | `disabled` | What cannot be used. |
/// | `primary` | Links, the one main action. |
/// | `focus` | The focused panel's border and title, a focused field's underline. |
/// | `solid` | The main action's face: text on the primary ground. |
/// | `accent` | Highlights. |
/// | `key` | A key in a hint (`[key]q[/] [muted]quit[/]`). |
/// | `hint` | A label over content that must be read at once (a link's hint, a badge): the page's ink on the accent ground, bold. |
/// | `success`, `warning`, `error` | States only. |
/// | `link` | A link's text. |
/// | `diff-added`, `diff-removed` | The grounds of added and removed lines. |
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Role {
    /// The page.
    Background,
    /// Cards, fields, sidebars.
    Surface,
    /// Bars, pop-ups, dialogs.
    Panel,
    /// Hover, chips, a default button.
    Boost,
    /// The selected row.
    Selection,
    /// The selected row of a list without the focus.
    SelectionBlur,
    /// What is behind a modal.
    Backdrop,
    /// Under anything that floats.
    Shadow,
    /// A panel's outline.
    Border,
    /// Body text.
    Text,
    /// Secondary text.
    Muted,
    /// Captions.
    Faint,
    /// What cannot be used.
    Disabled,
    /// Links, the one main action.
    Primary,
    /// The focused panel's border and title.
    Focus,
    /// The main action's face.
    Solid,
    /// Highlights.
    Accent,
    /// A key in a hint.
    Key,
    /// A label over content that must be read at once: a link's hint.
    Hint,
    /// Done, added.
    Success,
    /// Needs a decision.
    Warning,
    /// Failed, removed.
    Error,
    /// A link's text.
    Link,
    /// An added line's ground.
    DiffAdded,
    /// A removed line's ground.
    DiffRemoved,
}

impl Role {
    /// Every role, grounds first.
    pub const ALL: [Role; 25] = [
        Role::Background,
        Role::Surface,
        Role::Panel,
        Role::Boost,
        Role::Selection,
        Role::SelectionBlur,
        Role::Backdrop,
        Role::Shadow,
        Role::DiffAdded,
        Role::DiffRemoved,
        Role::Solid,
        Role::Hint,
        Role::Border,
        Role::Text,
        Role::Muted,
        Role::Faint,
        Role::Disabled,
        Role::Primary,
        Role::Focus,
        Role::Accent,
        Role::Key,
        Role::Success,
        Role::Warning,
        Role::Error,
        Role::Link,
    ];

    /// The theme style's name: what markup, a node's style and a
    /// stylesheet's `$name` say.
    pub fn name(self) -> &'static str {
        match self {
            Role::Background => "background",
            Role::Surface => "surface",
            Role::Panel => "panel",
            Role::Boost => "boost",
            Role::Selection => "selection",
            Role::SelectionBlur => "selection-blur",
            Role::Backdrop => "backdrop",
            Role::Shadow => "shadow",
            Role::Border => "border",
            Role::Text => "text",
            Role::Muted => "muted",
            Role::Faint => "faint",
            Role::Disabled => "disabled",
            Role::Primary => "primary",
            Role::Focus => "focus",
            Role::Solid => "solid",
            Role::Accent => "accent",
            Role::Key => "key",
            Role::Hint => "hint",
            Role::Success => "success",
            Role::Warning => "warning",
            Role::Error => "error",
            Role::Link => "link",
            Role::DiffAdded => "diff-added",
            Role::DiffRemoved => "diff-removed",
        }
    }

    /// Whether it is a ground: a style that sets a background (in a
    /// theme of 16 colours some set none, where the terminal has no step
    /// to give).
    pub fn is_ground(self) -> bool {
        matches!(
            self,
            Role::Background
                | Role::Surface
                | Role::Panel
                | Role::Boost
                | Role::Selection
                | Role::SelectionBlur
                | Role::Backdrop
                | Role::Shadow
                | Role::DiffAdded
                | Role::DiffRemoved
                | Role::Solid
                | Role::Hint
        )
    }
}

impl std::fmt::Display for Role {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// The spacing scale, in cells: 0, 1, 2 and 4 across; 0 and 1 down. A
/// stylesheet has the same as `$space-none`, `$space-small`,
/// `$space-medium` and `$space-large`, and the paddings as `$pad-panel`
/// and `$pad-surface`.
///
/// ```
/// use intuituive::design::space;
/// use intuituive::prelude::*;
///
/// // A borderless card: the surface's padding, a section's gap.
/// let card = column([label("Title"), label("body")])
///     .gap(space::SECTION)
///     .padding(space::SURFACE.0, space::SURFACE.1)
///     .style("surface");
/// # drop(card);
/// ```
pub mod space {
    /// Nothing.
    pub const NONE: u16 = 0;
    /// One cell: between a control and its label, inside a border.
    pub const SMALL: u16 = 1;
    /// Two cells: a borderless surface's inset, between columns.
    pub const MEDIUM: u16 = 2;
    /// Four cells: between groups set side by side.
    pub const LARGE: u16 = 4;
    /// One row: between sections.
    pub const SECTION: u16 = 1;
    /// A panel's padding inside its border: rows above and below, columns
    /// either side, as [`Node::padding`](crate::Node::padding) takes them.
    pub const PANEL: (u16, u16) = (NONE, SMALL);
    /// A borderless surface's padding: rows, columns.
    pub const SURFACE: (u16, u16) = (1, MEDIUM);
    /// A dialog's padding inside its border: rows, columns.
    pub const DIALOG: (u16, u16) = (1, MEDIUM);

    /// The scale as stylesheet variables: `(name, value)`.
    pub(crate) const TOKENS: [(&str, &str); 8] = [
        ("space-none", "0"),
        ("space-small", "1"),
        ("space-medium", "2"),
        ("space-large", "4"),
        ("space-section", "1"),
        // A stylesheet's padding is rows first, as CSS's.
        ("pad-panel", "0 1"),
        ("pad-surface", "1 2"),
        ("pad-dialog", "1 2"),
    ];
}

/// How far something is lifted off the page. Depth comes from the ground
/// stepping up, not from a border: borders are for groups with a name.
///
/// | Level | Ground | Border | Shadow | Backdrop |
/// |---|---|---|---|---|
/// | `Base` | `background` | none | no | no |
/// | `Surface` | `surface` | none | no | no |
/// | `Raised` | the ground it is on | `border`, `focus` with the focus | no | no |
/// | `Popup` | `panel` | `focus` | yes | no |
/// | `Modal` | `panel` | `focus` | yes | yes |
///
/// [`Node::elevation`](crate::Node::elevation) gives a node a level's
/// ground; [`Ctx::popup`](crate::Ctx::popup) and
/// [`Ctx::modal`](crate::Ctx::modal) give theirs the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Elevation {
    /// The page.
    #[default]
    Base,
    /// A background step: sidebars, cards, code blocks, fields.
    Surface,
    /// A group with a name: a border on the ground it sits on.
    Raised,
    /// Menus, palettes, prompts: lifted, with a shadow.
    Popup,
    /// A dialog: lifted, with a shadow, over a backdrop.
    Modal,
}

impl Elevation {
    /// The role of the level's ground.
    pub fn ground(self) -> Role {
        match self {
            Elevation::Base | Elevation::Raised => Role::Background,
            Elevation::Surface => Role::Surface,
            Elevation::Popup | Elevation::Modal => Role::Panel,
        }
    }

    /// Whether the level casts a shadow.
    pub fn shadow(self) -> bool {
        matches!(self, Elevation::Popup | Elevation::Modal)
    }

    /// Whether what is behind the level is dimmed.
    pub fn backdrop(self) -> bool {
        self == Elevation::Modal
    }

    /// The theme style a node of this level draws in: `elevation.base`,
    /// `elevation.surface`, `elevation.raised`, `elevation.popup` or
    /// `elevation.modal` (the text colour on the level's ground).
    pub fn style(self) -> &'static str {
        match self {
            Elevation::Base => "elevation.base",
            Elevation::Surface => "elevation.surface",
            Elevation::Raised => "elevation.raised",
            Elevation::Popup => "elevation.popup",
            Elevation::Modal => "elevation.modal",
        }
    }
}

/// The contrast ratio of two colours as WCAG 2 defines it, from 1 (the
/// same) to 21 (black on white); `None` for a colour that is the
/// terminal's default, which has no value to measure. A terminal colour
/// is taken at its usual value (xterm's).
///
/// ```
/// use intuituive::design::contrast;
/// use rich::Color;
///
/// let white = Color::parse("#ffffff").unwrap();
/// let black = Color::parse("#000000").unwrap();
/// assert_eq!(contrast(&white, &black), Some(21.0));
/// ```
pub fn contrast(a: &Color, b: &Color) -> Option<f64> {
    let luminance = |color: &Color| {
        if color.is_default() {
            return None;
        }
        let rgb = color.get_truecolor()?;
        let linear = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        Some(0.2126 * linear(rgb.red) + 0.7152 * linear(rgb.green) + 0.0722 * linear(rgb.blue))
    };
    let (a, b) = (luminance(a)?, luminance(b)?);
    let (light, dark) = if a > b { (a, b) } else { (b, a) };
    Some((light + 0.05) / (dark + 0.05))
}

/// A theme's roles, each as a piece of a style definition: a colour
/// (`#5cb6ff`, `color(75)`, `bright_cyan`), for an ink possibly an
/// attribute instead (`dim`), or nothing, where the terminal's own colour
/// stands in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Roles {
    pub background: String,
    pub surface: String,
    pub panel: String,
    pub boost: String,
    pub selection: String,
    pub selection_blur: String,
    pub backdrop: String,
    pub shadow: String,
    pub border: String,
    pub text: String,
    pub muted: String,
    pub faint: String,
    pub primary: String,
    /// The focused border and title; the primary, unless a palette
    /// says otherwise.
    pub focus: String,
    /// The primary button's ground, and the text on it.
    pub solid: String,
    pub on_solid: String,
    pub accent: String,
    pub success: String,
    pub warning: String,
    pub error: String,
    pub link: String,
    pub diff_added: String,
    pub diff_removed: String,
}

/// `ink on ground`, either of them possibly nothing.
fn on(ink: &str, ground: &str) -> String {
    match (ink.is_empty(), ground.is_empty()) {
        (true, true) => "none".to_string(),
        (false, true) => ink.to_string(),
        (true, false) => format!("on {ground}"),
        (false, false) => format!("{ink} on {ground}"),
    }
}

/// `attributes` before a style, which may be `none`.
fn with(attributes: &str, style: &str) -> String {
    match style {
        "none" | "" => attributes.to_string(),
        style => format!("{attributes} {style}"),
    }
}

impl Roles {
    /// Tide, for a terminal of true colour. Where a value differs from the
    /// design's starting point it was moved for contrast: the dark muted
    /// text and solid ground; the light muted and faint text, primary,
    /// accent, success, warning and error.
    pub(crate) fn tide(dark: bool) -> Roles {
        let pick = |dark_value: &str, light_value: &str| {
            (if dark { dark_value } else { light_value }).to_string()
        };
        Roles {
            background: pick("#0f131a", "#f6f7f9"),
            surface: pick("#171d28", "#eceff4"),
            panel: pick("#1f2735", "#e0e5ee"),
            boost: pick("#2b364a", "#d1d9e6"),
            selection: pick("#1c3250", "#d3e3fb"),
            selection_blur: pick("#2b364a", "#d1d9e6"),
            backdrop: pick("#090c11", "#c6ccd7"),
            // A step darker than the page and than the backdrop.
            shadow: pick("#070a0e", "#b3bbc8"),
            border: pick("#36425c", "#b6c0d1"),
            text: pick("#dbe1ec", "#1a2230"),
            muted: pick("#96a1b4", "#535e72"),
            faint: pick("#566176", "#7d879a"),
            primary: pick("#5cb6ff", "#105cb6"),
            focus: pick("#5cb6ff", "#105cb6"),
            solid: pick("#2874ca", "#105cb6"),
            on_solid: "#ffffff".to_string(),
            accent: pick("#f0b35c", "#8f5406"),
            success: pick("#73d19a", "#126d39"),
            warning: pick("#ecc04e", "#846000"),
            error: pick("#f2777a", "#b92833"),
            link: pick("#8ccaff", "#105cb6"),
            diff_added: pick("#163526", "#dcf2e4"),
            diff_removed: pick("#3b1d23", "#fbdfe2"),
        }
    }

    /// Tide in the 256 colours of an xterm palette: each role the entry
    /// chosen for it (not the nearest to the true colour, which runs the
    /// grounds together and the tints to grey).
    pub(crate) fn tide_256(dark: bool) -> Roles {
        let pick = |dark_value: u8, light_value: u8| {
            format!("color({})", if dark { dark_value } else { light_value })
        };
        Roles {
            background: pick(233, 255),
            surface: pick(234, 254),
            panel: pick(235, 253),
            boost: pick(236, 252),
            selection: pick(17, 189),
            selection_blur: pick(237, 251),
            backdrop: pick(232, 250),
            shadow: pick(16, 247),
            border: pick(240, 248),
            text: pick(254, 234),
            muted: pick(247, 239),
            faint: pick(243, 244),
            primary: pick(75, 25),
            focus: pick(75, 25),
            solid: pick(26, 25),
            on_solid: "color(231)".to_string(),
            accent: pick(215, 94),
            success: pick(114, 22),
            warning: pick(221, 58),
            error: pick(210, 124),
            link: pick(117, 25),
            diff_added: pick(22, 194),
            diff_removed: pick(52, 224),
        }
    }

    /// Tide in the terminal's 16 colours. There is no step to give the
    /// grounds, so the page, surfaces and panels are the terminal's own
    /// background and depth is left to borders; the selection is still a
    /// ground and a bar.
    pub(crate) fn tide_16(dark: bool) -> Roles {
        let pick = |dark_value: &str, light_value: &str| {
            (if dark { dark_value } else { light_value }).to_string()
        };
        Roles {
            background: String::new(),
            surface: String::new(),
            panel: String::new(),
            // Bright black and white are too unlike from one terminal's
            // scheme to the next to put text on: no step, and faces that
            // must show as blocks are reverse video.
            boost: String::new(),
            selection: pick("blue", "cyan"),
            selection_blur: String::new(),
            backdrop: String::new(),
            // A terminal's black is not always darker than its
            // background: what is under a shadow goes faint, no more.
            shadow: String::new(),
            border: "bright_black".to_string(),
            text: String::new(),
            muted: "dim".to_string(),
            faint: "bright_black".to_string(),
            primary: pick("bright_cyan", "blue"),
            focus: pick("bright_cyan", "blue"),
            solid: "blue".to_string(),
            on_solid: "bright_white".to_string(),
            accent: pick("yellow", "magenta"),
            success: "green".to_string(),
            warning: pick("bright_yellow", "bright_red"),
            error: pick("bright_red", "red"),
            link: pick("bright_cyan", "blue"),
            diff_added: String::new(),
            diff_removed: String::new(),
        }
    }

    /// Without colour: emphasis only, as the `mono` preset.
    pub(crate) fn mono() -> Roles {
        let none = String::new;
        Roles {
            background: none(),
            surface: none(),
            panel: none(),
            boost: none(),
            selection: none(),
            selection_blur: none(),
            backdrop: none(),
            shadow: none(),
            border: "dim".to_string(),
            text: none(),
            muted: "dim".to_string(),
            faint: "dim".to_string(),
            primary: "bold".to_string(),
            focus: "bold".to_string(),
            solid: none(),
            on_solid: "reverse".to_string(),
            accent: "bold".to_string(),
            success: "bold".to_string(),
            warning: "underline".to_string(),
            error: "bold reverse".to_string(),
            link: "underline".to_string(),
            diff_added: none(),
            diff_removed: none(),
        }
    }

    /// The role's style definition.
    /// Text on `ink` used as a ground (a hint's label, a search match, a
    /// gauge's filled part): the page's own colour on it, which is as
    /// far from an ink as the theme goes. In 16 colours, where the page
    /// is the terminal's own, black on the dark theme's bright inks and
    /// bright white on the light theme's dark ones; without colour,
    /// reverse video. Never a named colour on a named colour where the
    /// theme has values: a terminal's scheme decides what those look like.
    pub(crate) fn on_ink(&self, ink: &str) -> String {
        let named = |ink: &str| Style::parse(ink).is_ok_and(|style| style.color().is_some());
        if !named(ink) {
            // No colour to stand on: the mono form.
            return "reverse".to_string();
        }
        match self.background.as_str() {
            // (The dark 16-colour theme's inks are the bright ones.)
            "" if self.solid.is_empty() => "reverse".to_string(),
            "" if named(&self.primary) && self.primary.starts_with("bright_") => on("black", ink),
            "" => on("bright_white", ink),
            ground => on(ground, ink),
        }
    }

    pub(crate) fn definition(&self, role: Role) -> String {
        let ground = |ground: &str| on("", ground);
        match role {
            Role::Background => ground(&self.background),
            Role::Surface => ground(&self.surface),
            Role::Panel => ground(&self.panel),
            Role::Boost => ground(&self.boost),
            Role::Selection => with("bold", &on(&self.text, &self.selection)),
            Role::SelectionBlur if self.selection_blur.is_empty() => "underline".to_string(),
            Role::SelectionBlur => on(&self.text, &self.selection_blur),
            // Behind a modal everything goes quiet: one faint ink.
            Role::Backdrop if self.backdrop.is_empty() => "dim".to_string(),
            Role::Backdrop => on(&self.faint, &self.backdrop),
            Role::Shadow => on(&self.faint, &self.shadow),
            // Without a ground of their own (16 colours) the lines are
            // told apart by their ink.
            Role::DiffAdded if self.diff_added.is_empty() => self.success.clone(),
            Role::DiffRemoved if self.diff_removed.is_empty() => self.error.clone(),
            Role::DiffAdded => ground(&self.diff_added),
            Role::DiffRemoved => ground(&self.diff_removed),
            Role::Solid => with("bold", &on(&self.on_solid, &self.solid)),
            Role::Hint => with("bold", &self.on_ink(&self.accent)),
            Role::Border => on(&self.border, ""),
            Role::Text => on(&self.text, ""),
            Role::Muted => on(&self.muted, ""),
            Role::Faint => on(&self.faint, ""),
            Role::Disabled => on(&self.faint, ""),
            Role::Primary => on(&self.primary, ""),
            Role::Focus => on(&self.focus, ""),
            Role::Accent => on(&self.accent, ""),
            Role::Key => with("bold", &on(&self.accent, "")),
            Role::Success => on(&self.success, ""),
            Role::Warning => on(&self.warning, ""),
            Role::Error => on(&self.error, ""),
            Role::Link => with("underline", &on(&self.link, "")),
        }
    }

    /// Every style a theme of these roles names: the roles, the older
    /// names for them (`good`, `warn`, `bad`, `selected`), the levels, and
    /// the built-in components' parts. No component style is reverse
    /// video: a selected row is the selection ground under a bar, a
    /// focused control the same ground, a caret the primary ground.
    pub(crate) fn styles(&self) -> Vec<(String, String)> {
        let r = self;
        let mut out: Vec<(String, String)> = Role::ALL
            .iter()
            .map(|role| (role.name().to_string(), r.definition(*role)))
            .collect();
        let selection = r.definition(Role::Selection);
        let blur = r.definition(Role::SelectionBlur);
        let solid = r.definition(Role::Solid);
        // The ink that reads on an ink used as a ground (a caret, a
        // search match): the page's colour, else black or white.
        let caret = r.on_ink(&r.primary);
        let focus = with("bold", &on(&r.text, &r.selection));
        // A face that must show as a block: on the boost, or, where there
        // is none (16 colours), in reverse video.
        let block = |ink: &str| match r.boost.as_str() {
            "" => with("reverse", &on(ink, "")),
            boost => on(ink, boost),
        };
        let raised = |ink: &str| match (r.panel.as_str(), r.boost.as_str()) {
            ("", "") => with("reverse", &on(ink, "")),
            ("", boost) => on(ink, boost),
            (panel, _) => on(ink, panel),
        };
        let mut put = |name: &str, definition: String| out.push((name.to_string(), definition));
        // The older names.
        put("good", on(&r.success, ""));
        put("warn", on(&r.warning, ""));
        put("bad", with("bold", &on(&r.error, "")));
        put("selected", selection.clone());
        put("screen", on(&r.text, &r.background));
        // Levels.
        put("elevation.base", on(&r.text, &r.background));
        put("elevation.surface", on(&r.text, &r.surface));
        put("elevation.raised", on(&r.text, ""));
        put("elevation.popup", on(&r.text, &r.panel));
        put("elevation.modal", on(&r.text, &r.panel));
        // Selection: the row, the bar at its left edge, and a list
        // without the focus.
        put("selection.bar", on(&r.primary, &r.selection));
        put("selected.blur", blur.clone());
        put("selected.cell", solid.clone());
        put("selected.range", on("", &r.boost));
        put("selected.column", "bold".to_string());
        put("tree.selected", blur.clone());
        put("list.selected", blur.clone());
        put("table.selected", blur.clone());
        put("log.targets.selected", blur.clone());
        put("calendar.selected", blur.clone());
        put("board.selected", with("bold", &on(&r.primary, "")));
        put("completion", on(&r.text, &r.panel));
        put("completion.selected", selection.clone());
        put("completion.detail", on(&r.muted, ""));
        put("drop.target", on("", &r.selection));
        put("chart.cursor", on("", &r.boost));
        // Focus.
        put("control.focus", focus.clone());
        put("control.disabled", on(&r.faint, ""));
        put("control.placeholder", on(&r.faint, ""));
        put("steps.focus", focus.clone());
        put("pager.focus", focus.clone());
        put("chip.focus", focus.clone());
        put(
            "link.focus",
            with("bold underline", &on(&r.link, &r.selection)),
        );
        put(
            "markdown.link.focus",
            with("bold underline", &on(&r.link, &r.selection)),
        );
        put("color_picker.focus", with("bold", &on(&r.primary, "")));
        put("split.divider", on(&r.border, ""));
        put("split.divider.hover", with("bold", &on(&r.primary, "")));
        // Fields.
        put("field", on(&r.text, &r.surface));
        put("field.focus", with("underline", &on(&r.primary, "")));
        put("field.error", with("underline", &on(&r.error, "")));
        put("input.error", on(&r.error, ""));
        put("input.ghost", on(&r.faint, ""));
        put("caret", caret.clone());
        put("tag_input.caret", caret.clone());
        put("color_picker.caret", caret.clone());
        put("text_area.placeholder", on(&r.faint, ""));
        // A mark over text: a link's hint label, a badge that must be seen.
        let hint = r.definition(Role::Hint);
        put("highlight", hint.clone());
        put("text_area.search", r.on_ink(&r.warning));
        put("text_area.search.current", hint.clone());
        // A match of a search over content, and the one the search is on.
        put("find.match", r.on_ink(&r.warning));
        put("find.current", hint.clone());
        // The part of a hint's label already typed: quieter, same pair.
        put("hint.typed", with("dim", &r.on_ink(&r.accent)));
        // Buttons: one row; only the main action is solid.
        put("button", block(&r.text));
        put("button.primary", solid.clone());
        put("button.danger", raised(&r.error));
        put("button.success", raised(&r.success));
        put("button.warning", raised(&r.warning));
        put("button.disabled", on(&r.faint, &r.surface));
        put("button.focus", "bold underline".to_string());
        // Chips and tabs.
        put("chip", block(&r.text));
        put("chip.selected", solid.clone());
        put("tabs.selected", with("bold", &on(&r.primary, &r.selection)));
        put(
            "tabs.selected.blur",
            with("bold", &on(&r.text, &r.selection_blur)),
        );
        put("tabs.unselected", on(&r.muted, ""));
        put("tabs.divider", on(&r.border, ""));
        // Bars and chrome.
        put("header", with("bold", &raised(&r.text)));
        put("notice", block(&r.text));
        put("notice.picked", "bold underline".to_string());
        put("tooltip", block(&r.text));
        put("command.title", with("bold", &on(&r.primary, "")));
        put("key_hints.key", with("bold", &on(&r.accent, "")));
        put("key_hints.desc", on(&r.muted, ""));
        put("key_hints.separator", on(&r.faint, ""));
        put("key_hints.disabled", on(&r.faint, ""));
        put("key_panel.section", with("bold", &on(&r.primary, "")));
        put("menu.separator", on(&r.border, ""));
        put("menu.hint", on(&r.muted, ""));
        put("menu.disabled", on(&r.faint, ""));
        put("breadcrumb", on(&r.muted, ""));
        put("breadcrumb.separator", on(&r.faint, ""));
        put("status_bar.gauge.rest", block(&r.text));
        put("status_bar.gauge", r.on_ink(&r.success));
        put("marker.selected", on("", &r.warning));
        put("marker.visual", on("", &r.primary));
        put("marker.unset", on("", &r.error));
        put("panel.shadow", on(&r.faint, ""));
        put("steps.separator", on(&r.faint, ""));
        put("pager.dot", on(&r.faint, ""));
        put("pager.disabled", on(&r.faint, ""));
        put("pager.arrow", on(&r.primary, ""));
        put("progress.track", on(&r.border, ""));
        put("progress.bar", on(&r.primary, ""));
        put("scrollbar", on(&r.boost_or_border(), ""));
        put("scrollbar.thumb", on(&r.faint, ""));
        put("scrollbar.thumb.hover", on(&r.muted, ""));
        put("scrollbar.arrow", on(&r.faint, ""));
        // rs-rich-ext's badges, which chips draw.
        put("badge.label", block(&r.text));
        // rich's own names that carry a colour, in the roles'.
        put("rule.line", on(&r.border, ""));
        put("logging.level.debug", on(&r.muted, ""));
        put("logging.level.info", on(&r.primary, ""));
        put("logging.level.warning", on(&r.warning, ""));
        put("logging.level.error", with("bold", &on(&r.error, "")));
        put(
            "logging.level.critical",
            with("bold underline", &on(&r.error, "")),
        );
        put("log.time", on(&r.faint, ""));
        put("bar.back", on(&r.border, ""));
        put("bar.complete", on(&r.primary, ""));
        put("bar.finished", on(&r.success, ""));
        put("bar.pulse", on(&r.primary, ""));
        put("progress.percentage", on(&r.muted, ""));
        put("progress.remaining", on(&r.muted, ""));
        put("progress.elapsed", on(&r.muted, ""));
        put("progress.spinner", on(&r.primary, ""));
        put("status.spinner", on(&r.primary, ""));
        put("markdown.code", on(&r.accent, &r.surface));
        put("markdown.code_block", on(&r.text, &r.surface));
        put("markdown.block_quote", on(&r.muted, ""));
        put("markdown.list", on(&r.primary, ""));
        put("markdown.item.number", on(&r.primary, ""));
        put("markdown.h2", with("bold", &on(&r.primary, "")));
        put("markdown.h3", with("bold", &on(&r.text, "")));
        put("markdown.h4", with("italic", &on(&r.text, "")));
        put("markdown.link", on(&r.link, ""));
        put("markdown.link_url", with("underline", &on(&r.link, "")));
        put("markdown.table.border", on(&r.border, ""));
        put("markdown.table.header", with("bold", &on(&r.text, "")));
        put("markdown.kbd", with("bold", &on(&r.accent, "")));
        // Toasts.
        put("toast", on(&r.text, &r.panel));
        // Text parts.
        put("calendar.today", with("bold", &on(&r.primary, "")));
        put("calendar.header", on(&r.muted, ""));
        put("calendar.disabled", on(&r.faint, ""));
        put("board.card", on(&r.muted, ""));
        put("log.target", on(&r.muted, ""));
        put("log.target.off", with("strike", &on(&r.faint, "")));
        put("loading", on(&r.muted, ""));
        put("diff.cursor", with("bold", &on(&r.primary, "")));
        put("diff.added", r.definition(Role::DiffAdded));
        put("diff.removed", r.definition(Role::DiffRemoved));
        put("inspector.selected", selection);
        put("inspector.cursor", r.on_ink(&r.warning));
        put("inspector.flash", r.definition(Role::DiffAdded));
        out
    }

    /// A quiet ink for a track: the boost's colour, or the border's
    /// where the boost is a terminal colour used as a ground.
    fn boost_or_border(&self) -> String {
        if self.panel.is_empty() {
            self.border.clone()
        } else {
            self.boost.clone()
        }
    }
}

/// What a theme sets besides styles: whether its `screen` style is
/// painted under everything, the selection's bar, and the default
/// paddings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    /// Paint the `screen` style's colours under every cell of a
    /// full-screen app.
    pub ground: bool,
    /// The columns a list keeps at its rows' left edge for the selection's
    /// bar.
    pub gutter: u16,
    /// A panel's padding inside its border, where code and the stylesheet
    /// set none: rows, columns.
    pub panel: (u16, u16),
    /// A built-in dialog's.
    pub dialog: (u16, u16),
    /// How far a shadow reaches right and down.
    pub shadow: (u16, u16),
    /// Whether pop-ups and modals take the theme's `shadow` and
    /// `backdrop` where code asks for neither, and a button's face is
    /// its label's rows only, however tall the layout makes it.
    pub lifted: bool,
    /// Dark or light, where the theme says (else by its grounds).
    pub dark: Option<bool>,
    /// Whether its colours are the terminal's own, where the theme says.
    pub ansi: Option<bool>,
}

impl Look {
    /// The presets' (`dark`, `light`, `mono`): nothing painted, no bar, no
    /// padding, a shadow one cell each way only where code asks.
    pub(crate) const CLASSIC: Look = Look {
        ground: false,
        gutter: 0,
        panel: (0, 0),
        dialog: (0, 0),
        shadow: (1, 1),
        lifted: false,
        dark: None,
        ansi: None,
    };

    /// The design language's.
    pub(crate) const TIDE: Look = Look {
        ground: true,
        gutter: 2,
        panel: space::PANEL,
        dialog: space::DIALOG,
        shadow: (1, 1),
        lifted: true,
        dark: None,
        ansi: None,
    };
}

/// What a role is drawn in by a theme that does not name it (one whose
/// styles an app replaced): the 16-colour preset's.
pub(crate) fn last_resort(name: &str) -> Option<&'static str> {
    Some(match name {
        "error" | "bad" => "bold red",
        "warning" | "warn" => "yellow",
        "success" | "good" => "green",
        "primary" | "focus" | "accent" | "link" => "bright_cyan",
        "muted" | "faint" | "disabled" => "dim",
        "border" => "blue",
        "selection" | "selected" | "selection-blur" | "solid" => "reverse",
        "key" => "bold",
        "highlight" | "hint" | "find.current" => "bold black on yellow",
        "find.match" => "black on yellow",
        "hint.typed" => "dim black on yellow",
        "shadow" | "shadow.dim" => "on grey15",
        "panel.shadow" => "grey35",
        "backdrop" => "dim",
        _ => return None,
    })
}

/// The look of the theme the app being built or drawn is in; the
/// presets' outside an app.
pub(crate) fn look() -> Look {
    crate::reactive::Runtime::try_current().map_or(Look::CLASSIC, |runtime| runtime.look.get())
}

/// The xterm-256 entry nearest `color` (16 to 255: the cube and the grey
/// ramp, never the first 16, which a terminal's scheme changes), by
/// distance in sRGB weighted for the eye. rich's own downgrade rounds
/// lightness, which merges neighbouring grounds; a theme's 256-colour form
/// is made with this instead.
pub(crate) fn nearest_256(color: &Color) -> Color {
    if color.kind != rich::color::ColorType::Truecolor {
        return color.clone();
    }
    let Some(rgb) = color.get_truecolor() else {
        return color.clone();
    };
    let levels = [0u8, 95, 135, 175, 215, 255];
    let entry = |n: u16| -> (u8, u8, u8) {
        if n >= 232 {
            let v = (8 + 10 * (n - 232)) as u8;
            (v, v, v)
        } else {
            let n = n - 16;
            (
                levels[usize::from(n / 36)],
                levels[usize::from(n / 6 % 6)],
                levels[usize::from(n % 6)],
            )
        }
    };
    let distance = |(r, g, b): (u8, u8, u8)| {
        let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        2 * d(r, rgb.red) + 4 * d(g, rgb.green) + 3 * d(b, rgb.blue)
    };
    let best = (16..=255u16)
        .min_by_key(|n| distance(entry(*n)))
        .expect("a palette");
    Color::from_ansi(best as u8)
}

/// `style` with its true colours as their nearest xterm-256 entries.
pub(crate) fn style_256(style: &Style) -> Style {
    let (fg, bg) = (style.color(), style.bgcolor());
    let truecolor =
        |color: Option<&Color>| color.is_some_and(|c| c.kind == rich::color::ColorType::Truecolor);
    if !truecolor(fg) && !truecolor(bg) {
        return style.clone();
    }
    // Colours last, so they replace the style's own.
    style.combine(&Style::from_color(fg.map(nearest_256), bg.map(nearest_256)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_has_a_name_of_its_own() {
        let mut names: Vec<&str> = Role::ALL.iter().map(|role| role.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Role::ALL.len());
    }

    #[test]
    fn every_tide_style_parses() {
        for dark in [true, false] {
            for roles in [
                Roles::tide(dark),
                Roles::tide_256(dark),
                Roles::tide_16(dark),
            ] {
                for (name, definition) in roles.styles() {
                    assert!(Style::parse(&definition).is_ok(), "{name}: {definition}");
                }
            }
        }
    }

    #[test]
    fn the_nearest_palette_entry_keeps_an_entry_and_the_grounds_apart() {
        let nearest = |hex: &str| nearest_256(&Color::parse(hex).unwrap()).name.to_string();
        assert_eq!(nearest("#5fafff"), "color(75)");
        assert_eq!(nearest("#121212"), "color(233)");
        assert_ne!(nearest("#0f131a"), nearest("#1f2735"));
    }
}
