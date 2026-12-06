//! Positioned drawing: render any rich renderable into a rectangle of the
//! terminal, and write only the cells that changed.
//!
//! A [`Surface`] keeps a [`Screen`] of cells between frames. Each
//! [`draw`](Surface::draw) hands a [`Drawing`] to a closure that renders
//! into rectangles of it; the surface then writes what changed inside those
//! rectangles and nothing else, so a clock ticking in one corner sends a few
//! bytes rather than the whole screen. It is the drawing half of
//! `rs-rich-intuituive`, which builds on the same [`Screen`] and [`Painter`],
//! without the widget tree or the event loop: input stays yours.
//!
//! ```
//! use rich::Text;
//! use rich_ext::surface::{Rect, Surface};
//!
//! let mut surface = Surface::new(Vec::new(), 20, 2);
//! surface
//!     .draw(|s| {
//!         s.render(Rect::new(0, 0, 20, 1), &Text::new("tick 1"));
//!     })
//!     .unwrap();
//! surface.writer_mut().clear();
//! surface
//!     .draw(|s| {
//!         s.render(Rect::new(0, 0, 20, 1), &Text::new("tick 2"));
//!     })
//!     .unwrap();
//! // One cell changed: move there and write it.
//! let out = String::from_utf8(surface.writer().clone()).unwrap();
//! assert_eq!(out, "\x1b[1;6H\x1b[0m2");
//! ```
//!
//! The surface fills the terminal on the alternate screen
//! ([`Viewport::Fullscreen`], the default), or takes a fixed number of rows
//! below the cursor and leaves the scrollback alone ([`Viewport::Inline`]).
//! A [`resize`](Surface::resize) keeps what was drawn and writes everything
//! once. Graphics (micro assets drawn with Kitty, iTerm2 or Sixel) come
//! through a [`PlacementSource`], as they do for [`frame`](crate::frame)s.
//!
//! [`Screen::write_premeasured`] is a separate import of an externally
//! measured grid, preserving opaque text and supplied occupied columns.
//! It does not change [`Draw`]'s native parity contract. Imported painting
//! supports owned fullscreen terminals only (DECAWM/CUP, autowrap enabled
//! between paints); inline input returns an error. Surface retries wrap
//! restoration after writer failures and restores it on finish/drop.
//! A bare [`Painter`] only constructs bytes: its caller owns writing,
//! flushing and terminal restoration after errors and panics.

mod screen;

use std::io::{self, Write};
use std::sync::Arc;

use rich::{Console, ConsoleOptions, Renderable, Segment};

use crate::frame::{Change, Frame, Placement, PlacementSource, plan_graphics};

pub(crate) use screen::char_width;
pub use screen::{
    Cell, PaintStats, PaintStrategy, Painter, ParsePaintStrategyError, PremeasuredCell,
    PremeasuredCellError, PremeasuredError, Rect, Screen, TextRun,
};

/// Drawing straight into a [`Screen`]'s cells: rs-rich-ext's fast path.
///
/// rich renders to [`Segment`]s, each owning its text and a [`Style`](rich::Style)
/// (whose colours own their names), and a [`Screen`] turns those back into
/// cells. rich's path is the faithful one, and stays the reference: rich's
/// public types are unchanged. A renderable that also implements `Draw`
/// writes the same cells without building them: its own data goes into
/// the screen's cells with each style interned once
/// ([`Screen::write_runs`], [`Screen::put_rgb`], [`Screen::put`]).
/// rs-rich-ext's charts implement it, and intuiTUIve draws with it by
/// default.
///
/// rich's path is [`draw_rendered`]: render, then [`Screen::write_lines`].
/// An implementation must give the same cells as it (the tests compare the
/// two for every chart that has one).
///
/// ```
/// use rich::Console;
/// use rich_ext::chart::{Dataset, Chart};
/// use rich_ext::surface::{Draw, Rect, Screen};
///
/// let console = Console::builder().width(30).build();
/// let options = console.options().update_width(30).update_height(8);
/// let chart = Chart::new([Dataset::new([(0.0, 0.0), (1.0, 1.0), (2.0, 0.5)])]);
/// let rect = Rect::new(0, 0, 30, 8);
///
/// let mut fast = Screen::new(30, 8);
/// chart.draw(&console, &options, &mut fast, rect);
///
/// let mut rich_path = Screen::new(30, 8);
/// rich_path.write_lines(rect, &console.render_lines(&chart, &options, false));
/// assert_eq!(fast.lines(), rich_path.lines());
/// ```
///
/// This trait is open: it is meant to be implemented outside rs-rich-ext, by
/// users and plugins. A method added to it later has a default body, so an
/// implementation keeps compiling.
pub trait Draw: Renderable {
    /// Draw into `rect` of `screen`, rendered with `options` (its width and
    /// height are the rectangle's): the cells `screen.write_lines(rect,
    /// &console.render_lines(self, options, false))` would give.
    fn draw(&self, console: &Console, options: &ConsoleOptions, screen: &mut Screen, rect: Rect);
}

/// rich's path, the reference [`Draw`] is held to: `renderable` rendered
/// with `options`, its lines written into `rect` of `screen`.
pub fn draw_rendered(
    console: &Console,
    renderable: &dyn Renderable,
    options: &ConsoleOptions,
    screen: &mut Screen,
    rect: Rect,
) {
    let lines = console.render_lines(renderable, options, false);
    screen.write_lines(rect, &lines);
}

/// Begins a synchronized update (DEC private mode 2026): the terminal holds
/// the screen until [`END_SYNCHRONIZED_UPDATE`].
pub const BEGIN_SYNCHRONIZED_UPDATE: &str = "\x1b[?2026h";
/// Ends a synchronized update: the terminal shows what was written since
/// [`BEGIN_SYNCHRONIZED_UPDATE`] in one go.
pub const END_SYNCHRONIZED_UPDATE: &str = "\x1b[?2026l";

