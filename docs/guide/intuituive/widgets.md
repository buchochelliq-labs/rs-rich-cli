# Chrome, your own widgets and effects

The rows round an app's content (status bars, breadcrumbs, key hints,
description lists), dials, ratings and carousels, then how to write a widget of your own with the same
powers as the built-in ones, and effects that rework what a node drew.

## Bars for an app's chrome

Ready-made nodes cover the rows round an app's content (in
`intuituive::widgets`):

```rust
use intuituive::widgets::{breadcrumb, cells, key_hints, live, seg, status_bar, Caps};

column([
    breadcrumb(move || trail.get()).crumb_suffix(move || flags()),
    body.flex(1),
    status_bar(
        [
            seg(move || format!(" {} ", mode.get())).style_with(move || mode_style()),
            seg(move || format!(" {} ", size())).style("blue on white"),
            seg(move || format!(" {}", name())),
        ],
        [seg(move || format!(" {}/{} ", at(), len())).style("white on blue")],
    )
    .caps(Caps::Rounded),
    key_hints(),
])
```

- **`status_bar(left, right)`** is one row of segments, the left group
  from the left edge and the right against the right one. A segment is
  markup on a style (`seg(..).style(..)`, or `style_with` for one that
  changes); with `.caps(Caps::Powerline)` or `Caps::Rounded` (Yazi's;
  both need a Nerd Font) a glyph between two segments takes the colour of
  the one it ends on the background of the next, as lualine and
  vim-airline draw them. A segment with no background gets no cap, an
  empty one is left out, and the left group is cut with `…` when the two
  do not fit. **`seg_gauge(|| fraction, || label)`** is a segment that is
  a gauge, `.width(cells)` wide (10 by default): the share filled in its
  style (`status_bar.gauge`, black on green), the rest in
  `status_bar.gauge.rest`, the label centred over both: a task's
  progress. `.when(|| cond)` on any segment leaves it and its caps out
  while `cond` is false: a gauge only while tasks run. `.on_click(|cx|
  ..)` runs an action when the segment is clicked (a mode that cycles, a
  count that opens its list); a click on a cap or between segments does
  nothing.
