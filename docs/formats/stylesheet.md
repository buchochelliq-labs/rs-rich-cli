# The stylesheet language

intuiTUIve's stylesheets (`App::stylesheet`, `App::stylesheet_file`,
`Stylesheet::parse`, often kept in a `.tcss` file) are a CSS subset that
styles and lays out nodes. This page is the grammar rs-rich-intuituive
reads and what it promises, decided in
[#958](https://github.com/buchochelliq-labs/rs-rich-cli/issues/958) item 8.
It is a promise for the life of rs-rich-intuituive 1.x.

## Compatibility

- What a version accepts keeps its meaning in every later 1.x: a property,
  value, state, media feature, selector form or precedence rule is not
  removed or changed in a minor.
- New properties, values, units, states and media features come in minors.
- **A sheet written for a newer version loads in an older one.** A
  property, a state, an `@media` feature or an at-rule the version does not
  know is skipped, with a warning, and the rest of the sheet applies:
    - an unknown property leaves out its declaration;
    - a selector with an unknown state is left out (the others of its list
      stay, and so do the rule's declarations for them);
    - an `@media` block with an unknown feature is left out whole;
    - an unknown at-rule is left out: a statement (`@name …;`) up to its
      `;`, a block (`@name … { … }`) up to its `}`.
- Each warning is in `Stylesheet::warnings()`, with its line, column and
  message. `App::stylesheet` and `App::stylesheet_file` show the first in a
  toast, with how many more.
- What is malformed in what the version knows is an **error**, and the
  whole sheet is refused: a value a known property does not take, a
  selector that is not one, an unclosed block or comment, an `@media`
  block inside another, nesting past the limit. `App::stylesheet` shows it
  in a toast and runs without the sheet; `App::stylesheet_file` keeps the
  last sheet that parsed. A misspelt property (`colour`) is an unknown
  property, so it is a warning, not an error.
- Node kind names (`label`, `table`, `panel`, `column`, …: what the
  inspector shows) are part of the promise: a kind name changes only in a
  major.

## Comments, variables and limits

`/* … */` comments may stand anywhere; one that never ends is an error.

`$name: value;` at the top level (not inside a rule) declares a variable.
Later values that say `$name` have its value put in. A `$name` that is not
declared is the theme's style of that name (`$accent`, `$muted`, …), read
when the sheet applies.

Rules nest at most 32 deep, and the text nesting and variables expand to
(each nested selector, read with its parents', and each value with its
variables put in) is at most four times the sheet's length, or 64 KiB for a
shorter sheet. Past either, the sheet is an error, so a sheet parses in
time linear in its length.

## Rules and selectors

```css
selector, selector { property: value; property: value; }
```

A selector is compounds joined by a space (a descendant) or `>` (a child).
A compound is any of, in any order:

| part | matches |
|---|---|
| `kind` | the node's kind (`label`, `panel`, `table`, …) |
| `*` | any node |
| `#name` | the node's name (`Node::name`) |
| `.class` | one of its classes (`Node::class`, `Node::class_when`) |
| `:state` | a state, below |

Sibling combinators (`+`, `~`) are not part of the language (an error).

### States

| state | holds when |
|---|---|
| `:focus` | the node has the focus |
| `:focus-within` | it or a node inside it has the focus |
| `:hover` | the pointer is over it |
| `:blur` | it does not have the focus |
| `:selected` | it is selected (a list's row, a tab) |
| `:disabled`, `:enabled` | it is disabled, or not |
| `:error` (also `:invalid`) | it reports an error |
| `:can-focus` | it takes the focus |
| `:first-child`, `:last-child` | it is first or last among its siblings |
| `:first-of-type`, `:last-of-type` | first or last among its siblings of its kind |
| `:odd`, `:even` | its place among its siblings, from 1 |
| `:empty` | it has no children |
| `:dark`, `:light` | the theme is dark, or light |
| `:ansi` | the theme's colours are the terminal's own |
| `:nocolor` | the console shows no colour (`NO_COLOR`) |
| `:inline` | the app is inline (`App::inline`) |

An ancestor compound that is only `:dark` or `:light` (`:dark #logo`) is
about the app, so it holds at the top as well.

### Nesting

A rule may hold rules: `&` is the parent selector (`&:hover { … }`,
`& .title { … }`); a nested selector without `&` is a descendant
(`.title { … }`), or a child with a leading `>`. Each is read as its
flattened form, after its parent.

### Precedence

The more specific rule wins: names count first, then classes and states,
then kinds. Between rules equally specific, the later one wins. What code
sets on a node (`.fixed(3)`, `.style(…)`) wins over every rule.

Colours and text styles follow the states and conditional classes as they
change. Layout properties (sizes, padding, margin, the border, `display`,
`dock`, gaps, grid tracks, alignment) are decided by kind, name and fixed
classes, again whenever the viewport crosses an `@media` bound.

## `@media`

```css
@media (max-width: 80) and (min-height: 20) { #sidebar { display: none; } }
```

A condition is `(min-width: N)`, `(max-width: N)`, `(min-height: N)` or
`(max-height: N)`, in cells, inclusive, joined by `and`. Width and height
are the app's viewport. `@media` blocks do not nest.

## Properties

Colours are rich's colour names (`red`, `bright_black`, `#ff8800`,
`rgb(1,2,3)`, `color(214)`) or a `$variable`. Cells are whole numbers. A
size is `N` (cells), `N%`, `a/b` (a fraction), `Nfr` (a flexible share) or
`auto` (the content's).

| property | value |
|---|---|
| `color`, `background` | a colour |
| `text-style` | words: `bold`, `dim`, `italic`, `underline`, `reverse`, `strike`, `blink`; `none` turns them all off |
| `border`, `outline` | a kind (`round`, `square`, `heavy`, `double`, `ascii`, `dashed`, `dotted`, the dashed variants, `inner`, `outer`, or `none`), then a colour |
| `keyline` | `none`, `thin`, `heavy` or `double`, then a colour |
| `border-title`, `border-subtitle` | a quoted string |
| `border-title-align`, `border-subtitle-align` | `left`, `center` or `right` |
| `border-sides` | `all`, `none`, or any of `top`, `right`, `bottom`, `left` |
| `border-collapse` | `collapse` or `separate` |
| `text-align` | `left`, `center`, `right` or `justify` (`start`, `end`) |
| `text-wrap` | `wrap` or `nowrap` |
| `text-overflow` | `clip`, `ellipsis` or `fold` |
| `size` | a size |
| `min-size`, `max-size` | cells |
| `padding`, `margin` | one to four cells (top, right, bottom, left as in CSS) |
| `visibility` | `visible` or `hidden` |
| `scrollbar-color`, `scrollbar-background`, `scrollbar-color-hover` | a colour |
| `scrollbar-size` | two cells, across then down; `scrollbar-size-horizontal`, `scrollbar-size-vertical`: one |
| `offset` | two offsets, across then down; `offset-x`, `offset-y`: one (cells, may be negative) |
| `opacity`, `text-opacity` | a fraction (`0.5`) or a percentage |
| `tint` | a colour, then how much of it (a percentage) |
| `hatch` | `none`, or a kind (`left`, `right`, `cross`, `horizontal`, `vertical`) or a quoted character, then a colour and how much of it |
| `gap` | cells |
| `grid-columns`, `grid-rows` | one or more sizes |
| `display` | `none` or `block` (`flex`) |
| `dock` | `top`, `bottom`, `left` or `right` |
| `align-items`, `align-self` | `start`, `center`, `end` or `stretch` (`align-self` also `auto`) |
| `justify-content` | `start`, `center`, `end`, `space-between`, `space-around` or `space-evenly` |
| `flex-wrap` | `nowrap` or `wrap` |
| `align-content` | `start`, `center`, `end`, `space-between`, `space-around`, `space-evenly` or `stretch` |

The exact words each value takes are the error messages' lists; the parser's
tests (`crates/rich-intuituive/src/sheet.rs`, `tests/stylesheet.rs`) pin
them. The `stylesheet` fuzz target feeds `Stylesheet::parse`.
