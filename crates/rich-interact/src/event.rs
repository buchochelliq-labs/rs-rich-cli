//! Input events: keys, mouse, resizes, pastes and ticks.
//!
//! These are the crate's own types, so a component never sees crossterm,
//! termion or termwiz, and a test can write `Key::parse("ctrl+c")` instead
//! of building one. The backends translate their library's events
//! privately; a host that reads the terminal with crossterm itself (or
//! with ratatui, which re-exports it) turns on the opt-in `crossterm`
//! feature for `from_crossterm` and `from_crossterm_kitty`, which follow
//! crossterm 0.29.
//!
//! The enums and [`Modifiers`] and [`Mouse`] are `#[non_exhaustive]`:
//! terminals report more than they hold today (focus changes, keypad and
//! media keys, horizontal scrolling), and a match on them keeps a `_` arm.
//! A component ignores what it does not know.
//!
//! # Key names
//!
//! Key names appear in configuration files (keymap overrides), in
//! rs-rich-plugin-api's `ComponentEvent::Key`, in help overlays and in
//! [`headless::Script`](crate::headless::Script). [`Key::parse`] reads
//! them and [`Key`]'s `Display` writes them. The grammar is a promise for
//! 1.x: every name `parse` accepts keeps meaning that key, new names may
//! be added in a minor, and `Display`'s output is canonical and stable
//! (`Key::parse(&key.to_string()) == Some(key)`, pinned by a golden table
//! of every key and modifier combination).
//!
//! - A name is modifiers and a key joined by `+`: `ctrl+c`, `alt+shift+x`.
//!   Case does not matter in names.
//! - Modifiers: `ctrl` (or `control`), `alt` (or `meta`), `shift`, `super`
//!   (or `cmd`, `win`). `Display` writes them in that order.
//! - Keys: `enter` (or `return`), `tab`, `backtab` (written `shift+tab`),
//!   `backspace`, `delete` (or `del`), `insert`, `menu`, `escape` (or
//!   `esc`), `space`, `up`, `down`, `left`, `right`, `home`, `end`,
//!   `pageup`, `pagedown`, `f1` to `f35`, the modifier keys alone (`shift`,
//!   `ctrl`, `alt`, `super`), any single character, and the punctuation
//!   names of [`punctuation`] (`comma`, `equals`, `minus`, …).
//! - `shift` with a letter is the capital letter (`shift+a` is `A`; Ctrl
//!   with a capital is written `ctrl+shift+a`); `shift` with any other
//!   character is not a name, since it depends on the keyboard layout.
//!   `ctrl++` is Ctrl and the plus key.
//! - A list of names ([`keymap::try_keys`](crate::keymap::try_keys)) is
//!   split on spaces or commas; a name in quotes keeps them.
//!
//! **Reserved:** Ctrl+C ends the loop with
//! [`Outcome::Interrupted`](crate::Outcome::Interrupted), and Ctrl+Z
//! suspends the program where the backend can
//! ([`Backend::can_suspend`](crate::Backend::can_suspend)). A binding on
//! either is never reached.

use std::fmt;
use std::ops::{BitOr, BitOrAssign};

#[cfg(all(unix, feature = "termion"))]
mod via_termion;
#[cfg(all(unix, feature = "termion"))]
pub(crate) use via_termion::from_termion;
#[cfg(feature = "termwiz")]
mod via_termwiz;
#[cfg(feature = "termwiz")]
pub(crate) use via_termwiz::{from_termwiz, from_termwiz_kitty};

/// Modifier keys held with a key or mouse event.
///
/// Built from the constants and `|`, or with the setters:
///
/// ```
/// use rich_interact::Modifiers;
///
/// let held = Modifiers::CTRL | Modifiers::SHIFT;
/// assert_eq!(held, Modifiers::NONE.ctrl(true).shift(true));
/// assert!(held.ctrl && !held.alt);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Modifiers {
    /// Shift. A capital letter carries no Shift: it is the capital
    /// ([`Key::parse`]).
    pub shift: bool,
    /// Ctrl (Control).
    pub ctrl: bool,
    /// Alt (Option, Meta).
    pub alt: bool,
    /// The Super key (Windows, Command). Parsed and written as `super+`.
    /// The backends drop a key pressed with Super held today (Super+A is
    /// not A to a component that reads the letter alone); one that reports
    /// it sets this.
    pub super_key: bool,
}

impl Modifiers {
    /// No modifier.
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
        super_key: false,
    };
    /// Shift alone.
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    /// Ctrl alone.
    pub const CTRL: Modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };
    /// Alt alone.
    pub const ALT: Modifiers = Modifiers {
        alt: true,
        ..Modifiers::NONE
    };
    /// Super alone.
    pub const SUPER: Modifiers = Modifiers {
        super_key: true,
        ..Modifiers::NONE
    };

    /// These modifiers with Shift held or not.
    #[must_use]
    pub const fn shift(mut self, held: bool) -> Modifiers {
        self.shift = held;
        self
    }

    /// These modifiers with Ctrl held or not.
    #[must_use]
    pub const fn ctrl(mut self, held: bool) -> Modifiers {
        self.ctrl = held;
        self
    }

    /// These modifiers with Alt held or not.
    #[must_use]
    pub const fn alt(mut self, held: bool) -> Modifiers {
        self.alt = held;
        self
    }

    /// These modifiers with Super held or not.
    #[must_use]
    pub const fn super_key(mut self, held: bool) -> Modifiers {
        self.super_key = held;
        self
    }

    /// Whether no modifier is held.
    pub const fn is_empty(self) -> bool {
        !(self.shift || self.ctrl || self.alt || self.super_key)
    }
}

impl BitOr for Modifiers {
    type Output = Modifiers;

    fn bitor(self, other: Modifiers) -> Modifiers {
        Modifiers {
            shift: self.shift || other.shift,
            ctrl: self.ctrl || other.ctrl,
            alt: self.alt || other.alt,
            super_key: self.super_key || other.super_key,
        }
    }
}

impl BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, other: Modifiers) {
        *self = *self | other;
    }
}

/// A key, without its modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyCode {
    /// A character: a letter (a capital for Shift with it), a digit, a
    /// punctuation key or Space.
    Char(char),
    /// Enter (Return).
    Enter,
    /// Tab.
    Tab,
    /// Shift+Tab, as terminals send it.
    BackTab,
    /// Backspace.
    Backspace,
    /// Delete (forward delete).
    Delete,
    /// Insert.
    Insert,
    /// Escape.
    Escape,
    /// The up arrow.
    Up,
    /// The down arrow.
    Down,
    /// The left arrow.
    Left,
    /// The right arrow.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// A function key, 1 to 35 (F25 to F35 only from a terminal with the
    /// kitty keyboard protocol).
    F(u8),
    /// The menu key (the context-menu key beside the right Ctrl), parsed
    /// as `menu`. Terminals with the kitty keyboard protocol report it;
    /// others send nothing for it, so a binding on it usually has
    /// Shift+F10 beside it.
    Menu,
    /// A modifier key on its own, parsed as `shift`, `ctrl`, `alt` or
    /// `super`: only a terminal with the kitty keyboard protocol asked to
    /// report every key reports these
    /// ([`SessionOptions::all_keys`](crate::SessionOptions::all_keys)).
    /// Either side's key is the same one.
    Modifier(ModifierKey),
}

