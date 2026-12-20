# Forms and controls

A page's controls become [intuiTUIve](../intuituive/index.md) widgets:
fields, check boxes, radios, selects, sliders and buttons. What you do to
a widget becomes an action on the real page in Chrome, checked first so
it never lands on the wrong thing.

Here, against a real Chrome, a field is typed into and applied, a check
box ticked, and the form sent to a page that reads the query back:

| Filled in | Sent |
|---|---|
| ![The form with the name applied and the check box ticked](../../media/tapes/noctiluca-chrome/live-form.png) | ![The echo page reading the form's query back](../../media/tapes/noctiluca-chrome/live-echo.png) |

## From control to widget

Noctiluca finds controls in Chrome's accessibility tree, by their role,
and gives each the stock widget for it:

| On the page (role) | Widget |
|---|---|
| A link, a button, a tab, a menu item | A button whose label follows the page's name for it |
| A check box | A check box with the page's three states: off, on and mixed |
| A switch | A switch |
| Radio buttons of one group | One radio widget, its choices kept apart by their own element |
| A select (`<select>`) | A select whose choices are the page's options |
| A combo box you type in (a search box with suggestions: `<input role="combobox">`) | A one-line text field. Each suggestion the page lists under it is a control of its own, chosen with a hint or a click |
| A combo box the page draws itself (a button that opens its own list) | A button: using it opens the page's list |
| A slider (a range input) | A slider with the page's minimum, maximum and step, and its number |
| A text field, a search box, a password field, a number field | A one-line text field |
| A rich text editor: an editable box with no role (`contenteditable`, as ProseMirror's), or the textarea an editor types into out of sight (CodeMirror's) | A one-line text field; the hidden textarea's on the editor's last line |

Disabled controls and disabled options stay in view, marked, and cannot be
used. A control's label is its accessible name: what a screen reader
would say.

- **Icon-only buttons** (an icon and no text) take their name from
  `aria-label`, `title`, `aria-labelledby` or an inner drawing's
  `<title>`. A name, or an icon's own name (`<use href="#icon-close">`,
  `class="icon-search"`), that is a known icon's draws its glyph: `[⋯]`
  for "More actions", `[✕]` for "Close", `[🔍]` for "Search". The name is
  still what hints, site keys and `F1` say.