/// The visible stand-in for a terminal control or an invisible format
/// character, or `None` for any other character. One character for one,
/// in the style of
/// [`sanitize_terminal_controls`](crate::sanitize::sanitize_terminal_controls): C0
/// controls as their control pictures (`␛`, `␇`), DEL as `␡`, a tab as a
/// space (it would move the cursor), and C1 controls (8-bit CSI and OSC
/// among them) as `�`.
///
/// Format characters that print nothing are shown too, so one text cannot
/// pass for another: the bidirectional controls
/// ([`is_bidi_control`](crate::sanitize::is_bidi_control)), the zero-width
/// space, word joiner and invisible operators (U+200B, U+2060–U+2064), the
/// deprecated format characters (U+206A–U+206F), the byte order mark
/// (U+FEFF) and the interlinear annotation marks (U+FFF9–U+FFFB) as `�`,
/// and the soft hyphen (U+00AD) as `-`. The joiners (U+200C, U+200D), which
/// emoji and several scripts need, the tag characters of subdivision
/// flags, and the format characters scripts print (Arabic number signs,
/// U+0600–U+0605) stay as they are.
pub fn control_picture(c: char) -> Option<char> {
    match c {
        '\t' => Some(' '),
        '\u{1b}' => Some('␛'),
        '\u{7f}' => Some('␡'),
        '\0'..='\u{1f}' => char::from_u32(0x2400 + c as u32),
        '\u{80}'..='\u{9f}' => Some('\u{fffd}'),
        '\u{ad}' => Some('-'),
        '\u{200b}' | '\u{2060}'..='\u{2064}' | '\u{206a}'..='\u{206f}' | '\u{feff}' => {
            Some('\u{fffd}')
        }
        '\u{fff9}'..='\u{fffb}' => Some('\u{fffd}'),
        c if crate::sanitize::is_bidi_control(c) => Some('\u{fffd}'),
        _ => None,
    }
}

/// Make the terminal controls in `line`'s text visible, so nothing drawn
/// can drive the terminal: styles are already [`Style`](rich::Style)s, and
/// whatever is left in the text would otherwise reach it raw. Each control
/// becomes one character (see [`control_picture`]), so character offsets
/// into the text still hold. Control segments are left alone; frames skip
/// them.
pub fn sanitize_line(line: &mut [Segment]) {
    for segment in line.iter_mut().filter(|segment| !segment.control) {
        if segment.text.chars().any(|c| control_picture(c).is_some()) {
            segment.text = segment
                .text
                .chars()
                .map(|c| control_picture(c).unwrap_or(c))
                .collect();
        }
    }
}

/// Where a [`Surface`] draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Viewport {
    /// The whole terminal, on the alternate screen: what was there before
    /// comes back when the surface finishes.
    #[default]
    Fullscreen,
    /// This many rows from the cursor's row down, scrolling the terminal if
    /// they pass its bottom. The rows above (the shell's scrollback) are
    /// left alone, and the last frame stays on screen when the surface
    /// finishes, with the cursor below it.
    Inline(u16),
}

/// A drawing handle on the terminal: a screen of cells kept between frames,
/// the painter that writes the difference, and where it writes. See the
/// [module docs](self).
pub struct Surface<W: Write> {
    writer: W,
    console: Console,
    screen: Screen,
    painter: Painter,
    viewport: Viewport,
    synchronized: bool,
    started: bool,
    finished: bool,
    cursor_shown: bool,
    /// The next draw writes every cell.
    full: bool,
    graphics: Option<Arc<dyn PlacementSource>>,
    placements: Vec<Placement>,
    /// [`paint_strategy`](Surface::paint_strategy), when chosen.
    strategy: Option<PaintStrategy>,
    /// [`terminal_scroll`](Surface::terminal_scroll), when chosen.
    terminal_scroll: Option<bool>,
    /// `TMUX` was set when the surface was made.
    under_tmux: bool,
}

impl<W: Write> std::fmt::Debug for Surface<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surface")
            .field("screen", &self.screen)
            .field("painter", &self.painter)
            .field("viewport", &self.viewport)
            .finish_non_exhaustive()
    }
}

impl Surface<io::Stdout> {
    /// A surface on standard output, as large as the terminal (inline, as
    /// wide as it), with the colours `Console::new()` detects.
    pub fn stdout(viewport: Viewport) -> Surface<io::Stdout> {
        let console = Console::new();
        let size = console.size();
        let width = clamp(size.width);
        let height = match viewport {
            Viewport::Fullscreen => clamp(size.height),
            // No taller than the terminal: relative moves stop at its edges.
            Viewport::Inline(rows) => rows.min(clamp(size.height)),
        };
        Surface::new(io::stdout(), width, height)
            .viewport(viewport)
            .console(console)
    }
}

impl<W: Write> Surface<W> {
    /// A full-screen surface of `width` by `height` cells writing to
    /// `writer`, in truecolor. [`console`](Self::console) sets the colours
    /// and how renderables are rendered. It paints with
    /// [`PaintStrategy::Best`] unless [`paint_strategy`](Self::paint_strategy)
    /// or `RICH_PAINT_STRATEGY` says otherwise.
    pub fn new(writer: W, width: u16, height: u16) -> Surface<W> {
        let console = Console::builder()
            .width(width.max(1) as usize)
            .height(height.max(1) as usize)
            .force_terminal(true)
            .color_system(Some(rich::ColorSystem::Truecolor))
            .build();
        let system = console.color_system();
        Surface {
            writer,
            console,
            screen: Screen::new(width, height),
            painter: Painter::new(system),
            viewport: Viewport::Fullscreen,
            synchronized: false,
            started: false,
            finished: false,
            cursor_shown: true,
            full: true,
            graphics: None,
            placements: Vec::new(),
            strategy: None,
            terminal_scroll: None,
            under_tmux: std::env::var_os("TMUX").is_some(),
        }
        .configured()
    }