- **`facts([("Name", value), ..])`** is a description list: the keys in a
  column as wide as the widest (at most half), in the theme's `facts.key`
  style (bold) or `.key_style(..)`'s, each value beside its key, wrapped
  under itself. `facts_of(|| rows)` reads signals: the details of
  whatever is hovered. `.value_style("yellow")` styles the values (the
  theme's `facts.value`, none by default), and `.value_style_for(|i|
  Some(style))` one row's value over it. Read aloud as `key: value`
  pairs.
- **`breadcrumb(|| parts)`** is a trail header over any parts (a tree's
  ancestors, a wizard's steps, a path's directories): the parts joined by
  ` › ` (`.crumb_separator("/")` changes it), the last in the theme's
  `breadcrumb.last` style (bold by default), the rest in `breadcrumb` and
  the separators in `breadcrumb.separator`; an empty part shows nothing,
  so a leading one puts a separator first. Too long, it loses its start,
  `…` where it was cut. `.crumb_suffix(|| markup)` adds markup after it
  that is never cut. `.on_select(|i, cx| ..)` is run with a part's index
  (0 the first) when it is clicked, cut or not, to go back up the trail.
  A file path, with the home directory as `~`, is the
  `files` plugin's `path_crumb(|| path)`, built on it.
- **`key_hints()`** is a footer of the keys that work now: the described
  bindings of the focused node and its ancestors (a pop-up's while one is
  open), innermost first, `key description` in `key_hints.key` and
  `key_hints.desc`, `·` apart; what does not fit is left out whole. Bubbles'
  `help` and Textual's `Footer`, from the same `.bind` descriptions the
  help uses. **`key_hints_with(KeyHintsOptions)`** shows them other ways:
  `.format(|key, desc| format!("{desc} [{key}]"))` (drawn whole in
  `key_hints.hint`), `.key_symbols(true)` (`⏎ ⇥ ↑ ^u`) or
  `.key_format(KeyFormat::Vim)`, `.show_disabled(true)` greying the
  `bind_when` bindings that cannot run now (`key_hints.disabled`) instead
  of leaving them out, `.separator("  ")`, and `.more(expanded, "more
  [.]")`: the label in place of what does not fit, and every hint on as
  many rows as it takes while `expanded` holds (gitui's command bar).
- **`hex_view(|| bytes, top)`** is rs-rich-ext's `HexView` as a
  scrolling node: any bytes as `hexdump -C` lays them out.
- **`cells([(35, a), (25, b), ..])`** is ratatui's one-row `Table`: a row
  of nodes sized by percentages with `Solver::Ratatui` and a cell between
  (`.gap(n)` changes it), text cut at each cell's edge with no `…`
  (the `ratatui-layout` feature).
- **`live(fps_cap, || renderable)`** draws a renderable at most `fps_cap`
  times a second of the app's clock: a plot fed by a fast source draws at
  the cap and drops the changes between, the next draw showing the newest,
  and a change within the cap waits its turn, so the last one is shown.

### Small widgets after Textual's

```rust
use intuituive::{header, key_panel, link, masked_input, placeholder, progress_bar};

header().clock()                                  // the app's title, the screen's subtitle
link("Docs", "https://example.com")               // Enter or a click opens it
progress_bar(done, total).show_percentage(true).show_eta(true)
masked_input(date, "9999-99-99")                  // 20261027 shows 2026-10-27
key_panel()                                       // the keys that work now, one a row
placeholder("sidebar")                            // a coloured block for a prototype
```

- **`header()`** shows `App::title(..)` and the top screen's
  `cx.set_subtitle(..)`, centred, in the theme's `header` style.
  `.clock()` adds the time (UTC, moving with the app's clock), `.tall()`
  makes it three rows; a click toggles tall.
- **`link(text, url)`** can take the focus; Enter or a click opens the URL
  with the system's opener (`$OPENER`, `xdg-open`, `open`), or runs
  `.on_activate(|cx| ..)` instead. `.open_with(|url| ..)` opens it another
  way, as a test's stub does. It is an OSC 8 hyperlink too.
- **`progress_bar(done, total)`** draws `done` of `total` (signals of
  `f64` and `Option<f64>`); with no total it pulses on the app's clock.
  The ETA counts from its first frame, at the rate so far.
- **`masked_input(value, template)`** keeps to a template as Textual's
  `MaskedInput` does: `9`/`0` a digit (required, optional), `A`/`a` a
  letter, `N`/`n` a letter or digit, `X`/`x` anything, `>`/`<` upper or
  lower case, `;_` the blank. Separators are fixed, the caret and Backspace
  skip them, and the node is `:invalid` while partly filled.
- **`key_panel()`** lists the focused path's bindings as `key  description`,
  greying those that do not apply; `cx.toggle_key_panel()` hides and shows
  it.
- **`placeholder(label)`** fills its area with the next of twelve colours
  and its label; `.placeholder_variant(PlaceholderVariant::Size)` shows its
  size, `Text` a paragraph, and a click cycles them.

### Notice bars

![A notice bar opened over the kit example: a warning that notes.md changed on disk, with Reload, Keep mine and a close mark](../../media/tapes/kit/notice.png)

```rust
use intuituive::{notice_bar, Level};

notice_bar(shown, || "Changed".into(), move || format!("{name} changed on disk"))
    .notice_level(Level::Warn)
    .notice_action("Reload", move |cx| reload(cx))
    .notice_action("Keep mine", |_| {})
    .notice_closes(true)
```

- **`notice_bar(shown, title, text)`** shows while `shown` holds: one row,
  `▸`, the level's mark (`ℹ ✓ ⚠ ✗`), the title in bold and the text cut
  with `…`, its actions and a `×` at the right. Enter or a click on the
  text opens it: the title on the first row, the whole text wrapped
  under it. `×`, or Esc while it has the focus, sets `shown` false.
  Put it first or last in a column, or dock it there with
  `.dock(Dock::Top)` or `.dock(Dock::Bottom)` (any node takes `.dock`,
  as a stylesheet's `dock`, which code wins over).
- ← and → pick the text, an action or `×`; Enter or Space runs it.
  `.notice_closes(true)` dismisses the bar after an action runs, and
  `.notice_open(signal)` opens it from the app and says whether it is.
- It is drawn on the theme's `notice` style (reversed by default), the
  picked part in `notice.picked`, the mark in the level's `notify.*`
  style. A screen reader hears it as a status: `Warning: Changed: …`.

### Steps

![The kit example: a wizard's stepper on Payment above a plan's checklist, button variants and an accordion with Display open](../../media/tapes/kit/steps.png)

```rust
use intuituive::{steps, StepState};

// A plan's checklist: the states from the app's data.
steps(move || plan.get().titles(), move |i| plan.get().state(i))
// A wizard's stepper over its pages, moved with the keys and clicks.
steps(move || pages(), move |i| StepState::at(i, page.get())).steps_across(" ─ ").step_nav(page)
```

- **`steps(items, status)`** lists `items` (markup), each after the mark
  of `status(i)`, wrapped to the width under its text and keeping its own
  line breaks: `✓` done, `▸` current, `○` pending, `✗` failed
  (`[x]`, `[>]`, `[ ]`, `[!]` in text mode), in the theme's `steps.done`,
  `steps.current`, `steps.pending` and `steps.failed` styles. Both
  closures may read signals.
- **`StepState::at(i, current)`** is a wizard's states: those before the
  current page done, those after it pending.
- **`.steps_across(separator)`** lays them in one row; **`.step_nav(page)`**
  lets the list take the focus and move `page`: → or ↓ on, ← or ↑ back,
  Home and End, or a click on a step. A wizard's Next and Back buttons
  set the same signal.

### Chips and a tag input

![A tag input with rust, tui and a newly typed docs, each with a × to remove it](../../media/tapes/kit/tags.png)

```rust
use intuituive::{chip, chip_of, tag_input};
use rich_ext::{a11y::Status, badge::Badge};

row([chip("beta"), chip_of(|| Badge::status(Status::Ok, "build"))])
chip(name.clone()).on_remove(move |_| tags.update(|t| t.retain(|x| *x != name)))
tag_input(tags)                                   // a Signal<Vec<String>>
```

- **`chip(text)`** is rs-rich-ext's `Badge::label` as a node: the text
  padded on the theme's `badge.label` style, or `[text]` where the
  console shows no colour. **`chip_of(|| badge)`** shows any badge: a
  status, a key and value, a label in another style.
- **`.on_remove(|cx| ..)`** puts a `×` in the chip that runs it when
  clicked; the chip takes the focus, and Delete or Backspace runs it too.
- **`tag_input(tags)`** types tags into a row of removable chips: Enter,
  Tab or a comma adds what was typed (once), Backspace with nothing typed
  removes the last tag, a click on a `×` removes that one, and a paste
  adds a tag at each comma. ← and →, Home and End move the caret in what
  is typed; Backspace and Delete take the character before or after it.
- The chips wrap onto more rows when they do not fit. It is one row
  unless sized otherwise; **`.grow(min, max)`** makes it as tall as its
  rows, from `min` to `max`, as a `text_area`'s. Past its height the rest
  go on the last row, cut at the width, starting at a later chip while
  something is typed so that it shows.

### A colour picker

```rust
use intuituive::color_picker;
use rich::Color;

let accent = signal(Color::from_rgb(0x3a, 0x7b, 0xd5));
color_picker(accent)              // a Signal<Color>, set as it changes
```

- **`color_picker(value)`** draws a grid of saturation (across) and value
  (down) at the colour's hue, with a strip of hues at its right, both in
  half blocks, and under them a swatch, the `#rrggbb` and the colour's
  name when it has one (the console's own, `bright_red`, or CSS's basic
  sixteen and orange). The grid takes the width less the strip and eight
  rows unless the node is sized taller. The app setting `value` moves it.
- With the focus ← → ↑ ↓ move in the grid (PageUp, PageDown, Home and End
  to its edges); Tab goes on to the hue strip (↑ and ↓ turn the hue) and
  the hex field, where the first digit typed replaces it, six digits (or
  three, then Enter) set it and Esc puts it back. Shift+Tab goes back. A
  click or a drag in the grid or the strip picks there.
- On 256 colours or fewer the console shows the nearest colour it has, and
  the name says which (`≈ color(68)`); the value stays exact. In text mode
  it is the hex field alone. A screen reader hears a slider, `Colour`,
  valued `#ff0000 red`. The kit example opens one with `c`.

### A board

```rust
use intuituive::{board, BoardMove};

let cards = signal(vec![vec!["Write".to_string()], vec![], vec![]]);
board(|| vec!["Todo".into(), "Doing".into(), "Done".into()], move || cards.get())
    .on_board_move(move |step: BoardMove, _| cards.update(|c| step.apply(c)))
```

- **`board(columns, cards)`** lays the columns side by side, each a stack
  of its cards (markup, each in a box, wrapped to the column), scrolling
  on its own to keep the selected card in view. Narrower than 18 cells a
  column, fewer columns show and the rest are paged, with `‹` and `›` on
  the title row.
- ← → ↑ ↓ (or `h` `l` `k` `j`) select. Alt+← and Alt+→ (`H`, `L`) move the
  selected card to the next column, at its place there; Alt+↑ and Alt+↓
  (`K`, `J`) move it within its column. Space grabs it, the arrows carry
  it, Space drops it and Esc puts it back. A mouse drag carries it too.
- Each move goes to **`.on_board_move(|step, cx| ..)`** as a `BoardMove`
  (`from` and `to`, each a column and an index) for the app to make in
  its own cards with `step.apply(&mut columns)`; without it the cards do
  not move.
- Titles are in `board.title`, boxes in `board.card`, the selected one in
  `board.selected`, a carried card marked `↕`. A screen reader hears a
  grid valued by the selected card (`Doing, card 2 of 3: Review`), and
  each move is announced (`Moved to Done, 1 of 1`). The kit example opens
  one with `b`.

### A pager strip

`pager(page, || pages)` shows which page a `Signal<usize>` is on, from 0,
as `‹ 2 of 5 ›`, or a dot a page with `.pager_dots()` (`○ ● ○`). With the
focus, ← and → (PageUp, PageDown) go back and on, Home and End to the
ends; a click on an arrow or a dot goes there. The app shows the page: a
list's or a table's rows from `page * per_page`, or a `switch` of pages.

### Clickable spans of markup

A span of markup in a `text` or `label` can run an action, as Textual's
`[@click=…]` does:

```rust
label("[@click=save]Save[/] · [@click=app.quit]Quit[/] · [link=https://example.com]Docs[/]")
    .focus_spans()
```

- **`[@click=name]…[/]`** runs the action `name` when it is clicked:
  the binding of the focused node or one above it whose id
  (`.binding_id(..)`) or description is `name`, else one of the app's
  own, `quit`, `bell`, `help` or `palette` (also as `app.quit`, …).
  `cx.run_action(name)` does the same from a handler. Arguments in the
  tag (`[@click=open('a.txt')]`) are rich's handler syntax.
- **`.on_span(|cx, target| ..)`** takes the clicks instead, with a
  `SpanTarget`: `Action { name, args }` or `Link(url)`. With it,
  `[link=url]` spans are clickable too.
- **`.focus_spans()`** lets the text take the focus: ← and → pick a span
  (in the theme's `link.focus` style, reversed by default), and Enter or
  Space runs it. Its links open with the system's opener unless
  `on_span` takes them. Without either, a link is left to the terminal
  (an OSC 8 hyperlink), and a click on it may start a selection.

## Dials, ratings and carousels

Three nodes for what a dashboard or a web page states rather than asks:
a value in a range, a score, and a strip of items too wide to show at
once. `examples/indicators.rs` has all of them, a speed test's two dials
over a shelf of rated items:

```bash
cargo run -p rs-rich-intuituive --example indicators
```

```text
--8<-- "crates/rich-intuituive/tests/snapshots/indicators_example.txt"
```

```rust
use intuituive::{carousel, dial, rating, rating_input};

dial(move || speed.get(), 0.0..=1000.0)       // a 270° arc, the reading inside
    .unit("Mbps")
    .caption("Download")
    .bands(100.0, 800.0, 1000.0);              // as a <meter>'s low, high, optimum
rating(|| 4.5, 5);                             // ★★★★½ 4.5
rating_input(mine, 5).label("Your rating");    // set by keys, digits, clicks
carousel(|| items.len(), first, |i| card(i))   // ‹ … › and 1–4 of 12
    .item_width(14)
    .on_page(|first| load_more(first));
```

### Dials

`dial(value, range)` draws what `value` returns (a closure that may read
signals, so it follows them) as an arc filled up to it: 270° open at the
bottom, or any `.sweep(degrees)` (180 for a half circle, 360 for a ring).
The reading sits in the middle, in big [`digits`](plugins.md#levels-sparklines-and-big-text)
when they fit inside the arc and in text when they do not; `.unit(..)`
goes under it, the range's two ends under the arc's ends
(`.range_labels(false)` hides them), and `.caption(..)` at the bottom.
The reading is the value with as many decimals as the range calls for
(none for a range of 100 or more, one for 10 or more, two below);
`.readout(|| ..)` says it another way.

The arc is Braille dots, eight a cell, so it is round from 10 by 5 cells
up; `.arc_mode(PixelMode::HalfBlocks)` draws it solid in half blocks. In a
smaller box, and in text mode, a dial is one row: the caption, a bar in
eighths and the reading, `CPU ██████▎░░░░░░░░ 42 %`.

The filled arc and the reading take the style of the zone the value is
in. `.bands(low, high, optimum)` colours as a browser colours an HTML
`<meter>`: the region holding the optimum is `good`, the next `warn`, the
far one `bad`. `.zones([(60.0, "good"), (90.0, "warn"), (120.0, "bad")])`
names a style for each threshold (a theme style or a style). With neither,
it is `dial.fill` (else `accent`); the rest of the arc is `dial.track`
(else `muted`), the ends and the unit `dial.label`, the caption
`dial.caption` (else `bold`).

A dial is a `meter` to assistive technology, its value the reading and
unit: `Download, meter: 287 Mbps`, and a browser gets `aria-valuetext`.

### Ratings

`rating(value, out_of)` shows a score in stars, to the nearest half:
`★★★★½ 4.5`, the number to one decimal. It is an image named by its
score, `4.5 out of 5` (with a `.label`, `Rating: 4.5 out of 5`). In text
mode it is `4.5/5`. The stars are `rating.on` (else `warn`), the empty
ones `rating.off` (else `muted`), the number `rating.score`.

`rating_input(value, out_of)` is one the user sets, held in a
`Signal<f64>`: ←/↓ and →/↑ take a star off or add one, Home and End set
none and all, a digit sets that many, a click sets up to the star clicked
(a second click on it makes it a half), and the wheel adds and takes off.
It is a slider, `Your rating, slider: 4 out of 5`.

### Carousels

`carousel(len, first, item)` shows `len()` items a page at a time, side
by side: `item(i)` builds the node for item `i` when its page shows (and
the node is kept while it stays shown), and `first` holds the first item
shown, so the app can read the page and set it. A page holds as many
items as fit at `.item_width(cells)` (16 by default) with a cell between
them, so it follows the terminal's width; `.per_page(n)` fixes it. The
last page is kept full: `9–12 of 12`, not `11–12`.

`‹` and `›` at the ends turn the page (dimmed at the ends of the items),
and a counter under it says what shows, `1–4 of 12`. `[` and `]` turn
pages from anywhere inside it; with the strip focused, ← and →, PageUp
and PageDown, Home and End do too. A click on an arrow turns the page,
and so does the wheel with Shift (the wheel alone scrolls what the strip
is in). When a key turns the page from inside an item, the focus moves to
the new page's first item rather than vanishing with the old one.
`.on_page(|first| ..)` hears each turn the user makes: to load more, or
to scroll something else along.

The arrows are `carousel.control` (else `accent`), the counter
`carousel.counter` (else `muted`). It is a region whose value is the
counter: `Shelf, region: 1–4 of 12`.

## Your own widgets

Anything the built-in nodes do, a widget of yours can do too. It
implements `Widget`, and `widget(w)` makes a node of it, which takes every
builder (`.flex`, `.panel`, `.on_key`, `.name`):

```rust
use intuituive::widget::{widget, Canvas, DrawCx, EventCx, MouseExt, Used, Widget, WidgetEvent};

/// A counter that a click or `+` counts up.
struct Counter(u32);

impl Widget for Counter {
    fn name(&self) -> &'static str {
        "counter"
    }

    fn draw(&mut self, cx: &mut DrawCx, canvas: &mut Canvas) {
        let style = cx.style("accent", "bold");
        canvas.print(0, 0, &format!("count {}", self.0), Some(&style));
    }

    fn event(&mut self, cx: &mut EventCx, event: &WidgetEvent) -> Used {
        match event {
            WidgetEvent::Key(key) if *key == Key::char('+') => {}
            WidgetEvent::Mouse(mouse) if mouse.is_press() => {}
            _ => return Used::No,
        }
        self.0 += 1;
        cx.redraw();
        Used::Yes
    }

    fn focusable(&self) -> bool {
        true
    }
}
```

What a widget can do:

- **`draw`** writes cells on a `Canvas`, the widget's rectangle in its own
  coordinates. It writes with `print`, `set`, `set_cell`, `fill`,
  `fill_with` (a glyph), `clear`, `lines` (rendered rich segments) and
  `render` (any rich renderable). It can also write one row of markup with
  `markup`, draw a rounded edge with `border`, lay a style over cells with
  `restyle`, and move everything up with `scroll_up`. `cell(x, y)` reads
  what is there now (its `symbol()` and `style()`). Signals read here make
  it draw again.
- **`draw_over`** draws after its children, over what they drew, in every
  frame where the widget or a node inside it drew: a badge, a highlight,
  an effect. Its canvas is not cleared, and what it writes is sent. When
  only a child drew, the rest of the canvas still holds what `draw_over`
  wrote before, so an overlay should come out the same when it runs twice
  (restyling cells does), or the widget should not be `retained`.
- **`event`** gets these events:
  - keys while the focus is on it or inside it (with nothing focused,
    while the pointer is over it), and `KeyUp` when one is let go (from a
    terminal with the kitty keyboard protocol, for keys other than plain
    text, Enter, Tab and Backspace unless the app asks for
    [every key](input.md#held-keys-releases-and-key-repeat));
  - mouse events over it, and pasted text;
  - `Focus`, `Hover` and `Resize` when the focus or the pointer comes or
    goes, or its size: after the frame it is first laid out in, and
    whenever its size changes (a widget drawing that first frame reads its
    size from the canvas);
  - `Preview`: keys on their way to the focused node inside it, first,
    when its `previews_keys` is true (a container's shortcuts that win
    over its children's).

  Keys, releases, the mouse and paste it does not use bubble on. `cx.redraw()`
  draws it again after a change to its own state, and `cx.app()` can
  quit, open a screen or move the focus.
- **Hover and the pointer:**
  - `cx.hovered()` in `draw` redraws the widget only when the pointer
    enters or leaves it.
  - `cx.pointer()` gives the pointer's cell inside it, for hover effects
    on a part.
  - `cx.report_movement()` turns on movement events without redrawing on
    them.
- **Where it is:** `cx.rect()` in `draw` is its rectangle on the screen
  (in a viewport's content, inside one), as `EventCx::rect` is in
  `event`: for what is drawn outside the cells, a terminal graphic over
  the widget.
- **A picture a cell at a time:** `canvas.put_rgb(x, y, '▀', Some(fg),
  Some(bg))` sets one cell with plain RGB colours, building no segment
  and no style (the pixel nodes draw with it): a full screen of half
  blocks whose every colour changes each frame costs about 8 ms at
  160x50 in a release build, painting included (`tests/pixel_frames.rs`).
  Styles no cell uses any more are dropped between frames, so such a
  screen keeps only a frame's worth of them.
- **`measure`** says how big it wants to be, for `Size::Auto` and for
  modals sized to their content. `MeasureCx::measure`, `extent` and
  `stack` measure and lay out children as the built-in nodes do.
- **`children` and `layout`** make it a container. Its children are
  ordinary nodes, drawn after it, so it can draw chrome round them (a
  header, a scrollbar). `layout` runs each time the widget draws, before
  `draw`, and the signals it reads lay it out again.
- **`retained`** keeps what it drew. When only its own state changed, the
  canvas is not cleared, only the cells it writes are sent, and its
  children redraw only where it drew over them. `cx.repaint()` says when
  it must draw everything. A border that changes colour on focus, or a
  log that scrolls, costs a few cells.
- **`viewport` and `scroll`** show its children through a window. They
  are laid out at their full size, drawn offscreen with their own damage,
  and copied out where the widget looks. Clicks and the caret are
  translated through it.
- **`overlapping`** lets its children overlap, later ones on top, as
  [`layers`](layout.md#layers) does: when any of them is to draw, they all
  draw once, bottom first, none clearing what is under it, so the ones
  below show where a later one draws nothing; a click goes to the later
  one.
- **`caret`** places the text caret while it has the focus.
- **`access_text`** says what it shows to assistive technology (`Level
  42%` for a meter of block glyphs): the widget is read as text with that
  name, after a `.label` code gave it, in the accessibility tree, linear
  mode and to a screen reader, with no `described` child to wrap.
- **`cx.now()`** in `draw` is the app's clock, the time its loop (or a
  test's `update` and `advance`) gave it: a peak that holds for a second,
  a stall seen after five, tested frame by frame.

Every built-in node is a widget built on this trait: text, labels,
renderables, columns, rows, grids, panels, padding, `each`, `switch`,
logs, hosted components and `scroll`, as well as `table`, `tabs`, `tree`,
the split panes, the calendar and the menus. `leaf` is still the shortest
way to a node that only draws, and `component` hosts rs-rich-interact
components, which also run outside an app.

The `meters` example is a whole board of widgets of their own
(`cargo run -p rs-rich-intuituive --example meters`). Each meter keeps
what it drew and redraws only its inside rows on a new sample; it redraws
its border on `Focus`, sizes its sparkline on `Resize`, reads the sample
under the pointer, and eases its gauge with an animation. The board that
holds them sees keys first (`previews_keys`), and while it is paused it
keeps them from the meters.

![Four meters, each a widget of its own](../../media/tapes/intuituive/meters.png)

## Effects

`effect(node, |canvas, cx| …)` runs a closure over what a node drew, with
no widget to write: ratatui's post-processing of `frame.buffer_mut()`. The
closure reads cells with `canvas.cell(x, y)` and writes them back. It runs
whenever the node or anything inside it drew, always over what the node
drew afresh, so an effect that moves cells comes out the same each time.
The signals it reads draw it again, so a timer or an animation drives it:

```rust
let phase = signal(0u16);
every(Duration::from_millis(16), move |_| phase.update(|p| *p += 1));
effect(app_body, move |canvas, _cx| {
    // Each column drips a little further down every frame.
    let phase = phase.get();
    for x in 0..canvas.width() {
        let drop = (phase * (x % 3 + 1) / 2).min(canvas.height());
        let column: Vec<_> = (0..canvas.height())
            .map(|y| canvas.cell(x, y).map(|c| (c.symbol().to_string(), c.style().cloned())))
            .collect();
        for y in 0..canvas.height() {
            let (symbol, style) = match y.checked_sub(drop) {
                Some(from) => column[from as usize].clone().unwrap_or_default(),
                None => (" ".to_string(), None),
            };
            canvas.set_cell(x, y, &symbol, style.as_ref());
        }
    }
})
```

Three frames in (`tests/effects.rs`):

```text
--8<-- "crates/rich-intuituive/tests/snapshots/effect_drip.txt"
```

### Effect presets

`intuituive::fx` has the effects most apps want, ready made, each timed
and eased on the app's clock (so a test steps it exactly), and each an
`effect` underneath. Play one over any node:

```rust
use intuituive::fx;

// Once, when the node first draws.
fx::play(welcome, fx::fade_in(Duration::from_millis(400)))
```

| Preset | What it does |
|---|---|
| `fade_in(d)` / `fade_out(d)` | Each cell's colours from (to) the background colour; faded out, the cells are blank |
| `dissolve(d)` / `coalesce(d)` | The cells go (come) one by one, in a scattered order |
| `sweep(direction, d)` | The cells show as a soft edge moving toward `direction` passes them |
| `slide_in(direction, d)` | The node slides in toward `direction`, coming to rest where it belongs |
| `hsl_shift(hue, saturation, lightness, d)` | The colours turn round the wheel, and lighten or darken |
| `glitch(d)` | Noise glyphs and rows jumping sideways, worst half way, gone at the end |
| `rain()` | Digital rain falling over the node, for ever |
| `shimmer(period)` | A band of light crossing text on the slant, for ever |
| `skeleton(period)` | What the node shows as bars pulsing dim to bright, for ever: a view whose data is loading |
| `placeholder(widths)` | A node: skeleton bars of the widths given, read as "Loading" |

An `Fx` composes. `fx::sequence([..])` runs effects one after another
(the last holds its end), `fx::parallel([..])` at once, `fx::wait(d)` is a
pause; on an effect, `.delay(d)` holds its start first (a fade in delayed
stays hidden), `.hold(d)` its end after, `.repeat(n)`, `.forever()`,
`.ping_pong()`, `.reversed()`, `.limit(d)` and `.easing(Easing::…)`
(a preset's own easing, or a whole sequence's timeline):

```rust
let ms = Duration::from_millis;
// In, held, out, held, again and again.
let cycle = fx::sequence([
    fx::coalesce(ms(900)).hold(ms(900)),
    fx::dissolve(ms(900)).hold(ms(400)),
])
.forever();
```

How it is played decides when:

- `fx::play(node, fx)` runs once, from when the node first draws (a page
  of a `switch` built later plays when it shows).
- `fx::play_when(node, fx, || cond)` runs from its start each time the
  condition turns true: a flash when a value changes, a glitch on an
  error.
- `fx::play_while(node, fx, || cond)` runs while it holds, the node as it
  is otherwise: `play_while(table, fx::skeleton(period), move ||
  loading.get())`.
- `fx::transition(node, fx, || shown)` plays forwards as the node shows
  and backwards as it goes, and hides it (`shown_when`) once back at the
  start; a change half way turns round from where it is.

A running effect asks for a frame every `fx::FRAME` (16 ms); once it is
over it asks for none, and its last state stays, so a finished fade costs
nothing. In accessible and linear mode there is no motion: an effect is
drawn at its end at once (an endless one at its start, where a skeleton
is still bars and rain has not begun), as `cx.animate` does.

The colours come from the theme: the `fx` style's background is the
colour cells fade to (black unless set) and its colour the one assumed for
text that has none; `fx.shimmer`, `fx.rain` and `fx.skeleton` (its colour
the dim end of the pulse, its background the bright end) colour those
presets:

```rust
let theme = Theme::light().style("fx", Style::parse("grey30 on white")?);
```

`Fx::new(length, |frame, canvas, cx| …)` makes your own: it gets the
canvas as `effect` does, and a `Frame` with its eased `progress` (0 to 1)
and `elapsed` time; `Fx::endless` one that never ends. It composes and
plays like the presets.

Coalesce and dissolve, frame by frame (`tests/fx.rs`):

```text
--8<-- "crates/rich-intuituive/tests/snapshots/fx_dissolve.txt"
```

#### A splash screen

`fx::splash(cover, hold, app)` fades the cover in, keeps it for `hold`,
fades it out, and fades the app in in its place; Enter or Esc skips it.
The cover is any node, so with the `art` feature it is an image:

```rust
App::new(|| {
    let logo = image("logo.png").fixed(12);
    fx::splash(logo, Duration::from_secs(1), main_view())
})
```

`examples/fx.rs` is a gallery of every preset, after a splash:
`cargo run -p rs-rich-intuituive --example fx`.