- **Hover-only controls**, transparent until the pointer is over them (a
  card's "More actions"), are not drawn, as Chrome does not draw them;
  they are still on the page's lists, so `Ctrl+K` can bind a key to one.
- A `<label for>` names the control it points at. One that points at
  something that is not a control, or at nothing, stays the text it is.

## Meters, progress bars and ratings

Values a page states in a range are drawn as native ones, read again at
every reading, so a bar that moves on the page moves here:

| On the page | Drawn as |
|---|---|
| `<meter>`, `role=meter` | A bar, green, yellow or red by the meter's `low`, `high` and `optimum`; a narrow meter of a few steps (a signal's "3 of 5 bars") as rising blocks `▁▃▄▆█` |
| `<progress>`, `role=progressbar` with `aria-valuenow` | A bar and its share, `Upload ━━━━━━━━ 40%` |
| A progress with no value | A busy bar, `busy` |
| A roughly square box of at least 10 x 5 cells (a speed test's gauge, a `<canvas>` or `<svg>` given `role=meter`) | intuiTUIve's `dial`: an arc in Braille dots filled to its value, its value text inside (in big digits when they fit), its label under it, and the range's ends when the page states the value in words |
| `role=img` named "4.5 out of 5 stars" or "4.5 / 5" | intuiTUIve's `rating`: stars to the nearest half and the number, `★★★★½ 4.5`; what follows it on its line moves right, so the count keeps its space (`★★★★½ 4.5 12,408`); nothing when the name is not a rating |

Each shows its label (its `<label for>` or accessible name) and its
`aria-valuetext`, else its share. A canvas or drawing that is an
indicator too is drawn as the indicator in its place, by the
[`indicators`](adaptations.md#terminal-adaptations) rule.

## Getting to a control

**In reader mode**, the widgets sit in the page's column, where the page
has them.

<div class="tape-player" data-cast="../../../media/tapes/noctiluca-forms/noctiluca-forms.cast" data-poster="npt:0:3">
  <img src="../../media/tapes/noctiluca-forms/noctiluca-forms.gif" alt="A form in reader mode: hint labels on its controls, a field typed into, a select opened, and the form in the projection">
</div>

Press `f` for [link hints](reading.md#link-hints): every control that is
not disabled gets a label. Typing a field's label focuses its field;
typing a button's, a check box's or a radio's label clicks it. `Tab` and
`Shift+Tab` move from widget to widget.

| The form in reader mode | Its hint labels |
|---|---|
| ![A sign-up form as widgets in reader mode](../../media/tapes/noctiluca-forms/form.png) | ![A label on every control of the form](../../media/tapes/noctiluca-forms/form-hints.png) |

**In the projection**, controls show as faces where Chrome put them
(`[Ada_]`, `‹First mirror ▾›`, `[ Send ]`). A hint on a field, a select
or a slider opens its widget in a box over the page. Esc closes the box.

| The form in the projection | A select's widget in a box |
|---|---|
| ![The form's controls as faces at Chrome's positions](../../media/tapes/noctiluca-forms/form-projection.png) | ![The Mirror select opened from its hint](../../media/tapes/noctiluca-forms/control-box.png) |

## Typing in a field

What you type into a field is a **draft**, kept in Noctiluca until you
press Enter. The line beside the field says where it is:

| Beside the field | Meaning |
|---|---|
| `● edited · Enter applies` | You changed it; the page does not have it yet |
| `… applying` | Sent; waiting for the page |
| `⚠ the page changed it to "…" · Ctrl+R takes it` | A conflict: the page changed the value while you were editing |
| `✗ …` | The page refused it, and why |

![A field typed into: its draft, not yet applied](../../media/tapes/noctiluca-forms/draft.png)

Enter applies the draft: Noctiluca focuses the field in Chrome, selects
what it holds and types the new value, so the page sees real input and its
`input` and `change` events fire. First it checks that the page still
holds the value your edit started from. If the page changed it meanwhile,
nothing is sent, and the field shows the conflict. **What you typed is
never overwritten, and the page's value is never overwritten either.**
`Ctrl+R` in the field drops your draft and takes the page's value.

In a search box, Enter also searches: once the value is applied,
Noctiluca presses Enter in the page's field and closes the editor, so a
search that a script runs (with no form to submit) starts too.

Keys you type in a focused field go to the field, even the ones that are
actions elsewhere. Esc does not leave a field: `Tab` moves on to the next
widget, and the page's keys work again from there.

**Password fields.** A password field's value is never read from the page,
so it never reaches the screen, the model or `--dump`. What you type shows
as `•`. Since its value cannot be read, it has no conflict check: Enter
replaces it with what you typed.

## Check boxes, radios, switches and buttons

Ticking a check box, choosing a radio, flipping a switch or pressing a
button is a real mouse click in Chrome, at the middle of the element. The
widget then follows what the page says. If the page does not change (a
script refused it, say), the widget goes back to the page's state.

Clicking a mixed check box ticks it, on the page as here.

## Selects and sliders

A select lists the page's options. A page can do anything when its
select changes (a sort control reloads the page), so moving through
the options sends nothing: `↑` and `↓`, or a letter, show another option,
and the line beside says `● Enter applies · Esc puts it back`. Enter
applies the option shown; Esc puts the page's back. This is the rule of
Chrome's open option list (and of a select on macOS), not of its closed
select on Windows and Linux, which applies each arrow at once. With
nothing to apply, Enter (or Space, or a click) opens the list, and
choosing in it applies at once. Applying an option sets it on the page's
own element and fires `input` and `change`. A select's box over the
projection closes when the page is replaced under it.
Two options with the same value stay apart, since each is the page's own
element. A disabled option is shown as one ("disabled on the page") and
cannot be chosen.

![A select opened, its disabled option shown as one](../../media/tapes/noctiluca-forms/select.png)

A slider moves by the page's step, between its minimum and maximum, and
sets the page's value as it moves.

## Every action is checked first

Before any action reaches the page, Noctiluca reads the page again and
checks that the control is still there, still the same document, and still
means the same thing. A disabled or read-only control, a stale target or a
changed value refuses the action with a reason ("The "Send" button is
disabled."), and nothing is sent.

A rich text editor's box is a field too. What you type in it is a draft;
Enter sets it in the editor (as typing would) and does nothing else: the
form is posted only by its own button.

## Not supported yet

- **Multi-line text.** A text area, or a rich text editor, is edited in
  a one-line field. Formatting is the editor's own: its toolbar's
  buttons are controls of their own.
- **Choosing a file** to upload.
- **Custom widgets** that do not say what they are in the accessibility
  tree read as text, not as controls.
- **Signing in** is not tested yet: a login form, and every widget through
  the same guarded commit as text fields, come in the forms and tables
  phase. See [what's next](status.md).

Noctiluca never fills in CAPTCHAs or bot checks for you. See
[Privacy and security](privacy.md#bot-checks).