/// A modifier key pressed or let go on its own ([`KeyCode::Modifier`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ModifierKey {
    /// Either Shift key.
    Shift,
    /// Either Ctrl key.
    Ctrl,
    /// Either Alt (or Meta) key.
    Alt,
    /// The Windows, Command or Super key.
    Super,
}

/// Which key releases ([`Event::KeyUp`]) a terminal reports, so an app
/// knows whether it can count on them: a game that moves while a key is
/// held falls back on the terminal's repeats, or on releases it makes up
/// itself, for the keys it is not told about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Releases {
    /// None: a terminal without the kitty keyboard protocol (or a backend
    /// that does not read releases).
    #[default]
    None,
    /// Every key's but the text keys': characters typed without Ctrl or
    /// Alt (Space and Shift with a letter too), Enter, Tab and Backspace.
    /// The kitty keyboard protocol as a session pushes it by default.
    ExceptText,
    /// Every key's: the kitty keyboard protocol asked to report every key
    /// ([`SessionOptions::all_keys`](crate::SessionOptions::all_keys)),
    /// and the Windows console.
    All,
}

impl Releases {
    /// Whether the release of `key` is reported.
    ///
    /// ```
    /// use rich_interact::{Key, Releases};
    ///
    /// let up = Key::parse("up").unwrap();
    /// let w = Key::parse("w").unwrap();
    /// assert!(Releases::ExceptText.reported(&up));
    /// assert!(!Releases::ExceptText.reported(&w));
    /// assert!(Releases::All.reported(&w));
    /// assert!(!Releases::None.reported(&up));
    /// ```
    pub fn reported(self, key: &Key) -> bool {
        match self {
            Releases::None => false,
            Releases::All => true,
            Releases::ExceptText => {
                let text = match key.code {
                    KeyCode::Char(_) => !key.modifiers.ctrl && !key.modifiers.alt,
                    KeyCode::Enter | KeyCode::Tab | KeyCode::Backspace => true,
                    // Reported only with every key.
                    KeyCode::Modifier(_) => true,
                    _ => false,
                };
                !text
            }
        }
    }
}

/// A key press.
///
/// Two keys are equal when their code and modifiers are. How the terminal
/// reported one changes only which bindings it [`matches`](Key::matches):
/// a terminal without the kitty keyboard protocol (a legacy terminal) sends
/// one byte for Tab and for Ctrl+I, so its Tab could be either key, while a
/// key marked [`exact`](Key::exact) is only itself.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    /// The key.
    pub code: KeyCode,
    /// The modifiers held with it.
    pub modifiers: Modifiers,
    /// Reported by a terminal that tells every key apart.
    exact: bool,
}

impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        self.code == other.code && self.modifiers == other.modifiers
    }
}

impl Eq for Key {}

impl std::hash::Hash for Key {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.code.hash(state);
        self.modifiers.hash(state);
    }
}

impl Key {
    /// A key with no modifier.
    pub const fn new(code: KeyCode) -> Key {
        Key::with(code, Modifiers::NONE)
    }

    /// A key and the modifiers held with it.
    pub const fn with(code: KeyCode, modifiers: Modifiers) -> Key {
        Key {
            code,
            modifiers,
            exact: false,
        }
    }

    /// Ctrl and a character: `Key::ctrl('c')` is Ctrl+C.
    pub const fn ctrl(c: char) -> Key {
        Key::with(KeyCode::Char(c), Modifiers::CTRL)
    }

    /// A character key with no modifier.
    pub const fn char(c: char) -> Key {
        Key::new(KeyCode::Char(c))
    }