    /// The painter set up as the surface asks: its strategy, and whether it
    /// may scroll (not on Windows, nor under tmux, unless
    /// [`terminal_scroll`](Self::terminal_scroll) says so; an inline
    /// painter never does).
    fn configured(mut self) -> Surface<W> {
        self.painter.set_strategy(
            self.strategy
                .or_else(PaintStrategy::from_env)
                .unwrap_or_default(),
        );
        // tmux redraws a scrolled region itself, so moving rows there saves
        // little; as intuiTUIve's apps, the surface paints there instead.
        let scroll = self
            .terminal_scroll
            .unwrap_or(!cfg!(windows) && !self.under_tmux);
        self.painter.set_scroll(scroll);
        self
    }

    /// How each frame's changes become bytes (see [`PaintStrategy`]):
    /// [`Best`](PaintStrategy::Best) by default, or what the
    /// `RICH_PAINT_STRATEGY` environment variable names (`cells`, `rows`,
    /// `full`, `scroll` or `best`) when the surface does not choose. `best`
    /// scrolls rows that moved and otherwise paints cells. Scrolling is off
    /// on Windows, under tmux, inline and over graphics, and
    /// [`terminal_scroll`](Self::terminal_scroll) overrides it. Every
    /// strategy shows the same screen.
    ///
    /// ```
    /// use rich::Text;
    /// use rich_ext::surface::{PaintStrategy, Rect, Surface};
    ///
    /// let mut surface = Surface::new(Vec::new(), 10, 1).paint_strategy(PaintStrategy::Full);
    /// surface
    ///     .draw(|s| s.render(Rect::new(0, 0, 10, 1), &Text::new("hello")))
    ///     .unwrap();
    /// assert_eq!(surface.screen().plain()[0].trim_end(), "hello");
    /// ```
    #[must_use]
    pub fn paint_strategy(mut self, strategy: PaintStrategy) -> Surface<W> {
        self.strategy = Some(strategy);
        self.configured()
    }

    /// Whether [`PaintStrategy::Scroll`] and [`PaintStrategy::Best`] may
    /// move rows with the terminal's own scrolling. Unset, it is on, but
    /// off on Windows (whose consoles have been seen to scroll the wrong
    /// rows) and under tmux; set, it holds wherever the surface runs. An
    /// inline surface never scrolls.
    #[must_use]
    pub fn terminal_scroll(mut self, on: bool) -> Surface<W> {
        self.terminal_scroll = Some(on);
        self.configured()
    }

    /// Draw inline or full screen. An inline viewport's row count replaces
    /// the surface's height, up to that height (the terminal's).
    #[must_use]
    pub fn viewport(mut self, viewport: Viewport) -> Surface<W> {
        self.viewport = viewport;
        if let Viewport::Inline(rows) = viewport {
            // The surface's height is the terminal's: a region taller than
            // that would lose rows at its edges.
            let area = self.screen.area();
            self.screen = Screen::new(area.width, rows.min(area.height.max(1)));
        }
        let system = self.console.color_system();
        self.painter = match viewport {
            Viewport::Fullscreen => Painter::new(system),
            Viewport::Inline(_) => Painter::new(system).inline(),
        };
        self.full = true;
        self.configured()
    }

    /// Render with `console`: its colour system is the one written (`None`
    /// writes no colour at all), and its theme and highlighting apply.
    #[must_use]
    pub fn console(mut self, console: Console) -> Surface<W> {
        self.painter.set_color_system(console.color_system());
        self.console = console;
        self
    }

    /// Write each frame as one synchronized update (DEC private mode 2026),
    /// which a terminal that has it shows whole and one that does not
    /// ignores (off by default).
    #[must_use]
    pub fn synchronized(mut self, on: bool) -> Surface<W> {
        self.synchronized = on;
        self
    }

    /// Draw the graphics `source` places on the screen's cells, after the
    /// cells, and redraw them when the cells under them are repainted.
    #[must_use]
    pub fn graphics(mut self, source: Option<Arc<dyn PlacementSource>>) -> Surface<W> {
        self.graphics = source;
        self
    }

    /// The whole surface, at `(0, 0)`.
    pub fn area(&self) -> Rect {
        self.screen.area()
    }

    /// What is on the surface now.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// The writer the surface paints to.
    pub fn writer(&self) -> &W {
        &self.writer
    }

    /// The writer the surface paints to, mutably.
    pub fn writer_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    /// The terminal changed size: keep what was drawn (cut to the new
    /// size), and write everything on the next [`draw`](Self::draw). An
    /// inline viewport keeps its row count, up to the terminal's height,
    /// and takes the new width.
    pub fn resize(&mut self, width: u16, height: u16) {
        let height = match self.viewport {
            Viewport::Fullscreen => height,
            Viewport::Inline(rows) => rows.min(height.max(1)),
        };
        if (width, height) == (self.screen.area().width, self.screen.area().height) {
            return;
        }
        let mut screen = Screen::new(width, height);
        let old = self.screen.area();
        screen.blit(&self.screen, old, 0, 0);
        self.screen = screen;
        self.full = true;
    }

    /// Blank the surface; the next [`draw`](Self::draw) writes everything.
    pub fn clear(&mut self) {
        let area = self.screen.area();
        self.screen.clear(area);
        self.full = true;
    }

