# Images

`ImageArt` draws a still image in the terminal. It owns the decoded picture,
picks a backend (ASCII, Braille, half blocks, quadrants, or real pixels with
Kitty, iTerm2 or Sixel), and applies
the optional steps in between: fitting and cropping, flattening transparency,
reducing colours, dithering, tone adjustments, rotation and flips.

Use it for thumbnails, previews, a logo in a report, or the picture half of a
tool that already prints tables. It needs the `image` feature
(`cargo add rs-rich-art --features image`).

## The smallest example

The examples on this page draw their own test card, so they need no image file:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:test-image"
```

Render it with half blocks, 48 columns wide:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:quickstart"
```

![The test card drawn with half blocks](../../media/guide/guide_images-quickstart.svg)

For a file, use `ImageArt::from_path("photo.png")?` (PNG, JPEG, GIF and WebP
with the `image` feature; an animation draws its first frame). `ImageArt::from_bytes` decodes from memory
and `ImageArt::new` takes a `Raster` you already have. Every renderable has the
same three constructors, and every decode is bounded by `DecodeLimits` (a pixel
cap checked from the header, a memory cap and a frame cap; see
`rich_art::decode::decode_with` to set your own), failing with a typed
`DecodeError`.

## Modes

`.mode(ImageMode::…)` pins a backend. Each one trades detail, colour and
compatibility differently:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:modes"
```

![ASCII, coloured ASCII, half blocks, quadrants and Braille side by side](../../media/guide/guide_images-modes.svg)

| Mode | What to notice |
|---|---|
| `Ascii` | One character per pixel, chosen by brightness from a density ramp (`rich_art::DEFAULT_RAMP`, spaces through `M`). Works with no colour at all. `.color(true)` also colours each character with its pixel. |
| `Blocks` | `▀` with the top pixel as foreground and the bottom one as background: twice ASCII's vertical detail and every cell painted. Needs colour. |
| `Quadrants` | Splits each cell into 2×2 pixels. A cell still has only two colours, so it picks the split with the smallest error. Sharper edges than blocks. |
| `Braille` | 2×4 dots per cell, each on or off by a fixed brightness threshold. Monochrome. |
| `Sixel` | Real pixels. See [Sixel](#sixel) below. |
| `Kitty` | Real pixels in Kitty's placeholder cells. See [Kitty and iTerm2](#kitty-and-iterm2) below. |
| `Iterm` | Real pixels with iTerm2's inline images (also WezTerm). See [Kitty and iTerm2](#kitty-and-iterm2). |
| `Auto` | The default. ASCII without colour; Kitty, then iTerm2, then Sixel where one is compiled in and the terminal looks able to show it; otherwise blocks. |

Terminal cells are about twice as tall as they are wide. Every backend corrects
for that, so a square image stays square.

## Size

- `.width(columns)` sets the width. Without it the image fills the console
  width (or the table cell, panel or column it is placed in).
- `.height(rows)` sets the height. Without `.fit`, the backends treat it
  differently: ASCII uses it as an exact row count, the others as a cap that
  keeps the aspect ratio.
- `.max_width(columns)` and `.max_height(rows)` are upper bounds that never
  enlarge anything. They are useful when the width comes from the terminal.

The terminal's height does not cap an image: an image taller than the screen
scrolls, like any long output. Rows are capped only by `.height`,
`.max_height`, or a fixed `options.height` from the container rendering it (a
`Layout` region, for one). This is deliberate: shrinking every tall image to
the screen would change output for everyone who scrolls it or pipes it. To fit
the screen, pass its height yourself, as `.max_height(rows)`.

## Fit and crop

`.fit(…)` makes the image fill an exact `width` × `height` box of cells. It
needs both dimensions.

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:fit"
```

![Contain, cover, cover anchored top-left, and stretch](../../media/guide/guide_images-fit.svg)

| Fit | Effect |
|---|---|
| `ImageFit::Contain` | The whole image, centred, with background-coloured padding. |
| `ImageFit::Cover` | Fills the box and crops what overflows. `.anchor(…)` picks what to keep. |
| `ImageFit::Stretch` | Fills the box exactly, ignoring the aspect ratio. |