    /// Parse a key name such as `enter`, `ctrl+c`, `shift+tab`, `pagedown`,
    /// `f5` or a single character, by the grammar in [the module
    /// docs](self#key-names). Case does not matter for names. The
    /// comma key is `,` or `comma` (`ctrl+comma`), the name a list of key
    /// names can hold without quotes; the other punctuation keys have names
    /// too, for where the character is awkward (a key list, a TOML string,
    /// `ctrl+minus`): see [`punctuation`]. A key named so is the character,
    /// and shows as it (`equals` is `=`).
    ///
    /// A name means the key: `ctrl+i` is Ctrl+I, not Tab, although a legacy
    /// terminal sends the two alike; [`matches`](Key::matches) is what lets
    /// a Tab from such a terminal fire a `ctrl+i` binding.
    pub fn parse(text: &str) -> Option<Key> {
        if text == "+" {
            return Some(Key::char('+'));
        }
        let mut modifiers = Modifiers::NONE;
        let mut parts: Vec<&str> = text.split('+').collect();
        // `ctrl++` is Ctrl and the plus key.
        if text.ends_with("++") {
            parts.truncate(parts.len() - 2);
            parts.push("+");
        }
        let (name, held) = parts.split_last()?;
        for modifier in held {
            match modifier.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers.ctrl = true,
                "alt" | "meta" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                "super" | "cmd" | "win" => modifiers.super_key = true,
                _ => return None,
            }
        }
        let mut chars = name.chars();
        let code = match (chars.next(), chars.next()) {
            // Shift with a letter is the capital letter, with Ctrl too
            // (`ctrl+shift+a`), as the key arrives. Shift with anything
            // else (`shift+1`) depends on the keyboard layout, and is not a
            // key name.
            (Some(c), None) if modifiers.shift => {
                if !c.is_alphabetic() {
                    return None;
                }
                modifiers.shift = false;
                KeyCode::Char(c.to_uppercase().next().unwrap_or(c))
            }
            // Ctrl with a letter of either case is the lower-case letter:
            // `ctrl+A` is Ctrl+A, and Ctrl+Shift+A is `ctrl+shift+a`.
            (Some(c), None) if modifiers.ctrl => KeyCode::Char(c.to_ascii_lowercase()),
            (Some(c), None) => KeyCode::Char(c),
            _ => match name.to_ascii_lowercase().as_str() {
                "enter" | "return" => KeyCode::Enter,
                "tab" if modifiers.shift => {
                    modifiers.shift = false;
                    KeyCode::BackTab
                }
                "tab" => KeyCode::Tab,
                "backtab" => KeyCode::BackTab,
                "backspace" => KeyCode::Backspace,
                "delete" | "del" => KeyCode::Delete,
                "insert" => KeyCode::Insert,
                "menu" => KeyCode::Menu,
                "shift" => KeyCode::Modifier(ModifierKey::Shift),
                "ctrl" | "control" => KeyCode::Modifier(ModifierKey::Ctrl),
                "alt" | "meta" => KeyCode::Modifier(ModifierKey::Alt),
                "super" | "cmd" | "win" => KeyCode::Modifier(ModifierKey::Super),
                "escape" | "esc" => KeyCode::Escape,
                "space" => KeyCode::Char(' '),
                // A list of key names is separated by commas too.
                "comma" => KeyCode::Char(','),
                // Shift with punctuation depends on the layout, as above.
                other if punctuation(other).is_some() && modifiers.shift => return None,
                other if punctuation(other).is_some() => KeyCode::Char(punctuation(other)?),
                "up" => KeyCode::Up,
                "down" => KeyCode::Down,
                "left" => KeyCode::Left,
                "right" => KeyCode::Right,
                "home" => KeyCode::Home,
                "end" => KeyCode::End,
                "pageup" => KeyCode::PageUp,
                "pagedown" => KeyCode::PageDown,
                other => match other.strip_prefix('f')?.parse().ok()? {
                    // The function keys terminals send (F25 to F35 with
                    // the kitty keyboard protocol).
                    n @ 1..=35 => KeyCode::F(n),
                    _ => return None,
                },
            },
        };
        Some(Key::with(code, modifiers))
    }

    /// This key as a terminal that tells every key apart reports it (the
    /// kitty keyboard protocol): it [`matches`](Key::matches) a binding for
    /// itself only. A [`Session`](crate::Session) with the protocol on
    /// reads keys so, and a test marks them to stand for such a terminal.
    #[must_use]
    pub const fn exact(self) -> Key {
        Key {
            exact: true,
            ..self
        }
    }

    /// Whether the key came from a terminal that tells every key apart.
    pub const fn is_exact(&self) -> bool {
        self.exact
    }

    /// This key as a legacy terminal sends it: Ctrl+I arrives as Tab,
    /// Ctrl+M as Enter, Ctrl+[ as Esc, Ctrl+\ ] ^ _ as Ctrl+4 to 7, Ctrl+@
    /// as Ctrl+Space, and Ctrl+Shift with a letter as Ctrl and the letter.
    /// Any other key arrives as itself. The result is not
    /// [`exact`](Key::exact).
    #[must_use]
    pub fn legacy(self) -> Key {
        let mut key = Key {
            exact: false,
            ..self
        };
        let KeyCode::Char(c) = key.code else {
            return key;
        };
        if !key.modifiers.ctrl {
            return key;
        }
        key.code = match c.to_ascii_lowercase() {
            'i' => KeyCode::Tab,
            'm' => KeyCode::Enter,
            '[' => KeyCode::Escape,
            '\\' => KeyCode::Char('4'),
            ']' => KeyCode::Char('5'),
            '^' => KeyCode::Char('6'),
            '_' => KeyCode::Char('7'),
            '@' => KeyCode::Char(' '),
            c => KeyCode::Char(c),
        };
        // Tab, Enter and Esc are bytes of their own, without Ctrl.
        if matches!(key.code, KeyCode::Tab | KeyCode::Enter | KeyCode::Escape) {
            key.modifiers.ctrl = false;
        }
        key
    }

    /// Whether this key, as read, fires a binding for `binding`. A key
    /// fires a binding for itself. One from a legacy terminal also fires a
    /// binding for any key that terminal sends alike (see
    /// [`legacy`](Key::legacy)): its Tab fires `tab` or `ctrl+i`; and its
    /// Ctrl+H, which some terminals send for Backspace, fires `ctrl+h` or
    /// `backspace`. An [`exact`](Key::exact) key fires only its own.
    pub fn matches(&self, binding: &Key) -> bool {
        if self == binding {
            return true;
        }
        if self.exact {
            return false;
        }
        if binding.legacy() == *self {
            return true;
        }
        binding.code == KeyCode::Backspace
            && !binding.modifiers.ctrl
            && self.code == KeyCode::Char('h')
            && self.modifiers
                == Modifiers {
                    ctrl: true,
                    ..binding.modifiers
                }
    }

    /// Whether this key fires a binding for any of `bindings`.
    pub fn matches_any<'a>(&self, bindings: impl IntoIterator<Item = &'a Key>) -> bool {
        bindings.into_iter().any(|binding| self.matches(binding))
    }

    /// Which of `sets` (each the keys of one binding) this key fires: the
    /// first that has it exactly, else the first it
    /// [`matches`](Key::matches). A Tab from a legacy terminal picks a
    /// `tab` binding over an earlier `ctrl+i` one.
    pub fn pick<'a>(&self, sets: impl IntoIterator<Item = &'a [Key]>) -> Option<usize> {
        let sets: Vec<&[Key]> = sets.into_iter().collect();
        sets.iter()
            .position(|keys| keys.contains(self))
            .or_else(|| sets.iter().position(|keys| self.matches_any(*keys)))
    }

    /// Ctrl+C: the event loop ends every component with
    /// [`Outcome::Interrupted`](crate::Outcome::Interrupted) on it.
    pub fn is_interrupt(&self) -> bool {
        self.modifiers.ctrl && self.code == KeyCode::Char('c')
    }
}

/// The character a punctuation key's name stands for: `equals` `=`,
/// `minus` (or `dash`) `-`, `plus` `+`, `underscore` `_`, `slash` `/`,
/// `backslash` `\`, `period` (or `dot`) `.`, `semicolon` `;`, `colon` `:`,
/// `quote` (or `apostrophe`) `'`, `doublequote` `"`, `backtick` (or
/// `grave`) `` ` ``, `tilde` `~`, `bracketleft` `[`, `bracketright` `]`,
/// `braceleft` `{`, `braceright` `}`, `parenleft` `(`, `parenright` `)`,
/// `lt` (or `less`) `<`, `gt` (or `greater`) `>`, `question` `?`, `exclam`
/// (or `bang`) `!`, `at` `@`, `hash` `#`, `dollar` `$`, `percent` `%`,
/// `caret` `^`, `ampersand` `&`, `asterisk` (or `star`) `*`, `pipe` `|`,
/// and `comma` `,`. Lower case; [`Key::parse`] takes any case.
///
/// ```
/// use rich_interact::punctuation;
/// use rich_interact::Key;
///
/// assert_eq!(punctuation("equals"), Some('='));
/// assert_eq!(Key::parse("ctrl+minus"), Some(Key::ctrl('-')));
/// assert_eq!(Key::parse("question").unwrap().to_string(), "?");
/// ```
pub fn punctuation(name: &str) -> Option<char> {
    Some(match name {
        "equals" => '=',
        "minus" | "dash" => '-',
        "plus" => '+',
        "underscore" => '_',
        "slash" => '/',
        "backslash" => '\\',
        "period" | "dot" => '.',
        "comma" => ',',
        "semicolon" => ';',
        "colon" => ':',
        "quote" | "apostrophe" => '\'',
        "doublequote" => '"',
        "backtick" | "grave" => '`',
        "tilde" => '~',
        "bracketleft" => '[',
        "bracketright" => ']',
        "braceleft" => '{',
        "braceright" => '}',
        "parenleft" => '(',
        "parenright" => ')',
        "lt" | "less" => '<',
        "gt" | "greater" => '>',
        "question" => '?',
        "exclam" | "bang" => '!',
        "at" => '@',
        "hash" => '#',
        "dollar" => '$',
        "percent" => '%',
        "caret" => '^',
        "ampersand" => '&',
        "asterisk" | "star" => '*',
        "pipe" => '|',
        _ => return None,
    })
}