    /// Draw a frame: `f` renders into rectangles of the [`Drawing`], then
    /// what changed inside them is written and flushed. Cells nothing drew
    /// keep what they showed. The cursor is hidden unless `f` placed it
    /// with [`Drawing::set_cursor`].
    pub fn draw(&mut self, f: impl FnOnce(&mut Drawing<'_>)) -> io::Result<()> {
        let mut drawing = Drawing {
            screen: &mut self.screen,
            console: &self.console,
            graphics: self.graphics.as_deref(),
            damage: Vec::new(),
            cursor: None,
        };
        f(&mut drawing);
        let Drawing { damage, cursor, .. } = drawing;
        self.painter.check_screen(&self.screen)?;
        let out = self.frame(damage, cursor)?;
        self.write_owned(&out)?;
        if let Some(source) = &self.graphics {
            source.output_written();
        }
        Ok(())
    }

    /// The bytes for one frame.
    fn frame(&mut self, damage: Vec<Rect>, cursor: Option<(u16, u16)>) -> io::Result<String> {
        let mut out = String::new();
        if !self.started {
            if self.viewport == Viewport::Fullscreen {
                out.push_str("\x1b[?1049h");
            }
            self.started = true;
        }
        let full = std::mem::take(&mut self.full);
        if full {
            self.painter.invalidate();
        }
        let damage = if full {
            vec![self.screen.area()]
        } else {
            damage
        };
        // No scroll may move a graphic on screen: the terminal would move
        // it, and the graphics' plan would not know.
        let fixed: Vec<Rect> = self
            .placements
            .iter()
            .map(|p| Rect::new(p.column as u16, p.row as u16, p.cols as u16, p.rows as u16))
            .collect();
        self.painter.set_fixed(&fixed);
        let painted = self.painter.try_paint(&self.screen, &damage)?;
        let written = self.painter.written().to_vec();
        if self.cursor_shown && !painted.is_empty() {
            // Hidden while the frame is written, so it does not flicker
            // across the screen.
            out.push_str("\x1b[?25l");
            self.cursor_shown = false;
        }
        out.push_str(&painted);
        if self.graphics.is_some() {
            out.push_str(&self.draw_graphics(&written));
        }
        let area = self.screen.area();
        match cursor.filter(|&(x, y)| x < area.width && y < area.height) {
            Some((x, y)) => {
                out.push_str(&self.painter.move_to(x, y));
                if !self.cursor_shown {
                    out.push_str("\x1b[?25h");
                    self.cursor_shown = true;
                }
            }
            None => {
                if self.cursor_shown {
                    out.push_str("\x1b[?25l");
                    self.cursor_shown = false;
                }
            }
        }
        // Styles no cell uses any more go, once they pile up.
        self.painter.compact(&mut self.screen);
        if self.synchronized && !out.is_empty() {
            out = format!("{BEGIN_SYNCHRONIZED_UPDATE}{out}{END_SYNCHRONIZED_UPDATE}");
        }
        Ok(out)
    }

    /// After the cells: the graphics that moved, went away or had their
    /// cells repainted under them. `written` is what the painter actually
    /// wrote: a damaged cell that did not change was not written, so a
    /// graphic over it was not wiped.
    fn draw_graphics(&mut self, written: &[Rect]) -> String {
        let Some(source) = self.graphics.clone() else {
            return String::new();
        };
        let frame = screen_frame(&self.screen);
        let height = frame.height();
        let next: Vec<Placement> = source
            .placements(&frame)
            .into_iter()
            .filter(|p| p.row + p.rows <= height)
            .collect();
        let changes: Vec<Change> = written
            .iter()
            .flat_map(|rect| {
                (rect.y..rect.bottom()).map(move |row| Change {
                    row: row as usize,
                    columns: rect.x as usize..rect.right() as usize,
                })
            })
            .collect();
        let plan = plan_graphics(&self.placements, &next, &changes);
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
            out.push_str(&self.painter.repaint(&self.screen, &repaint));
        }
        for placement in &plan.draw {
            out.push_str(
                &self
                    .painter
                    .move_to(placement.column as u16, placement.row as u16),
            );
            out.push_str(&placement.graphic.draw(placement.frame));
        }
        out.push_str(&source.reconcile(&next));
        self.placements = next;
        out
    }

    /// Writing can fail after DECAWM was disabled. Retry cleanup on the
    /// same writer, preserving the original error or panic. A second panic
    /// during best-effort cleanup must not replace the original one.
    fn write_owned(&mut self, out: &str) -> io::Result<()> {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.writer.write_all(out.as_bytes())?;
            self.writer.flush()
        }));
        if !matches!(&result, Ok(Ok(()))) {
            self.full = true;
            if self.viewport == Viewport::Fullscreen {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = self.writer.write_all(b"\x1b[?2026l\x1b[?7h");
                    let _ = self.writer.flush();
                }));
            }
        }
        match result {
            Ok(result) => result,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    /// Give the terminal back: the alternate screen is left (full screen),
    /// or the cursor goes below the last frame (inline); styles are reset
    /// and the cursor shown. Called by `Drop` if not before.
    pub fn finish(&mut self) -> io::Result<()> {
        if self.finished || !self.started {
            self.finished = true;
            return Ok(());
        }
        let mut out = String::new();
        if let Some(source) = &self.graphics {
            let retained = match self.viewport {
                Viewport::Inline(_) => self.placements.clone(),
                Viewport::Fullscreen => Vec::new(),
            };
            out.push_str(&source.release(&retained));
        }
        out.push_str(&self.painter.finish());
        out.push_str("\x1b[0m\x1b[?25h");
        if self.viewport == Viewport::Fullscreen {
            out.push_str("\x1b[?7h\x1b[?1049l");
        }
        self.write_owned(&out)?;
        if let Some(source) = &self.graphics {
            source.output_written();
        }
        // Only now: a failed write leaves `finish` (and `Drop`) to try again.
        self.finished = true;
        Ok(())
    }
}