`ImageAnchor` is `Center` (the default), `Top`, `Bottom`, `Left`, `Right`,
`TopLeft`, `TopRight`, `BottomLeft` or `BottomRight`. It only matters for
`Cover`.

Fitting clamps the width to the space available, and refuses boxes above 16
megapixels (including the intermediate image cover resizes to). Invalid sizes
are reported by [`render`](#strict-rendering); `console.print` then draws
nothing.

## Native size

`.fit(ImageFit::Native)` renders the image at its own size, in whole cells, and
needs no `width` or `height`. Icons, logos and pixel art come out the size they
are, where the default would enlarge them to fill the console.

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:native"
```

![A 16×16 icon at native size in blocks, quadrants and Braille](../../media/guide/guide_images-native.svg)

| Mode | Pixels per cell | A 16×16 image |
|---|---|---|
| Ascii, Blocks | 1 × 2 | 16 × 8 cells |
| Quadrants, Braille | 2 × 4 | 8 × 4 cells |
| Sixel | 8 × 16 (the assumed cell size) | 2 × 1 cells |
| Kitty, Iterm | the terminal's cell size (`.cell_pixels`, 8 × 16 by default) | 2 × 1 cells at 8 × 16 |

Every mode keeps the aspect ratio on a cell twice as tall as it is wide. A size
that is not a whole number of cells rounds up: each pixel lands on exactly one
sub-cell pixel, unscaled, and the rest of the last cell takes the background
(transparent with `ImageBackground::TerminalDefault`). A 1×1 image is one cell.

The console width, `.width`/`.height` and `.max_width`/`.max_height` only ever
shrink a native image. It then fits the capped grid as `Contain` does, keeping
the aspect ratio. `ImageArt::native_grid(mode, available)` returns the grid a
render will use.

## Transparency

Without a background, transparent pixels read as black (in ASCII, as the
darkest character). `.background([r, g, b])` flattens transparency onto a colour
of your choice before resizing, and also colours `Contain` padding:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:background"
```

![A transparent logo without and with a purple background](../../media/guide/guide_images-background.svg)

## Colour depth

By default colours are sent as 24-bit truecolor. `.color_mode(…)` reduces them
to a palette, for terminals (or recordings) that cannot show truecolor:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:color-modes"
```

![Truecolor, ANSI 256, ANSI 16 and grayscale](../../media/guide/guide_images-color-modes.svg)

| `ImageColorMode` | Palette |
|---|---|
| `TrueColor` | The sampled RGB, unchanged (default). |
| `Ansi256` | The fixed entries 16–255. Entries 0–15 are left out because terminal themes redefine them. |
| `Ansi16` | The 16 system colours. The terminal theme decides how they look, so output follows the user's theme at the cost of fidelity. |
| `Grayscale` | The 26 neutral entries (16, 232–255 and 231), chosen by luma. |

The nearest colour is found by squared distance in encoded RGB, with ties going
to the lowest palette index. It is deterministic, not perceptual.

## Dithering

Reducing colours creates flat bands. `.dither(…)` trades them for a pattern
that averages to the right colour from a distance:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:dither"
```

![ANSI 16 with no dithering, Floyd–Steinberg and Bayer 4×4](../../media/guide/guide_images-dither.svg)

- `Dither::FloydSteinberg` diffuses each pixel's error to its neighbours,
  scanning left to right, top to bottom. Error at the edges is dropped.
- `Dither::Bayer4x4` adds a fixed 4×4 threshold pattern anchored at the top-left
  corner. It is stable from frame to frame.

Dithering needs a reduced palette (`Ansi256`, `Ansi16` or `Grayscale`).

Palette reduction and dithering work with the `Ascii`, `Blocks` and `Quadrants`
backends. Braille has no colour and Sixel does its own palette, so both reject
them.

## Tone adjustments

`ImageTransforms` carries brightness, contrast and gamma. Each defaults to
`1.0`, which leaves the image untouched:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:tone"
```

![Unchanged, darker, higher contrast and brighter mid-tones](../../media/guide/guide_images-tone.svg)

They act on each colour channel `v` in `0..1`, clamping after each step, and
never touch alpha:

1. brightness `b`: `v × b`
2. contrast `c`: `(v − 0.5) × c + 0.5`
3. gamma `g`: `v^(1/g)`, so values above 1 brighten the mid-tones

Brightness and contrast must be finite and at least 0; gamma must be finite and
above 0. Anything else is `ImageArtError::InvalidAdjustment`.

## Rotation, flips and grayscale

The same struct rotates clockwise in quarter turns, flips, and converts to
grayscale:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:transforms"
```

![Rotated 90°, flipped horizontally, flipped vertically, and grayscale](../../media/guide/guide_images-transforms.svg)

The order is fixed: rotation, horizontal flip, vertical flip, brightness,
contrast, gamma, grayscale; then fitting and background, sampling, palette
reduction and dithering, and finally the backend picks characters. Rotation and
flips keep transparency. Grayscale composites onto the background first (and
turns contain padding gray too).

These transforms apply to still images only, not to GIFs or image diffs.

## Strict rendering

`console.print(&art)` cannot fail, so when a request is impossible — an
explicit Sixel without the feature, palette reduction with Braille, a bad
adjustment — it quietly falls back to ASCII. Call `render` instead when you want
to know why:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:strict"
```

`render` returns the segments on success, or an `ImageArtError`:

| Error | Cause |
|---|---|
| `FeatureNotEnabled { mode, feature }` | An explicit mode this build cannot draw, e.g. Sixel without `sixel`. |
| `NonTerminalDestination` | Sixel, Kitty or iTerm2 requested for output that is not a terminal. |
| `SixelNotSupported` | Sixel requested on a terminal not known to support it; `RICH_SIXEL=1` or `RICH_GRAPHICS=sixel` forces it. |
| `SixelEncodeFailed` | The encoder rejected this image or size. |
| `SixelTooLarge` | The Sixel raster would exceed 16 megapixels (8×16 pixels per cell); narrow it or cap its height. |
| `InvalidFitDimensions` | Fitting without a positive width and height, or above 16 megapixels. |
| `UnsupportedColorOptions` | Palette reduction or dithering with a backend that cannot do it, or dithering with truecolor. |
| `InvalidAdjustment` | Brightness, contrast or gamma out of range. |
| `TooLarge` | An explicit width and height over `MAX_CELLS`, or a Kitty or iTerm2 raster over 16 megapixels. |
| `GraphicsNeedColor` | Kitty on a console with no colour or only 16: its placeholder cells name the picture by colour. |
| `EncodeFailed { mode }` | The Kitty or iTerm2 picture would not encode as PNG. |

To see what `Auto` would choose, ask `resolve_mode` with the capabilities you
care about: rs-rich-plugin-api's `TargetCapabilities`, the type a render
environment carries. `console_capabilities` reads them off a console:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:resolve"
```

![Strict rendering output and what Auto resolves to](../../media/guide/guide_images-programmatic.svg)

A console with an attached `rich_plugin_api::environment::RenderEnvironment`
(re-exported as `rich_ext::environment`, as the CLI
uses) is honoured by `render`; `render_with_environment` takes one explicitly.
Through an environment, `Auto` picks ASCII when Unicode is unavailable.

## Sixel

Sixel draws real pixels, so a photo keeps its detail. It needs the `sixel`
feature and a terminal that understands it, such as Windows Terminal 1.22+,
WezTerm, mintty, foot or mlterm.

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:sixel"
```

There is no reliable way to ask a terminal whether it supports Sixel without a
round trip on a tty, so a console's support is guessed from environment
variables (`TERM`, `TERM_PROGRAM`, `WT_SESSION`; the last only where no
`TERM_PROGRAM` names another terminal, since VS Code inherits it from a Windows
Terminal it was started in). A full-screen program can afford the round trip:
rs-rich-ext's `graphics::query_graphics` asks the terminal (on Windows, through
the console) and its answer wins over the guess. VS Code's terminal draws Sixel
only with its `terminal.integrated.enableImages` setting on.
`RICH_GRAPHICS=sixel` forces Sixel on and `RICH_GRAPHICS=none` (or `kitty`,
`iterm`) rules it out; otherwise `RICH_SIXEL=1` or `RICH_SIXEL=0` overrides the
guess. With the feature on you can also use `SixelArt` directly:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:sixel-direct"
```

Sixel output is terminal graphics, not text, so it cannot be exported to HTML
or SVG; exports use blocks instead. Run the example with `-- --sixel` in a Sixel
terminal to see it.


## Kitty and iTerm2

`ImageMode::Kitty` and `ImageMode::Iterm` draw real pixels too, each behind a
feature of its own (`kitty`, `iterm`). `Auto` picks one of them, best first,
only where the terminal looks able to show it:

```rust
--8<-- "crates/rich-art/examples/guide_images.rs:pixels"
```

- **Kitty** sends the picture once, as a PNG under a fresh random image id, in
  chunks of 4096 base64 bytes with `q=2` (so the terminal never answers into
  your program's input), and gives it a *virtual placement* of the picture's
  cells. Each row is then printed as Unicode placeholder cells (U+10EEEE with
  a row and a column diacritic) in the foreground colour that names the id.
  The picture is real cells: it sits inside a panel or a table, scrolls with
  the text, and is overwritten like any other cell. It needs a 256-colour or
  truecolour console, and at most 297 rows and columns (the diacritics).
- **iTerm2** writes one `OSC 1337 ; File=` escape sized in cells, then ends the
  line, as `imgcat` does: the terminal draws at the cursor and moves the
  cursor below the picture. The console does not know about those cells, so
  draw an iTerm2 picture on its own line, not inside a panel.

Both fit the image to `cols × cell width` by `rows × cell height` pixels, so
the terminal never scales it. The width is the console's (or `.width`, never
more than the console's); the height keeps the image's shape on the
terminal's cells, capped by `.max_height` and by the console's height less a
row, so a tall picture is narrowed to fit the screen instead of scrolling off
it. An explicit `.height` is kept. Pass the terminal's real cell size with
`.cell_pixels(CellPixels::new(w, h))`; the CLI reads it from the terminal.

`rich image` does the same on the command line. Recorded with `RICH_GRAPHICS`
standing in for the terminal's own variables: the recorder draws both
protocols into its PNG and GIF (its text and SVG screenshots hold only the
cells, as any export would), so the first shot is the half-block fallback this
terminal gets on its own, the second Kitty, the third iTerm2:

![rich image drawing a ball with half blocks](../../media/tapes/image-pixels/cells.png)

![The same ball in real pixels through Kitty's placeholders](../../media/tapes/image-pixels/kitty.png)

![The same ball in real pixels through iTerm2's inline images](../../media/tapes/image-pixels/iterm.png)

[Tape](../../tapes/image-pixels.tape) · [GIF](../../media/tapes/image-pixels/image-pixels.gif)

### Which terminal gets which

`console_capabilities` asks the console's render environment when it has
one (rs-rich-ext's `RenderTarget`, filled by its capability detection);
otherwise it reads the same variables by the same rules, checked against
one table of cases in both crates' tests:

| Terminal | `Auto` draws with | Notes |
|---|---|---|
| kitty (`TERM=xterm-kitty` or `KITTY_WINDOW_ID`) | Kitty placeholders | Unicode placeholders need kitty 0.28 or later |
| Ghostty (`TERM_PROGRAM=ghostty`, `TERM=xterm-ghostty`) | Kitty placeholders | |
| iTerm2 (`TERM_PROGRAM=iTerm.app`) | iTerm2 inline images | |
| WezTerm (`TERM_PROGRAM=WezTerm`) | iTerm2 inline images | WezTerm's Kitty support does not establish placeholders, so it is not chosen; Sixel when built without `iterm` |
| Konsole, other Kitty-protocol terminals | half blocks | `RICH_GRAPHICS=kitty` if yours draws placeholders |
| foot, mlterm, mintty, Windows Terminal 1.22+ | Sixel | see [Sixel](#sixel) |
| Alacritty, GNOME Terminal, Terminal.app, anything else | half blocks (ASCII without colour) | |
| tmux, GNU screen (`TMUX`, `STY`) | half blocks | passthrough is not attempted: the multiplexer's graphics transport is unknown. An explicit mode is sent as it is and may be dropped |
| a pipe, a file, a recording console (`.record(true)`), an export | cells | never an escape, whatever the variables say |

`RICH_GRAPHICS=kitty|iterm|sixel|none` overrides the guess (on a terminal
only). A caller with better detection passes its own with
`.capabilities(TargetCapabilities::default().kitty(Support::Confirmed) …)`
(rs-rich-ext's `Report::to_target_capabilities` gives them, cell size
included); `Auto` still draws cells off a terminal and on a recording
console. When `Auto` picked Kitty and the
console cannot write its id colour, it draws half blocks instead.

One case detection cannot see: `Console::capture` and the `export_*(|c| …)`
helpers render through a console that may be a terminal. Pin a character
mode (or use a console that is not a terminal) for those.

### The encoders

The modes are built on the encoders, which stay public for callers that
place pictures themselves:

- **`iterm`**: `iterm::inline_image(bytes, cols, rows)` is the one escape
  that draws a PNG (or a GIF, which the terminal animates) at the cursor in
  exactly `cols × rows` cells.
- **`kitty`**: `kitty::transmit(id, png, cols, rows)` sends the image once,
  under an id, and gives it a virtual placement; `kitty::placeholder_row`
  and `kitty::id_color(id, truecolor)` are the cells and their colour, and
  `kitty::delete(id)` frees it.

```rust
use rich::{Console, Style, Text};
use rich_art::{iterm, kitty};

let png = std::fs::read("cat.png")?;
let (cols, rows) = (20, 10);

// iTerm2 or WezTerm: one escape at the cursor.
print!("{}", iterm::inline_image(&png, cols, rows));

// Kitty: send it once, then print its placeholder cells in its colour.
print!("{}", kitty::transmit(1, &png, cols, rows));
let style = Style::from_color(kitty::id_color(1, true), None);
let console = Console::new();
for row in 0..rows {
    let cells = kitty::placeholder_row(row, cols).expect("fits the diacritics");
    console.print(&Text::styled(cells, style.clone()));
}
# Ok::<(), std::io::Error>(())
```

intuiTUIve's `art` plugin ([Terminal apps](../intuituive/index.md)) and micro
assets ([Terminal compatibility](../micro/terminals.md)) use them too, and
`rich record` draws all three into its video.

## The individual backends

`ImageArt` is a front end. The backends are public too, for when you want one
and none of the preprocessing: `AsciiArt` (with `.ramp()`, `.invert()`,
`.color()`, and `to_text()` for a plain `String`), `BlockArt`, `QuadrantArt`,
`BrailleArt` and `SixelArt`. Each has `new(image)`, `width` and `height`.

## Gotchas

- Colour backends (blocks, quadrants) need colour. With `NO_COLOR`, or output
  that is not a terminal, prefer `Ascii` or `Braille`; `Auto` does this for you.
- The image is resampled to the cell grid, so fine text in a screenshot will
  not survive at 40 columns. Sixel, Kitty and iTerm2 are the modes that keep
  pixels.
- Kitty image ids are random, so two runs in one terminal rarely meet; the
  pictures stay in the terminal's memory while their cells are in the
  scrollback (kitty evicts old ones past its quota).
- `.color(true)` only affects ASCII; the colour backends are always in colour.

## See also

- [rich-art overview](index.md)
- [Animated GIFs](gifs.md)
- [`rich image` on the command line](../cli/walkthrough.md#images-gifs-and-image-diffs)
  and [every image option](../../cli.md#render-a-still-image)
- [Image mode recordings](../../demos.md)