impl fmt::Display for Key {
    /// The key's canonical name: modifiers in the order `ctrl+`, `alt+`,
    /// `shift+`, `super+`, then the key, lower case. [`Key::parse`] reads
    /// it back to the same key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.modifiers.ctrl {
            f.write_str("ctrl+")?;
        }
        if self.modifiers.alt {
            f.write_str("alt+")?;
        }
        // Shift+Tab is written as it is parsed and documented: `shift+tab`,
        // and so is Ctrl with a capital letter: `ctrl+shift+a`.
        let capital =
            matches!(self.code, KeyCode::Char(c) if self.modifiers.ctrl && c.is_ascii_uppercase());
        if self.modifiers.shift || self.code == KeyCode::BackTab || capital {
            f.write_str("shift+")?;
        }
        if self.modifiers.super_key {
            f.write_str("super+")?;
        }
        // Spelled out, never through `Debug`: a renamed variant must not
        // change a written name.
        let name = match self.code {
            KeyCode::Char(' ') => "space",
            KeyCode::Char(c) if capital => return write!(f, "{}", c.to_ascii_lowercase()),
            KeyCode::Char(c) => return write!(f, "{c}"),
            KeyCode::F(n) => return write!(f, "f{n}"),
            KeyCode::Enter => "enter",
            KeyCode::Tab | KeyCode::BackTab => "tab",
            KeyCode::Backspace => "backspace",
            KeyCode::Delete => "delete",
            KeyCode::Insert => "insert",
            KeyCode::Escape => "escape",
            KeyCode::Up => "up",
            KeyCode::Down => "down",
            KeyCode::Left => "left",
            KeyCode::Right => "right",
            KeyCode::Home => "home",
            KeyCode::End => "end",
            KeyCode::PageUp => "pageup",
            KeyCode::PageDown => "pagedown",
            KeyCode::Menu => "menu",
            KeyCode::Modifier(ModifierKey::Shift) => "shift",
            KeyCode::Modifier(ModifierKey::Ctrl) => "ctrl",
            KeyCode::Modifier(ModifierKey::Alt) => "alt",
            KeyCode::Modifier(ModifierKey::Super) => "super",
        };
        f.write_str(name)
    }
}

/// A mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Button {
    /// The left (primary) button.
    Left,
    /// The right (secondary) button.
    Right,
    /// The middle button (the wheel pressed).
    Middle,
}

/// What the mouse did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MouseKind {
    /// A button went down.
    Down(Button),
    /// A button went up.
    Up(Button),
    /// The pointer moved with a button down.
    Drag(Button),
    /// The pointer moved with no button down (reported only with motion
    /// tracking on).
    Moved,
    /// The wheel turned up (away from the user).
    ScrollUp,
    /// The wheel turned down.
    ScrollDown,
}

/// A mouse event, at a column and row (0-based). The event loop reports
/// them to a component relative to the top left of its own view (#476), so
/// row 0 is the view's first line wherever the view is on screen.
///
/// Built with [`Mouse::new`] (or [`Mouse::from_pixels`]) and the setters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Mouse {
    /// What the mouse did.
    pub kind: MouseKind,
    /// The column, 0-based.
    pub column: u16,
    /// The row, 0-based.
    pub row: u16,
    /// The modifiers held.
    pub modifiers: Modifiers,
    /// Where in its cell the pointer was, from a terminal that reports the
    /// mouse in pixels (SGR-Pixels, mode 1016; #819); `None` from one that
    /// reports cells. It is relative to the cell, not the screen, so it
    /// stays right however the column and row are moved into a view's or
    /// a node's own coordinates. [`precise`](Self::precise) reads it.
    pub pixel: Option<Subcell>,
}

/// Where in a cell a pixel-precise mouse event was ([`Mouse::pixel`]): the
/// pixel's offset from the cell's top left corner, and the cell's size in
/// pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Subcell {
    /// Pixels from the cell's left edge, below [`width`](Self::width).
    pub x: u16,
    /// Pixels from the cell's top edge, below [`height`](Self::height).
    pub y: u16,
    /// The cell's width in pixels, never 0.
    pub width: u16,
    /// The cell's height in pixels, never 0.
    pub height: u16,
}

impl Mouse {
    /// A mouse event at a column and row, with no modifier and no pixel.
    pub const fn new(kind: MouseKind, column: u16, row: u16) -> Mouse {
        Mouse {
            kind,
            column,
            row,
            modifiers: Modifiers::NONE,
            pixel: None,
        }
    }

    /// This event with another kind.
    #[must_use]
    pub const fn kind(mut self, kind: MouseKind) -> Mouse {
        self.kind = kind;
        self
    }

    /// This event at another column.
    #[must_use]
    pub const fn column(mut self, column: u16) -> Mouse {
        self.column = column;
        self
    }

    /// This event at another row.
    #[must_use]
    pub const fn row(mut self, row: u16) -> Mouse {
        self.row = row;
        self
    }

    /// This event with these modifiers held.
    #[must_use]
    pub const fn modifiers(mut self, modifiers: Modifiers) -> Mouse {
        self.modifiers = modifiers;
        self
    }

    /// This event with this place in its cell ([`Mouse::pixel`]).
    #[must_use]
    pub const fn pixel(mut self, pixel: Option<Subcell>) -> Mouse {
        self.pixel = pixel;
        self
    }

    /// A mouse event a terminal reported in pixels (SGR-Pixels, mode
    /// 1016): `x` and `y` from the screen's top left, 0-based, in cells of
    /// `cell` pixels (width, height). `None` for a cell size of 0.
    ///
    /// ```
    /// use rich_interact::{Mouse, MouseKind, Button, Subcell};
    ///
    /// // 10 by 20 pixel cells: pixel (25, 47) is in column 2, row 2.
    /// let mouse = Mouse::from_pixels(MouseKind::Down(Button::Left), 25, 47, (10, 20)).unwrap();
    /// assert_eq!((mouse.column, mouse.row), (2, 2));
    /// assert_eq!(mouse.pixel, Some(Subcell { x: 5, y: 7, width: 10, height: 20 }));
    /// let (column, row) = mouse.precise();
    /// assert_eq!(format!("{column:.2} {row:.2}"), "2.50 2.35");
    /// ```
    pub fn from_pixels(kind: MouseKind, x: u32, y: u32, cell: (u16, u16)) -> Option<Mouse> {
        let (width, height) = cell;
        if width == 0 || height == 0 {
            return None;
        }
        let (w, h) = (u32::from(width), u32::from(height));
        let cells = |at: u32, size: u32| u16::try_from(at / size).unwrap_or(u16::MAX);
        Some(Mouse {
            pixel: Some(Subcell {
                x: (x % w) as u16,
                y: (y % h) as u16,
                width,
                height,
            }),
            ..Mouse::new(kind, cells(x, w), cells(y, h))
        })
    }