impl<W: Write> Drop for Surface<W> {
    fn drop(&mut self) {
        // Cleanup must not cause a second panic while a writer unwinds.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.finish()));
    }
}

/// One frame being drawn: render into rectangles of the surface. See
/// [`Surface::draw`].
pub struct Drawing<'a> {
    screen: &'a mut Screen,
    console: &'a Console,
    graphics: Option<&'a dyn PlacementSource>,
    damage: Vec<Rect>,
    cursor: Option<(u16, u16)>,
}

impl std::fmt::Debug for Drawing<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Drawing")
            .field("damage", &self.damage)
            .field("cursor", &self.cursor)
            .finish_non_exhaustive()
    }
}

impl Drawing<'_> {
    /// The whole surface, at `(0, 0)`.
    pub fn area(&self) -> Rect {
        self.screen.area()
    }

    /// The console renderables are rendered with.
    pub fn console(&self) -> &Console {
        self.console
    }

    /// Render `renderable` into `rect`, `rect.width` cells wide and at most
    /// `rect.height` rows tall, replacing what was there: the cells it does
    /// not reach are cleared.
    pub fn render(&mut self, rect: Rect, renderable: &dyn Renderable) {
        let options = self
            .console
            .options()
            .update_width(rect.width.max(1) as usize)
            .update_height(rect.height.max(1) as usize);
        let lines = self.console.render_lines(renderable, &options, false);
        self.write_lines(rect, lines);
    }

    /// [`render`](Self::render) through rs-rich-ext's fast path
    /// ([`Draw`]): the same cells. With graphics to place, rich's path, which
    /// they are found in.
    pub fn draw(&mut self, rect: Rect, drawable: &dyn Draw) {
        if self.graphics.is_some() {
            return self.render(rect, drawable);
        }
        let options = self
            .console
            .options()
            .update_width(rect.width.max(1) as usize)
            .update_height(rect.height.max(1) as usize);
        drawable.draw(self.console, &options, self.screen, rect);
        self.damage.push(rect);
    }

    /// Write rendered `lines` into `rect`, replacing what was there (see
    /// [`Screen::write_lines`]).
    pub fn write_lines(&mut self, rect: Rect, lines: Vec<Vec<Segment>>) {
        let lines: Vec<Vec<Segment>> = match self.graphics {
            Some(source) => lines.into_iter().map(|l| source.prepare(l)).collect(),
            None => lines,
        };
        self.screen.write_lines(rect, &lines);
        self.damage.push(rect);
    }

    /// Clear `rect` to blank cells.
    pub fn clear(&mut self, rect: Rect) {
        self.screen.clear(rect);
        self.damage.push(rect);
    }

    /// Show the cursor at `x`, `y` once the frame is written.
    pub fn set_cursor(&mut self, x: u16, y: u16) {
        self.cursor = Some((x, y));
    }

    /// The screen itself, for what rendering does not cover (laying a
    /// style over cells with [`Screen::restyle`], copying with
    /// [`Screen::blit`]). Everything is compared with what was sent.
    pub fn screen_mut(&mut self) -> &mut Screen {
        let area = self.screen.area();
        self.damage.push(area);
        self.screen
    }
}

/// The screen as a frame, for finding the graphics placed on its cells.
fn screen_frame(screen: &Screen) -> Frame {
    let mut segments = Vec::new();
    for line in screen.lines() {
        segments.extend(line);
        segments.push(Segment::line());
    }
    Frame::from_segments(&segments)
}

