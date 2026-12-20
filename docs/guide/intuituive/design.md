# The design language

An app built on intuiTUIve looks deliberate before its author styles
anything. That look is a set of decisions, written down here and applied by
default: a theme with a page and three steps above it, colours that each
mean one thing, one way to show the selection and the focus, levels for
what floats, and a spacing scale. The default theme is called **Tide**.

![The design example in the default theme: the roles as swatches, the four levels, a row of buttons, two fields and a list with its selected row](../../media/tapes/design/dark.png)

The screen above is `examples/design.rs`
(`cargo run -p rs-rich-intuituive --example design`). It names no colour:
every style in it is a role, so it follows whichever theme is in use.

## Roles

App code names a **role**, never a colour. A role is a style of the theme,
by name: in markup (`[muted]…[/]`), as a node's style
(`.style("surface")`, `.fg("primary")`), in a stylesheet
(`color: $muted;`), or from code through
[`Theme::role`](https://docs.rs/rs-rich-intuituive/latest/intuituive/struct.Theme.html)
and `intuituive::design::Role`.

| Role | What it is for |
|---|---|
| `background` | The page: what everything sits on. |
| `surface` | Cards, fields, sidebars: one step up, no border. |
| `panel` | Bars, pop-ups and dialogs. |
| `boost` | Hover, chips, a default button. |
| `selection` | The selected row: a tinted ground, text at full strength, bold. |
| `selection-blur` | The selected row of a list that does not have the focus. |
| `backdrop` | What is behind a modal, dimmed. |
| `shadow` | Under anything that floats. |
| `border` | A panel's outline. |
| `text`, `muted`, `faint` | Body text, secondary text, captions. |
| `disabled` | What cannot be used. |
| `primary` | Links and the one main action. |
| `focus` | The focused panel's border and title, a focused field's underline. |
| `solid` | The main action's face: its label on the primary ground. |
| `accent` | Highlights. |
| `key` | A key in a hint: `[key]q[/] [muted]quit[/]`. |
| `hint` | A label over content that must be read at once (a link's hint, a badge): the page's ink on the accent ground, bold. |
| `success`, `warning`, `error` | States, and nothing else. |
| `link` | A link's text. |
| `diff-added`, `diff-removed` | The grounds of added and removed lines. |

```rust
use intuituive::design::Role;
use intuituive::prelude::*;

let empty = label("[muted]No results.[/] [key]n[/] [muted]new search[/]");
let saved = label("saved").fg(Role::Success.name());
```

Every built-in theme defines every role: Tide, the 16-colour presets
(`dark`, `light`, `mono`) and the themes made from Textual's palettes. The
names the presets had before are still there and are the roles: `good` is
`success`, `warn` is `warning`, `bad` is `error` in bold, `selected` is
`selection`. A theme that leaves a role out (one whose styles an app
replaced) gets the 16-colour preset's value for it.

## The themes

| Theme | Name | |
|---|---|---|
| Tide dark | `tide-dark` | The default: `Theme::default()`, `Theme::tide_dark()`. |
| Tide light | `tide-light` | `Theme::tide_light()`. Designed for a light ground, not inverted. |
| The presets | `dark`, `light`, `mono` | Sixteen terminal colours, as before 0.1.1. |
| Textual's | `nord`, `gruvbox`, … | From a palette, with the same roles and look. |

![The same screen in the light theme](../../media/tapes/design/light.png)

A user picks a theme for an app that sets none with
`INTUITUIVE_THEME=tide-light`; an app sets one with `App::theme`, or lets
the user switch with the palette's *Theme* command.

### The page is painted

A full-screen app in Tide paints its `background` and `text` under every
cell, so the grounds step as designed whatever the terminal's own colours
are. It is how the frame is written, not part of the screen: a test that
reads `driver.screen()` or `testing::styled` sees what the app drew, and
`driver.ground()` has the colours under it. `Theme::ground(false)` leaves
the terminal's own background; an inline app never paints.

### Fewer colours

Tide is written for true colour and has a checked form for each lesser
depth. The app draws in the form its console shows
(`Theme::for_colors`).

- **256 colours.** Each role is an xterm palette entry chosen for it. The
  nearest entry to the true colour would run the four grounds together and
  turn the tints grey.
- **16 colours.** There is no step to give, so the page, surfaces and
  panels are the terminal's own background and depth is left to borders.
  The selection is still a ground and a bar. A face that has to show as a
  block (a default button, a chip) is reverse video, the one case that is.
- **No colour.** The `mono` preset.

![The 256-colour form](../../media/tapes/design/colours-256.png)

![The 16-colour form, in the recorder's own sixteen colours](../../media/tapes/design/colours-16.png)

A terminal is taken for true colour unless the environment says less: a
`TERM` known for 16 colours, Apple's Terminal (256), or
`INTUITUIVE_COLORS` set to `256`, `16` or `none`. An app that passes its
own console (`App::console`) decides for itself.

The tests hold the numbers. In true colour and in 256 colours, text is at
least 7:1 on every ground; muted text and the primary colour at least
4.5:1 on the page, a surface and a panel; the accent and the state colours
at least 4.5:1 on the page and a surface; the main action's label at least
4.5:1 on its face. Six of the light theme's colours and two of the dark
one's were moved from the first design to meet them.

## Selection and focus

**A selected row is the `selection` ground under a bar** at its left edge,
with its text at full strength and bold. Never reverse video. Lists,
tables, trees, menus, completions and the command palette all draw it the
same way, and keep two cells at the left of every row for the bar, so
nothing shifts when the selection moves. A list that does not have the
focus shows `selection-blur`: the ground, without the bar.

A selected tab is the same: the ground, with the bar in the first cell of
its padding, so the titles do not move. A diff's hunks can be panels
(`DiffOptions::hunk_panels`): the hunk under the cursor then has its
border in the focus colour, as a focused panel does.

**The focus is one treatment.** The focused panel's border and title take
the `focus` colour; an unfocused panel has a quiet border and its title in
text. A focused one-line field shows it on its underline, in the same
colour; a field in error shows the error colour there. A focused control
without a border (a checkbox, a switch) sits on the selection ground.

An app's own symbol (`.symbol("> ")`) or selected style still wins: the
bar is the default, not a rule the widget enforces.

## Levels

Depth comes from the ground stepping up. A border is for a group with a
name.

| Level | Ground | Border | Shadow | Backdrop |
|---|---|---|---|---|
| Base | `background` | none | no | no |
| Surface | `surface` | none | no | no |
| Raised panel | the ground it is on | `border`; `focus` with the focus | no | no |
| Pop-up | `panel` | `focus` | yes | no |
| Modal | `panel` | `focus` | yes | yes |

`.elevation(Elevation::Surface)` gives a node a level's ground. Pop-ups
and modals get theirs without asking: `cx.popup` casts a shadow, and
`cx.modal` and the built-in dialogs also dim what is behind them.
`ModalOptions::no_shadow()`, `no_backdrop()` and `plain()` turn that off,
and `shadow("…")` and `backdrop("…")` still take a style of your own.
A shadow is the `shadow` ground, a step darker than what it falls on, one
cell to the right and one row down. Toasts float the same way, inside the
screen's margin and inside the innermost panel at their corner, so a
toast's box never lies across a panel's border.

![A dialog over the design example: what is behind it is dimmed, and the box casts a shadow](../../media/tapes/design/dialog.png)

## Buttons and chips

A button is one row tall, however much room the layout gives it. Only the
screen's main action is solid.

| Variant | Face |
|---|---|
| `Primary` | `solid`: the label on the primary ground. One per screen. |
| `Default` | Text on `boost`. |
| `Danger`, `Success`, `Warning` | The state's colour as text, on `panel`. |
| disabled | `faint` on `surface`. |

A chip is text on `boost`. Key hints are a key in `key` and its label in
`muted`, once per screen: not in a dialog and again in the footer.

## Spacing

One scale, in cells: 0, 1, 2 and 4 across; 0 and 1 down.

| Token | Code | Stylesheet | Cells |
|---|---|---|---|
| none | `space::NONE` | `$space-none` | 0 |
| small | `space::SMALL` | `$space-small` | 1 |
| medium | `space::MEDIUM` | `$space-medium` | 2 |
| large | `space::LARGE` | `$space-large` | 4 |
| a section's gap | `space::SECTION` | `$space-section` | 1 row |
| a panel's padding | `space::PANEL` | `$pad-panel` | 1 across, 0 down |
| a surface's padding | `space::SURFACE` | `$pad-surface` | 2 across, 1 down |
| a dialog's padding | `space::DIALOG` | `$pad-dialog` | 2 across, 1 down |

A bordered panel pads its content one cell either side by default, so the
text in neighbouring panels lines up. A panel whose content keeps its own
inset does not: a list, table or tree (the bar's column), a scroll view (so
its scroll bar stays at the edge), a text area, or a `.padding(…)` from
code. A stylesheet's `padding` always wins.

```css
#card { padding: $pad-surface; background: $surface; }
```

## Do and don't

| Do | Don't |
|---|---|
| Name a role: `[muted]`, `.fg("error")`. | Name a colour: `[dim]`, `[red]`, `#5cb6ff`. |
| Step the ground for a card or a sidebar. | Put a border round everything. |
| Keep borders for groups with a name. | Use a border where a surface would do. |
| One solid button for the main action. | A row of solid buttons in three colours. |
| Let the selection be a ground and a bar. | Reverse the selected row. |
| Use `success`, `warning`, `error` for states. | Use them for decoration. |
| Show key hints once. | Repeat them in a dialog and the footer. |
| Take paddings from the scale. | Choose a padding per call. |

A test in the crate keeps intuiTUIve itself to the first row: no string in
a component's source may hold a colour
(`tests/tide_theme.rs`, `component_code_holds_no_colour`).

## Testing an app

A headless driver draws an app in the same theme a terminal would. A test
suite written against the 16-colour preset keeps its expectations by
pinning it, in code (`.theme(Theme::dark())`) or for every test at once:

```toml
# .cargo/config.toml
[env]
INTUITUIVE_TEST_THEME = { value = "dark", force = false }
```

`INTUITUIVE_TEST_THEME` names the theme a headless driver uses for an app
whose code sets none. An app run on a terminal never reads it. This
repository's own suites pin `dark` this way, and test Tide in
`tests/tide_theme.rs`.

## What is not here yet

An icon set with fallbacks, built-in empty, loading and error states,
light or dark chosen from the terminal's background, and density modes are
planned and not part of this page's promises. Components hosted from
rs-rich-interact (`component(…)`) keep that crate's own colours, apart
from the command palette.