    /// Where the pointer was, in fractional cells (column, row) of the
    /// same coordinates as [`column`](Self::column) and [`row`](Self::row):
    /// to the pixel from a pixel-precise terminal, else the cell's centre
    /// (`column + 0.5`, `row + 0.5`).
    ///
    /// ```
    /// use rich_interact::{Mouse, MouseKind};
    ///
    /// assert_eq!(Mouse::new(MouseKind::Moved, 3, 1).precise(), (3.5, 1.5));
    /// ```
    pub fn precise(&self) -> (f32, f32) {
        match self.pixel {
            Some(p) if p.width > 0 && p.height > 0 => (
                f32::from(self.column) + f32::from(p.x) / f32::from(p.width),
                f32::from(self.row) + f32::from(p.y) / f32::from(p.height),
            ),
            _ => (f32::from(self.column) + 0.5, f32::from(self.row) + 0.5),
        }
    }

    /// The same event read as a pixel report: a terminal with mode 1016 on
    /// sends pixels where the column and row are, and a library that
    /// parses SGR mouse reports (crossterm, termion, termwiz) reads them
    /// as cells. `None` for a cell size of 0.
    pub fn reread_as_pixels(self, cell: (u16, u16)) -> Option<Mouse> {
        Mouse::from_pixels(self.kind, u32::from(self.column), u32::from(self.row), cell).map(
            |read| Mouse {
                modifiers: self.modifiers,
                ..read
            },
        )
    }

    /// A press of the left button: the start of a click.
    pub fn is_click(&self) -> bool {
        self.kind == MouseKind::Down(Button::Left)
    }
}

/// One input event.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// A key pressed, or held down long enough to repeat.
    Key(Key),
    /// A key let go. Terminals report it with the kitty keyboard protocol
    /// on (see [`SessionOptions::legacy_keys`](crate::SessionOptions)), and
    /// the Windows console always. Nothing binds it: a component that wants
    /// it matches it itself.
    KeyUp(Key),
    /// The mouse: a button, a drag, a move or the wheel.
    Mouse(Mouse),
    /// The terminal is now this size.
    Resize {
        /// The width in cells.
        columns: u16,
        /// The height in cells.
        rows: u16,
    },
    /// Text pasted with bracketed paste on.
    Paste(String),
    /// A component's tick interval passed (see
    /// [`Component::tick`](crate::Component::tick)).
    Tick,
    /// A command the component handed the terminal to (with
    /// [`Flow::Handoff`](crate::Flow::Handoff)) exited with this code
    /// (`None`: killed by a signal).
    Returned(Option<i32>),
    /// The left button went down on a hyperlink (an OSC 8 region: a
    /// [`Style`](rich::Style) with a link) in the component's view (#476).
    /// Delivered instead of the [`Event::Mouse`]; what to do with the URL
    /// (open it, print it, ignore it) is the component's or its caller's
    /// choice, never the event loop's.
    Link(String),
}

impl Event {
    /// The key, when this is a key press.
    pub fn key(&self) -> Option<Key> {
        match self {
            Event::Key(key) => Some(*key),
            _ => None,
        }
    }
}

impl Event {
    /// The mouse event, when this is one.
    pub fn mouse(&self) -> Option<Mouse> {
        match self {
            Event::Mouse(mouse) => Some(*mouse),
            _ => None,
        }
    }
}

impl From<Key> for Event {
    fn from(key: Key) -> Event {
        Event::Key(key)
    }
}

/// The mouse button held down, for a library that does not say which
/// button a release or a drag is of: termion names the button only when it
/// is pressed, and termwiz reports which buttons are down rather than what
/// changed. Keep one per terminal, and pass it to each translation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HeldButton(Option<Button>);

impl HeldButton {
    /// The button down, if any.
    #[allow(dead_code)]
    pub(crate) fn get(self) -> Option<Button> {
        self.0
    }
}

/// A character as it arrives from a terminal: a control character is the
/// key that sends it (Enter, Tab, Esc, Backspace, or Ctrl with a letter,
/// with Space for NUL and with 4 to 7 for the four after Esc). Any other
/// character is itself.
#[cfg(any(unix, feature = "termwiz"))]
fn char_key(c: char, mut modifiers: Modifiers) -> Key {
    let code = match c {
        '\r' | '\n' => KeyCode::Enter,
        '\t' => KeyCode::Tab,
        '\x1b' => KeyCode::Escape,
        '\x7f' => KeyCode::Backspace,
        '\0' => {
            modifiers.ctrl = true;
            KeyCode::Char(' ')
        }
        '\x01'..='\x1a' => {
            modifiers.ctrl = true;
            KeyCode::Char((c as u8 - 1 + b'a') as char)
        }
        '\x1c'..='\x1f' => {
            modifiers.ctrl = true;
            KeyCode::Char((c as u8 - 0x1c + b'4') as char)
        }
        c => KeyCode::Char(c),
    };
    Key::with(code, modifiers)
}

/// The keys in `bytes` as a legacy terminal sends them (before the kitty
/// keyboard protocol is pushed): characters, control characters, Alt with
/// a character (Esc before it), and the cursor, editing and function keys
/// as xterm's `CSI` and `SS3` sequences, with xterm's modifiers. A
/// sequence it does not know, or one cut short at the end, is dropped.
/// For bytes read before the library's reader opened (keys typed while the
/// session waited for the terminal's answer).
#[cfg(unix)]
pub(crate) fn from_legacy_bytes(bytes: &[u8]) -> Vec<Event> {
    let text = String::from_utf8_lossy(bytes);
    let chars: Vec<char> = text.chars().collect();
    let mut events = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c != '\x1b' {
            events.push(Event::Key(char_key(c, Modifiers::NONE)));
            at += 1;
            continue;
        }
        match chars.get(at + 1) {
            None | Some('\x1b') => {
                events.push(Event::Key(Key::new(KeyCode::Escape)));
                at += 1;
            }
            Some('[') => {
                let start = at + 2;
                let mut end = start;
                while chars
                    .get(end)
                    .is_some_and(|c| ('\x20'..='\x3f').contains(c))
                {
                    end += 1;
                }
                let Some(&last) = chars.get(end) else {
                    break;
                };
                let parameters: String = chars[start..end].iter().collect();
                if let Some(key) = csi_key(&parameters, last) {
                    events.push(Event::Key(key));
                }
                at = end + 1;
            }
            Some('O') if at + 2 < chars.len() => {
                if let Some(key) = csi_key("", chars[at + 2]) {
                    events.push(Event::Key(key));
                }
                at += 3;
            }
            Some(&c) => {
                events.push(Event::Key(char_key(c, Modifiers::ALT)));
                at += 2;
            }
        }
    }
    events
}