fn clamp(cells: usize) -> u16 {
    cells.clamp(1, u16::MAX as usize) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use rich::Text;

    /// Every format character (Unicode category Cf, Unicode 16) and what a
    /// drawn frame shows for it: a stand-in for the ones that print nothing
    /// and could make one text pass for another, itself for the ones emoji
    /// and scripts need.
    #[test]
    fn every_format_character_has_a_decided_picture() {
        let shown = |c: char| control_picture(c);
        let replaced: Vec<u32> = [
            0x200b, 0x200e, 0x200f, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x2060, 0x2061, 0x2062,
            0x2063, 0x2064, 0x2066, 0x2067, 0x2068, 0x2069, 0x206a, 0x206b, 0x206c, 0x206d, 0x206e,
            0x206f, 0xfeff, 0xfff9, 0xfffa, 0xfffb, 0x061c,
        ]
        .to_vec();
        for code in &replaced {
            let c = char::from_u32(*code).unwrap();
            assert_eq!(shown(c), Some('\u{fffd}'), "U+{code:04X}");
        }
        assert_eq!(shown('\u{ad}'), Some('-'));
        let kept = [
            0x0600, 0x0601, 0x0602, 0x0603, 0x0604, 0x0605, 0x06dd, 0x070f, 0x0890, 0x0891, 0x08e2,
            0x180e, 0x200c, 0x200d, 0x110bd, 0x110cd, 0x13430, 0x1343f, 0x1bca0, 0x1bca3, 0x1d173,
            0x1d17a, 0xe0001, 0xe0020, 0xe007f,
        ];
        for code in kept {
            let c = char::from_u32(code).unwrap();
            assert_eq!(shown(c), None, "U+{code:04X}");
        }
        // One character for one, so offsets into the text still hold.
        let mut line = vec![Segment::new("report\u{202e}fdp.exe", None)];
        sanitize_line(&mut line);
        assert_eq!(line[0].text.as_str(), "report\u{fffd}fdp.exe");
    }

    fn output(surface: &mut Surface<Vec<u8>>) -> String {
        String::from_utf8(std::mem::take(surface.writer_mut())).unwrap()
    }

    /// A surface painting with `strategy`, as if `TMUX` were set or not
    /// (whatever the environment running the tests says).
    fn painting(strategy: PaintStrategy, tmux: bool, width: u16, height: u16) -> Surface<Vec<u8>> {
        let mut surface = Surface::new(Vec::new(), width, height);
        surface.under_tmux = tmux;
        surface.paint_strategy(strategy)
    }

    /// Whether `out` moves rows with the terminal's scrolling: SU or SD,
    /// or DECSTBM margins.
    fn scrolls(out: &str) -> bool {
        let bytes = out.as_bytes();
        bytes.iter().enumerate().any(|(i, &b)| {
            if b != 0x1b || bytes.get(i + 1) != Some(&b'[') {
                return false;
            }
            let rest = &bytes[i + 2..];
            let digits = rest
                .iter()
                .take_while(|c| c.is_ascii_digit() || **c == b';')
                .count();
            matches!(rest.get(digits), Some(b'S' | b'T' | b'r'))
        })
    }

    /// Where two vt100 screens differ, cell by cell: text, colours and
    /// attributes.
    fn differences(a: &vt100::Screen, b: &vt100::Screen, width: u16, height: u16) -> Vec<String> {
        let mut found = Vec::new();
        for row in 0..height {
            for col in 0..width {
                let (Some(x), Some(y)) = (a.cell(row, col), b.cell(row, col)) else {
                    continue;
                };
                let look = |c: &vt100::Cell| {
                    (
                        // An erased cell and a written space look the same.
                        match c.contents() {
                            "" => " ".to_string(),
                            text => text.to_string(),
                        },
                        c.fgcolor(),
                        c.bgcolor(),
                        c.bold(),
                        c.italic(),
                        c.underline(),
                        c.inverse(),
                    )
                };
                if look(x) != look(y) {
                    found.push(format!("({col}, {row}): {:?} != {:?}", look(x), look(y)));
                }
            }
        }
        found
    }

    /// Draw each of `frames` with `best` and with `full`, replay both
    /// through vt100 after every frame, and require the same screen.
    /// Returns `best`'s bytes after the first frame.
    fn best_matches_full(frames: &[Vec<String>], width: u16, height: u16, tmux: bool) -> String {
        let mut best = painting(PaintStrategy::Best, tmux, width, height);
        let mut full = painting(PaintStrategy::Full, tmux, width, height);
        let mut best_term = vt100::Parser::new(height, width, 0);
        let mut full_term = vt100::Parser::new(height, width, 0);
        let mut later = String::new();
        for (n, lines) in frames.iter().enumerate() {
            for (is_best, surface, term) in [
                (true, &mut best, &mut best_term),
                (false, &mut full, &mut full_term),
            ] {
                surface
                    .draw(|s| {
                        for (y, line) in lines.iter().enumerate() {
                            let text = Text::from_markup(line).unwrap();
                            s.render(Rect::new(0, y as u16, width, 1), &text);
                        }
                    })
                    .unwrap();
                term.process(surface.writer());
                if n > 0 && is_best {
                    later.push_str(std::str::from_utf8(surface.writer()).unwrap());
                }
                surface.writer_mut().clear();
            }
            let wrong = differences(best_term.screen(), full_term.screen(), width, height);
            assert!(wrong.is_empty(), "frame {n}: {wrong:?}");
        }
        later
    }

    /// A log that scrolls: each frame shows the rows one further on, in
    /// colours that move with them.
    fn scrolling_log(frames: usize, rows: usize) -> Vec<Vec<String>> {
        const STYLES: [&str; 4] = ["red", "bold green", "italic", "on blue"];
        (0..frames)
            .map(|frame| {
                (frame..frame + rows)
                    .map(|i| format!("[{}]entry {i}[/] of the log", STYLES[i % STYLES.len()]))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn surfaces_paint_with_best_by_default() {
        if PaintStrategy::from_env().is_none() {
            let surface = Surface::new(Vec::new(), 4, 1);
            assert_eq!(surface.painter.strategy(), PaintStrategy::Best);
        }
        let surface = Surface::new(Vec::new(), 4, 1).paint_strategy(PaintStrategy::Rows);
        assert_eq!(surface.painter.strategy(), PaintStrategy::Rows);
        // A new viewport keeps the strategy chosen.
        let surface = surface.viewport(Viewport::Inline(1));
        assert_eq!(surface.painter.strategy(), PaintStrategy::Rows);
    }

    #[test]
    fn best_replayed_equals_a_full_repaint_when_rows_scroll() {
        let later = best_matches_full(&scrolling_log(8, 6), 30, 6, false);
        if cfg!(windows) {
            assert!(!scrolls(&later), "{later:?}");
        } else {
            assert!(scrolls(&later), "best should have scrolled: {later:?}");
        }
    }

    #[test]
    fn best_replayed_equals_a_full_repaint_when_nothing_scrolls() {
        let frames: Vec<Vec<String>> = (0..6)
            .map(|t| {
                vec![
                    "[bold]a clock[/]".to_string(),
                    format!("tick [cyan]{t}[/] of [red]{}[/]", 10 - t),
                    "#".repeat(t + 1),
                ]
            })
            .collect();
        let later = best_matches_full(&frames, 20, 3, false);
        assert!(!scrolls(&later), "{later:?}");
    }

    #[test]
    fn under_tmux_best_does_not_scroll() {
        let later = best_matches_full(&scrolling_log(8, 6), 30, 6, true);
        assert!(!scrolls(&later), "{later:?}");
        // Unless the surface says it may.
        let mut surface =
            painting(PaintStrategy::Best, true, 30, 6).terminal_scroll(!cfg!(windows));
        let mut out = String::new();
        for (n, lines) in scrolling_log(4, 6).iter().enumerate() {
            surface
                .draw(|s| {
                    for (y, line) in lines.iter().enumerate() {
                        let text = Text::from_markup(line).unwrap();
                        s.render(Rect::new(0, y as u16, 30, 1), &text);
                    }
                })
                .unwrap();
            let frame = output(&mut surface);
            if n > 0 {
                out.push_str(&frame);
            }
        }
        assert_eq!(scrolls(&out), !cfg!(windows), "{out:?}");
    }

    #[test]
    fn an_inline_surface_does_not_scroll() {
        let mut surface = painting(PaintStrategy::Best, false, 30, 6)
            .viewport(Viewport::Inline(6))
            .terminal_scroll(true);
        let mut out = String::new();
        for (n, lines) in scrolling_log(4, 6).iter().enumerate() {
            surface
                .draw(|s| {
                    for (y, line) in lines.iter().enumerate() {
                        let text = Text::from_markup(line).unwrap();
                        s.render(Rect::new(0, y as u16, 30, 1), &text);
                    }
                })
                .unwrap();
            let frame = output(&mut surface);
            if n > 0 {
                out.push_str(&frame);
            }
        }
        assert!(!scrolls(&out), "{out:?}");
    }

    #[test]
    fn the_first_draw_enters_the_alternate_screen_and_writes_everything() {
        let mut surface = Surface::new(Vec::new(), 10, 2);
        surface
            .draw(|s| s.render(Rect::new(0, 0, 10, 1), &Text::new("hello")))
            .unwrap();
        let out = output(&mut surface);
        assert!(out.starts_with("\x1b[?1049h\x1b[?25l"), "{out:?}");
        assert!(out.contains("\x1b[2J") && out.contains("hello"), "{out:?}");
        surface.finish().unwrap();
        let out = output(&mut surface);
        assert!(
            out.ends_with("\x1b[0m\x1b[?25h\x1b[?7h\x1b[?1049l"),
            "{out:?}"
        );
    }

    #[test]
    fn an_unchanged_frame_writes_nothing() {
        let mut surface = Surface::new(Vec::new(), 10, 2);
        let draw = |s: &mut Drawing<'_>| s.render(Rect::new(0, 0, 10, 1), &Text::new("same"));
        surface.draw(draw).unwrap();
        output(&mut surface);
        surface.draw(draw).unwrap();
        assert_eq!(output(&mut surface), "");
    }

    #[test]
    fn a_resize_keeps_the_cells_and_writes_everything_once() {
        let mut surface = Surface::new(Vec::new(), 10, 2);
        surface
            .draw(|s| s.render(Rect::new(0, 0, 10, 1), &Text::new("kept")))
            .unwrap();
        output(&mut surface);
        surface.resize(6, 3);
        assert_eq!(surface.screen().plain()[0], "kept  ");
        surface.draw(|_| {}).unwrap();
        let out = output(&mut surface);
        assert!(out.contains("\x1b[2J") && out.contains("kept"), "{out:?}");
        surface.draw(|_| {}).unwrap();
        assert_eq!(output(&mut surface), "");
    }

    #[test]
    fn inline_draws_below_the_cursor_and_leaves_the_frame_on_finish() {
        let mut surface = Surface::new(Vec::new(), 8, 24).viewport(Viewport::Inline(2));
        assert_eq!(surface.area(), Rect::new(0, 0, 8, 2));
        surface
            .draw(|s| s.render(s.area(), &Text::new("one\ntwo")))
            .unwrap();
        let out = output(&mut surface);
        assert!(!out.contains("\x1b[?1049h"), "{out:?}");
        assert!(!out.contains("\x1b[2J"), "{out:?}");
        assert!(out.contains("one") && out.contains("two"), "{out:?}");
        surface.finish().unwrap();
        let out = output(&mut surface);
        assert!(out.ends_with("\r\n\x1b[0m\x1b[?25h"), "{out:?}");
    }

    #[test]
    fn the_cursor_shows_only_where_a_frame_puts_it() {
        let mut surface = Surface::new(Vec::new(), 10, 2);
        surface
            .draw(|s| {
                s.render(Rect::new(0, 0, 10, 1), &Text::new("> "));
                s.set_cursor(2, 0);
            })
            .unwrap();
        let out = output(&mut surface);
        assert!(out.ends_with("\x1b[1;3H\x1b[?25h"), "{out:?}");
        surface.draw(|_| {}).unwrap();
        assert_eq!(output(&mut surface), "\x1b[?25l");
    }

    #[test]
    fn a_synchronized_surface_wraps_each_frame() {
        let mut surface = Surface::new(Vec::new(), 10, 1).synchronized(true);
        surface
            .draw(|s| s.render(s.area(), &Text::new("x")))
            .unwrap();
        let out = output(&mut surface);
        assert!(out.starts_with(BEGIN_SYNCHRONIZED_UPDATE), "{out:?}");
        assert!(out.ends_with(END_SYNCHRONIZED_UPDATE), "{out:?}");
        surface.draw(|_| {}).unwrap();
        assert_eq!(output(&mut surface), "", "nothing to write, no wrapper");
    }

    #[test]
    fn controls_in_rendered_text_become_visible() {
        let mut surface = Surface::new(Vec::new(), 10, 1);
        surface
            .draw(|s| s.render(s.area(), &Text::new("a\x1b[2Jb")))
            .unwrap();
        assert_eq!(surface.screen().plain()[0], "a␛[2Jb    ");
    }

    /// A writer whose next `fails` writes fail.
    struct Flaky {
        fails: usize,
        out: Vec<u8>,
    }

    impl Write for Flaky {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.fails > 0 {
                self.fails -= 1;
                return Err(io::Error::other("full"));
            }
            self.out.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_finish_can_be_retried() {
        let mut surface = Surface::new(
            Flaky {
                fails: 0,
                out: Vec::new(),
            },
            4,
            1,
        );
        surface
            .draw(|s| s.render(s.area(), &Text::new("x")))
            .unwrap();
        surface.writer_mut().fails = 1;
        assert!(surface.finish().is_err());
        surface.finish().unwrap();
        let out = String::from_utf8(surface.writer().out.clone()).unwrap();
        assert!(out.ends_with("\x1b[?1049l"), "{out:?}");
    }

    /// A one-cell graphic on every `*`.
    #[derive(Debug)]
    struct Star;

    impl crate::frame::Graphic for Star {
        fn key(&self) -> u64 {
            1
        }
        fn draw(&self, _frame: usize) -> String {
            "<star>".into()
        }
    }

    /// One star at a column it is told, whatever the cells say.
    struct Moving(std::sync::Mutex<usize>);

    impl PlacementSource for Moving {
        fn placements(&self, _frame: &Frame) -> Vec<Placement> {
            vec![Placement {
                row: 0,
                column: *self.0.lock().unwrap(),
                cols: 1,
                rows: 1,
                graphic: Arc::new(Star),
                frame: 0,
            }]
        }
    }

    #[test]
    fn a_graphic_that_moves_off_unchanged_cells_leaves_no_ghost() {
        let source = Arc::new(Moving(std::sync::Mutex::new(1)));
        let mut surface = Surface::new(Vec::new(), 6, 1)
            .graphics(Some(source.clone() as Arc<dyn PlacementSource>));
        let draw = |s: &mut Drawing<'_>| s.render(s.area(), &Text::new("abcdef"));
        surface.draw(draw).unwrap();
        output(&mut surface);
        *source.0.lock().unwrap() = 3;
        // The row is drawn again with the same cells: none is written by the
        // diff, so the cell under the old star must be repainted on purpose.
        surface.draw(draw).unwrap();
        let out = output(&mut surface);
        assert_eq!(out, "\x1b[1;2H\x1b[0mb\x1b[1;4H<star>", "{out:?}");
    }

    #[test]
    fn dropping_a_started_surface_gives_the_terminal_back() {
        let mut sink = Vec::new();
        {
            let mut surface = Surface::new(&mut sink, 4, 1);
            surface
                .draw(|s| s.render(s.area(), &Text::new("x")))
                .unwrap();
        }
        let out = String::from_utf8(sink).unwrap();
        assert!(out.ends_with("\x1b[?1049l"), "{out:?}");
    }
}

#[cfg(test)]
mod premeasured_lifecycle_tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct FaultWriter {
        bytes: Rc<RefCell<Vec<u8>>>,
        fault: u8,
    }
    impl Write for FaultWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let fault = if self.fault == 3 {
                0
            } else {
                std::mem::take(&mut self.fault)
            };
            if fault != 0 {
                self.bytes.borrow_mut().extend_from_slice(b"\x1b[?7l");
                if fault == 2 {
                    panic!("writer panic");
                }
                return Err(io::Error::other("original write failure"));
            }
            self.bytes.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            if self.fault == 3 {
                self.fault = 0;
                return Err(io::Error::other("original flush failure"));
            }
            Ok(())
        }
    }

    fn draw_import(drawing: &mut Drawing<'_>) {
        let area = drawing.area();
        drawing
            .screen
            .write_premeasured(
                area,
                &[PremeasuredCell {
                    text: "字",
                    width: 1,
                    style: None,
                }],
            )
            .unwrap();
        drawing.damage.push(area);
    }

    #[test]
    fn premeasured_surface_retries_wrap_after_partial_write_flush_or_panic() {
        for fault in [1, 2, 3] {
            let bytes = Rc::new(RefCell::new(Vec::new()));
            let mut surface = Surface::new(
                FaultWriter {
                    bytes: bytes.clone(),
                    fault,
                },
                1,
                1,
            );
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                surface.draw(draw_import)
            }));
            match (fault, result) {
                (2, Err(_)) => {}
                (1, Ok(Err(error))) => assert_eq!(error.to_string(), "original write failure"),
                (3, Ok(Err(error))) => assert_eq!(error.to_string(), "original flush failure"),
                _ => panic!("wrong failure result"),
            }
            assert!(bytes.borrow().ends_with(b"\x1b[?7h"));
            surface.finish().unwrap();
            let out = String::from_utf8(bytes.borrow().clone()).unwrap();
            assert!(out.rfind("\x1b[?7h").unwrap() < out.rfind("\x1b[?1049l").unwrap());
        }
    }

    #[test]
    fn premeasured_surface_inline_rejection_writes_nothing() {
        let mut surface = Surface::new(Vec::new(), 1, 1).viewport(Viewport::Inline(1));
        let error = surface.draw(draw_import).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(surface.writer().is_empty());
        assert!(!surface.started);
    }

    #[test]
    fn premeasured_surface_drop_restores_wrap_before_leaving() {
        let bytes = Rc::new(RefCell::new(Vec::new()));
        {
            let mut surface = Surface::new(
                FaultWriter {
                    bytes: bytes.clone(),
                    fault: 0,
                },
                1,
                1,
            );
            surface.draw(draw_import).unwrap();
            bytes.borrow_mut().clear();
        }
        let out = String::from_utf8(bytes.borrow().clone()).unwrap();
        assert!(out.find("\x1b[?7h").unwrap() < out.find("\x1b[?1049l").unwrap());
    }
}