/// The key a legacy `CSI <parameters> <last>` (or `SS3 <last>`) sequence
/// stands for, with xterm's modifiers (`1;5A` is Ctrl+↑).
#[cfg(unix)]
fn csi_key(parameters: &str, last: char) -> Option<Key> {
    let mut parts = parameters.split(';');
    let first = parts.next().unwrap_or("");
    let modifiers = match parts.next().map(str::parse::<u8>) {
        Some(Ok(code)) => {
            let bits = code.saturating_sub(1);
            Modifiers::NONE
                .shift(bits & 1 != 0)
                .alt(bits & 2 != 0)
                .ctrl(bits & 4 != 0)
        }
        Some(Err(_)) => return None,
        None => Modifiers::NONE,
    };
    let code = match last {
        'A' => KeyCode::Up,
        'B' => KeyCode::Down,
        'C' => KeyCode::Right,
        'D' => KeyCode::Left,
        'H' => KeyCode::Home,
        'F' => KeyCode::End,
        'P'..='S' => KeyCode::F(1 + (last as u8 - b'P')),
        'Z' => return Some(Key::new(KeyCode::BackTab)),
        '~' => match first.parse::<u8>().ok()? {
            1 | 7 => KeyCode::Home,
            2 => KeyCode::Insert,
            3 => KeyCode::Delete,
            4 | 8 => KeyCode::End,
            5 => KeyCode::PageUp,
            6 => KeyCode::PageDown,
            n @ 11..=15 => KeyCode::F(n - 10),
            n @ 17..=21 => KeyCode::F(n - 11),
            n @ 23..=24 => KeyCode::F(n - 12),
            _ => return None,
        },
        _ => return None,
    };
    Some(Key::with(code, modifiers))
}

#[cfg(not(target_arch = "wasm32"))]
fn modifiers(state: crossterm::event::KeyModifiers) -> Modifiers {
    use crossterm::event::KeyModifiers as M;
    Modifiers::NONE
        .shift(state.contains(M::SHIFT))
        .ctrl(state.contains(M::CONTROL))
        .alt(state.contains(M::ALT))
}

#[cfg(not(target_arch = "wasm32"))]
fn button(button: crossterm::event::MouseButton) -> Button {
    use crossterm::event::MouseButton as B;
    match button {
        B::Left => Button::Left,
        B::Right => Button::Right,
        B::Middle => Button::Middle,
    }
}

/// Translate a crossterm event, for a loop of your own that reads the
/// terminal with crossterm (or with ratatui, which re-exports it), in its
/// legacy mode: keys may be others the terminal sends alike (see
/// [`Key::matches`]). With the kitty protocol pushed, use
/// [`from_crossterm_kitty`]. Repeats arrive as presses, releases as
/// [`Event::KeyUp`]; focus changes are dropped.
///
/// Behind the opt-in `crossterm` feature, which follows crossterm 0.29: a
/// crossterm minor is an rs-rich-interact major for this function only.
#[cfg(all(feature = "crossterm", not(target_arch = "wasm32")))]
#[cfg_attr(docsrs, doc(cfg(feature = "crossterm")))]
pub fn from_crossterm(event: crossterm::event::Event) -> Option<Event> {
    translate(event, false)
}

/// [`from_crossterm`] for a terminal with the kitty keyboard protocol
/// pushed (`PushKeyboardEnhancementFlags` with at least
/// `DISAMBIGUATE_ESCAPE_CODES`): every key is [`exact`](Key::exact).
///
/// Behind the opt-in `crossterm` feature, as [`from_crossterm`].
#[cfg(all(feature = "crossterm", not(target_arch = "wasm32")))]
#[cfg_attr(docsrs, doc(cfg(feature = "crossterm")))]
pub fn from_crossterm_kitty(event: crossterm::event::Event) -> Option<Event> {
    translate(event, true)
}

/// The session's own translation of crossterm's events (`exact` with the
/// kitty keyboard protocol pushed).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn translate(event: crossterm::event::Event, exact: bool) -> Option<Event> {
    use crossterm::event::{
        Event as E, KeyCode as K, KeyEventKind, KeyModifiers as M, MouseEventKind as MK,
    };
    Some(match event {
        E::Key(key) if matches!(key.code, crossterm::event::KeyCode::Modifier(_)) => {
            use crossterm::event::{KeyCode as K, ModifierKeyCode as MK};
            let K::Modifier(which) = key.code else {
                return None;
            };
            let code = KeyCode::Modifier(match which {
                MK::LeftShift | MK::RightShift => ModifierKey::Shift,
                MK::LeftControl | MK::RightControl => ModifierKey::Ctrl,
                MK::LeftAlt | MK::RightAlt | MK::LeftMeta | MK::RightMeta => ModifierKey::Alt,
                MK::LeftSuper | MK::RightSuper => ModifierKey::Super,
                _ => return None,
            });
            // The key itself, not the modifiers it leaves held.
            let mut read = Key::new(code);
            read.exact = exact;
            if key.kind == KeyEventKind::Release {
                Event::KeyUp(read)
            } else {
                Event::Key(read)
            }
        }
        E::Key(key) => {
            // Super and Hyper, which only the kitty protocol reports, are
            // not modifiers here: Super+A is not A.
            if key.modifiers.intersects(M::SUPER | M::HYPER) {
                return None;
            }
            let mut held = modifiers(key.modifiers);
            held.alt |= key.modifiers.contains(M::META);
            let code = match key.code {
                K::Char(c) => {
                    // An upper-case letter already says Shift; the kitty
                    // protocol sends Ctrl+Shift+A as Shift and `a`.
                    if held.shift && c.is_ascii_lowercase() {
                        held.shift = false;
                        KeyCode::Char(c.to_ascii_uppercase())
                    } else {
                        if c.is_uppercase() {
                            held.shift = false;
                        }
                        KeyCode::Char(c)
                    }
                }
                K::Enter => KeyCode::Enter,
                K::Tab => KeyCode::Tab,
                K::BackTab => {
                    held.shift = false;
                    KeyCode::BackTab
                }
                K::Backspace => KeyCode::Backspace,
                K::Delete => KeyCode::Delete,
                K::Insert => KeyCode::Insert,
                K::Esc => KeyCode::Escape,
                K::Up => KeyCode::Up,
                K::Down => KeyCode::Down,
                K::Left => KeyCode::Left,
                K::Right => KeyCode::Right,
                K::Home => KeyCode::Home,
                K::End => KeyCode::End,
                K::PageUp => KeyCode::PageUp,
                K::PageDown => KeyCode::PageDown,
                K::F(n) => KeyCode::F(n),
                K::Menu => KeyCode::Menu,
                _ => return None,
            };
            let mut read = Key::with(code, held);
            read.exact = exact;
            if key.kind == KeyEventKind::Release {
                Event::KeyUp(read)
            } else {
                Event::Key(read)
            }
        }
        E::Mouse(mouse) => Event::Mouse(
            Mouse::new(
                match mouse.kind {
                    MK::Down(b) => MouseKind::Down(button(b)),
                    MK::Up(b) => MouseKind::Up(button(b)),
                    MK::Drag(b) => MouseKind::Drag(button(b)),
                    MK::Moved => MouseKind::Moved,
                    MK::ScrollUp => MouseKind::ScrollUp,
                    MK::ScrollDown => MouseKind::ScrollDown,
                    _ => return None,
                },
                mouse.column,
                mouse.row,
            )
            .modifiers(modifiers(mouse.modifiers)),
        ),
        E::Resize(columns, rows) => Event::Resize { columns, rows },
        E::Paste(text) => Event::Paste(text),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The session's translation, as the `crossterm` feature's functions
    /// give it.
    #[cfg(not(target_arch = "wasm32"))]
    fn from_crossterm(event: crossterm::event::Event) -> Option<Event> {
        translate(event, false)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn from_crossterm_kitty(event: crossterm::event::Event) -> Option<Event> {
        translate(event, true)
    }

    #[cfg(unix)]
    #[test]
    fn reads_legacy_bytes() {
        let keys = |bytes: &[u8]| -> Vec<String> {
            from_legacy_bytes(bytes)
                .into_iter()
                .map(|event| event.key().expect("a key").to_string())
                .collect()
        };
        assert_eq!(
            keys(b"qA \r\t\x7f\x03"),
            ["q", "A", "space", "enter", "tab", "backspace", "ctrl+c"]
        );
        assert_eq!(
            keys(b"\x1b[A\x1b[1;5C\x1bOP\x1b[5~\x1b[15~\x1b[Z"),
            ["up", "ctrl+right", "f1", "pageup", "f5", "shift+tab"]
        );
        assert_eq!(keys("\x1bxé\x1b".as_bytes()), ["alt+x", "é", "escape"]);
        // Unknown, and cut short: dropped.
        assert_eq!(keys(b"a\x1b[99q b\x1b[1;"), ["a", "space", "b"]);
    }

    #[test]
    fn parses_key_names() {
        assert_eq!(Key::parse("enter"), Some(Key::new(KeyCode::Enter)));
        assert_eq!(Key::parse("Ctrl+C"), Some(Key::ctrl('c')));
        assert!(Key::parse("ctrl+c").unwrap().is_interrupt());
        assert_eq!(Key::parse("shift+tab"), Some(Key::new(KeyCode::BackTab)));
        assert_eq!(Key::parse("f12"), Some(Key::new(KeyCode::F(12))));
        assert_eq!(Key::parse("space"), Some(Key::char(' ')));
        assert_eq!(Key::parse("comma"), Some(Key::char(',')));
        assert_eq!(Key::parse("ctrl+comma"), Some(Key::ctrl(',')));
        assert_eq!(Key::parse("x"), Some(Key::char('x')));
        assert_eq!(Key::parse("ctrl++").unwrap().code, KeyCode::Char('+'));
        assert_eq!(Key::parse("+"), Some(Key::char('+')));
        assert_eq!(Key::parse("hyper+x"), None);
        assert_eq!(Key::parse("fx"), None);
    }

    #[test]
    fn punctuation_keys_have_names() {
        for (name, c) in [
            ("equals", '='),
            ("minus", '-'),
            ("plus", '+'),
            ("underscore", '_'),
            ("slash", '/'),
            ("backslash", '\\'),
            ("period", '.'),
            ("dot", '.'),
            ("semicolon", ';'),
            ("colon", ':'),
            ("quote", '\''),
            ("backtick", '`'),
            ("tilde", '~'),
            ("bracketleft", '['),
            ("bracketright", ']'),
            ("lt", '<'),
            ("gt", '>'),
            ("question", '?'),
        ] {
            assert_eq!(Key::parse(name), Some(Key::char(c)), "{name}");
            // Shown as the character it names.
            assert_eq!(Key::parse(name).unwrap().to_string(), c.to_string());
        }
        assert_eq!(Key::parse("Ctrl+Equals"), Some(Key::ctrl('=')));
        let alt = Modifiers {
            alt: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            Key::parse("alt+slash"),
            Some(Key::with(KeyCode::Char('/'), alt))
        );
        // Shift with punctuation is a layout's, not a key name.
        assert_eq!(Key::parse("shift+minus"), None);
    }

    #[test]
    fn the_menu_key_has_a_name() {
        assert_eq!(Key::parse("menu"), Some(Key::new(KeyCode::Menu)));
        assert_eq!(Key::parse("Menu").unwrap().to_string(), "menu");
        assert_eq!(Key::parse("shift+menu").unwrap().to_string(), "shift+menu");
    }

    fn key(name: &str) -> Key {
        Key::parse(name).expect("a key name")
    }

    #[test]
    fn names_are_the_keys_terminals_send() {
        // Shift and a letter is the capital letter, with Ctrl too.
        assert_eq!(Key::parse("shift+a"), Some(Key::char('A')));
        assert_eq!(Key::parse("alt+shift+a"), Key::parse("alt+A"));
        assert_eq!(
            Key::parse("ctrl+shift+a"),
            Some(Key::with(KeyCode::Char('A'), Modifiers::CTRL))
        );
        assert_eq!(Key::parse("ctrl+A"), Some(Key::ctrl('a')));
        // Shift with a symbol depends on the layout.
        assert_eq!(Key::parse("shift+1"), None);
        // A name means the key, even where a legacy terminal sends another.
        assert_eq!(Key::parse("ctrl+i"), Some(Key::ctrl('i')));
        assert_eq!(Key::parse("ctrl+m"), Some(Key::ctrl('m')));
        assert_eq!(Key::parse("ctrl+["), Some(Key::ctrl('[')));
        assert_eq!(Key::parse("ctrl+]"), Some(Key::ctrl(']')));
        assert_eq!(Key::parse("ctrl+@"), Some(Key::ctrl('@')));
        assert_eq!(Key::parse("ctrl+h"), Some(Key::ctrl('h')));
        // ... and a key from a legacy terminal fires the bindings of every
        // key it could be.
        assert!(key("tab").matches(&key("ctrl+i")));
        assert!(key("enter").matches(&key("ctrl+m")));
        assert!(key("esc").matches(&key("ctrl+[")));
        assert!(Key::ctrl('5').matches(&key("ctrl+]")));
        assert!(key("ctrl+space").matches(&key("ctrl+@")));
        assert!(key("ctrl+a").matches(&key("ctrl+shift+a")));
        // Function keys terminals have.
        assert_eq!(Key::parse("f24"), Some(Key::new(KeyCode::F(24))));
        assert_eq!(Key::parse("f0"), None);
        assert_eq!(Key::parse("f99"), None);
    }

    #[test]
    fn legacy_keys_match_every_key_they_could_be() {
        // What a legacy terminal sends for each name.
        for (name, sent) in [
            ("ctrl+i", "tab"),
            ("ctrl+m", "enter"),
            ("ctrl+[", "esc"),
            ("ctrl+\\", "ctrl+4"),
            ("ctrl+]", "ctrl+5"),
            ("ctrl+^", "ctrl+6"),
            ("ctrl+_", "ctrl+7"),
            ("ctrl+@", "ctrl+space"),
            ("alt+ctrl+i", "alt+tab"),
            ("ctrl+shift+a", "ctrl+a"),
            ("ctrl+h", "ctrl+h"),
            ("tab", "tab"),
            ("f5", "f5"),
        ] {
            assert_eq!(key(name).legacy(), key(sent), "{name}");
            // Its bytes fire a binding for the name and for what was sent.
            assert!(key(sent).matches(&key(name)), "{sent} fires {name}");
            assert!(key(sent).matches(&key(sent)), "{sent} fires {sent}");
        }
        // Some terminals send Ctrl+H for Backspace; Backspace is only itself.
        assert!(key("ctrl+h").matches(&key("backspace")));
        assert!(key("alt+ctrl+h").matches(&key("alt+backspace")));
        assert!(!key("backspace").matches(&key("ctrl+h")));
        // Keys that send bytes of their own never match each other.
        assert!(!key("ctrl+i").matches(&key("tab")));
        assert!(!key("tab").matches(&key("ctrl+j")));
        assert!(!key("ctrl+a").matches(&key("ctrl+b")));
        assert!(key("tab").matches_any(&keys(&["x", "ctrl+i"])));
    }

    fn keys(names: &[&str]) -> Vec<Key> {
        names.iter().map(|name| key(name)).collect()
    }

    #[test]
    fn exact_keys_match_only_themselves() {
        assert!(key("tab").exact().matches(&key("tab")));
        assert!(!key("tab").exact().matches(&key("ctrl+i")));
        assert!(key("ctrl+i").exact().matches(&key("ctrl+i")));
        assert!(!key("ctrl+i").exact().matches(&key("tab")));
        assert!(!key("enter").exact().matches(&key("ctrl+m")));
        assert!(!key("esc").exact().matches(&key("ctrl+[")));
        assert!(!key("ctrl+h").exact().matches(&key("backspace")));
        assert!(!key("ctrl+a").exact().matches(&key("ctrl+shift+a")));
        // How a key was read is not part of what it is.
        assert_eq!(key("tab").exact(), key("tab"));
        assert!(key("tab").exact().is_exact());
        assert!(!key("tab").exact().legacy().is_exact());
        let mut set = std::collections::HashSet::new();
        set.insert(key("q").exact());
        assert!(set.contains(&key("q")));
    }

    #[test]
    fn an_exact_name_wins_over_a_key_it_could_be() {
        let bindings = [keys(&["ctrl+i"]), keys(&["x", "tab"])];
        let sets = || bindings.iter().map(Vec::as_slice);
        assert_eq!(key("tab").pick(sets()), Some(1));
        assert_eq!(key("tab").exact().pick(sets()), Some(1));
        assert_eq!(key("ctrl+i").pick(sets()), Some(0));
        let only = [keys(&["ctrl+i"])];
        assert_eq!(key("tab").pick(only.iter().map(Vec::as_slice)), Some(0));
        assert_eq!(
            key("tab").exact().pick(only.iter().map(Vec::as_slice)),
            None
        );
    }

    #[test]
    fn keys_display_as_they_parse() {
        for name in [
            "ctrl+c",
            "enter",
            "pagedown",
            "space",
            "f3",
            "alt+x",
            "ctrl+i",
            "ctrl+[",
            "ctrl+shift+a",
            "shift+tab",
            "A",
        ] {
            assert_eq!(key(name).to_string(), name);
        }
    }

    #[test]
    fn translates_crossterm_events() {
        use crossterm::event::{Event as E, KeyCode as K, KeyEvent, KeyModifiers as M};
        let press = E::Key(KeyEvent::new(K::Char('c'), M::CONTROL));
        assert_eq!(from_crossterm(press), Some(Event::Key(Key::ctrl('c'))));
        let upper = E::Key(KeyEvent::new(K::Char('A'), M::SHIFT));
        assert_eq!(from_crossterm(upper), Some(Event::Key(Key::char('A'))));
        assert_eq!(
            from_crossterm(E::Resize(80, 24)),
            Some(Event::Resize {
                columns: 80,
                rows: 24
            })
        );
    }

    #[test]
    fn releases_and_repeats_from_crossterm() {
        use crossterm::event::{
            Event as E, KeyCode as K, KeyEvent, KeyEventKind, KeyModifiers as M,
        };
        let with = |code, modifiers, kind| {
            let mut event = KeyEvent::new(code, modifiers);
            event.kind = kind;
            E::Key(event)
        };
        let release = with(K::Char('q'), M::NONE, KeyEventKind::Release);
        assert_eq!(from_crossterm(release), Some(Event::KeyUp(Key::char('q'))));
        let repeat = with(K::Down, M::NONE, KeyEventKind::Repeat);
        assert_eq!(
            from_crossterm(repeat),
            Some(Event::Key(Key::new(KeyCode::Down)))
        );
        // Released, the key is read as pressed: exact with the protocol.
        let up = with(K::Tab, M::NONE, KeyEventKind::Release);
        let Some(Event::KeyUp(tab)) = from_crossterm_kitty(up) else {
            panic!("a release");
        };
        assert!(tab.is_exact());
    }

    #[test]
    fn kitty_keys_from_crossterm_are_exact() {
        use crossterm::event::{Event as E, KeyCode as K, KeyEvent, KeyModifiers as M};
        let read =
            |code, modifiers| match from_crossterm_kitty(E::Key(KeyEvent::new(code, modifiers))) {
                Some(Event::Key(key)) => Some(key),
                _ => None,
            };
        let ctrl_i = read(K::Char('i'), M::CONTROL).unwrap();
        assert!(ctrl_i.is_exact() && ctrl_i.matches(&key("ctrl+i")));
        let tab = read(K::Tab, M::NONE).unwrap();
        assert!(tab.matches(&key("tab")) && !tab.matches(&key("ctrl+i")));
        // Ctrl+Shift+A arrives as Shift and `a`: the name is ctrl+shift+a.
        assert_eq!(
            read(K::Char('a'), M::CONTROL | M::SHIFT),
            Key::parse("ctrl+shift+a")
        );
        // Super is not a modifier here, so Super+A is not A.
        assert_eq!(read(K::Char('a'), M::SUPER), None);
        // The legacy translation leaves the same keys ambiguous.
        let Some(Event::Key(legacy_tab)) = from_crossterm(E::Key(KeyEvent::new(K::Tab, M::NONE)))
        else {
            panic!("a key");
        };
        assert!(!legacy_tab.is_exact() && legacy_tab.matches(&key("ctrl+i")));
    }
}
