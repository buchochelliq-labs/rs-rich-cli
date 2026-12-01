#!/usr/bin/env python3
"""Regenerate golden parity fixtures from the real Python `rich` library.

This is the source of truth for the byte-parity tests in
`crates/rich/tests/golden.rs`. When syncing a new upstream release (see the
`sync-upstream` skill), install the matching `rich` version and re-run this to
refresh the expected output:

    pip install "rich==<version-from-UPSTREAM.toml>" -c scripts/upstream-oracle-constraints.txt
    python scripts/capture_golden.py

Only add cases here whose behavior the Rust core is expected to reproduce
exactly. Features that are *our* additions (e.g. the [error]/[warning]/[info]
theme conveniences) are NOT upstream and must not be captured here.
"""

from __future__ import annotations

import getpass
import io
import json
import importlib.metadata
import os
import pathlib
import subprocess
import sys
import tomllib

from rich import box
from rich.align import Align, VerticalCenter
from rich.ansi import AnsiDecoder
from rich.bar import Bar as HBar
from rich.columns import Columns
from rich.console import Console
from rich.errors import MarkupError
from rich.constrain import Constrain
from rich.control import Control
from rich.json import JSON
from rich.layout import Layout
from rich.live_render import LiveRender
from rich.markdown import Markdown
from rich.measure import Measurement
from rich.padding import Padding
from rich.panel import Panel
from rich.region import Region
from rich.progress import BarColumn, Progress, TaskProgressColumn, TextColumn
from rich.progress_bar import ProgressBar

JSON_SAMPLE = (
    '{"name": "Alice", "age": 30, "admin": true, '
    '"tags": ["a", "b"], "meta": null}'
)
from rich.rule import Rule
from rich.styled import Styled
from rich.syntax import Syntax
from rich.table import Table
from rich.prompt import Confirm as RichConfirm
from rich.prompt import FloatPrompt as RichFloatPrompt
from rich.prompt import IntPrompt as RichIntPrompt
from rich.prompt import Prompt as RichPrompt
from rich.prompt import InvalidResponse
from rich.text import Text
from rich.theme import Theme as RichTheme
from rich.tree import Tree

from parity_docs import capture_parity_docs


def _progress_table():
    """The default-column Progress display (no time columns) as a static grid."""
    progress = Progress(
        TextColumn("[progress.description]{task.description}"),
        BarColumn(),
        TaskProgressColumn(),
    )
    progress.add_task("Downloading", total=100, completed=50)
    progress.add_task("Processing", total=100, completed=100)
    progress.add_task("Waiting", total=100, completed=0)
    return progress.make_tasks_table(progress.tasks)


def _ansi(text: str):
    """Decode an ANSI string into a single styled Text (fresh decoder)."""
    return AnsiDecoder().decode_line(text)


def _layout_column() -> Layout:
    layout = Layout()
    layout.split_column(Layout(Text("top")), Layout(Text("bottom")))
    return layout


def _layout_row() -> Layout:
    layout = Layout()
    layout.split_row(Layout(Text("L")), Layout(Text("R")))
    return layout


def _layout_nested() -> Layout:
    layout = Layout()
    top = Layout()
    top.split_row(Layout(Text("A")), Layout(Text("B")))
    layout.split_column(top, Layout(Text("bottom"), size=1))
    return layout


def _layout_panel() -> Layout:
    # A single Panel leaf expands to fill the region height.
    return Layout(Panel("hi", box=box.SQUARE))


def _layout_row_panels() -> Layout:
    layout = Layout()
    layout.split_row(
        Layout(Panel("L", box=box.SQUARE)),
        Layout(Panel("R", box=box.SQUARE)),
    )
    return layout


def _tree() -> Tree:
    tree = Tree("root")
    child_a = tree.add("child A")
    child_a.add("leaf A1")
    child_a.add("leaf A2")
    tree.add("child B")
    return tree


def _tree_deep() -> Tree:
    # Guides eat the width: at 4 cells and below a child label has no room left
    # and upstream renders neither it nor its guides.
    tree = Tree("root")
    tree.add("child one").add("grand")
    return tree


def _tree_multiline() -> Tree:
    tree = Tree("root\nlabel")
    tree.add("child\nline two").add("grand kid")
    tree.add("last\nx")
    return tree


def _markup_table() -> Table:
    # `str` headers and cells are console markup (with emoji); a `Text` cell
    # is never re-parsed, and an escaped tag prints literally.
    table = Table(box=box.SQUARE)
    table.add_column("[b]Name")
    table.add_column("[i]Age[/i] :rocket:", justify="right")
    table.add_row("[red]Alice[/]", "[green]30")
    table.add_row("plain [bold]x[/] y", "7")
    table.add_row(Text("[b]literal[/b]"), "\\[b]escaped")
    return table


def _highlight_table() -> Table:
    # `Table(highlight=True)` highlights `str` headers and cells even when the
    # console's own highlighting is off.
    table = Table(box=box.SQUARE, highlight=True)
    table.add_column("value 1")
    table.add_column("[b]n[/] = 2")
    table.add_row("n = 42 True", "'s' None")
    return table


def _markup_tree() -> Tree:
    tree = Tree("[b]root[/] :rocket:")
    child = tree.add("[i]child[/i] 1")
    child.add("[red]leaf[/] True")
    tree.add(Text("[b]literal"))
    return tree


def _highlight_tree() -> Tree:
    tree = Tree("n = 1", highlight=True)
    tree.add("x = None")
    return tree


def _inner_table() -> Table:
    inner = Table(box=box.SQUARE)
    inner.add_column("k")
    inner.add_column("v")
    inner.add_row("a", "1")
    return inner


def _nested_table() -> Table:
    # The nested table sizes its column by `Table.__rich_measure__`.
    outer = Table(box=box.SQUARE)
    outer.add_column("Nested")
    outer.add_column("Note")
    outer.add_row(_inner_table(), "short")
    outer.add_row("x", "a longer note here")
    return outer


def _renderable_cells_table() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("Panel")
    table.add_column("Fit")
    table.add_column("Pad")
    table.add_column("Align")
    table.add_column("Constrain")
    table.add_row(
        Panel("hi"),
        Panel.fit("ok"),
        Padding("p", (0, 2)),
        Align.center("mid"),
        Constrain(Panel("c"), 7),
    )
    return table


def _tree_cell_table() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("Tree")
    table.add_column("B")
    table.add_row(_markup_tree(), "b")
    return table


def _name_age_table() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


COLUMNS_MIXED = ["a", "supercalifragilistic", "bc", "def"]
COLUMNS_SIX = ["one", "two", "three", "four", "five", "six"]


def _table(box_set) -> Table:
    table = Table(box=box_set)
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _shrink_table() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("Name")
    table.add_column("Description")
    table.add_row("Alice", "A software engineer who likes Rust")
    table.add_row("Bob", "Short bio")
    return table


def _expand_table() -> Table:
    table = Table(box=box.SQUARE, expand=True)
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _title_table() -> Table:
    table = Table(box=box.SQUARE, title="Users", caption="2 rows")
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _markup_title_table() -> Table:
    table = _table(box.SQUARE)
    table.title = "[bold red]Users[/] :rocket:"
    table.caption = "[green]2 rows[/] :white_check_mark:"
    return table


def _wrapped_title_table() -> Table:
    table = _table(box.SQUARE)
    table.title = "[red]Long title wraps onto lines[/]"
    table.caption = "[green]a\tb\nc[/]"
    return table


def _lines_table() -> Table:
    table = Table(box=box.SQUARE, show_lines=True)
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _width_table() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("Id")
    table.add_column("Note", width=8)
    table.add_row("1", "alpha beta gammagammagamma")
    table.add_row("2", "ok")
    return table


def _style_table() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("Name", style="red")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _headless_table(box_set) -> Table:
    # `show_header=False` draws with `box.get_plain_headed_box()`.
    table = Table(box=box_set, show_header=False)
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _pad_edge_table() -> Table:
    table = Table(box=box.SQUARE, pad_edge=False)
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _no_edge_table() -> Table:
    table = Table(box=box.SQUARE, show_edge=False)
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _collapse_table() -> Table:
    table = Table(box=box.SQUARE, collapse_padding=True)
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _vpad_table(
    grid: bool,
    padding: tuple,
    collapse: bool = False,
    pad_edge: bool = True,
    header: bool = True,
    rows: int = 3,
) -> Table:
    """Vertical padding by row position (`_get_cells`' `get_padding`)."""
    if grid:
        table = Table.grid(padding=padding, collapse_padding=collapse, pad_edge=pad_edge)
        table.show_header = header
    else:
        table = Table(
            box=box.SQUARE,
            padding=padding,
            collapse_padding=collapse,
            pad_edge=pad_edge,
            show_header=header,
        )
    table.add_column("h1")
    table.add_column("h2")
    for index in range(rows):
        table.add_row(f"a{index}", "b")
    return table


def _zero_width_table(padding: tuple) -> Table:
    """Columns squeezed to no content width: `Console.render` yields nothing
    for a cell narrower than 1, so its vertical padding never appears."""
    table = Table(box=box.SQUARE, padding=padding)
    table.add_column("h")
    table.add_column("i")
    table.add_row("a", "b")
    table.add_row("c", "d")
    return table


def _table_style() -> Table:
    table = Table(box=box.SQUARE, style="blue")
    table.add_column("Name")
    table.add_column("Age")
    table.add_row("Alice", "30")
    table.add_row("Bob", "7")
    return table


def _csv_table() -> Table:
    # Reproduces rich-cli's render_csv styling: HEAVY_HEAD, blue border, and a
    # numeric column (Age) right-justified with a bold-green body + header.
    table = Table(show_header=True, box=box.HEAVY_HEAD, border_style="blue")
    table.add_column("Name")
    table.add_column("Age")
    table.columns[-1].justify = "right"
    table.columns[-1].style = "bold green"
    table.columns[-1].header_style = "bold green"
    table.add_column("City")
    table.add_row("Alice", "30", "NYC")
    table.add_row("Bob", "25", "LA")
    return table


def _table_ratio() -> Table:
    table = Table(box=box.SQUARE, expand=True)
    table.add_column("A", ratio=1)
    table.add_column("B", ratio=2)
    table.add_row("x", "y")
    return table


def _table_min_width() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("A", min_width=10)
    table.add_row("hi")
    return table


def _table_max_width() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("A", max_width=5)
    table.add_row("a very long cell value here")
    return table


def _nowrap_table() -> Table:
    # A single no_wrap column that must crop to one line (with ellipsis).
    table = Table(box=box.SQUARE)
    table.add_column("Note", no_wrap=True)
    table.add_row("this is a fairly long note that will not fit")
    table.add_row("short")
    return table


def _justify_table() -> Table:
    table = Table(box=box.SQUARE)
    table.add_column("L", justify="left")
    table.add_column("C", justify="center")
    table.add_column("R", justify="right")
    table.add_row("a", "bb", "ccc")
    table.add_row("xxxx", "y", "zz")
    return table

# (name, console-markup) — keep in sync with the Rust test's expectations.
CASES: list[tuple[str, str]] = [
    ("bold_red", "[bold red]hello[/]"),
    ("two_tags", "[bold]Hello[/] [red]World[/]"),
    ("fg_on_bg", "[white on blue]bg[/]"),
    ("nested_inner_wins", "[red]a[blue]x[/]b[/]"),
    # Two tags over the *exact same* range — the inner one must win. Sorting the
    # spans by (start, end desc) makes these compare equal, leaves the innermost
    # first, and hands the win to the outer tag. Only an identical range shows
    # it; `nested_inner_wins` above has differing ends and passes either way.
    ("coincident_inner_wins", "[red][blue]x[/][/]"),
    ("coincident_inner_wins_swapped", "[blue][red]x[/][/]"),
    ("coincident_attrs_merge", "[bold][dim]y[/][/]"),
    # Tag names are normalized (`Style.normalize`) before they are stored or
    # matched, so an abbreviation opens what its long form closes, and a
    # mixed-case name reaches the theme lowercased.
    ("abbrev_tag", "[b]x[/]"),
    ("abbrev_open_long_close", "[b]x[/bold]"),
    ("long_open_abbrev_close", "[bold]x[/b]"),
    ("normalized_multi_word", "[dim i]x[/]"),
    ("mixed_case_unknown_is_noop", "[nOpE]x[/]"),
    ("not_attribute", "[not bold]x[/]"),
    # An uppercase tag is not a tag at all (RE_TAGS is `[a-z#/@]`), so this is
    # literal text followed by a close with nothing open.
    ("uppercase_is_not_a_tag", "[BOLD]x"),
    # Colour names normalize to lower case, so a mixed-case open matches a
    # lower-case close and `Style::definition` round-trips.
    ("mixed_case_hex_colour", "[on #FF0000]x[/on #ff0000]"),
    ("mixed_case_named_colour", "[RED]x"),
    # A bare `link` is a syntax error, so this tag resolves to nothing rather
    # than emitting a hyperlink to nowhere.
    ("bare_link_is_not_a_style", "[link]y[/]"),
    ("hex_truecolor", "[#ff8800]x[/]"),
    ("plain_text", "no styles here"),
    ("emoji_rocket", ":rocket: launch :fire:"),
    ("emoji_full_table", "deploy :ship: at :clock3: with :zap:"),
    ("named_color_orange1", "[orange1]sun[/]"),
    ("named_color_grey37", "[grey37]dim[/]"),
    ("named_on_named", "[white on deep_sky_blue1]hi[/]"),
    # `[…]` is only a tag when it starts with [a-z#/@]; else it is literal.
    ("literal_bracket_upper", "[Hello] world"),
    ("literal_bracket_num", "[42] items"),
    ("meta_tag_no_style", "[@handler]y[/]"),
]

# (name, width, renderable) — the Rust test builds a matching renderable per name.
# `legacy_windows`/`safe_box` are pinned OFF for deterministic, platform-neutral
# box glyphs (the port does not yet do platform box substitution).
RENDERABLE_CASES = [
    ("rule_plain", 20, Rule()),
    ("rule_title", 20, Rule("Hi")),
    ("rule_title_odd", 21, Rule("Hi")),
    ("rule_left", 20, Rule("Hi", align="left")),
    ("rule_right", 20, Rule("Hi", align="right")),
    ("rule_title_markup", 24, Rule("[bold red]Ready[/] :rocket:")),
    ("rule_title_literal", 24, Rule(r"\[red]literal\[/red]")),
    ("rule_title_spaces", 24, Rule("[bold]a\tb\nc[/]")),
    ("rule_title_truncate", 12, Rule("[red]long[/][bold blue]title[/]")),
    ("rule_left_markup", 16, Rule("[red]Title[/]", align="left")),
    ("rule_right_markup", 16, Rule("[red]Title[/]", align="right")),
    ("rule_title_wide_truncate", 6, Rule("[red]界[/][blue]abc[/]")),
    ("rule_empty_title", 12, Rule("")),
    ("panel_title_markup", 24, Panel("x", title="[bold red]Ready[/] :rocket:", border_style="blue")),
    ("panel_title_literal", 24, Panel("x", title=r"\[red]literal\[/red]")),
    ("panel_title_spaces", 24, Panel("x", title="[bold]a\tb\nc[/]")),
    ("panel_title_truncate", 12, Panel("x", title="[red]long[/][bold blue]title[/]", border_style="green")),
    ("panel_subtitle_markup", 24, Panel("x", subtitle="[italic yellow]Done[/] :rocket:", subtitle_align="right", border_style="blue")),
    ("panel_subtitle_truncate", 12, Panel("x", subtitle="[red]long[/][bold blue]title[/]", border_style="green")),
    ("panel_title_wide_truncate", 6, Panel("x", title="[red]界[/][blue]abc[/]")),
    ("panel_empty_title", 12, Panel("x", title="", subtitle="")),
    ("panel_tiny_title", 4, Panel("x", title="[bold red]T[/]", subtitle="[green]S[/]")),
    ("panel_plain", 20, Panel("hello")),
    # A Text's blank last line survives inside containers.
    ("padding_text_trailing_blank", 12, Padding(Text("a\n"), (0, 1))),
    ("panel_text_trailing_blanks", 12, Panel(Text("a\n\n"))),
    ("panel_title", 20, Panel("hello", title="T")),
    ("panel_title_left", 20, Panel("x", title="T", title_align="left", box=box.SQUARE)),
    ("panel_title_right", 20, Panel("x", title="T", title_align="right", box=box.SQUARE)),
    ("panel_square", 20, Panel("hi", box=box.SQUARE)),
    ("panel_subtitle", 20, Panel("x", subtitle="S", box=box.SQUARE)),
    ("panel_subtitle_left", 20, Panel("x", subtitle="S", subtitle_align="left", box=box.SQUARE)),
    ("panel_title_and_sub", 20, Panel("x", title="T", subtitle="S", box=box.SQUARE)),
    ("padding_1_2", 10, Padding("hi", (1, 2))),
    ("padding_0_1", 10, Padding("hi", (0, 1))),
    ("wrap_words", 10, Text("The quick brown fox")),
    ("wrap_fold", 6, Text("abcdefghij")),
    # Repeated non-ASCII folds and hard lines exercise char-to-byte progress.
    ("wrap_many_unicode", 7, Text.from_markup(("[red]界é🙂[/]" * 32) + "\n" + ("[blue]❤️xyz[/]" * 16))),
    ("wrap_many_words", 9, Text.from_markup("[green]éclair 界 hello [/]" * 24)),
    # Decomposed base+combining (U+0301) folds by grapheme without a grapheme
    # table — the combining marks are 0-width and stay with their base char.
    ("wrap_combining", 3, Text("".join(ch + "́" for ch in "abcdef"))),
    ("panel_wrap", 14, Panel("The quick brown fox", box=box.SQUARE)),
    ("panel_just_center", 14, Panel(Text("hi", justify="center"), box=box.SQUARE)),
    ("panel_just_right", 14, Panel(Text("hi", justify="right"), box=box.SQUARE)),
    ("panel_just_left", 14, Panel(Text("hi", justify="left"), box=box.SQUARE)),
    # A bare justified Text is shrunk to its content width (measurement-fit),
    # so it appears unpadded — the payoff of the Measurement port.
    ("text_justify_bare", 10, Text("hi", justify="center")),
    # Tabs must be expanded to 8-cell stops before anything measures or wraps.
    ("text_tabs", 40, Text("a\tb\tc")),
    ("text_tabs_multiline", 40, Text("ab\tc\nd\te")),
    # Control codes are stripped on construction (BEL, BS, VT, FF, CR) while
    # tab and newline survive.
    ("text_control_codes", 40, Text("a\rb\x07c\x08d")),
    ("table_square", 40, _table(box.SQUARE)),
    ("table_default", 40, _table(box.HEAVY_HEAD)),
    ("table_simple", 40, _table(box.SIMPLE)),
    ("table_double_edge", 40, _table(box.DOUBLE_EDGE)),
    ("table_headless_heavy_head", 40, _headless_table(box.HEAVY_HEAD)),
    ("table_headless_square_double_head", 40, _headless_table(box.SQUARE_DOUBLE_HEAD)),
    ("table_headless_minimal_heavy_head", 40, _headless_table(box.MINIMAL_HEAVY_HEAD)),
    ("table_headless_ascii_double_head", 40, _headless_table(box.ASCII_DOUBLE_HEAD)),
    ("table_shrink", 30, _shrink_table()),
    ("table_expand", 30, _expand_table()),
    ("table_justify", 30, _justify_table()),
    ("table_title", 30, _title_table()),
    ("table_title_markup", 30, _markup_title_table()),
    ("table_title_wrap", 30, _wrapped_title_table()),
    ("table_lines", 30, _lines_table()),
    ("table_col_width", 40, _width_table()),
    ("table_col_style", 40, _style_table()),
    ("table_nowrap", 20, _nowrap_table()),
    ("table_pad_edge", 40, _pad_edge_table()),
    ("table_no_edge", 40, _no_edge_table()),
    ("table_collapse", 40, _collapse_table()),
    ("table_vpad_grid", 40, _vpad_table(True, (0, 2, 1, 0), collapse=True, pad_edge=False)),
    ("table_vpad_boxed", 40, _vpad_table(False, (1, 1, 1, 1))),
    ("table_vpad_collapse", 40, _vpad_table(False, (2, 0, 1, 0), collapse=True)),
    ("table_vpad_no_edge", 40, _vpad_table(False, (1, 1, 2, 1), pad_edge=False)),
    ("table_vpad_header_only", 40, _vpad_table(False, (1, 1, 1, 1), pad_edge=False, rows=0)),
    ("table_vpad_no_header", 40, _vpad_table(True, (1, 0, 2, 0), collapse=True, pad_edge=False, header=False)),
    ("table_style", 40, _table_style()),
    ("table_csv_style", 40, _csv_table()),
    ("table_ratio", 30, _table_ratio()),
    ("table_min_width", 30, _table_min_width()),
    ("table_max_width", 40, _table_max_width()),
    ("tree_nested", 40, _tree()),
    ("tree_deep_w3", 3, _tree_deep()),
    ("tree_deep_w4", 4, _tree_deep()),
    ("tree_deep_w6", 6, _tree_deep()),
    ("tree_deep_w10", 10, _tree_deep()),
    ("tree_deep_w20", 20, _tree_deep()),
    ("tree_multiline_w6", 6, _tree_multiline()),
    ("tree_multiline_w12", 12, _tree_multiline()),
    ("align_center", 20, Align.center("hi")),
    ("align_right", 20, Align.right("hi")),
    ("align_center_odd", 21, Align.center("hi")),
    ("constrain_panel", 20, Constrain(Panel("hi", box=box.SQUARE), width=10)),
    ("columns_two_rows", 20, Columns(["one", "two", "three", "four", "five", "six"])),
    ("columns_one_row", 30, Columns(["alpha", "beta", "gamma", "delta"])),
    # Items wider than the width: each width is capped at `max_width` by
    # `Measurement.get`, and the grid truncates (one word) or wraps the item.
    ("columns_long_w8", 8, Columns(["supercalifragilistic"])),
    ("columns_long_w5", 5, Columns(["supercalifragilistic"])),
    ("columns_long_w3", 3, Columns(["supercalifragilistic"])),
    ("columns_wrap_w13", 13, Columns(["name name name"])),
    ("columns_mixed_w12", 12, Columns(COLUMNS_MIXED)),
    ("columns_mixed_equal_w12", 12, Columns(COLUMNS_MIXED, equal=True)),
    ("columns_mixed_expand_w12", 12, Columns(COLUMNS_MIXED, expand=True)),
    ("columns_equal_w20", 20, Columns(COLUMNS_SIX, equal=True)),
    ("columns_expand_w20", 20, Columns(COLUMNS_SIX, expand=True)),
    ("columns_equal_expand_w20", 20, Columns(COLUMNS_SIX, equal=True, expand=True)),
    ("columns_equal_expand_wrap_w13", 13, Columns(["name name name", "x"], equal=True, expand=True)),
    ("bar_empty", 20, ProgressBar(total=100, completed=0, width=20)),
    ("bar_half", 20, ProgressBar(total=100, completed=50, width=20)),
    ("bar_third", 20, ProgressBar(total=100, completed=33, width=20)),
    ("bar_full", 20, ProgressBar(total=100, completed=100, width=20)),
    ("json_python_numbers", 80, JSON("[1234567890123456789012345678901234567890,-1234567890123456789012345678901234567890,1e400,-1e400,-0]")),
    # Floats go through float.__repr__: exponent form below 1e-4 and from 1e16.
    ("json_python_floats", 80, JSON("[1e20,1e-7,1e16,1e15,0.0001,0.00001,-0.0,1.5,2.5e-300,123456789012345680000.0,0.1,1E+2,3.14159265358979,5e-324]")),
    ("json_object", 40, JSON(JSON_SAMPLE)),
    # Non-ASCII strings: rich's JSON defaults to ensure_ascii=False, so accented
    # characters and symbols render as UTF-8 (not \uXXXX). Keys keep input order.
    ("json_unicode", 40, JSON('{"name": "café", "emoji": "❤"}')),
    # Narrow JSON lines exercise boundaries around every escape form emitted by
    # json.dumps: quote, backslash, short control escapes, and \uXXXX controls.
    ("json_escapes_w8", 8, JSON(r'{"v":"a\"b\\c\nd\u0001e"}')),
    ("json_escapes_w10", 10, JSON(r'{"v":"a\"b\\c\nd\u0001e"}')),
    ("json_escapes_w12", 12, JSON(r'{"v":"a\"b\\c\nd\u0001e"}')),
    ("markdown_doc", 24, Markdown("# Title\n\nHello **bold** and *italic* and `code`.")),
    ("markdown_list", 20, Markdown("Items:\n\n- one\n- two\n\n1. a\n2. b")),
    ("markdown_quote_hr", 20, Markdown("Note:\n\n> important\n\n---\n\ndone")),
    # A document ending with a thematic break emits one extra trailing blank line.
    ("markdown_empty", 30, Markdown("", hyperlinks=False)),
    ("markdown_rule_only_quote", 30, Markdown("> ---", hyperlinks=False)),
    ("markdown_rule_then_quote_text", 30, Markdown("> ---\n>\n> text", hyperlinks=False)),
    ("markdown_html_then_paragraph", 30, Markdown("<div>hidden</div>\n\nParagraph", hyperlinks=False)),
    ("markdown_html_only", 30, Markdown("<div>hidden</div>", hyperlinks=False)),
    ("markdown_html_between_paragraphs", 30, Markdown("A\n\n<div>x</div>\n\nB", hyperlinks=False)),
    ("markdown_images_same_table_cell", 30, Markdown("| h |\n|---|\n| ![a](x) ![b](y) |\n| ![c](z) |", hyperlinks=False)),
    ("markdown_hr_end", 20, Markdown("a\n\n---")),
    (
        "markdown_image_table_cell",
        44,
        Markdown(
            "| Icon | Name |\n| --- | --- |\n| ![crate](crate.svg) | rich |\n",
            hyperlinks=False,
        ),
    ),
    (
        "markdown_images_one_container",
        50,
        Markdown(
            "Before ![one](one.svg) + ![two](two.svg) after.",
            hyperlinks=False,
        ),
    ),
    (
        "markdown_badge_table",
        44,
        Markdown(
            "| Badge |\n| --- |\n| ![build](build.svg) |\n"
            "| ![docs](docs.svg) |\n| ![crate](crate.svg) |\n",
            hyperlinks=False,
        ),
    ),
    (
        "markdown_table",
        40,
        Markdown(
            "| Name | Age |\n| :--- | ---: |\n| Alice | 30 |\n| Bob | 7 |\n"
        ),
    ),
    ("hbar_full", 20, HBar(size=100, begin=0, end=100, width=20)),
    ("hbar_mid", 20, HBar(size=100, begin=25, end=75, width=20)),
    ("hbar_edge", 20, HBar(size=100, begin=0, end=33, width=20)),
    ("control_clear", 20, Control.clear()),
    ("control_move", 20, Control.move(2, -1)),
    ("control_move_to", 20, Control.move_to(3, 4)),
    ("control_hide_cursor", 20, Control.show_cursor(False)),
    ("ansi_bold_red", 20, _ansi("\x1b[1;31mhi\x1b[0m")),
    ("ansi_8bit", 20, _ansi("\x1b[38;5;214mx\x1b[0m")),
    ("ansi_truecolor", 20, _ansi("\x1b[38;2;255;136;0mx\x1b[0m")),
    ("ansi_attrs", 20, _ansi("\x1b[3;4;9mstyled\x1b[0m")),
    # `ESC (` skips the next character, however many bytes it is (the
    # `ansi` fuzz target's finding).
    ("ansi_charset_multibyte", 20, _ansi("a\x1b(\u00e9b")),
    ("ansi_charset_wide", 20, _ansi("\x1b(\u4e2d\u6587")),
    ("ansi_charset_then_sgr", 20, _ansi("\x1b(\x1b[1mz\x1b[0m")),
    ("styled_on_red", 20, Styled(Text("hi"), "on red")),
    ("styled_panel", 8, Styled(Panel("x", box=box.SQUARE), "green")),
    ("progress_three", 50, _progress_table()),
    # Markup in `str` table cells/headers, tree labels and columns items.
    ("table_markup_cells", 40, _markup_table()),
    ("table_markup_highlight", 40, _highlight_table()),
    ("tree_markup", 30, _markup_tree()),
    ("tree_highlight", 30, _highlight_tree()),
    ("columns_markup", 30, Columns(["[b]one[/]", "[red]two", ":rocket: three", Text("[i]four")])),
    # `__rich_measure__` of renderables nested in tables, columns and panels.
    ("table_nested", 40, _nested_table()),
    ("table_renderable_cells", 60, _renderable_cells_table()),
    ("table_renderable_cells_w30", 30, _renderable_cells_table()),
    ("table_tree_cell", 40, _tree_cell_table()),
    ("columns_panels", 30, Columns([Panel("a"), Panel("bb"), Panel.fit("ccc"), "d"])),
    ("columns_panels_equal", 30, Columns([Panel.fit("a"), Panel.fit("bbbb"), "cc"], equal=True)),
    ("columns_tables", 40, Columns([_inner_table(), _inner_table(), _inner_table()])),
    ("panel_fit_table", 40, Panel(_name_age_table(), expand=False)),
    ("panel_fit_title", 40, Panel.fit("hi", title="A longer title")),
    ("panel_fit_rule", 30, Panel.fit(Rule())),
    ("panel_fit_rule_title", 30, Panel.fit(Rule("x"), title="T")),
    ("panel_width", 30, Panel("x", width=12)),
    ("panel_fit_tree", 30, Panel.fit(_markup_tree())),
    ("align_table", 40, Align.center(_name_age_table())),
    ("align_panel_fit", 30, Align.right(Panel.fit("x"))),
    # Vertical padding of cells whose width collapsed to zero.
    ("table_zero_width_p10_w2", 2, _zero_width_table((1, 0))),
    ("table_zero_width_p21_w1", 1, _zero_width_table((2, 1))),
    ("table_zero_width_p21_w2", 2, _zero_width_table((2, 1))),
    ("table_zero_width_p21_w3", 3, _zero_width_table((2, 1))),
    ("table_zero_width_p21_w5", 5, _zero_width_table((2, 1))),
    ("table_zero_width_p21_w7", 7, _zero_width_table((2, 1))),
    ("panel_fit_zero_width_table_w6", 6, Panel.fit(_zero_width_table((1, 0)), box=box.SQUARE)),
    ("panel_fit_zero_width_table_p21_w6", 6, Panel.fit(_zero_width_table((2, 1)))),
]

HIGHLIGHT_RENDERABLE_HEADER = """\
# Renderables printed on a console with highlight=True (upstream's default),
# captured from real Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\\t<width>\\t<expected-ansi>
# Console: force_terminal=True, color_system="truecolor", highlight=True,
#          safe_box=False, legacy_windows=False.
# `Columns` converts `str` items with the console's defaults, so they are
# highlighted; `Table` and `Tree` pass their own `highlight` (default False).
# The Rust test builds the renderable matching each <name> with the same
# builder as renderables.tsv.
"""

HIGHLIGHT_RENDERABLE_CASES = [
    ("columns_highlight", 40, Columns(["n = 1", "True", "[b]x[/] 'y'", Text("2")])),
    ("table_highlight_default_off", 40, _name_age_table()),
    ("table_markup_highlight", 40, _highlight_table()),
    ("tree_markup", 30, _markup_tree()),
    ("tree_highlight", 30, _highlight_tree()),
]

MEASURE_RENDERABLE_HEADER = """\
# Measurement.get of containers with a `__rich_measure__`, captured from Python rich.
# Columns: name<TAB>max_width<TAB>minimum<TAB>maximum
# Console: width=<max_width>, highlight=False. The Rust test builds the
# renderable matching each <name> with the same builder as renderables.tsv.
"""

MEASURE_RENDERABLE_CASES = [
    ("measure_table", 40, _name_age_table()),
    ("measure_table_narrow", 10, _name_age_table()),
    ("measure_table_nested", 40, _nested_table()),
    ("measure_table_markup", 40, _markup_table()),
    ("measure_table_renderables", 60, _renderable_cells_table()),
    ("measure_grid_empty", 40, Table.grid()),
    ("measure_tree", 40, _markup_tree()),
    ("measure_panel", 40, Panel("hello world")),
    ("measure_panel_title", 40, Panel("x", title="Title here")),
    ("measure_panel_width", 40, Panel("x", width=9)),
    ("measure_padding", 40, Padding("hello world", (0, 2, 0, 3))),
    ("measure_padding_tight", 4, Padding("hello", (0, 2))),
    ("measure_constrain", 40, Constrain(Text("hello world wide"), 8)),
    ("measure_align", 40, Align.left(Text("abc de"))),
    ("measure_rule", 40, Rule("title")),
    ("measure_styled_panel", 40, Styled(Panel("x"), "red")),
    ("measure_hbar", 40, HBar(10, 2, 5)),
    ("measure_hbar_width", 40, HBar(10, 2, 5, width=7)),
]

# (name, width, height, layout) — layouts need an explicit console height.
LAYOUT_CASES = [
    ("layout_column", 24, 4, _layout_column()),
    ("layout_row", 24, 4, _layout_row()),
    ("layout_nested", 20, 4, _layout_nested()),
    ("layout_panel", 12, 4, _layout_panel()),
    ("layout_row_panels", 20, 5, _layout_row_panels()),
]

LAYOUT_HEADER = """\
# Golden parity fixtures for LAYOUTS — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\\t<width>\\t<height>\\t<expected-ansi>
# Console: force_terminal=True, color_system="truecolor", highlight=False,
#          safe_box=False, legacy_windows=False, and an explicit height.
"""

RENDERABLE_HEADER = """\
# Golden parity fixtures for RENDERABLES — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\\t<width>\\t<expected-ansi>
# `\\x1b` = ESC byte, `\\n` = newline (both unescaped by the test).
# Console: force_terminal=True, color_system="truecolor", highlight=False,
#          safe_box=False, legacy_windows=False.
# The Rust test builds the renderable matching each <name>; keep them in sync.
"""

THEMES_HEADER = """\
# Golden parity fixtures for TERMINAL THEMES — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\\t{"background": [r,g,b], "foreground": [r,g,b], "ansi": [[r,g,b] x16]}
#
# 18 hand-transcribed colour triplets per theme; capturing them means a typo
# fails the build instead of quietly shifting an exported palette.
"""

FUNCTIONS_HEADER = """\
# Golden parity fixtures for PURE FUNCTIONS — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py
#
# Format: <function>\\t<json-args>\\t<json-result>
#
# These underpin every renderable (cell widths decide all layout, ratio_resolve
# sizes every Layout split) but had no golden coverage — they were verified only
# against our own unit tests, which is how two Color::downgrade bugs survived.
"""

#: `(function, args)` pairs. Args are JSON-encodable and passed positionally.
#: Chosen to hit the awkward cases: double-width CJK, zero-width combining
#: marks, cropping that would split a wide glyph, and ratio edge cases.
FUNCTION_CASES: list[tuple[str, list]] = [
    # cell_len
    ("cell_len", [""]),
    ("cell_len", ["hello"]),
    ("cell_len", ["宽宽"]),
    ("cell_len", ["a宽b"]),
    ("cell_len", ["é"]),          # e + combining acute = 1 cell
    ("cell_len", ["abćdef"]),
    # set_cell_size — pad, exact, crop, and cropping onto a wide glyph
    ("set_cell_size", ["hi", 5]),
    ("set_cell_size", ["hello", 5]),
    ("set_cell_size", ["hello", 3]),
    ("set_cell_size", ["宽宽", 3]),
    ("set_cell_size", ["宽宽", 2]),
    ("set_cell_size", ["宽宽", 1]),
    ("set_cell_size", ["", 3]),
    ("set_cell_size", ["abc", 0]),
    # chop_cells — the over-long-word fold
    ("chop_cells", ["abcdefghij", 4]),
    ("chop_cells", ["宽宽宽宽", 3]),
    ("chop_cells", ["宽宽", 1]),
    # ratio_resolve — args are (total, [[size, ratio, minimum_size], ...])
    ("ratio_resolve", [10, [[None, 1, 1], [None, 1, 1]]]),
    ("ratio_resolve", [10, [[None, 1, 1], [None, 2, 1]]]),
    ("ratio_resolve", [10, [[3, 1, 1], [None, 1, 1]]]),
    ("ratio_resolve", [10, [[None, 1, 4], [None, 1, 4]]]),
    ("ratio_resolve", [3, [[None, 1, 2], [None, 1, 2]]]),
    ("ratio_resolve", [20, [[None, 1, 1], [None, 1, 1], [None, 1, 1]]]),
    ("ratio_resolve", [7, [[None, 3, 1], [None, 1, 1]]]),
    # text_markup — `Text.markup` of Text(plain, style=base, spans=[Span(...)])
    # with spans as [start, end, style], offsets in characters. Opening tags
    # sort before closing ones at a shared offset; a falsy style adds no tag.
    ("text_markup", ["hello", "", []]),
    ("text_markup", ["hello world", "", [[0, 5, "bold"]]]),
    ("text_markup", ["hello", "red", []]),
    ("text_markup", ["", "red", []]),
    ("text_markup", ["[x] a[b] [/] \\[y]", "", [[4, 8, "italic"]]]),
    ("text_markup", ["abcdef", "", [[0, 4, "bold"], [2, 6, "red"]]]),
    ("text_markup", ["abcd", "", [[0, 2, "bold"], [2, 4, "red"]]]),
    ("text_markup", ["abcd", "dim", [[0, 4, "bold"], [0, 4, "red"]]]),
    ("text_markup", ["abc", "", [[1, 1, "bold"]]]),
    ("text_markup", ["宽é🙂x", "", [[1, 3, "green"], [0, 4, "u"]]]),
    ("text_markup", ["trailing\\", "", [[0, 3, "b"]]]),
    ("text_markup", ["a [1] b", "", [[0, 7, "repr.number"]]]),
    # text_markup_from_markup — `Text.from_markup(arg).markup`
    ("text_markup_from_markup", ["[bold red]hi[/] [i]there[/i]"]),
    ("text_markup_from_markup", ["[b]a[i]b[/b]c[/i]"]),
    ("text_markup_from_markup", ["[link=https://example.com]link[/link] x"]),
    ("text_markup_from_markup", ["\\[not a tag] [b]\\[x][/b]"]),
    ("text_markup_from_markup", ["[on blue]  [/on blue][bold not italic]x[/]"]),
    # (No `[@handler]` case: those tags carry no meta here, DIVERGENCES §3a,
    # so upstream's `[none]bell[/none]` is `bell`.)
]

COLORS_HEADER = """\
# Golden parity fixtures for COLOR SYSTEMS — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\\t<color-system>\\t<console-markup>\\t<expected-ansi>
# Console: force_terminal=True, width=20, highlight=False, no_color=False, and
#          the <color-system> column as `color_system`.
#
# This is what pins `Color::downgrade`: the SAME markup is captured against
# truecolor, 256 and standard, so a truecolor value's fall-back to the 8-bit
# palette and then to the 16 ANSI colors is byte-checked against upstream
# rather than only against our own unit tests.
"""

# Markup chosen to exercise downgrade paths, not just to be colourful: a
# truecolor value has to fall back twice, an 8-bit index once, and a named
# standard colour not at all.
COLOR_CASES: list[tuple[str, str]] = [
    ("truecolor_fg", "[#ff8800]x[/]"),
    ("truecolor_bg", "[on #003366]x[/]"),
    ("truecolor_both", "[#00ff00 on #330000]x[/]"),
    ("truecolor_dark", "[#101010]x[/]"),
    ("truecolor_light", "[#f5f5f5]x[/]"),
    ("eight_bit_fg", "[color(214)]x[/]"),
    ("eight_bit_bg", "[on color(57)]x[/]"),
    ("eight_bit_grey", "[color(244)]x[/]"),
    ("standard_named", "[red]x[/]"),
    ("standard_bright", "[bright_cyan]x[/]"),
    ("standard_on", "[white on blue]x[/]"),
    ("attrs_with_color", "[bold underline #cc3366]x[/]"),
    ("default_color", "[default on default]x[/]"),
]

def _span_text(plain: str, style: str, start: int, end: int) -> Text:
    text = Text(plain)
    text.stylize(style, start, end)
    return text


# (name, width, Text, overflow, no_wrap) — the Rust test rebuilds each Text by
# name and renders it with the same overflow/no_wrap.
#
# "supercalifragilistic" is one unbreakable word, which is the only thing that
# tells `fold` apart from `crop`: a line of ordinary words wraps identically
# under every method, so a case built from those would pass against a stub.
OVERFLOW_CASES = [
    ("fold_long_word", 8, Text("supercalifragilistic"), "fold", False),
    ("crop_long_word", 8, Text("supercalifragilistic"), "crop", False),
    ("ellipsis_long_word", 8, Text("supercalifragilistic"), "ellipsis", False),
    ("ignore_long_word", 8, Text("supercalifragilistic"), "ignore", False),
    ("fold_sentence", 8, Text("the quick brown fox jumps"), "fold", False),
    ("crop_sentence", 8, Text("the quick brown fox jumps"), "crop", False),
    ("ellipsis_sentence", 8, Text("the quick brown fox jumps"), "ellipsis", False),
    ("ignore_sentence", 8, Text("the quick brown fox jumps"), "ignore", False),
    # no_wrap keeps each hard line whole, then the overflow method cuts it.
    ("nowrap_fold", 8, Text("the quick brown fox"), "fold", True),
    ("nowrap_crop", 8, Text("the quick brown fox"), "crop", True),
    ("nowrap_ellipsis", 8, Text("the quick brown fox"), "ellipsis", True),
    ("nowrap_ignore", 8, Text("the quick brown fox"), "ignore", True),
    # Hard newlines are still honoured when wrapping is off.
    ("nowrap_multiline", 8, Text("first line here\nsecond line here"), "ellipsis", True),
    # A double-width character straddling the cut is dropped whole and the
    # leftover cell padded with a space.
    ("wide_crop", 5, Text("aa你好世"), "crop", False),
    ("wide_ellipsis", 5, Text("aa你好世"), "ellipsis", False),
    ("wide_ellipsis_exact", 6, Text("aa你好世"), "ellipsis", False),
    # Which style the ellipsis inherits depends on where the cut lands relative
    # to a span: inside one, exactly on its start, and after it has ended.
    ("ellipsis_in_span", 4, _span_text("abcdefgh", "bold", 2, 5), "ellipsis", False),
    ("ellipsis_at_span_start", 5, _span_text("aaaabbbb", "bold red", 4, 8), "ellipsis", False),
    ("ellipsis_after_span", 5, _span_text("aaaabbbb", "bold red", 0, 4), "ellipsis", False),
    # Text that exactly fills the width must not be cut, and a width of 1 leaves
    # room for nothing but the marker itself.
    ("crop_exact_width", 5, Text("hello"), "crop", False),
    ("ellipsis_exact_width", 5, Text("hello"), "ellipsis", False),
    ("ellipsis_width_one", 1, Text("hello"), "ellipsis", False),
]

def _styled(plain: str, *spans) -> Text:
    text = Text(plain)
    for style, start, end in spans:
        text.stylize(style, start, end)
    return text


def _op_divide():
    return _styled("hello world", ("bold", 0, 5), ("red", 6, 11)).divide([5])


def _op_divide_span_across():
    return _styled("abcdefgh", ("bold", 2, 7)).divide([4])


def _op_split_newline():
    return _styled("one\ntwo\nthree", ("bold", 4, 7)).split("\n")


def _op_split_include():
    return _styled("one\ntwo\nthree", ("bold", 4, 7)).split("\n", include_separator=True)


def _op_split_trailing():
    return Text("one\ntwo\n").split("\n")


def _op_split_trailing_blank():
    return Text("one\ntwo\n").split("\n", allow_blank=True)


def _op_split_absent():
    return Text("no separator here").split("|")


def _op_split_word():
    return _styled("a-b-c", ("bold", 2, 3)).split("-")


def _mutated(text: Text, mutate) -> list:
    mutate(text)
    return [text]


def _op_pad():
    return _mutated(_styled("hi", ("bold", 0, 2)), lambda t: t.pad(3))


def _op_pad_left():
    return _mutated(_styled("hi", ("bold", 0, 2)), lambda t: t.pad_left(3, "."))


def _op_pad_right():
    return _mutated(_styled("hi", ("bold", 0, 2)), lambda t: t.pad_right(3, "."))


def _op_right_crop():
    return _mutated(_styled("hello world", ("bold", 3, 9)), lambda t: t.right_crop(4))


def _op_rstrip():
    return _mutated(_styled("hi there   ", ("bold", 0, 2)), lambda t: t.rstrip())


def _op_rstrip_end_partial():
    # 6 cells of trailing space but only 3 cells of excess: 3 must survive.
    return _mutated(Text("hello      "), lambda t: t.rstrip_end(8))


def _op_rstrip_end_noop():
    return _mutated(Text("hi   "), lambda t: t.rstrip_end(10))


def _op_expand_tabs():
    return _mutated(Text("a\tb\tc"), lambda t: t.expand_tabs(4))


def _op_expand_tabs_span_across_tabs():
    # A span crossing several tabs. Upstream splits it into one span per
    # tab-part, so this renders as three segments — remapping offsets instead
    # would keep one span, same colours but different bytes.
    return _mutated(_styled("a\tb\tc", ("bold", 0, 5)), lambda t: t.expand_tabs(4))


def _op_expand_tabs_styled():
    return _mutated(_styled("a\tb", ("bold", 0, 2)), lambda t: t.expand_tabs(8))


def _op_expand_tabs_multiline():
    return _mutated(Text("ab\tc\nd\te"), lambda t: t.expand_tabs(4))


def _op_join():
    return [Text(", ").join([Text("a"), _styled("b", ("bold", 0, 1)), Text("c")])]


def _op_join_styled_sep():
    return [_styled(" | ", ("red", 0, 3)).join([Text("x"), Text("y")])]


def _op_join_empty_sep():
    return [Text("").join([Text("a"), Text("b")])]


def _op_highlight_words():
    text = Text("the cat sat on the mat")
    text.highlight_words(["cat", "mat"], "bold red")
    return [text]


def _op_highlight_words_nocase():
    text = Text("Cat cat CAT")
    text.highlight_words(["cat"], "bold", case_sensitive=False)
    return [text]


def _op_highlight_regex():
    text = Text("abc 123 def 456")
    text.highlight_regex(r"\d+", "bold cyan")
    return [text]


# (name, factory) — the factory returns a list of Text, each rendered and joined
# with US (\x1f) so a multi-piece result stays one fixture row.
TEXT_OPS_CASES = [
    ("divide", _op_divide),
    ("divide_span_across", _op_divide_span_across),
    ("split_newline", _op_split_newline),
    ("split_include", _op_split_include),
    ("split_trailing", _op_split_trailing),
    ("split_trailing_blank", _op_split_trailing_blank),
    ("split_absent", _op_split_absent),
    ("split_word", _op_split_word),
    ("pad", _op_pad),
    ("pad_left", _op_pad_left),
    ("pad_right", _op_pad_right),
    ("truncate_styled_ellipsis", lambda: [
        _mutated(Text.from_markup("[red]long[/][bold blue]title[/]"),
                 lambda t, w=width: t.truncate(w, overflow="ellipsis"))[0]
        for width in (1, 2, 5, 8)
    ]),
    ("truncate_wide_styled", lambda: [
        _mutated(Text.from_markup("[red]界[/][blue]abc[/]"),
                 lambda t, w=width, o=overflow: t.truncate(w, overflow=o))[0]
        for width, overflow in ((1, "crop"), (1, "ellipsis"), (2, "ellipsis"), (3, "ellipsis"))
    ]),
    ("right_crop", _op_right_crop),
    ("rstrip", _op_rstrip),
    ("rstrip_end_partial", _op_rstrip_end_partial),
    ("rstrip_end_noop", _op_rstrip_end_noop),
    ("expand_tabs", _op_expand_tabs),
    ("expand_tabs_span_across_tabs", _op_expand_tabs_span_across_tabs),
    ("expand_tabs_styled", _op_expand_tabs_styled),
    ("expand_tabs_multiline", _op_expand_tabs_multiline),
    ("join", _op_join),
    ("join_styled_sep", _op_join_styled_sep),
    ("join_empty_sep", _op_join_empty_sep),
    ("highlight_words", _op_highlight_words),
    ("highlight_words_nocase", _op_highlight_words_nocase),
    ("highlight_regex", _op_highlight_regex),
]

# (name, builder, default) — `builder(console)` returns a prompt object, and the
# fixture records `make_prompt(default)`. `...` means "no default", which is what
# upstream uses to distinguish it from a default of "" or 0.
PROMPT_CASES = [
    ("prompt_plain", lambda c: RichPrompt("Name", console=c), ...),
    ("prompt_default", lambda c: RichPrompt("Name", console=c), "World"),
    ("prompt_markup", lambda c: RichPrompt("[bold]Name[/]", console=c), ...),
    (
        "prompt_choices",
        lambda c: RichPrompt("Pick", console=c, choices=["a", "b"]),
        ...,
    ),
    (
        "prompt_choices_default",
        lambda c: RichPrompt("Pick", console=c, choices=["a", "b"]),
        "a",
    ),
    (
        "prompt_no_show_choices",
        lambda c: RichPrompt("Pick", console=c, choices=["a", "b"], show_choices=False),
        "a",
    ),
    (
        "prompt_no_show_default",
        lambda c: RichPrompt("Pick", console=c, choices=["a", "b"], show_default=False),
        "a",
    ),
    ("confirm_plain", lambda c: RichConfirm("Sure", console=c), ...),
    ("confirm_default_true", lambda c: RichConfirm("Sure", console=c), True),
    ("confirm_default_false", lambda c: RichConfirm("Sure", console=c), False),
    ("int_plain", lambda c: RichIntPrompt("Age", console=c), ...),
    ("int_default", lambda c: RichIntPrompt("Age", console=c), 42),
    ("float_default", lambda c: RichFloatPrompt("Ratio", console=c), 1.5),
]

# (name, theme-overrides, input) — rendered with `highlight=True` so the built-in
# ReprHighlighter runs, then the span style *names* resolve against the theme.
#
# This is the only fixture set in the corpus with highlighting on: every other
# one pins `highlight=False`, which is why the theme-resolution path had no net
# under it. A port that resolves highlighter styles against a global default
# instead of the console's theme passes every other fixture and fails these.
HIGHLIGHT_CASES = [
    ("default_number", {}, "n = 42"),
    ("themed_number", {"repr.number": "bold red"}, "n = 42"),
    ("themed_bool_none", {"repr.bool_true": "bold magenta", "repr.none": "dim"}, "True and None"),
    ("themed_str", {"repr.str": "italic yellow"}, "greeting = 'hello'"),
    # A name the theme does not define falls back to the default table.
    ("partial_override", {"repr.number": "underline"}, "call(1, 'two', True)"),
    # A theme entry replaces the default style outright: `repr.number = bold`
    # has no colour, so neither do the numbers.
    ("attributes_only_number", {"repr.number": "bold"}, "[1, 2.5] abc123 v1.2"),
    # Markup and highlighting in the same string, both theme-resolved.
    ("markup_and_highlight", {"accent": "bold blue", "repr.number": "green"}, "[accent]total[/] = 7"),
    # An unknown tag name is a no-op upstream, not an error.
    ("unknown_tag_is_noop", {}, "[nope]x[/]"),
    # An explicit tag must BEAT the highlighter where they overlap. The
    # highlighter runs on the markup-stripped text and its spans go on first;
    # decorating the markup `Text` in place inverts that, which is the obvious
    # way to write it and produces the wrong colour on all four of these.
    ("markup_beats_highlight_colour", {}, "[green]123[/]"),
    ("markup_beats_highlight_bool", {}, "[red]True[/]"),
    ("markup_beats_highlight_str", {}, "[bold]'hi'[/]"),
    ("markup_over_highlight_inline", {}, "x = [magenta]99[/] ok"),
    # Attributes that do not collide merge instead of replacing.
    ("markup_merges_with_highlight", {}, "[underline]3.14[/]"),
]

# Markup edge cases, chosen to pin the three places a hand-rolled scanner
# diverges from upstream's RE_TAGS: backslash-run parity, `[` inside a tag body,
# and zero-length spans.
#
# Unlike CASES these may legitimately RAISE, so the fixture records `<ERROR>` and
# the Rust test asserts that too — for half of these, *which side errors* is the
# entire point.
MARKUP_EDGE_CASES = [
    # Backslash runs: only an ODD run escapes the tag. An even run emits half as
    # many literal backslashes and the tag still fires.
    ("bs1_escapes", r"\[b]x"),
    ("bs2_tag_fires", r"\\[b]x[/b]"),
    ("bs3_escapes", r"\\\[b]x"),
    ("bs4_tag_fires", r"\\\\[b]x[/b]"),
    ("bs5_escapes", r"\\\\\[b]x"),
    ("bs2_midtext", r"a\\[red]b[/red]c"),
    ("bs2_before_wide", "\\\\[b]\u4f60[/b]"),
    # A `[` inside a tag body means it is not a tag at all: the text is literal
    # and scanning resumes at the inner bracket.
    ("bracket_in_body", "[a[b]"),
    ("bracket_in_body_literal", "[bold[]x"),
    ("bracket_splits_tag", "[b[i]x[/i]"),
    ("bracket_in_close", "[b]x[/i[]"),
    ("bracket_nested_literal", "[b][c[]d[/b]"),
    ("bracket_breaks_link", "[link=a[b]c[/link]"),
    # Zero-length spans still contribute a segment boundary.
    ("empty_span_splits", "[b]a[i][/i]b[/b]"),
    ("empty_span_only", "[b][/b]x"),
    ("empty_nested", "[b][i][/i][/b]"),
    # The tag-start class, and other things that only look like tags.
    ("upper_not_tag", "[Hello]x"),
    ("digit_not_tag", "[42]x"),
    ("hex_colour", "[#ff0000]x[/]"),
    ("meta_tag", "[@meta]x[/]"),
    ("close_nothing_open", "[/]x"),
    ("unclosed_open", "[b]x"),
    ("close_unopened", "x[/b]"),
    ("empty_brackets", "[]x"),
    ("space_brackets", "[ ]x"),
    ("trailing_space_tag", "[b ]x[/]"),
    ("leading_space_not_tag", "[ b]x"),
    ("double_open_literal", "a[[b]c"),
    ("double_open_in_span", "[b]a[[/b]"),
    ("lone_escape", "\\["),
    ("lone_backslashes", "\\\\"),
    ("escaped_close", "[b]\\[/b]"),
    ("nested_same_range", "[red][blue]x[/][/]"),
    ("wide_chars", "[b]\u4f60\u597d[/]"),
]

COLOR_SYSTEMS = ["truecolor", "256", "standard"]

HEADER = """\
# Golden parity fixtures — captured from the real Python `rich` library.
# Regenerate with: python scripts/capture_golden.py  (see AGENTS.md → Parity)
#
# Format: <name>\\t<console-markup>\\t<expected-ansi>
# `\\x1b` in the expected column is the ESC byte (unescaped by the test).
# Console: force_terminal=True, color_system="truecolor", highlight=False.
#
# Only cases whose output is byte-identical to upstream belong here. Our theme
# conveniences ([error]/[warning]/[info]) are NOT upstream and live in unit tests.
"""


OVERFLOW_HEADER = """\
# Golden parity fixtures for Text overflow — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py  (see AGENTS.md → Parity)
#
# Format: <name>\\t<width>\\t<overflow>\\t<no_wrap>\\t<expected-ansi>
#
# Captured via `Console.print(text, overflow=..., no_wrap=...)`, so these cover
# the whole pipeline: wrap (folding only under "fold"), justify, per-line
# truncate, and the console-level crop that "ignore" relies on.
"""


HIGHLIGHT_HEADER = """\
# Golden parity fixtures for theme-resolved highlighting — captured from real
# Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\\t<theme-overrides-json>\\t<input>\\t<expected-ansi>
#
# Console: highlight=True (the ONLY fixture set with it on), width 80, truecolor.
# The theme column is applied over the default theme before rendering, so these
# pin that highlighter and markup styles resolve against the *console's* theme
# rather than a process-global default.
"""

MARKUP_EDGE_HEADER = """\
# Golden parity fixtures for markup edge cases — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py  (see AGENTS.md → Parity)
#
# Format: <name>\\t<markup>\\t<expected-ansi, or <ERROR>>
#
# `<ERROR>` means upstream raises MarkupError. Which side errors is often the
# whole point of the case, so the test asserts that too.
"""

PROMPT_HEADER = """\
# Golden parity fixtures for prompts — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py  (see AGENTS.md → Parity)
#
# Format: <name>\\t<expected-ansi>
#
# Each row is `make_prompt(default)` rendered at width 80 — the question line as
# the user sees it, including the `prompt.choices` and `prompt.default` styles.
# Reading the answer is not captured here; that half is covered by unit tests
# driving a scripted input source.
"""

TEXT_OPS_HEADER = """\
# Golden parity fixtures for Text manipulation — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py  (see AGENTS.md → Parity)
#
# Format: <name>\\t<expected-ansi>
#
# Each case renders its result at width 80 (so nothing wraps) — the ANSI output
# pins the plain text, the span boundaries and the styles in one go. Ops that
# return several pieces (split/divide) join them with \\x1f.
"""


PROGRESS_TIME_HEADER = """\
# Golden parity fixtures for PROGRESS time/rate/spinner columns and the task API
# — captured from real Python `rich` with an injected clock.
# Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<case json>\t<escaped output>
# Case: {"columns": [spec, ...] | null (upstream defaults), "steps": [step, ...]}
# Specs: ["description"] ["bar"] ["percentage"] ["task_progress", show_speed]
#   ["mofn"] ["download", binary_units] ["elapsed"] ["remaining", compact,
#   elapsed_when_finished] ["speed"] ["filesize"] ["total_filesize"]
#   ["spinner", name, finished_text] ["bar_width", width|null]
#   ["column", {Column options}, spec] (the column's `table_column=`)
# Case keys: "expand" (bool, default false)
# Steps: ["time", t] ["add", description, total|null, completed, start]
#   ["update", id, {"total", "completed", "advance", "description", "visible"}]
#   ["advance", id, amount] ["start", id] ["stop", id]
#   ["reset", id, {"start", "total", "completed"}] ["remove", id] ["render", width]
"""

#: Keep in sync with `progress_time_parity` in crates/rich/tests/golden.rs.
PROGRESS_TIME_CASES: list[tuple[str, dict]] = [
    ("speed_and_eta", {
        "columns": [["description"], ["bar"], ["percentage"], ["remaining", False, False], ["elapsed"], ["speed"]],
        "steps": [["time", 0], ["add", "Download", 100, 0, True], ["render", 80],
                  ["time", 2], ["advance", 0, 10], ["time", 4], ["advance", 0, 20], ["render", 80]],
    }),
    ("finishing", {
        "columns": [["description"], ["remaining", False, False], ["remaining", True, True], ["elapsed"], ["speed"]],
        "steps": [["time", 0], ["add", "Job", 50, 0, True], ["time", 1], ["advance", 0, 20],
                  ["time", 3], ["advance", 0, 30], ["time", 9], ["render", 60]],
    }),
    ("compact_and_hours", {
        "columns": [["description"], ["remaining", True, False], ["remaining", False, False]],
        "steps": [["time", 0], ["add", "Slow", 50000, 0, True], ["add", "Fast", 100, 0, True],
                  ["time", 10], ["advance", 0, 1], ["advance", 1, 50], ["time", 20], ["advance", 0, 1],
                  ["advance", 1, 10], ["render", 60]],
    }),
    ("unstarted", {
        "columns": [["description"], ["elapsed"], ["remaining", False, False], ["remaining", True, False], ["speed"], ["mofn"]],
        "steps": [["time", 5], ["add", "Queued", 10, 0, False], ["render", 60],
                  ["time", 8], ["start", 0], ["time", 11], ["render", 60]],
    }),
    ("indeterminate", {
        "columns": [["description"], ["task_progress", True], ["task_progress", False], ["remaining", False, False], ["mofn"], ["download", False]],
        "steps": [["time", 0], ["add", "Stream", None, 0, True], ["render", 70],
                  ["time", 2], ["advance", 0, 3000], ["time", 4], ["advance", 0, 5000], ["render", 70]],
    }),
    ("file_sizes", {
        "columns": [["description"], ["filesize"], ["total_filesize"], ["download", False], ["download", True], ["speed"]],
        "steps": [["time", 0], ["add", "iso", 3500000000, 0, True], ["time", 1], ["advance", 0, 1250000],
                  ["time", 3], ["advance", 0, 2500000], ["render", 80]],
    }),
    # Negative counts go through `int()` upstream, not a clamp to zero:
    # `filesize.decimal(-8)` is "-8 bytes" and the download column "-8/100 bytes".
    ("negative_completed", {
        "columns": [["description"], ["filesize"], ["total_filesize"], ["download", False],
                    ["download", True], ["mofn"]],
        "steps": [["time", 0], ["add", "neg", 100, -8.7, True], ["add", "big", 5000, -1234, True],
                  ["add", "none", None, -3, True], ["add", "total", -5, 0, True], ["render", 90]],
    }),
    ("negative_speed", {
        "columns": [["description"], ["speed"], ["task_progress", True]],
        "steps": [["time", 0], ["add", "back", None, 5000, True], ["time", 1], ["advance", 0, -1500],
                  ["time", 2], ["advance", 0, -1500], ["render", 60]],
    }),
    ("expand_default_bar", {
        "expand": True, "columns": [["description"], ["bar"], ["percentage"]],
        "steps": [["time", 0], ["add", "copy", 10, 4, True], ["add", "move", 10, 10, True],
                  ["render", 70], ["render", 40]],
    }),
    ("flexible_bar", {
        "columns": [["description"], ["bar_width", None], ["percentage"]],
        "steps": [["time", 0], ["add", "copy", 10, 4, True], ["render", 50], ["render", 20]],
    }),
    ("flexible_bar_expand", {
        "expand": True, "columns": [["description"], ["bar_width", None], ["mofn"]],
        "steps": [["time", 0], ["add", "a", 8, 2, True], ["add", "longer", 8, 8, True], ["render", 44]],
    }),
    ("table_column_options", {
        "expand": True,
        "columns": [["column", {"justify": "right", "width": 12}, ["description"]], ["bar_width", 10],
                    ["column", {"ratio": 1, "justify": "center"}, ["mofn"]],
                    ["column", {"style": "red", "min_width": 6}, ["elapsed"]]],
        "steps": [["time", 0], ["add", "fetch", 5, 2, True], ["time", 3], ["render", 60]],
    }),
    ("column_crop_and_style", {
        "columns": [["column", {"max_width": 6, "no_wrap": True, "overflow": "ellipsis", "style": "bold"},
                     ["description"]], ["bar_width", 5],
                    ["column", {"max_width": 4, "overflow": "fold"}, ["text", "{task.fields[tag]}", "cyan", "left", False]]],
        "steps": [["time", 0], ["add", "a long description", 4, 1, True, {"tag": "abcdefghij"}], ["render", 40]],
    }),
    ("narrow_wraps_columns", {
        "columns": None,
        "steps": [["time", 0], ["add", "Downloading files", 100, 30, True], ["time", 5], ["advance", 0, 10],
                  ["render", 24], ["render", 12]],
    }),
    ("spinner_frames", {
        "columns": [["spinner", "dots", " "], ["description"], ["spinner", "line", "[green]done"]],
        "steps": [["time", 100], ["add", "a", 10, 0, True], ["add", "b", 10, 0, True], ["render", 40],
                  ["time", 100.25], ["render", 40], ["time", 101], ["update", 1, {"completed": 10}], ["render", 40]],
    }),
    ("update_reset_stop_remove", {
        "columns": [["description"], ["percentage"], ["elapsed"], ["remaining", False, False], ["speed"]],
        "steps": [["time", 0], ["add", "one", 100, 0, True], ["add", "two", 100, 0, True],
                  ["time", 2], ["update", 0, {"completed": 40}], ["update", 1, {"advance": 5, "description": "TWO"}],
                  ["time", 4], ["update", 0, {"completed": 60}], ["render", 70],
                  ["update", 0, {"total": 200}], ["render", 70],
                  ["time", 6], ["stop", 1], ["time", 9], ["render", 70],
                  ["reset", 1, {"start": True, "total": 50, "completed": 5}], ["time", 12], ["render", 70],
                  ["update", 1, {"visible": False}], ["render", 70],
                  ["remove", 0], ["update", 1, {"visible": True}], ["render", 70]],
    }),
    ("sample_window", {
        "columns": [["description"], ["speed"], ["remaining", False, False]],
        "steps": [["time", 0], ["add", "w", 1000, 0, True], ["time", 1], ["advance", 0, 100],
                  ["time", 20], ["advance", 0, 10], ["time", 40], ["advance", 0, 10], ["render", 50],
                  ["time", 55], ["advance", 0, 10], ["render", 50]],
    }),
    ("long_elapsed", {
        "columns": [["description"], ["elapsed"]],
        "steps": [["time", 0], ["add", "d", 10, 0, True], ["time", 90061], ["render", 40],
                  ["time", 180000], ["render", 40]],
    }),
    ("pulse_unstarted", {
        "columns": [["description"], ["bar"], ["percentage"]],
        "steps": [["time", 0], ["add", "Queued", 10, 0, False], ["render", 60],
                  ["time", 0.2], ["render", 60], ["time", 1.35], ["render", 60],
                  ["start", 0], ["time", 2], ["advance", 0, 5], ["render", 60]],
    }),
    ("pulse_indeterminate", {
        "columns": [["description"], ["bar"], ["task_progress", True]],
        "steps": [["time", 3.7], ["add", "Stream", None, 0, True], ["render", 50],
                  ["time", 9.05], ["advance", 0, 42], ["render", 50],
                  ["update", 0, {"total": 100}], ["render", 50]],
    }),
    ("text_format_fields", {
        "columns": [["text", "{task.fields[name]:<6}|{task.completed:>6.1f}|{task.percentage:>3.0f}%", "cyan", "left", True],
                    ["text", "{task.description} ", "none", "right", False],
                    ["text", "[bold]{task.fields[size]:,}[/] items", "none", "center", True],
                    ["text", "{task.total} {task.finished} {task.id} {task.speed}", "magenta", "left", True]],
        "steps": [["time", 0], ["add", "Short", 200, 0, True, {"name": "disk", "size": 1234567}],
                  ["add", "A longer one", None, 5, True, {"name": "net", "size": 42}], ["render", 80],
                  ["time", 2], ["advance", 0, 50], ["update", 1, {"name": "cache", "size": 7, "completed": 9}],
                  ["render", 80], ["update", 0, {"completed": 200}], ["render", 80]],
    }),
    ("renderable_column", {
        "columns": [["description"], ["renderable", "[red]one[/]\ntwo lines"], ["bar"], ["renderable", "[b]x"]],
        "steps": [["time", 0], ["add", "job", 10, 4, True], ["add", "other", 10, 10, True], ["render", 50]],
    }),
    ("defaults", {
        "columns": None,
        "steps": [["time", 0], ["add", "Downloading", 100, 0, True], ["add", "Done", 100, 0, True],
                  ["time", 1], ["advance", 0, 25], ["time", 2], ["advance", 0, 25], ["advance", 1, 100],
                  ["render", 70]],
    }),
]


def progress_columns(specs):
    from rich.progress import (
        BarColumn, DownloadColumn, FileSizeColumn, MofNCompleteColumn, RenderableColumn, SpinnerColumn,
        TaskProgressColumn, TextColumn, TimeElapsedColumn, TimeRemainingColumn,
        TotalFileSizeColumn, TransferSpeedColumn,
    )

    build = {
        "description": lambda: TextColumn("[progress.description]{task.description}"),
        "bar": lambda: BarColumn(),
        "percentage": lambda: TaskProgressColumn(),
        "task_progress": lambda show_speed: TaskProgressColumn(show_speed=show_speed),
        "mofn": lambda: MofNCompleteColumn(),
        "download": lambda binary: DownloadColumn(binary_units=binary),
        "elapsed": lambda: TimeElapsedColumn(),
        "remaining": lambda compact, when: TimeRemainingColumn(compact=compact, elapsed_when_finished=when),
        "speed": lambda: TransferSpeedColumn(),
        "filesize": lambda: FileSizeColumn(),
        "total_filesize": lambda: TotalFileSizeColumn(),
        "spinner": lambda name, finished: SpinnerColumn(name, finished_text=finished),
        "text": lambda fmt, style, justify, markup: TextColumn(
            fmt, style=style, justify=justify, markup=markup
        ),
        "renderable": lambda markup: RenderableColumn(Text.from_markup(markup)),
        "bar_width": lambda width: BarColumn(bar_width=width),
    }

    def one(spec):
        if spec[0] == "column":
            # ["column", {Column options}, inner spec]: the `table_column=` argument.
            from rich.table import Column

            column = one(spec[2])
            column._table_column = Column(**spec[1])
            return column
        return build[spec[0]](*spec[1:])

    return [one(spec) for spec in specs]


LIVE_STATUS_HEADER = """\
# Golden parity fixtures for Spinner / Status frames and LiveRender control
# sequences (#15), captured from real Python `rich` by running step programs.
# Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<case JSON>\t<JSON list of outputs, one per output step>
# spinner: {"kind": "spinner", "name", "text", "style", "speed", "width",
#   "steps": [["render", t] | ["update", {"text", "style", "speed"}]]}
# status: {"kind": "status", "message", "spinner", "style", "speed", "width",
#   "steps": [["render", t] | ["update", {"status", "spinner", "spinner_style", "speed"}]]}
# live: {"kind": "live", "markup", "style", "width", "height",
#   "steps": [["render"] | ["position"] | ["restore"] | ["set", markup]]}
# clock: {"kind": "clock", "target": "spinner" | "status" | "align_spinner", "name",
#   "text", "style", "speed", "width", "steps": [["print", t]]} — the renderable
#   itself is printed on a Console(get_time=...) whose clock reads t, so the
#   frame comes from `Spinner.__rich_console__` → `render(console.get_time())`.
"""

LIVE_STATUS_CASES: list[tuple[str, dict]] = [
    ("spinner_from_zero", {"kind": "spinner", "name": "dots", "text": "", "style": None,
     "speed": 1.0, "width": 30, "steps": [["render", 0], ["render", 0.08], ["render", 0.25], ["render", 1.0]]}),
    ("spinner_starts_at_first_render", {"kind": "spinner", "name": "dots", "text": "work",
     "style": "green", "speed": 1.0, "width": 30,
     "steps": [["render", 5.0], ["render", 5.05], ["render", 5.3], ["render", 12.34]]}),
    ("spinner_speed_and_markup", {"kind": "spinner", "name": "line", "text": "[bold]busy[/] now",
     "style": "red", "speed": 2.5, "width": 30,
     "steps": [["render", 1.0], ["render", 1.1], ["render", 1.37]]}),
    ("spinner_update_speed", {"kind": "spinner", "name": "dots", "text": "a", "style": None,
     "speed": 1.0, "width": 30,
     "steps": [["render", 0], ["render", 0.25], ["update", {"speed": 3.0}], ["render", 0.3],
               ["render", 0.5], ["update", {"text": "b", "style": "blue"}], ["render", 0.6]]}),
    ("status_default", {"kind": "status", "message": "Loading [i]data[/]", "spinner": "dots",
     "style": "status.spinner", "speed": 1.0, "width": 40,
     "steps": [["render", 2.0], ["render", 2.4]]}),
    ("status_updates", {"kind": "status", "message": "Step 1", "spinner": "dots", "style": "status.spinner",
     "speed": 1.0, "width": 40,
     "steps": [["render", 0], ["update", {"status": "Step 2"}], ["render", 0.2],
               ["update", {"spinner": "line", "spinner_style": "magenta"}], ["render", 0.4], ["render", 0.9],
               ["update", {"speed": 2.0}], ["render", 1.0], ["render", 1.3]]}),
    ("live_render_cursor", {"kind": "live", "markup": "one\n[red]two[/]\nthree", "style": None,
     "width": 20, "height": 25,
     "steps": [["position"], ["restore"], ["render"], ["position"], ["restore"],
               ["set", "short"], ["position"], ["render"], ["position"]]}),
    ("live_render_style_wrap", {"kind": "live", "markup": "a line that wraps at twelve", "style": "on blue",
     "width": 12, "height": 25, "steps": [["render"], ["position"], ["restore"]]}),
    # The first print fixes the start time, so a later clock reading advances
    # the frame: a spinner animates just by being redrawn.
    ("clock_spinner_advances", {"kind": "clock", "target": "spinner", "name": "dots", "text": "work",
     "style": "green", "speed": 1.0, "width": 30,
     "steps": [["print", 5.0], ["print", 5.0], ["print", 5.1], ["print", 5.35], ["print", 9.99]]}),
    ("clock_status_advances", {"kind": "clock", "target": "status", "name": "line", "text": "Loading [i]data[/]",
     "style": "status.spinner", "speed": 2.0, "width": 40,
     "steps": [["print", 1.0], ["print", 1.07], ["print", 1.2], ["print", 3.3]]}),
    # `Align` measures its child first, and `Spinner.__rich_measure__` renders
    # frame 0 at time 0, fixing the start time there.
    ("clock_measured_spinner", {"kind": "clock", "target": "align_spinner", "name": "dots", "text": "",
     "style": None, "speed": 1.0, "width": 11,
     "steps": [["print", 5.0], ["print", 5.1]]}),
]


def run_live_status_case(case) -> list[str]:
    from rich.live_render import LiveRender
    from rich.spinner import Spinner
    from rich.status import Status

    console = Console(force_terminal=True, color_system="truecolor", width=case["width"],
                      height=case.get("height", 25), highlight=False, legacy_windows=False,
                      no_color=False)

    def capture(renderable) -> str:
        with console.capture() as cap:
            console.print(renderable, end="")
        return cap.get()

    outputs = []
    if case["kind"] == "spinner":
        spinner = Spinner(case["name"], text=case["text"], style=case["style"], speed=case["speed"])
        for step in case["steps"]:
            if step[0] == "render":
                outputs.append(capture(spinner.render(step[1])))
            else:
                spinner.update(**step[1])
    elif case["kind"] == "status":
        status = Status(case["message"], console=console, spinner=case["spinner"],
                        spinner_style=case["style"], speed=case["speed"])
        for step in case["steps"]:
            if step[0] == "render":
                outputs.append(capture(status.renderable.render(step[1])))
            else:
                status.update(**step[1])
    elif case["kind"] == "clock":
        now = [0.0]
        clock_console = Console(force_terminal=True, color_system="truecolor", width=case["width"],
                                height=25, highlight=False, legacy_windows=False,
                                no_color=False, get_time=lambda: now[0])

        def spinner():
            return Spinner(case["name"], text=case["text"], style=case["style"], speed=case["speed"])

        if case["target"] == "spinner":
            renderable = spinner()
        elif case["target"] == "status":
            renderable = Status(case["text"], console=clock_console, spinner=case["name"],
                                spinner_style=case["style"], speed=case["speed"])
        else:
            renderable = Align.center(spinner())
        for _, time in case["steps"]:
            now[0] = time
            with clock_console.capture() as cap:
                clock_console.print(renderable, end="")
            outputs.append(cap.get())
    else:
        live = LiveRender(Text.from_markup(case["markup"]), style=case["style"] or "")
        for step in case["steps"]:
            if step[0] == "render":
                outputs.append(capture(live))
            elif step[0] == "position":
                outputs.append(capture(live.position_cursor()))
            elif step[0] == "restore":
                outputs.append(capture(live.restore_cursor()))
            else:
                live.set_renderable(Text.from_markup(step[1]))
    return outputs


def run_progress_case(case) -> str:
    from rich.progress import Progress

    now = [0.0]
    columns = [] if case["columns"] is None else progress_columns(case["columns"])
    progress = Progress(*columns, get_time=lambda: now[0], auto_refresh=False,
                        expand=case.get("expand", False))
    out = []
    for step in case["steps"]:
        op = step[0]
        if op == "time":
            now[0] = float(step[1])
        elif op == "add":
            fields = step[5] if len(step) > 5 else {}
            progress.add_task(step[1], total=step[2], completed=step[3], start=step[4], **fields)
        elif op == "update":
            progress.update(step[1], **step[2])
        elif op == "advance":
            progress.advance(step[1], step[2])
        elif op == "start":
            progress.start_task(step[1])
        elif op == "stop":
            progress.stop_task(step[1])
        elif op == "reset":
            progress.reset(step[1], **step[2])
        elif op == "remove":
            progress.remove_task(step[1])
        elif op == "render":
            rconsole = Console(
                force_terminal=True, color_system="truecolor", width=step[1],
                highlight=False, no_color=False,
            )
            with rconsole.capture() as capture:
                rconsole.print(progress.make_tasks_table(progress.tasks))
            out.append(capture.get())
        else:
            raise SystemExit(f"unknown progress step {op!r}")
    return "".join(out)


MARKDOWN_STRIKE_HEADER = """\
# Golden parity fixtures for MARKDOWN STRIKETHROUGH delimiter pairing (markdown-it)
# — captured from real Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<markdown source as json>\t<escaped output of\n#   Markdown(source, hyperlinks=False) at width 40> (hyperlinks off: upstream's OSC 8\n#   links carry a random id= that is not reproducible)
"""

MARKDOWN_TABLE_INLINE_HEADER = """\
# Golden parity fixtures for inline styling inside MARKDOWN TABLE cells (#9)
# — captured from real Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<markdown source as json>\t<escaped output of\n#   Markdown(source, hyperlinks=False) at width 40>
"""

#: Data-driven like the strike cases: `markdown_table_inline_parity` reads the
#: source from the fixture, so cases are added here only.
MARKDOWN_TABLE_INLINE_CASES: list[tuple[str, str]] = [
    ("strong_em_code", "| a | b |\n|---|---|\n| **bold** x | *em* `code` |"),
    ("styled_header", "| **H1** | *h2* |\n|---|---|\n| x | y |"),
    ("strike_cells", "| a |\n|---|\n| ~~gone~~ kept |\n| a ~b~ c |"),
    ("link_label_and_url", "| site |\n|---|\n| [**rich**](https://x.io) docs |"),
    ("aligned_styled", "| l | c | r |\n|:--|:-:|--:|\n| **1** | *22* | `333` |"),
    ("wrapping_styled", "| text |\n|---|\n| some **very long bold words that wrap** across the width of the table |"),
    ("empty_and_nested", "| a | b |\n|---|---|\n|  | ***both*** |"),
    ("escaped_pipe", "| a |\n|---|\n| x \\| **y** |"),
]

MARKDOWN_OPTIONS_HEADER = """\
# Golden parity fixtures for Markdown(justify=…, style=…) — captured from real
# Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<markdown source as json>\t<options as json>\t<escaped output of\n#   Markdown(source, hyperlinks=False, **options) at width 40>
"""

MARKDOWN_OPTIONS_DOC = (
    "# Title\n\nA paragraph with **bold**, *em* and `code` that wraps across lines.\n\n"
    "## Sub\n\n- tight one\n- tight two\n\n1. loose\n\n2. items\n\n"
    "> quoted text\n\n| h | i |\n|---|--:|\n| **x** | 1 |\n\n"
    "A [link](https://x.io) here.\n\n---\n\nEnd."
)

#: (name, source, options). The Rust test maps each option onto a builder.
MARKDOWN_OPTIONS_CASES: list[tuple[str, str, dict]] = [
    ("justify_center", MARKDOWN_OPTIONS_DOC, {"justify": "center"}),
    ("justify_right", MARKDOWN_OPTIONS_DOC, {"justify": "right"}),
    ("justify_full", MARKDOWN_OPTIONS_DOC, {"justify": "full"}),
    ("style_on_blue", MARKDOWN_OPTIONS_DOC, {"style": "on blue"}),
    ("style_red", MARKDOWN_OPTIONS_DOC, {"style": "red"}),
    ("style_italic_centered", MARKDOWN_OPTIONS_DOC, {"style": "italic", "justify": "center"}),
    # Continuation rows of a wrapped item are padded in the marker's style.
    ("wrapped_items", "- one two three four five six seven eight nine ten eleven\n\n"
     "1. alpha beta gamma delta epsilon zeta eta theta iota kappa\n\n"
     "> - quoted item that wraps over more than one line here", {}),
    ("wrapped_items_styled", "- one two three four five six seven eight nine ten eleven\n\n"
     "> - quoted item that wraps over more than one line here", {"style": "on blue"}),
]

MARKDOWN_THEME_HEADER = """\
# Golden parity fixtures for Markdown under a console theme — captured from
# real Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<markdown source as json>\t<theme styles as json>\t<inherit>
#   \t<hyperlinks>\t<output of Console(theme=Theme(styles, inherit)).print(
#   Markdown(source, hyperlinks=hyperlinks)) at width 50, as json>
# OSC 8 `id=<n>` parameters (random upstream) are stripped.
#
# Upstream's Markdown looks every `markdown.*` style up in the console's theme
# (`console.get_style(name, default="none")`), so a theme's entries reach the
# document, an entry replaces the default style outright, and a name the theme
# lacks is the null style (`markdown.kbd` falls back to bold).
"""

MARKDOWN_THEME_DOC = (
    MARKDOWN_OPTIONS_DOC
    + "\n\nMixed *em **strong in em** em* and **strong *em in strong* strong**, "
    "~~gone~~ and <kbd>Ctrl</kbd>.\n\n- item with `code`\n\n  > quote in item\n\n"
    "> - item in quote\n\n### Three\n\n#### Four\n\n##### Five\n\n###### Six"
)

MARKDOWN_THEME_LINKS = (
    "**[bold link](https://x.io)** and [**link bold**](https://y.io) "
    "and [`code`](https://z.io).\n\n# [Heading link](https://h.io)"
)

#: Every `markdown.*` style rich 15.0.0's `markdown.py` reads, coloured, with
#: the inline ones in different colours so their nesting order shows.
MARKDOWN_THEME_FULL = {
    "markdown.paragraph": "#d0d0d0",
    "markdown.h1": "bold underline #d7b8ff",
    "markdown.h2": "bold #c39cf2",
    "markdown.h3": "italic #7fcbd8",
    "markdown.h4": "#eccb7a",
    "markdown.h5": "dim #9a96aa",
    "markdown.h6": "reverse",
    "markdown.code": "bold #f0e8ff on #2c2a3a",
    "markdown.block_quote": "italic #b9b3cc",
    "markdown.item": "#8fd694",
    "markdown.item.bullet": "bold #c39cf2",
    "markdown.item.number": "#7fcbd8",
    "markdown.hr": "#6b6488",
    "markdown.em": "italic #f58a98",
    "markdown.strong": "bold #f2b880",
    "markdown.s": "strike #9a96aa",
    "markdown.kbd": "bold #ffd75f",
    "markdown.link": "#93bfff",
    "markdown.link_url": "underline #5f87ff",
    "markdown.table.border": "#6b6488",
    "markdown.table.header": "bold #d7b8ff",
}

#: Attributes only: each entry replaces the default style, colour and all.
MARKDOWN_THEME_ATTRIBUTES = {
    "markdown.h1": "italic",
    "markdown.h2": "bold",
    "markdown.code": "underline",
    "markdown.block_quote": "bold",
    "markdown.item.bullet": "none",
    "markdown.item.number": "italic",
    "markdown.hr": "bold",
    "markdown.link": "underline",
    "markdown.link_url": "italic",
    "markdown.table.border": "dim",
    "markdown.table.header": "italic",
}

#: (name, source, theme styles, inherit, hyperlinks)
MARKDOWN_THEME_CASES: list[tuple[str, str, dict, bool, bool]] = [
    ("full", MARKDOWN_THEME_DOC, MARKDOWN_THEME_FULL, True, False),
    ("full_links", MARKDOWN_THEME_LINKS, MARKDOWN_THEME_FULL, True, True),
    ("attributes_only", MARKDOWN_THEME_DOC, MARKDOWN_THEME_ATTRIBUTES, True, False),
    ("attributes_only_links", MARKDOWN_THEME_LINKS, MARKDOWN_THEME_ATTRIBUTES, True, True),
    # A theme that does not inherit: every other `markdown.*` name is unknown.
    # (No table: upstream's Table itself needs `table.header`.)
    ("no_inherit", "## Two\n\nSome **strong**, *em*, <kbd>K</kbd> and `code`.\n\n"
     "- item\n\n> quote\n\n---\n\nEnd [link](https://x.io).",
     {"markdown.h2": "red", "markdown.strong": "underline"}, False, False),
]

PROGRESS_BAR_HEADER = """\
# Golden parity fixtures for ProgressBar (determinate, pulse, ASCII, no-colour)
# — captured from real Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<case as json>\t<escaped output of Console(...).print(ProgressBar(...))>
"""

#: Renders one PROGRESS_BAR_CASES entry (argv[1], JSON) and prints the output
#: as JSON, in a fresh interpreter.
PROGRESS_BAR_WORKER = """
import json, sys
from rich.console import Console
from rich.progress_bar import ProgressBar
case = json.loads(sys.argv[1])
console = Console(
    force_terminal=True,
    color_system=case.get("color_system", "truecolor"),
    width=80,
    highlight=False,
    no_color=case.get("no_color", False),
    legacy_windows=case.get("legacy_windows", False),
)
bar = ProgressBar(
    total=case["total"],
    completed=case["completed"],
    width=case["width"],
    pulse=case.get("pulse", False),
    animation_time=case.get("animation_time"),
)
with console.capture() as capture:
    console.print(bar)
print(json.dumps(capture.get()))
"""

#: Each case: total (None pulses), completed, width, pulse, animation_time,
#: color_system, no_color, legacy_windows (the ASCII glyphs). Data-driven.
PROGRESS_BAR_CASES: list[tuple[str, dict]] = [
    ("half", {"total": 100, "completed": 50, "width": 20}),
    ("zero_total", {"total": 0, "completed": 0, "width": 12}),
    ("negative_completed", {"total": 10, "completed": -3, "width": 12}),
    ("over_complete", {"total": 10, "completed": 30, "width": 12}),
    ("standard_colors", {"total": 100, "completed": 37, "width": 16, "color_system": "standard"}),
    ("no_color_determinate", {"total": 100, "completed": 37, "width": 16, "no_color": True}),
    ("ascii_determinate", {"total": 100, "completed": 37, "width": 16, "legacy_windows": True}),
    ("pulse_t0", {"total": 100, "completed": 0, "width": 30, "pulse": True, "animation_time": 0}),
    ("pulse_t1", {"total": 100, "completed": 0, "width": 30, "pulse": True, "animation_time": 1.0}),
    ("pulse_fraction", {"total": 100, "completed": 0, "width": 7, "pulse": True, "animation_time": 0.37}),
    ("pulse_no_total", {"total": None, "completed": 0, "width": 45, "animation_time": 12.25}),
    ("pulse_256", {"total": None, "completed": 0, "width": 25, "animation_time": 2, "color_system": "256"}),
    ("pulse_standard", {"total": None, "completed": 0, "width": 25, "animation_time": 2, "color_system": "standard"}),
    ("pulse_no_color", {"total": None, "completed": 0, "width": 25, "animation_time": 2, "no_color": True}),
    ("pulse_ascii", {"total": None, "completed": 0, "width": 25, "animation_time": 2, "legacy_windows": True}),
]

PROGRESS_LIVE_HEADER = """\
# Golden parity fixtures for a live Progress display's byte stream — captured from
# real Python `rich` (auto_refresh=False, explicit refreshes). Regenerate with:
# python scripts/capture_golden.py
#
# Format: <name>\t<case JSON>\t<escaped bytes written between start() and stop()>
# Case keys: "transient", "disable" (bool, default false), "terminal" (default true)
# Steps: ["time", t] | ["add", description, total, completed] | ["advance", id, n]
#   | ["update", id, {fields}] | ["refresh"]
"""

PROGRESS_LIVE_CASES: list[tuple[str, dict]] = [
    ("one_task", {
        "columns": [["description"], ["bar"], ["percentage"]], "width": 40,
        "steps": [["time", 0], ["add", "copy", 4, 0], ["refresh"], ["time", 1],
                  ["advance", 0, 2], ["refresh"], ["advance", 0, 2]],
    }),
    ("two_tasks_grow", {
        "columns": [["description"], ["mofn"]], "width": 30,
        "steps": [["time", 0], ["add", "a", 3, 0], ["refresh"], ["add", "bb", 5, 1], ["refresh"],
                  ["update", 0, {"completed": 3, "description": "a done"}], ["refresh"]],
    }),
    ("empty", {"columns": [["description"]], "width": 20, "steps": []}),
    ("transient", {
        "columns": [["description"], ["bar"], ["percentage"]], "width": 40, "transient": True,
        "steps": [["time", 0], ["add", "copy", 4, 0], ["refresh"], ["add", "move", 2, 1], ["refresh"],
                  ["advance", 0, 4]],
    }),
    ("disabled", {
        "columns": [["description"], ["bar"]], "width": 40, "disable": True,
        "steps": [["add", "copy", 4, 0], ["refresh"], ["advance", 0, 4], ["refresh"]],
    }),
    ("not_a_terminal", {
        "columns": [["description"], ["mofn"]], "width": 30, "terminal": False,
        "steps": [["add", "copy", 4, 0], ["refresh"], ["advance", 0, 4], ["refresh"]],
    }),
    ("not_a_terminal_transient", {
        "columns": [["description"], ["mofn"]], "width": 30, "terminal": False, "transient": True,
        "steps": [["add", "copy", 4, 0], ["refresh"], ["advance", 0, 4]],
    }),
]


def run_progress_live_case(case) -> str:
    import io

    from rich.progress import Progress

    now = [0.0]
    buffer = io.StringIO()
    terminal = case.get("terminal", True)
    console = Console(
        file=buffer, force_terminal=terminal, color_system="truecolor" if terminal else None,
        width=case["width"], highlight=False, no_color=False,
    )
    progress = Progress(
        *progress_columns(case["columns"]), console=console, auto_refresh=False,
        get_time=lambda: now[0], transient=case.get("transient", False),
        disable=case.get("disable", False),
    )
    progress.start()
    for step in case["steps"]:
        op = step[0]
        if op == "time":
            now[0] = float(step[1])
        elif op == "add":
            progress.add_task(step[1], total=step[2], completed=step[3])
        elif op == "advance":
            progress.advance(step[1], step[2])
        elif op == "update":
            progress.update(step[1], **step[2])
        elif op == "refresh":
            progress.refresh()
        else:
            raise SystemExit(f"unknown live progress step {op!r}")
    progress.stop()
    return buffer.getvalue()


LOG_RENDER_HEADER = """\
# Golden parity fixtures for rich._log_render.LogRender — captured from real Python
# `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<case JSON>\t<escaped output of every record, printed in order
#   through ONE LogRender (so repeated times are blanked)>
# Records: [time or null, level name or "", message markup, path or null, line or null]
"""

LOG_RENDER_CASES: list[tuple[str, dict]] = [
    ("defaults_repeated_time", {"width": 60, "options": {}, "records": [
        ["[09/23/26 09:00:00]", "", "server started", "app.py", 42],
        ["[09/23/26 09:00:00]", "", "same second, so the time is blanked", "app.py", 43],
        ["[09/23/26 09:00:01]", "", "next second", None, None],
    ]}),
    ("levels_and_wrapping", {"width": 50, "options": {"show_level": True}, "records": [
        ["[12:00:00]", "INFO", "listening on 0.0.0.0:8080", "server.rs", 12],
        ["[12:00:00]", "WARNING", "a long message that has to wrap inside the message column", "server.rs", 88],
        ["[12:00:05]", "ERROR", "[bold]connection[/] reset", "net.rs", 7],
        ["[12:00:05]", "DEBUG", "cache warm", None, None],
        ["[12:00:06]", "CRITICAL", "out of memory", "alloc.rs", 1],
    ]}),
    ("no_time_no_path_fit_level", {"width": 40, "options": {"show_time": False, "show_path": False, "show_level": True, "level_width": None}, "records": [
        [None, "INFO", "hello", "ignored.rs", 1],
        [None, "WARNING", "careful", None, None],
    ]}),
    ("keep_repeated_times", {"width": 40, "options": {"omit_repeated_times": False}, "records": [
        ["[t]", "", "first", "a.py", None],
        ["[t]", "", "second", "a.py", 0],
    ]}),
]


def run_log_render_case(case) -> str:
    from rich._log_render import LogRender

    console = Console(
        force_terminal=True, color_system="truecolor", width=case["width"],
        highlight=False, no_color=False,
    )
    render = LogRender(**case["options"])
    out = []
    for time, level, message, path, line in case["records"]:
        level_text = Text.styled(level.ljust(8), f"logging.level.{level.lower()}") if level else ""
        table = render(
            console,
            [Text.from_markup(message)],
            time_format=(lambda _, t=time: Text(t)) if time is not None else None,
            level=level_text,
            path=path,
            line_no=line,
        )
        with console.capture() as capture:
            console.print(table)
        out.append(capture.get())
    return "".join(out)


#: Keep the Rust side data-driven: `markdown_strike_parity` reads the source from
#: the fixture, so cases are added here only.
MARKDOWN_STRIKE_CASES: list[tuple[str, str]] = [
    ("double", "a ~~x~~ b"),
    ("single_is_literal", "a ~x~ b ~~y~~"),
    ("triple", "a ~~~x~~~ b"),
    ("quadruple", "a ~~~~x~~~~ b"),
    ("quintuple", "a ~~~~~x~~~~~ b"),
    ("two_then_three", "a ~~x~~~ b"),
    ("three_then_two", "a ~~~x~~ b"),
    ("one_then_two", "a ~x~~ b"),
    ("spaced_delimiters_do_not_flank", "a ~~ x ~~ b"),
    ("intraword", "x~~y~~z"),
    ("adjacent_spans", "~~a~~~~b~~ c"),
    ("chained", "~~a~~b~~c~~"),
    ("around_emphasis", "~~a *b* c~~"),
    ("inside_emphasis", "*a ~~b~~ c*"),
    ("crossing_emphasis", "*a ~~b* c~~"),
    ("code_is_opaque", "~~a `c~~` d~~"),
    ("escaped_tilde", "a \\~~~x~~ b"),
    ("soft_break", "a ~~b\nc~~ d"),
    ("unclosed", "a ~~~x b"),
    ("heading", "# H ~~~x~~~"),
    ("tight_list", "- a ~~~i~~~\n- ~~j~~"),
    # Table cells are left out: the port renders cell text unstyled (#9), so
    # their pairing is unit-tested on plain text in markdown.rs instead.
    ("link_label_scope", "~~a [b~~](http://x) c~~"),
    ("inside_link", "[~~~l~~~](http://x)"),
    ("punctuation_neighbours", "(~~~x~~~).~~y~~!"),
]


THEME_STACK_HEADER = """\
# Golden parity fixtures for the THEME STACK — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<steps json>\t<escaped output>
# Steps run on one Console(width=40, truecolor, highlight=False):
#   ["push", {name: style}, inherit]  Console.push_theme(Theme(styles, inherit=False), inherit=inherit)
#   ["pop"]                           Console.pop_theme(); a ThemeStackError prints "ERR:ThemeStackError:<msg>"
#   ["use", {name: style}, [steps]]   with Console.use_theme(Theme(styles, inherit=False)): <steps>
#   ["print", markup]                 Console.print(markup)
#   ["config", {name: style}, inherit] print Theme(styles, inherit).config when inherit is False,
#                                      else the number of styles
#   ["from_file", text, inherit]      print sorted "name=str(style)" of Theme.from_file(text), or
#                                      "ERR:<ExceptionType>" when it raises
"""

#: Keep in sync with `theme_stack_parity` in crates/rich/tests/golden.rs.
THEME_STACK_CASES: list[tuple[str, list]] = [
    ("push_inherits", [
        ["print", "[warning]w[/] [repr.number]1[/]"],
        ["push", {"warning": "bold red"}, True],
        ["print", "[warning]w[/] [repr.number]1[/]"],
    ]),
    ("push_without_inherit_drops_defaults", [
        ["push", {"warning": "bold red"}, False],
        ["print", "[warning]w[/] [repr.number]1[/] [bold]b[/]"],
    ]),
    ("nested_push_and_pop_restore", [
        ["push", {"warning": "red"}, True],
        ["push", {"warning": "green"}, True],
        ["print", "[warning]two[/]"],
        ["pop"],
        ["print", "[warning]one[/]"],
        ["pop"],
        ["print", "[warning]base[/]"],
    ]),
    ("pop_base_is_an_error", [
        ["pop"],
        ["push", {"x": "blue"}, True],
        ["pop"],
        ["pop"],
    ]),
    ("use_theme_scopes_and_ignores_inherit", [
        ["use", {"warning": "underline magenta"}, [
            ["print", "[warning]in[/] [repr.number]2[/]"],
        ]],
        ["print", "[warning]out[/]"],
    ]),
    ("theme_names_shadow_style_words", [
        ["push", {"red": "blue"}, True],
        ["print", "[red]r[/]"],
    ]),
    ("config_is_sorted_definitions", [
        ["config", {"b": "bold", "a": "red on blue", "c": "not italic link https://e.x", "d": "none"}, False],
        ["config", {"b": "bold"}, True],
    ]),
    ("from_file_parses_like_configparser", [
        ["from_file", "[DEFAULT]\nq = blue\n[styles]\nFoo = bold  red\nbar: green on black\n# c\n; c2\nurl = link https://x.y/%%20\nlong = bold\n  italic\nref = %(q)s\n", False],
    ]),
    ("from_file_errors", [
        ["from_file", "[other]\na = red\n", False],
        ["from_file", "[styles]\na = red\na = blue\n", False],
        ["from_file", "[styles]\nnovalue\n", False],
        ["from_file", "[styles]\nu = x%y\n", False],
        ["from_file", "[styles]\na = notacolor\n", False],
    ]),
]


def run_theme_steps(console, steps) -> None:
    import io

    from rich.theme import Theme, ThemeStackError

    for step in steps:
        op = step[0]
        if op == "push":
            console.push_theme(Theme(step[1], inherit=False), inherit=step[2])
        elif op == "pop":
            try:
                console.pop_theme()
            except ThemeStackError as error:
                console.print(f"ERR:ThemeStackError:{error}", markup=False)
        elif op == "use":
            with console.use_theme(Theme(step[1], inherit=False)):
                run_theme_steps(console, step[2])
        elif op == "print":
            console.print(step[1])
        elif op == "config":
            theme = Theme(step[1], inherit=step[2])
            if step[2]:
                console.print(str(len(theme.styles)), markup=False)
            else:
                console.print(theme.config, markup=False)
        elif op == "from_file":
            try:
                theme = Theme.from_file(io.StringIO(step[1]), inherit=step[2])
            except Exception as error:  # noqa: BLE001 - the type is the fixture
                console.print(f"ERR:{type(error).__name__}", markup=False)
            else:
                lines = sorted(f"{k}={v}" for k, v in theme.styles.items())
                console.print("\n".join(lines), markup=False)
        else:
            raise SystemExit(f"unknown theme step {op!r}")


def escape(text: str) -> str:
    """Render ESC and newline as the literal markers the Rust test unescapes."""
    return (
        text.replace("\x1b", "\\x1b").replace("\n", "\\n").replace("\x1f", "\\x1f")
    )


#: Worker run in a fresh interpreter, one per colour system. Reads
#: `[[name, markup], ...]` as JSON on stdin, writes `[[name, markup, out], ...]`.
_COLOR_WORKER = r"""
import json, sys
from rich.console import Console

system = sys.argv[1]
cases = json.load(sys.stdin)
out = []
for name, markup in cases:
    console = Console(force_terminal=True, color_system=system, width=20,
                      highlight=False, no_color=False)
    with console.capture() as capture:
        console.print(markup, end="")
    out.append([name, markup, capture.get()])
json.dump(out, sys.stdout)
"""


def _capture_colors_isolated(system: str) -> list[tuple[str, str, str]]:
    """Capture every colour case for `system` in a dedicated interpreter.

    See the call site: rich memoises rendered SGR codes on `Style`, so mixing
    colour systems in one process produces wrong fixtures.
    """
    proc = subprocess.run(
        [sys.executable, "-c", _COLOR_WORKER, system],
        input=json.dumps([[n, m] for n, m in COLOR_CASES]),
        capture_output=True,
        text=True,
        encoding="utf-8",
        env={**os.environ, "PYTHONUTF8": "1"},
    )
    if proc.returncode != 0:
        raise SystemExit(
            f"colour capture for {system!r} failed:\n{proc.stderr.strip()}"
        )
    return [(n, m, o) for n, m, o in json.loads(proc.stdout)]


def golden_dir() -> pathlib.Path:
    return (
        pathlib.Path(__file__).resolve().parent.parent
        / "crates"
        / "rich"
        / "tests"
        / "golden"
    )


def verify_upstream_version() -> str:
    """Refuse to capture fixtures from a Python rich version other than the pin."""
    upstream_path = pathlib.Path(__file__).resolve().parent.parent / "UPSTREAM.toml"
    with upstream_path.open("rb") as stream:
        expected = tomllib.load(stream)["rich"]["version"]
    try:
        installed = importlib.metadata.version("rich")
    except importlib.metadata.PackageNotFoundError as exc:
        raise SystemExit(
            "Python package 'rich' is not installed; install the pinned version "
            f"with: python -m pip install rich=={expected} -c scripts/upstream-oracle-constraints.txt"
        ) from exc
    if installed != expected:
        raise SystemExit(
            "wrong Python rich version for golden capture: "
            f"installed {installed}, expected {expected} from UPSTREAM.toml; "
            "do not capture fixtures until the environment is corrected"
        )
    return expected


NO_COLOR_HEADER = """\
# Golden parity fixtures for no-colour mode — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py  (see AGENTS.md → Parity)
#
# Format: <name>\t<case JSON>\t<outputs JSON>
# case: {"markup": str} or {"renderable": <renderables.tsv case name>}, plus
#   "width" and "system" (the colour system).
# outputs: {"color_system", "terminal", "text", "html"[, "svg"]}.
#
# Console(force_terminal=True, color_system=system, no_color=True, record=True,
# highlight=False). `terminal` is what print wrote: `_render_buffer` removes the
# colours but keeps bold/italic/underline/… (`Segment.remove_color`), and
# `color_system` still reports the system. The exports read the record buffer,
# which is kept BEFORE colour removal, so HTML/SVG keep their colours.
"""

NO_COLOR_MARKUP = (
    "[bold red]Hello[/] [italic green on blue]world[/] [underline #ff8800]u[/] "
    "[dim]d[/] [reverse magenta]r[/] [strike on yellow]s[/] [blink]b[/]"
)

NO_COLOR_CASES = [
    ("markup_truecolor", {"markup": NO_COLOR_MARKUP, "width": 60, "system": "truecolor", "svg": True}),
    ("markup_standard", {"markup": NO_COLOR_MARKUP, "width": 60, "system": "standard"}),
    ("colour_only_markup", {"markup": "[red]r[/][on blue]b[/] plain", "width": 20, "system": "truecolor"}),
    ("panel", {"renderable": "panel_title_markup", "width": 24, "system": "truecolor"}),
    ("table_title_markup", {"renderable": "table_title_markup", "width": 30, "system": "truecolor"}),
    ("table_col_style", {"renderable": "table_col_style", "width": 40, "system": "truecolor"}),
]


def run_no_color_case(case) -> dict:
    renderables = {name: renderable for name, _, renderable in RENDERABLE_CASES}
    file = io.StringIO()
    console = Console(file=file, force_terminal=True, color_system=case["system"], width=case["width"],
                      highlight=False, safe_box=False, legacy_windows=False, record=True, no_color=True)
    if "markup" in case:
        console.print(case["markup"])
    else:
        console.print(renderables[case["renderable"]])
    outputs = {
        "color_system": console.color_system,
        "terminal": file.getvalue(),
        "text": console.export_text(clear=False),
        "html": console.export_html(clear=False, inline_styles=True),
    }
    if case.get("svg"):
        outputs["svg"] = console.export_svg(title="X", unique_id="test", clear=False)
    return outputs


PROMPT_ASK_HEADER = """\
# Golden parity fixtures for the prompt ask loop — captured from real Python `rich`.
# Regenerate with: python scripts/capture_golden.py  (see AGENTS.md → Parity)
#
# Format: <name>\t<case JSON>\t<outputs JSON>
# case: {"kind": "prompt" | "confirm" | "int", "question", "choices"?, "default"?,
#   "answers": [lines typed]}
# outputs: {"terminal", "text", "result"}.
#
# `<Kind>.ask(question, console=..., stream=StringIO(answers))` on a
# Console(file=StringIO(), record=True, force_terminal=True, truecolor, width 80,
# highlight=False). The question reaches the console through `Console.input`
# → `print(prompt, end="")`, so it is in the terminal output and the recording
# alongside any re-ask messages. Answers are never empty: read from a stream
# an empty line is "\\n", not "", so upstream would not take the default.
#
# "password": true asks with `password=True`. Upstream reads that line with
# `getpass.getpass("", stream=stream)`, which reads the terminal, not the
# stream; the capture stands `getpass` in for one that reads the stream, so the
# console's side (the question, no echo, the re-asks) is what is compared.
# "kind": "validate" is upstream's documented way to check an answer: a
# `Prompt` subclass whose `process_response` takes six characters and gives
# them back upper-cased (the Rust test's `Prompt::validate` does the same).
"""

PROMPT_ASK_CASES = [
    ("prompt_answer", {"kind": "prompt", "question": "Enter [bold]name[/]", "answers": ["Ann"]}),
    ("prompt_choices_reask", {"kind": "prompt", "question": "Pick", "choices": ["a", "b"],
                              "default": "a", "answers": ["z", "b"]}),
    ("confirm_reask", {"kind": "confirm", "question": "Sure", "answers": ["maybe", "y"]}),
    ("int_reask", {"kind": "int", "question": "Age", "default": 3, "answers": ["x", "42"]}),
    ("prompt_password", {"kind": "prompt", "question": "Password", "password": True,
                         "answers": ["hunter2"]}),
    ("prompt_password_choices_reask", {"kind": "prompt", "question": "PIN", "password": True,
                                       "choices": ["1234", "0000"], "answers": ["9", "0000"]}),
    ("validate_reask", {"kind": "validate", "question": "Code", "answers": ["abc", "abc123"]}),
]


class _SixCharacters(RichPrompt):
    """Upstream's pattern for checking an answer: override `process_response`."""

    def process_response(self, value: str) -> str:
        value = super().process_response(value)
        if len(value) != 6:
            raise InvalidResponse("[prompt.invalid]Six characters, please")
        return value.upper()


def run_prompt_ask_case(case) -> dict:
    file = io.StringIO()
    console = Console(file=file, force_terminal=True, color_system="truecolor", width=80,
                      highlight=False, legacy_windows=False, record=True, no_color=False)
    prompt_type = {"prompt": RichPrompt, "confirm": RichConfirm, "int": RichIntPrompt,
                   "validate": _SixCharacters}[case["kind"]]
    stream = io.StringIO("".join(f"{answer}\n" for answer in case["answers"]))
    kwargs = {"console": console, "stream": stream}
    if "choices" in case:
        kwargs["choices"] = case["choices"]
    if "default" in case:
        kwargs["default"] = case["default"]
    if case.get("password"):
        kwargs["password"] = True
    real_getpass = getpass.getpass
    getpass.getpass = lambda prompt="", stream=None: stream.readline().rstrip("\n")
    try:
        result = prompt_type.ask(case["question"], **kwargs)
    finally:
        getpass.getpass = real_getpass
    return {"terminal": file.getvalue(), "text": console.export_text(clear=False), "result": result}


MEASURE_HEADER = """\
# Measurement.get of Syntax / JSON (#149), captured from Python rich.
# Columns: name<TAB>max_width<TAB>input (JSON: kind, source, padding)<TAB>minimum<TAB>maximum
"""

# Syntax measures its raw source (a tab counts zero cells) plus horizontal
# padding; JSON measures as its formatted Text (min = widest word).
MEASURE_CASES = [
    ("syntax_simple", 80, "syntax", "def f():\n    return 1\n", 0),
    ("syntax_padding", 80, "syntax", "x = 1\nlonger_line = 2", 2),
    ("syntax_tabs", 80, "syntax", "a\tb\n\tindented", 0),
    ("syntax_wide", 80, "syntax", "print('日本語テキスト')", 1),
    ("syntax_emoji_zwj", 80, "syntax", "👨\u200d👩\u200d👧 = 1", 0),
    ("syntax_empty", 80, "syntax", "", 0),
    ("syntax_blank_lines", 80, "syntax", "\n\n", 3),
    ("syntax_cr_lines", 80, "syntax", "ab\rabcdef\r\nabc", 0),
    ("syntax_clamped", 10, "syntax", "a_very_long_identifier = 1", 1),
    ("syntax_zero_width", 0, "syntax", "abc", 0),
    ("json_object", 80, "json", '{"name": "value text", "items": [1, 2, 3]}', 0),
    ("json_long_word", 80, "json", '{"k": "supercalifragilistic"}', 0),
    ("json_wide", 80, "json", '{"名前": "日本語 テキスト"}', 0),
    ("json_scalar", 80, "json", "42", 0),
    ("json_clamped", 12, "json", '{"alpha": "beta gamma delta"}', 0),
]


def _measure_input(kind: str, source: str, padding: int):
    if kind == "syntax":
        return Syntax(source, "python", padding=padding)
    return JSON(source)


PRINT_JUSTIFY_HEADER = """\
# Golden parity fixtures for print-level justify of a printed Text — captured
# from real Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<width>\t<justify>\t<expected output as JSON>
# Captured via `Console.print(text, justify=...)`. `Console.print` passes the
# text through `Text("").join([text])`, which turns the text's base style into
# a leading span: the justify padding is therefore left unstyled.
# Console: force_terminal=True, color_system="truecolor", highlight=False.
# The Rust test builds the text matching each <name>; keep them in sync.
"""


def _print_justify_spans() -> Text:
    text = Text("ab cd", style="bold")
    text.stylize("red", 0, 2)
    return text


PRINT_JUSTIFY_CASES = [
    ("base_style_center", 10, lambda: Text("hi", style="on red"), "center"),
    ("base_style_right", 10, lambda: Text("hi", style="on red"), "right"),
    ("base_style_left", 10, lambda: Text("hi", style="on red"), "left"),
    ("base_style_default", 10, lambda: Text("hi", style="on red"), "default"),
    ("base_style_and_spans_center", 11, _print_justify_spans, "center"),
    ("base_style_wrapped_center", 8, lambda: Text("hello world", style="on blue"), "center"),
    ("base_style_full", 8, lambda: Text("aa bb cc dd", style="on blue"), "full"),
    ("base_style_multiline_right", 6, lambda: Text("a\nbcd", style="on green"), "right"),
    ("markup_span_center", 10, lambda: Text.from_markup("[on red]hi[/]"), "center"),
]


MARKDOWN_LINKS_HEADER = """\
# Golden parity fixtures for MARKDOWN LINK DESTINATIONS — captured from real
# Python `rich`. Regenerate with: python scripts/capture_golden.py
#
# markdown-it runs every link, image and autolink destination through
# `normalizeLink` (percent-encoding + punycode host) and an autolink's text
# through `normalizeLinkText` before rich sees them.
# Format: <name>\t<markdown source as JSON>\t<hyperlinks: true|false>\t<output as JSON>
# Console: force_terminal=True, color_system="truecolor", width=60,
#          highlight=False. OSC 8 `id=<n>` parameters (random upstream, absent
#          in the port) are stripped from the captured output.
"""

MARKDOWN_LINKS_CASES = [
    ("osc_in_destination", "[x](<http://a\x1b]0;PWN\x07>) end"),
    ("idn_host_and_path", "[y](http://\u00e9.com/\u00fc)"),
    ("space_in_angle_destination", "[z](<http://a b>)"),
    ("existing_escapes_kept", "[p](http://a/%41%zz%2F)"),
    ("uppercase_scheme_not_punycoded", "[u](HTTP://\u00e9.com)"),
    ("mailto_link", "[m](mailto:\u00fc@\u00e9.de)"),
    ("reference_link", "[r][1]\n\n[1]: http://\u00e9.com/\u00fc"),
    ("autolink_decodes_text", "<http://xn--9ca.com/%C3%BC%2F%25>"),
    ("email_autolink", "<a+b@x.de>"),
    ("image_destination", "![alt](<http://\u00e9.com/a b.png>)"),
    ("image_without_alt", "![](<http://\u00e9.com/\u00fc.png>)"),
    ("linked_image", "[![a](http://x/\u00fc.png)](http://\u00e9.com)"),
    # `validateLink` refuses these, so the link/image/autolink rule fails and
    # the source prints as text (the label's own markup still parses).
    ("refused_javascript_link", "[j](javascript:alert(1)) t"),
    ("refused_link_keeps_label_markup", "[*j*](vbscript:x)"),
    ("refused_uppercase_file_link", "[f](FILE:///etc/passwd)"),
    ("refused_autolink", "<javascript:alert(1)>"),
    ("refused_data_image", "![i](data:text/html,x)"),
    ("allowed_data_image_link", "[ok](data:image/png;base64,xx)"),
    # An autolink is consumed whole: its tildes are not strikethrough.
    ("autolink_tildes_literal", "<http://a~~b~~c>"),
]


PYFORMAT_HEADER = """\
# Parity fixtures for Python's format() mini-language, as `TextColumn`
# templates reach it (`rich::pyformat::format_value`). Captured from the
# CPython running this script (3.11+, for the `z` flag; 3.11-3.13 agree).
# Regenerate with: python scripts/capture_golden.py
#
# Format: <value as JSON>\t<spec as JSON>\t<format(value, spec) as JSON, or null
#   where Python raises>
# Values: {"float": repr}, {"int": n}, {"str": s}, {"bool": b}, {"none": null}.
"""


def _pyformat_cases() -> list:
    """A deterministic sweep of values x specs (several thousand cases)."""
    floats = [
        0.0, -0.0, 0.5, 1.0, 1.5, 2.5, 12.5, 9.99, 99.95, 0.125, 100.0, 123.456,
        -123.456, 0.1, 0.0001, 1e-05, -0.0001, 1.23e-10, 1234567.891, 123456789.0,
        1e15, 1e16, 1.5e16, 1e100, float("inf"), float("-inf"), float("nan"),
    ]
    ints = [0, 7, -42, 255, -1, 1234567, 10**15, 65]
    strs = ["ab", "h\u00e9llo", "", "\u754cx"]
    flag_sets = ["", "#", "0", "z", "+", " ", ",", "_", "-", "z#", "+,", "#0", " _", "z0"]
    aligns = ["", "<", ">", "^", "=", "*^", "0>", "x="]
    widths = ["", "1", "8", "12"]
    precisions = ["", ".0", ".1", ".2", ".3", ".6", ".10"]
    float_types = ["", "e", "E", "f", "F", "g", "G", "%", "n"]
    int_types = ["", "d", "n", "x", "X", "o", "b", "c", "e", "f", "g", "%"]
    str_types = ["", "s"]

    cases = []
    counter = 0

    def pick(options):
        nonlocal counter
        counter += 1
        return options[(counter * 7 + counter // len(options)) % len(options)]

    def spec_for(kind, precision):
        return pick(aligns) + pick(flag_sets) + pick(widths) + precision + kind

    for value in floats:
        for kind in float_types:
            for precision in precisions:
                cases.append(({"float": repr(value)}, spec_for(kind, precision)))
                cases.append(({"float": repr(value)}, pick(flag_sets) + precision + kind))
    for value in ints:
        for kind in int_types:
            for _ in range(4):
                precision = pick(precisions) if kind in ("e", "f", "g", "%") else ""
                cases.append(({"int": value}, spec_for(kind, precision)))
    for value in strs:
        for kind in str_types:
            for precision in ["", ".0", ".2", ".4"]:
                for _ in range(3):
                    cases.append(({"str": value}, spec_for(kind, precision)))
    for flag in [True, False]:
        for spec in ["", "d", "5", ">5", "05", "x", ".1f", "s", ","]:
            cases.append(({"bool": flag}, spec))
    for spec in ["", "s", "5", ">5", "d"]:
        cases.append(({"none": None}, spec))
    # Named regressions from the audit.
    named = [
        (12.5, ".2"), (2.5, ".0"), (1e16, ","), (1e16, "_"), (float("inf"), "%"),
        (float("nan"), ".1%"), (123.0, "#g"), (123.0, "#.3g"), (-0.0001, "z.2f"),
        (-0.0, "z"), (1234.5, "n"), (1234.5, ".3n"), (0.0, ".2"), (-0.0, ".2"),
        (1e-05, ","), (1234567.891, ",.2e"), (1e100, ",.2f"),
    ]
    for value, spec in named:
        cases.append(({"float": repr(value)}, spec))
    cases.append(({"str": "h\u00e9llo"}, "08"))
    cases.append(({"str": "ab"}, "=5"))
    cases.append(({"str": "ab"}, "05s"))
    cases.append(({"int": 1234}, ",n"))
    cases.append(({"int": 1234}, "n"))

    seen = set()
    unique = []
    for value, spec in cases:
        key = (json.dumps(value), spec)
        if key not in seen:
            seen.add(key)
            unique.append((value, spec))
    return unique


def _pyformat_value(value: dict):
    (kind, raw), = value.items()
    if kind == "float":
        return float(raw)
    if kind == "none":
        return None
    return raw


def main() -> None:
    version = verify_upstream_version()
    print(f"verified Python rich {version} against UPSTREAM.toml")

    measure_path = golden_dir() / "measure.tsv"
    mlines = [MEASURE_HEADER.rstrip("\n")]
    for name, width, kind, source, padding in MEASURE_CASES:
        mconsole = Console(width=max(width, 1), highlight=False, no_color=False)
        options = mconsole.options.update_width(width)
        m = Measurement.get(mconsole, options, _measure_input(kind, source, padding))
        spec = json.dumps({"kind": kind, "source": source, "padding": padding}, ensure_ascii=False)
        mlines.append(f"{name}\t{width}\t{spec}\t{m.minimum}\t{m.maximum}")
    measure_path.write_text("\n".join(mlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(MEASURE_CASES)} measure cases to {measure_path}")
    # highlight=False so no ReprHighlighter styling leaks in — the Rust core
    # ships no default highlighter.
    console = Console(
        force_terminal=True,
        color_system="truecolor",
        width=80,
        highlight=False,
        no_color=False,
    )
    markup_path = golden_dir() / "truecolor.tsv"
    lines = [HEADER.rstrip("\n")]
    for name, markup in CASES:
        with console.capture() as capture:
            console.print(markup, end="")
        lines.append(f"{name}\t{markup}\t{escape(capture.get())}")
    markup_path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(CASES)} markup cases to {markup_path}")

    renderable_path = golden_dir() / "renderables.tsv"
    rlines = [RENDERABLE_HEADER.rstrip("\n")]
    for name, width, renderable in RENDERABLE_CASES:
        rconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=width,
            highlight=False,
            safe_box=False,
            legacy_windows=False,
            no_color=False,
        )
        with rconsole.capture() as capture:
            rconsole.print(renderable)
        output = capture.get()
        if name.startswith("json_escapes_"):
            # The fixture format reserves literal `\\n` for a physical newline.
            # Protect JSON backslashes before applying that transport encoding.
            output = output.replace("\\", "\\x5c")
        # Guard: if the capture console's encoding isn't UTF-8, rich substitutes
        # box-drawing glyphs with ASCII, producing non-deterministic fixtures.
        # Fail loudly instead of writing a bad fixture.
        if name == "rule_plain" and "─" not in output:
            raise SystemExit(
                "box glyphs were ASCII-substituted — run with UTF-8 mode:\n"
                "    PYTHONUTF8=1 python scripts/capture_golden.py"
            )
        rlines.append(f"{name}\t{width}\t{escape(output)}")
    renderable_path.write_text("\n".join(rlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(RENDERABLE_CASES)} renderable cases to {renderable_path}")

    hr_path = golden_dir() / "highlight_renderables.tsv"
    hrlines = [HIGHLIGHT_RENDERABLE_HEADER.rstrip("\n")]
    for name, width, renderable in HIGHLIGHT_RENDERABLE_CASES:
        hrconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=width,
            highlight=True,
            safe_box=False,
            legacy_windows=False,
            no_color=False,
        )
        with hrconsole.capture() as capture:
            hrconsole.print(renderable)
        hrlines.append(f"{name}\t{width}\t{escape(capture.get())}")
    hr_path.write_text("\n".join(hrlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(HIGHLIGHT_RENDERABLE_CASES)} highlight renderable cases to {hr_path}")

    mr_path = golden_dir() / "measure_renderables.tsv"
    mrlines = [MEASURE_RENDERABLE_HEADER.rstrip("\n")]
    for name, width, renderable in MEASURE_RENDERABLE_CASES:
        mrconsole = Console(width=width, highlight=False, no_color=False)
        m = Measurement.get(mrconsole, mrconsole.options.update_width(width), renderable)
        mrlines.append(f"{name}\t{width}\t{m.minimum}\t{m.maximum}")
    mr_path.write_text("\n".join(mrlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(MEASURE_RENDERABLE_CASES)} container measure cases to {mr_path}")

    highlight_path = golden_dir() / "highlight.tsv"
    hlines = [HIGHLIGHT_HEADER.rstrip("\n")]
    for name, overrides, source in HIGHLIGHT_CASES:
        hconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=80,
            highlight=True,
            safe_box=False,
            legacy_windows=False,
            no_color=False,
            theme=RichTheme(overrides) if overrides else None,
        )
        with hconsole.capture() as capture:
            hconsole.print(source, end="")
        hlines.append(
            f"{name}\t{json.dumps(overrides, sort_keys=True)}\t{source}\t{escape(capture.get())}"
        )
    highlight_path.write_text("\n".join(hlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(HIGHLIGHT_CASES)} highlight cases to {highlight_path}")

    edge_path = golden_dir() / "markup_edge.tsv"
    elines = [MARKUP_EDGE_HEADER.rstrip("\n")]
    for name, markup in MARKUP_EDGE_CASES:
        econsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=80,
            highlight=False,
            safe_box=False,
            legacy_windows=False,
            no_color=False,
        )
        try:
            with econsole.capture() as capture:
                econsole.print(markup, end="")
            expected = escape(capture.get())
        except MarkupError:
            expected = "<ERROR>"
        elines.append(f"{name}\t{escape(markup)}\t{expected}")
    edge_path.write_text("\n".join(elines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(MARKUP_EDGE_CASES)} markup edge cases to {edge_path}")

    prompt_path = golden_dir() / "prompts.tsv"
    plines = [PROMPT_HEADER.rstrip("\n")]
    for name, builder, default in PROMPT_CASES:
        pconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=80,
            highlight=False,
            safe_box=False,
            legacy_windows=False,
            no_color=False,
        )
        rendered = builder(pconsole).make_prompt(default)
        with pconsole.capture() as capture:
            pconsole.print(rendered, end="")
        plines.append(f"{name}\t{escape(capture.get())}")
    prompt_path.write_text("\n".join(plines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(PROMPT_CASES)} prompt cases to {prompt_path}")

    ops_path = golden_dir() / "text_ops.tsv"
    oplines = [TEXT_OPS_HEADER.rstrip("\n")]
    for name, factory in TEXT_OPS_CASES:
        pieces = []
        for piece in factory():
            opconsole = Console(
                force_terminal=True,
                color_system="truecolor",
                width=80,
                highlight=False,
                safe_box=False,
                legacy_windows=False,
                no_color=False,
            )
            with opconsole.capture() as capture:
                opconsole.print(piece, end="")
            pieces.append(capture.get())
        oplines.append(f"{name}\t{escape(chr(31).join(pieces))}")
    ops_path.write_text("\n".join(oplines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(TEXT_OPS_CASES)} text-op cases to {ops_path}")

    overflow_path = golden_dir() / "overflow.tsv"
    olines = [OVERFLOW_HEADER.rstrip("\n")]
    for name, width, text, overflow, no_wrap in OVERFLOW_CASES:
        oconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=width,
            highlight=False,
            safe_box=False,
            legacy_windows=False,
            no_color=False,
        )
        with oconsole.capture() as capture:
            oconsole.print(text, overflow=overflow, no_wrap=no_wrap)
        olines.append(
            f"{name}\t{width}\t{overflow}\t{str(no_wrap).lower()}\t{escape(capture.get())}"
        )
    overflow_path.write_text("\n".join(olines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(OVERFLOW_CASES)} overflow cases to {overflow_path}")

    layout_path = golden_dir() / "layout.tsv"
    llines = [LAYOUT_HEADER.rstrip("\n")]
    for name, width, height, layout in LAYOUT_CASES:
        lconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=width,
            height=height,
            highlight=False,
            safe_box=False,
            legacy_windows=False,
            no_color=False,
        )
        with lconsole.capture() as capture:
            lconsole.print(layout)
        llines.append(f"{name}\t{width}\t{height}\t{escape(capture.get())}")
    layout_path.write_text("\n".join(llines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(LAYOUT_CASES)} layout cases to {layout_path}")

    # --- colour systems -------------------------------------------------
    # The same markup through each system, so `Color::downgrade` is pinned to
    # upstream's exact fall-back rather than just to our own unit tests.
    colors_path = golden_dir() / "colors.tsv"
    clines = [COLORS_HEADER.rstrip("\n")]
    for system in COLOR_SYSTEMS:
        # Each system MUST be captured in a fresh interpreter. `Style.parse` is
        # lru_cached and `Style._ansi` memoises the rendered SGR codes on the
        # (shared) Style object, so whichever colour system renders a given
        # style first wins for the rest of the process — capturing all three
        # in-process silently yields three copies of the first system's output.
        for name, markup, output in _capture_colors_isolated(system):
            clines.append(f"{name}\t{system}\t{markup}\t{escape(output)}")
    colors_path.write_text("\n".join(clines) + "\n", encoding="utf-8", newline="\n")
    print(
        f"wrote {len(COLOR_CASES) * len(COLOR_SYSTEMS)} colour cases "
        f"({len(COLOR_SYSTEMS)} systems) to {colors_path}"
    )

    # --- pure functions -------------------------------------------------
    from dataclasses import dataclass

    from rich._ratio import ratio_resolve
    from rich.text import Span
    from rich.cells import cell_len, chop_cells, set_cell_size

    @dataclass
    class _Edge:
        """Matches `rich._ratio`'s Edge protocol (size / ratio / minimum_size)."""

        size: "int | None"
        ratio: int
        minimum_size: int

    def call(fn: str, args: list):
        if fn == "cell_len":
            return cell_len(*args)
        if fn == "set_cell_size":
            return set_cell_size(*args)
        if fn == "chop_cells":
            return list(chop_cells(*args))
        if fn == "ratio_resolve":
            total, raw_edges = args
            return ratio_resolve(total, [_Edge(*edge) for edge in raw_edges])
        if fn == "text_markup":
            plain, style, spans = args
            text = Text(plain, style=style, spans=[Span(*span) for span in spans])
            return text.markup
        if fn == "text_markup_from_markup":
            return Text.from_markup(args[0]).markup
        raise SystemExit(f"no capture wired for function {fn!r}")

    functions_path = golden_dir() / "functions.tsv"
    flines = [FUNCTIONS_HEADER.rstrip("\n")]
    for fn, args in FUNCTION_CASES:
        result = call(fn, args)
        flines.append(
            f"{fn}\t{json.dumps(args, ensure_ascii=False)}"
            f"\t{json.dumps(result, ensure_ascii=False)}"
        )
    functions_path.write_text("\n".join(flines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(FUNCTION_CASES)} function cases to {functions_path}")

    # --- progress time columns -------------------------------------------
    ptime_path = golden_dir() / "progress_time.tsv"
    plines = [PROGRESS_TIME_HEADER.rstrip("\n")]
    for name, case in PROGRESS_TIME_CASES:
        plines.append(f"{name}\t{json.dumps(case)}\t{escape(run_progress_case(case))}")
    ptime_path.write_text("\n".join(plines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(PROGRESS_TIME_CASES)} progress time cases to {ptime_path}")

    # --- spinner / status frames and live render -------------------------
    live_path = golden_dir() / "live_status.tsv"
    llines = [LIVE_STATUS_HEADER.rstrip("\n")]
    for name, case in LIVE_STATUS_CASES:
        outputs = run_live_status_case(case)
        llines.append(f"{name}\t{json.dumps(case, ensure_ascii=False)}\t{json.dumps(outputs, ensure_ascii=False)}")
    live_path.write_text("\n".join(llines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(LIVE_STATUS_CASES)} spinner/status/live cases to {live_path}")

    # --- no-colour mode ---------------------------------------------------
    no_color_path = golden_dir() / "no_color.tsv"
    nlines = [NO_COLOR_HEADER.rstrip("\n")]
    for name, case in NO_COLOR_CASES:
        outputs = run_no_color_case(case)
        nlines.append(f"{name}\t{json.dumps(case, ensure_ascii=False)}\t{json.dumps(outputs, ensure_ascii=False)}")
    no_color_path.write_text("\n".join(nlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(NO_COLOR_CASES)} no-colour cases to {no_color_path}")

    # --- prompt ask loop -------------------------------------------------
    ask_path = golden_dir() / "prompt_ask.tsv"
    alines = [PROMPT_ASK_HEADER.rstrip("\n")]
    for name, case in PROMPT_ASK_CASES:
        outputs = run_prompt_ask_case(case)
        alines.append(f"{name}\t{json.dumps(case, ensure_ascii=False)}\t{json.dumps(outputs, ensure_ascii=False)}")
    ask_path.write_text("\n".join(alines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(PROMPT_ASK_CASES)} prompt ask cases to {ask_path}")

    # --- markdown strikethrough --------------------------------------------
    strike_path = golden_dir() / "markdown_strike.tsv"
    klines = [MARKDOWN_STRIKE_HEADER.rstrip("\n")]
    for name, source in MARKDOWN_STRIKE_CASES:
        kconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=40,
            highlight=False,
            no_color=False,
        )
        with kconsole.capture() as capture:
            kconsole.print(Markdown(source, hyperlinks=False))
        klines.append(f"{name}\t{json.dumps(source)}\t{escape(capture.get())}")
    strike_path.write_text("\n".join(klines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(MARKDOWN_STRIKE_CASES)} markdown strike cases to {strike_path}")

    # --- markdown table cells with inline styles --------------------------
    table_inline_path = golden_dir() / "markdown_table_inline.tsv"
    tlines = [MARKDOWN_TABLE_INLINE_HEADER.rstrip("\n")]
    for name, source in MARKDOWN_TABLE_INLINE_CASES:
        tconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=40,
            highlight=False,
            no_color=False,
        )
        with tconsole.capture() as capture:
            tconsole.print(Markdown(source, hyperlinks=False))
        tlines.append(f"{name}\t{json.dumps(source)}\t{escape(capture.get())}")
    table_inline_path.write_text("\n".join(tlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(MARKDOWN_TABLE_INLINE_CASES)} markdown table inline cases to {table_inline_path}")

    # --- markdown constructor options -------------------------------------
    options_path = golden_dir() / "markdown_options.tsv"
    olines = [MARKDOWN_OPTIONS_HEADER.rstrip("\n")]
    for name, source, md_options in MARKDOWN_OPTIONS_CASES:
        mconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=40,
            highlight=False,
            no_color=False,
        )
        with mconsole.capture() as capture:
            mconsole.print(Markdown(source, hyperlinks=False, **md_options))
        olines.append(
            f"{name}\t{json.dumps(source)}\t{json.dumps(md_options)}\t{escape(capture.get())}"
        )
    options_path.write_text("\n".join(olines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(MARKDOWN_OPTIONS_CASES)} markdown option cases to {options_path}")

    # --- markdown under a console theme ----------------------------------
    import re as _re_theme

    theme_md_path = golden_dir() / "markdown_theme.tsv"
    tmlines = [MARKDOWN_THEME_HEADER.rstrip("\n")]
    for name, source, styles, inherit, hyperlinks in MARKDOWN_THEME_CASES:
        tmconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=50,
            highlight=False,
            no_color=False,
            theme=RichTheme(styles, inherit=inherit),
        )
        with tmconsole.capture() as capture:
            tmconsole.print(Markdown(source, hyperlinks=hyperlinks))
        output = _re_theme.sub(r"\x1b\]8;id=\d+;", "\x1b]8;;", capture.get())
        tmlines.append(
            f"{name}\t{json.dumps(source)}\t{json.dumps(styles)}\t{str(inherit).lower()}"
            f"\t{str(hyperlinks).lower()}\t{json.dumps(output)}"
        )
    theme_md_path.write_text("\n".join(tmlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(MARKDOWN_THEME_CASES)} markdown theme cases to {theme_md_path}")

    # --- progress bar ----------------------------------------------------
    bar_path = golden_dir() / "progress_bar.tsv"
    blines = [PROGRESS_BAR_HEADER.rstrip("\n")]
    for name, case in PROGRESS_BAR_CASES:
        # One interpreter per case: rich memoises a Style's escape codes on the
        # (shared, theme-owned) instance whatever the colour system, so a bar
        # rendered in truecolor first would leak its codes into a later
        # "standard" capture.
        rendered = subprocess.run(
            [sys.executable, "-c", PROGRESS_BAR_WORKER, json.dumps(case)],
            check=True,
            capture_output=True,
            text=True,
            encoding="utf-8",
        ).stdout
        blines.append(f"{name}\t{json.dumps(case)}\t{escape(json.loads(rendered))}")
    bar_path.write_text("\n".join(blines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(PROGRESS_BAR_CASES)} progress bar cases to {bar_path}")

    # --- live progress stream ---------------------------------------------
    live_progress_path = golden_dir() / "progress_live.tsv"
    llines = [PROGRESS_LIVE_HEADER.rstrip("\n")]
    for name, case in PROGRESS_LIVE_CASES:
        llines.append(f"{name}\t{json.dumps(case)}\t{escape(run_progress_live_case(case))}")
    live_progress_path.write_text("\n".join(llines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(PROGRESS_LIVE_CASES)} live progress cases to {live_progress_path}")

    # --- log render ------------------------------------------------------
    log_path = golden_dir() / "log_render.tsv"
    lglines = [LOG_RENDER_HEADER.rstrip("\n")]
    for name, case in LOG_RENDER_CASES:
        lglines.append(f"{name}\t{json.dumps(case)}\t{escape(run_log_render_case(case))}")
    log_path.write_text("\n".join(lglines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(LOG_RENDER_CASES)} log render cases to {log_path}")

    # --- theme stack -----------------------------------------------------
    stack_path = golden_dir() / "theme_stack.tsv"
    slines = [THEME_STACK_HEADER.rstrip("\n")]
    for name, steps in THEME_STACK_CASES:
        sconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=40,
            highlight=False,
            no_color=False,
        )
        with sconsole.capture() as capture:
            run_theme_steps(sconsole, steps)
        slines.append(f"{name}\t{json.dumps(steps)}\t{escape(capture.get())}")
    stack_path.write_text("\n".join(slines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(THEME_STACK_CASES)} theme stack cases to {stack_path}")

    # --- terminal themes -------------------------------------------------
    import rich.terminal_theme as _tt

    themes_path = golden_dir() / "themes.tsv"
    tlines = [THEMES_HEADER.rstrip("\n")]
    for theme_name in [
        "DEFAULT_TERMINAL_THEME",
        "MONOKAI",
        "DIMMED_MONOKAI",
        "NIGHT_OWLISH",
        "SVG_EXPORT_THEME",
    ]:
        theme = getattr(_tt, theme_name)
        payload = {
            "background": list(theme.background_color),
            "foreground": list(theme.foreground_color),
            "ansi": [list(c) for c in theme.ansi_colors._colors],
        }
        tlines.append(f"{theme_name}\t{json.dumps(payload)}")
    themes_path.write_text("\n".join(tlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(tlines) - 1} terminal themes to {themes_path}")

    # --- Python format() mini-language ---------------------------------
    pyformat_path = golden_dir() / "pyformat.tsv"
    pflines = [PYFORMAT_HEADER.rstrip("\n")]
    for value, spec in _pyformat_cases():
        try:
            result = json.dumps(format(_pyformat_value(value), spec), ensure_ascii=False)
        except (ValueError, TypeError, OverflowError):
            result = "null"
        pflines.append(
            f"{json.dumps(value, ensure_ascii=False)}\t{json.dumps(spec)}\t{result}"
        )
    pyformat_path.write_text("\n".join(pflines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(pflines) - 1} format() cases to {pyformat_path}")

    # --- markdown link destinations ------------------------------------
    import re as _re

    links_path = golden_dir() / "markdown_links.tsv"
    mllines = [MARKDOWN_LINKS_HEADER.rstrip("\n")]
    for name, source in MARKDOWN_LINKS_CASES:
        for hyperlinks in (False, True):
            mlconsole = Console(
                force_terminal=True,
                color_system="truecolor",
                width=60,
                highlight=False,
                no_color=False,
            )
            with mlconsole.capture() as capture:
                mlconsole.print(Markdown(source, hyperlinks=hyperlinks))
            output = _re.sub(r"\x1b\]8;id=\d+;", "\x1b]8;;", capture.get())
            mllines.append(
                f"{name}\t{json.dumps(source)}\t{str(hyperlinks).lower()}"
                f"\t{json.dumps(output)}"
            )
    links_path.write_text("\n".join(mllines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(MARKDOWN_LINKS_CASES) * 2} markdown link cases to {links_path}")

    # --- print-level justify of a printed Text -------------------------
    pj_path = golden_dir() / "print_justify.tsv"
    pjlines = [PRINT_JUSTIFY_HEADER.rstrip("\n")]
    for name, width, build, justify in PRINT_JUSTIFY_CASES:
        pjconsole = Console(
            force_terminal=True,
            color_system="truecolor",
            width=width,
            highlight=False,
            no_color=False,
        )
        with pjconsole.capture() as capture:
            pjconsole.print(build(), justify=None if justify == "default" else justify)
        pjlines.append(
            f"{name}\t{width}\t{justify}\t{json.dumps(capture.get(), ensure_ascii=False)}"
        )
    pj_path.write_text("\n".join(pjlines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(PRINT_JUSTIFY_CASES)} print justify cases to {pj_path}")

    # --- exports --------------------------------------------------------
    # These were previously pasted into Rust source as string literals, which
    # put them outside the CI drift check entirely. Capturing them here means
    # `git diff --exit-code` on the golden dir now covers exports too.
    def recording_console(width: int) -> Console:
        return Console(
            force_terminal=True,
            color_system="truecolor",
            width=width,
            highlight=False,
            record=True,
            no_color=False,
        )

    # Inputs below MUST match the corresponding Rust tests exactly, or the
    # fixtures are meaningless — including how many lines each prints, since
    # the two HTML tests deliberately differ.
    # console.rs::export_html_matches_upstream (width 20, TWO printed lines):
    html_inline_console = recording_console(20)
    html_inline_console.print("[bold red]hi[/] there")
    html_inline_console.print("plain line")
    (golden_dir() / "export_html.html").write_text(
        html_inline_console.export_html(clear=False, inline_styles=True),
        encoding="utf-8",
        newline="\n",
    )

    # console.rs::export_html_classes_matches_upstream (width 20, ONE line):
    html_classes_console = recording_console(20)
    html_classes_console.print("[bold red]hi[/] there")
    (golden_dir() / "export_html_classes.html").write_text(
        html_classes_console.export_html(clear=False),
        encoding="utf-8",
        newline="\n",
    )

    # SVG: svg.rs::export_svg_matches_upstream (width 10, one printed line).
    # A FIXED unique_id — upstream's default is adler32 over Python `repr()`
    # output, which Rust cannot reproduce (see docs/DIVERGENCES.md #15).
    svg_console = recording_console(10)
    svg_console.print("[bold red]Hi[/] ok")
    (golden_dir() / "svg_export.svg").write_text(
        svg_console.export_svg(title="X", unique_id="test", clear=False),
        encoding="utf-8",
        newline="\n",
    )
    print("wrote export fixtures (html inline, html classes, svg)")

    capture_core_gaps()
    capture_upstream_features()
    capture_api_gaps()
    capture_audit_edges()
    capture_audit2()
    capture_parity_widgets()
    capture_parity_live()

    from golden_parity_core import capture_parity_core

    capture_parity_core(golden_dir())
    capture_parity_docs()

    from golden_console import capture_console

    capture_console(golden_dir())


# --- core gaps (bindings foundation) ------------------------------------------
# One fixture, `core_gaps.tsv`: `name<TAB>json(output)`. Each case is a function
# returning the exact string upstream produces; `tests/golden_core_gaps.rs` has
# a Rust builder per name. Every console is truecolor, and its colour system is
# the only one used in the process for these cases (see the colour-isolation
# note on `_capture_colors_isolated`).


def _cg_console(width: int = 40, **overrides) -> Console:
    options = dict(
        force_terminal=True,
        color_system="truecolor",
        width=width,
        highlight=False,
        safe_box=False,
        legacy_windows=False,
        no_color=False,
    )
    options.update(overrides)
    return Console(**options)


def _cg_print(console: Console, *objects, **kwargs) -> str:
    with console.capture() as capture:
        console.print(*objects, **kwargs)
    return capture.get()


def _cg_render(console: Console, renderable, width: int) -> str:
    """`Console.render` at an explicit width, as a terminal string."""
    segments = list(console.render(renderable, console.options.update_width(width)))
    return console._render_buffer(segments)


def _cg_render_str(content: str, width: int = 20, console_options=None, **kwargs) -> str:
    console = _cg_console(width, **(console_options or {}))
    try:
        text = console.render_str(content, **kwargs)
    except MarkupError:
        return "<ERROR>"
    return _cg_print(console, Panel(text))


def _cg_json(source: str, width: int = 40, print_options=None, **options) -> str:
    try:
        renderable = JSON(source, **options)
    except ValueError:
        return "<ERROR>"
    return _cg_print(_cg_console(width), renderable, **(print_options or {}))


def _cg_log(width: int, renderables_factory) -> str:
    from rich._log_render import LogRender

    console = _cg_console(width)
    render = LogRender(show_level=True)
    out = []
    for time, renderables in renderables_factory():
        table = render(
            console,
            renderables,
            time_format=lambda _, t=time: Text(t),
            level=Text.styled("INFO".ljust(8), "logging.level.info"),
            path="app.py",
            line_no=7,
        )
        out.append(_cg_print(console, table))
    return "".join(out)


def _cg_log_records():
    table = Table("a", "b")
    table.add_row("1", "2")
    return [
        ("[t1]", [Text("plain message")]),
        ("[t1]", [Text("before the panel"), Panel("boxed", expand=False)]),
        ("[t2]", [table, Text.from_markup("[bold]after[/] the table")]),
    ]


def _cg_record(width: int, markup: str) -> Console:
    console = _cg_console(width, record=True)
    console.print(markup)
    return console


_CG_EXPORT_MARKUP = "[link=https://example.com/a?b=1&c=2]hi[/link] [blink]b[/] [bold red]r[/] <&>"
_CG_SVG_FORMAT = "{unique_id}|{char_width}|{char_height}|{line_height}|{terminal_width}|{terminal_height}|{width}|{height}|{terminal_x}|{terminal_y}|{{lit}}\n{styles}\n{matrix}\n{backgrounds}\n{lines}\n{chrome}"


def _cg_justify_panels() -> str:
    console = _cg_console(16)
    out = []
    for justify in ["left", "center", "right", "full"]:
        out.append(_cg_print(console, Panel(Text("abc", style="red", justify=justify))))
        out.append(_cg_print(console, Panel(Text.from_markup("x[red]abc[/]", style="bold", justify=justify))))
        out.append(_cg_print(console, Panel(Text.from_markup("[red]abc[/] de", justify=justify))))
    table = Table()
    table.add_column("hhhhhhh")
    table.add_row(Text.from_markup("[red]a[/][red]b[/]"))
    table.add_row(Text("c", style="green", justify="center"))
    out.append(_cg_print(console, table))
    return "".join(out)


CORE_GAP_CASES = [
    # 1. Console.render
    ("render_panel_width20", lambda: _cg_render(_cg_console(), Panel(Text("hello"), title="T"), 20)),
    ("render_zero_width", lambda: _cg_render(_cg_console(), Text("hello"), 0)),
    # 2. ConsoleOptions.highlight, set by containers for their children
    ("options_highlight_panel_default", lambda: _cg_print(_cg_console(30, highlight=True), Panel("x 123 True"))),
    ("options_highlight_panel_on", lambda: _cg_print(_cg_console(30), Panel("x 123 True", highlight=True))),
    ("options_highlight_tree_on", lambda: _cg_print(_cg_console(30), Tree("x 123", highlight=True))),
    # 3. Console.render_str keywords
    ("render_str_markup_off", lambda: _cg_render_str("[b]x[/] 1", markup=False)),
    ("render_str_highlight_drops_style", lambda: _cg_render_str("abc 12", style="red", justify="center", highlight=True)),
    ("render_str_style_justify", lambda: _cg_render_str("[b]abc[/]", style="red", justify="right", highlight=False)),
    ("render_str_emoji_off", lambda: _cg_render_str(":rocket: x", emoji=False)),
    ("render_str_console_markup_off", lambda: _cg_render_str("[b]x[/] :rocket:", console_options={"markup": False})),
    ("render_str_bad_markup", lambda: _cg_render_str("x [/b]")),
    # 5. tab_size
    ("tab_console_4", lambda: _cg_print(_cg_console(20, tab_size=4), Text("a\tbc\td"))),
    ("tab_text_2", lambda: _cg_print(_cg_console(20), Text("a\tb", tab_size=2))),
    ("tab_markup_console_3", lambda: _cg_print(_cg_console(20, tab_size=3), "x\ty")),
    ("tab_table_cell_console_4", lambda: _cg_print(_cg_console(20, tab_size=4), _cg_tab_table())),
    # 6. emoji_variant
    ("emoji_variant_text", lambda: _cg_print(_cg_console(20, emoji_variant="text"), ":rocket: hi")),
    ("emoji_variant_markup", lambda: _cg_print(_cg_console(20, emoji_variant="text"), ":rocket: [b]hi[/]")),
    ("emoji_variant_explicit", lambda: _cg_print(_cg_console(20, emoji_variant="emoji"), ":rocket-text: :rocket:")),
    # 7. LogRender over renderables
    ("log_renderables", lambda: _cg_log(50, _cg_log_records)),
    # 8. JSON options
    ("json_indent_4", lambda: _cg_json(JSON_SAMPLE, indent=4)),
    ("json_indent_none", lambda: _cg_json(JSON_SAMPLE, 80, indent=None)),
    ("json_indent_none_wrapped", lambda: _cg_json(JSON_SAMPLE, 30, indent=None)),
    ("json_indent_zero", lambda: _cg_json('{"a": [1, {"b": []}]}', indent=0)),
    ("json_indent_tab", lambda: _cg_json('{"a": [1, 2]}', indent="\t")),
    ("json_sort_keys", lambda: _cg_json('{"b": 1, "a": {"d": 2, "c": 3}, "B": 4}', sort_keys=True)),
    ("json_ensure_ascii", lambda: _cg_json('{"café": "❤ \U0001f600 \u007f"}', ensure_ascii=True)),
    ("json_no_highlight", lambda: _cg_json(JSON_SAMPLE, highlight=False)),
    ("json_trailing_backslash", lambda: _cg_json('{"k": "a\\\\", "b": 1}')),
    ("json_allow_nan_off", lambda: _cg_json("[NaN]", allow_nan=False)),
    ("json_print_no_wrap_ellipsis", lambda: _cg_json(JSON_SAMPLE, 16, print_options={"no_wrap": True, "overflow": "ellipsis"})),
    ("json_print_crop", lambda: _cg_json(JSON_SAMPLE, 16, print_options={"overflow": "crop"})),
    ("json_print_center", lambda: _cg_json('{"a": 1}', 20, print_options={"justify": "center"})),
    ("json_nested_panel", lambda: _cg_print(_cg_console(16), Panel(JSON(JSON_SAMPLE)))),
    # 9. HTML / SVG export options
    ("export_html_inline_links", lambda: _cg_record(40, _CG_EXPORT_MARKUP).export_html(inline_styles=True, clear=False)),
    ("export_html_classes_links", lambda: _cg_record(40, _CG_EXPORT_MARKUP).export_html(clear=False)),
    ("export_html_code_format", lambda: _cg_record(40, _CG_EXPORT_MARKUP).export_html(clear=False, code_format="<{foreground}|{background}>{stylesheet}<pre>{code}</pre>{{x}}")),
    ("export_svg_aspect", lambda: _cg_record(12, "[bold red]Hi[/] ok\n[on blue]x[/]").export_svg(title="T", unique_id="u", clear=False, font_aspect_ratio=0.5)),
    ("export_svg_code_format", lambda: _cg_record(12, "[bold red]Hi[/] ok\n[on blue]x[/]").export_svg(title="T", unique_id="u", clear=False, code_format=_CG_SVG_FORMAT)),
    # 10. Control codes
    ("control_alt_screen", lambda: str(Control.alt_screen(True)) + "|" + str(Control.alt_screen(False))),
    ("control_title", lambda: str(Control.title("my title"))),
    # 11. justify padding joins the text's last run
    ("justify_padding_runs", _cg_justify_panels),
    # 12. Panel title segmentation, visible in SVG export
    ("panel_title_svg", lambda: _cg_svg_of(22, Panel("hi", title="Title", subtitle="[b]S[/]"))),
    ("panel_title_styled_border_svg", lambda: _cg_svg_of(22, Panel("hi", title="Title", border_style="red"))),
    ("rule_title_svg", lambda: _cg_svg_of(22, Rule("Title"))),
    # 16. vertical alignment: Align, VerticalCenter, Table cells
    ("align_vertical", lambda: "".join(
        _cg_print(_cg_console(10), renderable, height=4)
        for renderable in (
            Align("hi", "center", vertical="top", style="on blue"),
            Align("hi", "center", vertical="middle", style="on blue"),
            Align("hi", "right", vertical="bottom"),
            Align("hi", "left", vertical="middle", pad=False),
            Align(Text("a b c d"), "center", width=3, vertical="middle", style="on red"),
        )
    )),
    ("vertical_center", lambda: _cg_print(_cg_console(6), VerticalCenter(Text("x"), style="on red"), height=3)),
    ("table_vertical", lambda: _cg_table_vertical()),
    # 17. a justified empty Text still pads to the width
    ("empty_text_justify", lambda: "".join(
        [_cg_print(_cg_console(10), Panel(Text("", style="on red", justify=justify)))
         for justify in ("left", "center", "right", "full", "default")]
        + [_cg_print(_cg_console(10), Text("", style="on red"), justify="left")]
    )),
    # Padding expand / indent / height, Bar colours
    ("padding_options", lambda: "".join([
        _cg_print(_cg_console(20), Padding("hi", (0, 2), expand=False, style="on blue")),
        _cg_print(_cg_console(20), Padding.indent(Text("x"), 3)),
        _cg_print(_cg_console(20), Padding(Text("a"), (1, 1), style="on blue"), height=5),
    ])),
    ("bar_colours", lambda: _cg_print(_cg_console(20), HBar(10, 2, 6, color="red", bgcolor="blue", width=10))),
    # 15. Panel at (almost) no inner width, with and without a height
    ("panel_narrow_heights", lambda: "".join(
        _cg_print(_cg_console(width), Panel(Text("hi"), padding=padding), height=height)
        for width in (2, 3, 4, 5)
        for padding in ((0, 1), (1, 1))
        for height in (None, 5)
    )),
]


def _cg_table_vertical() -> str:
    table = Table()
    table.add_column("a", vertical="middle")
    table.add_column("b")
    table.add_column("c", vertical="bottom")
    table.add_row("x", "1\n2\n3\n4", "z")
    table.add_row(Align("y", vertical="bottom"), "1\n2\n3", Align("w", vertical="top"))
    return _cg_print(_cg_console(30), table)


def _cg_tab_table() -> Table:
    table = Table()
    table.add_column("h")
    table.add_row(Text("a\tb"))
    return table


def _cg_svg_of(width: int, renderable) -> str:
    console = _cg_console(width, record=True)
    console.print(renderable)
    return console.export_svg(title="S", unique_id="p", clear=False)


def capture_core_gaps() -> None:
    path = golden_dir() / "core_gaps.tsv"
    lines = [
        "# name\tjson(expected output) — see CORE_GAP_CASES in scripts/capture_golden.py"
    ]
    for name, build in CORE_GAP_CASES:
        lines.append(f"{name}\t{json.dumps(build(), ensure_ascii=False)}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(CORE_GAP_CASES)} core gap cases to {path}")



# --- upstream features (bindings parity) --------------------------------------
# One fixture, `upstream_features.tsv`: `name<TAB>json(output)`, built like
# `core_gaps.tsv` (same `_cg_*` consoles). These are upstream options the Python
# bindings needed from core; `tests/golden_upstream_features.rs` has a Rust
# builder per name.


def _uf_render_with(console: Console, renderable, **attributes) -> str:
    """`Console.render` with `ConsoleOptions` attributes overridden."""
    options = console.options.copy()
    for name, value in attributes.items():
        setattr(options, name, value)
    return console._render_buffer(list(console.render(renderable, options)))


def _uf_tree(**root_options) -> Tree:
    tree = Tree("root", **root_options)
    a = tree.add("child [b]A[/]")
    a.add("leaf A1")
    a.add(Text("leaf A2\nsecond line"))
    tree.add("child B").add("leaf B1")
    return tree


def _uf_tree_styles() -> Tree:
    tree = Tree("root", style="on blue", guide_style="red")
    bold = tree.add("bold guides", guide_style="bold green")
    bold.add("x")
    bold.add("y").add("z")
    double = tree.add("double guides", guide_style="underline2", style="italic")
    double.add("p")
    double.add("q")
    return tree


_UF_WORDS = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven"]


def _uf_prints(console: Console, objects) -> str:
    with console.capture() as capture:
        for renderable in objects:
            console.print(renderable)
    return capture.get()


def _uf_layout() -> Layout:
    layout = Layout(name="root")
    layout.split_column(Layout(Text("head", style="on blue"), name="header", size=1), Layout(name="body"))
    layout["body"].split_row(
        Layout(Text("L"), name="left"),
        Layout(name="hidden", visible=False),
        Layout(Panel("side"), ratio=2, minimum_size=3),
    )
    layout["body"].add_split(Layout(name="extra", size=6))
    return layout


def _uf_layout_map() -> str:
    layout = _uf_layout()
    _cg_print(_cg_console(40, height=8), layout)
    return ";".join(
        f"{child.name}|{r.region.x},{r.region.y},{r.region.width},{r.region.height}|{len(r.render)}"
        for child, r in layout.map.items()
    )


def _uf_layout_update() -> str:
    layout = _uf_layout()
    layout["left"].update(Text("updated"))
    out = _cg_print(_cg_console(40, height=6), layout)
    layout["body"].unsplit()
    return out + _cg_print(_cg_console(40, height=6), layout)


_UF_INDENTED = Text.from_markup(
    "def f():\n    [red]if x:[/]\n        return 1\n\n      odd\n    [b]done[/]\n", style="green"
)


def _uf_stylize_before() -> Text:
    text = Text("hello world")
    text.stylize("red", 0, 3)
    text.stylize_before("bold on blue", 1, 7)
    text.stylize_before("italic", 5, 20)
    return text


def _uf_live_render(overflow: str, style: str, content: str = "1\n2\n3\n4\n5\n6") -> str:
    from rich.live_render import LiveRender

    live = LiveRender(Text(content), style=style, vertical_overflow=overflow)
    out = _cg_print(_cg_console(12, height=4), live)
    return out + "|" + str(live.position_cursor()) + "|"


def _uf_progress_custom() -> str:
    from rich.progress import ProgressColumn
    from rich.table import Column

    class Stars(ProgressColumn):
        def render(self, task):
            return Text("*" * int(task.percentage // 20), style="yellow")

    class Counter(ProgressColumn):
        max_refresh = 10.0

        def __init__(self):
            super().__init__(table_column=Column(width=4, justify="right"))
            self.calls = 0

        def render(self, task):
            self.calls += 1
            return Panel.fit(str(self.calls)) if task.description == "p" else Text(str(self.calls))

    now = [100.0]
    progress = Progress(
        Stars(), TextColumn("{task.description}"), Counter(), BarColumn(bar_width=6), get_time=lambda: now[0]
    )
    progress.add_task("a", total=100, completed=40)
    progress.add_task("b", total=100)
    progress.add_task("p", total=100, completed=100)
    console = _cg_console(40)
    out = _cg_print(console, progress.make_tasks_table(progress.tasks))
    now[0] += 1
    out += _cg_print(console, progress.make_tasks_table(progress.tasks))
    now[0] += 20
    return out + _cg_print(console, progress.make_tasks_table(progress.tasks))


_UF_CODE = "def f(x):\n    if x:\n        return 'a very long line of code'\n\n    return x\n"

_UF_SYNTAX_OPTIONS = [
    {},
    {"line_numbers": True},
    {"line_numbers": True, "start_line": 9, "highlight_lines": {10, 12}},
    {"line_numbers": True, "line_range": (2, 3)},
    {"line_range": (4, None)},
    {"line_range": (None, 2), "word_wrap": True},
    {"code_width": 12},
    {"word_wrap": True},
    {"word_wrap": True, "line_numbers": True, "code_width": 14},
    {"indent_guides": True},
    {"indent_guides": True, "line_numbers": True},
    {"padding": (1, 2)},
    {"padding": (0, 1, 2, 3), "line_numbers": True},
    {"background_color": "red"},
    {"background_color": "red", "line_numbers": True, "highlight_lines": {2}},
    {"background_color": "red", "word_wrap": True, "code_width": 20},
    {"tab_size": 2, "indent_guides": True},
]


def _uf_syntax(code: str = _UF_CODE, **options) -> Syntax:
    return Syntax(code, "text", theme="ansi_dark", **options)


def _uf_syntax_ranges() -> Syntax:
    syntax = _uf_syntax(line_numbers=True)
    syntax.stylize_range("reverse", (1, 4), (2, 6))
    syntax.stylize_range("on blue", (3, 0), (3, 99), style_before=True)
    syntax.stylize_range("bold", (4, 0), (9, 0))
    syntax.stylize_range("underline", (5, 2), (5, 5))
    return syntax


def _uf_strip_ansi(text: str) -> str:
    import re

    return re.sub(r"\x1b\[[0-9;]*m", "", text)


def _uf_small_table() -> Table:
    table = Table("a", "bb")
    table.add_row("1", "22")
    return table


def _uf_tree_highlight() -> Tree:
    tree = Tree("x 123", highlight=True, style="bold")
    tree.add("y 45 True")
    tree.add(Text("z 6"))
    return tree


def _uf_tree_collapsed() -> Tree:
    tree = Tree("root")
    closed = tree.add("closed", expanded=False)
    closed.add("hidden")
    tree.add("open").add("shown")
    return tree


UPSTREAM_FEATURE_CASES = [
    # 1. Tree
    ("tree_default", lambda: _cg_print(_cg_console(30), _uf_tree())),
    ("tree_styles", lambda: _cg_print(_cg_console(30), _uf_tree_styles())),
    ("tree_hide_root", lambda: _cg_print(_cg_console(30), _uf_tree(hide_root=True))),
    ("tree_collapsed", lambda: _cg_print(_cg_console(30), _uf_tree_collapsed())),
    ("tree_ascii", lambda: _uf_render_with(_cg_console(30), _uf_tree_styles(), encoding="ascii")),
    ("tree_highlight", lambda: _cg_print(_cg_console(30), _uf_tree_highlight())),
    ("tree_narrow", lambda: _cg_print(_cg_console(9), _uf_tree_styles())),
    ("tree_justify", lambda: _cg_print(_cg_console(20), _uf_tree(), justify="right")),
    ("tree_measure", lambda: _cg_print(_cg_console(40), Panel(_uf_tree_collapsed(), expand=False))),
    # 2. Columns
    ("columns_options", lambda: "".join(
        _cg_print(_cg_console(30), Columns(_UF_WORDS, **options))
        for options in (
            {},
            {"padding": (0, 2)},
            {"padding": (1, 1, 0, 3)},
            {"width": 6},
            {"width": 6, "padding": (0, 1, 0, 0)},
            {"column_first": True},
            {"column_first": True, "equal": True},
            {"right_to_left": True},
            {"right_to_left": True, "column_first": True, "expand": True},
            {"align": "right", "equal": True},
            {"align": "center", "expand": True},
            {"title": "[b]Words[/]"},
            {"title": "T", "expand": True, "align": "left"},
        )
    )),
    ("columns_renderables", lambda: _cg_print(_cg_console(30), Columns(
        [Panel("a"), Text("bb", style="red"), "[i]ccc[/]", Panel.fit("dddd")],
        align="center", equal=True, column_first=True,
    ))),
    # 3. Rule
    ("rule_end", lambda: _uf_prints(_cg_console(12), [
        Rule("t", end="\n\n"), "y", Rule(end="\n\n"), "z", Rule("t", end="\n"), Rule("t", end="!\n"),
    ])),
    ("rule_ascii", lambda: "".join(
        _uf_render_with(_cg_console(12), rule, encoding="ascii")
        for rule in (Rule("t"), Rule(), Rule("t", characters="="), Rule("t", align="left"), Rule("t", align="right"))
    )),
    ("rule_style", lambda: "".join([
        _cg_print(_cg_console(12), Rule("t", style="bold red")),
        _cg_print(_cg_console(12), Rule("t", style="rule.text")),
        _cg_print(_cg_console(12, theme=RichTheme({"rule.line": "blue", "rule.text": "italic"})), Rule("t")),
        _cg_print(_cg_console(12, theme=RichTheme({"rule.line": "blue"})), Rule()),
    ])),
    ("rule_text_title", lambda: "".join(
        _cg_print(_cg_console(14), Rule(Text("a\tb\n[c]", style="red"), align=align))
        for align in ("left", "center", "right")
    )),
    # 4. Layout
    ("layout_placeholder", lambda: "".join([
        _cg_print(_cg_console(30, height=7), Layout(name="root", size=3, ratio=2, minimum_size=4)),
        _cg_print(_cg_console(20, height=5), Layout()),
        _cg_print(_cg_console(40, height=4), Layout(name="it's")),
    ])),
    ("layout_split", lambda: _cg_print(_cg_console(40, height=8), _uf_layout())),
    ("layout_tree", lambda: _cg_print(_cg_console(50), _uf_layout().tree)),
    ("layout_map", _uf_layout_map),
    ("layout_update_unsplit", _uf_layout_update),
    # 6. Text
    ("text_indent_guides", lambda: "".join(
        _cg_print(_cg_console(30), text)
        for text in (
            _UF_INDENTED.with_indent_guides(),
            _UF_INDENTED.with_indent_guides(2, character="|", style="red"),
            _UF_INDENTED.with_indent_guides(3),
            Text("a\n\tb\n\n", style="on blue").with_indent_guides(4),
            Text("x\n  ", style="italic").with_indent_guides(),
        )
    ) + "|" + str(_UF_INDENTED.detect_indentation()) + "," + str(Text("a\n   b\n     c").detect_indentation())),
    ("text_from_ansi", lambda: "".join(
        _cg_print(_cg_console(20), text)
        for text in (
            Text.from_ansi("\x1b[1mbold\x1b[0m plain\nnext \x1b[31mred", style="on blue"),
            Text.from_ansi("a\tb", style="italic"),
            Text.from_ansi("x\r\ny\n"),
        )
    )),
    ("text_stylize_before", lambda: _cg_print(_cg_console(20), _uf_stylize_before())),
    # 9. LiveRender vertical_overflow
    ("live_render_vertical_overflow", lambda: "".join(
        _uf_live_render(overflow, style) for overflow in ("crop", "ellipsis", "visible") for style in ("", "on blue")
    ) + _uf_live_render("ellipsis", "", "1\n2\n3\n4")),
    # 10. Progress: a user-defined ProgressColumn
    ("progress_custom_column", _uf_progress_custom),
    # 5. Syntax (DIVERGENCES #18: colours come from syntect, so these use the
    # plain-text lexer with upstream's `ansi_dark` theme, which the port
    # reproduces, or compare the plain text of a background theme)
    ("syntax_ansi_options", lambda: "".join(
        _cg_print(_cg_console(30), _uf_syntax(**options))
        for options in _UF_SYNTAX_OPTIONS
    )),
    ("syntax_ansi_ranges", lambda: _cg_print(_cg_console(30), _uf_syntax_ranges())),
    ("syntax_measure", lambda: "".join(
        _cg_print(_cg_console(40), Panel.fit(_uf_syntax(**options)))
        for options in ({}, {"line_numbers": True}, {"code_width": 8}, {"padding": (0, 2)}, {"line_numbers": True, "code_width": 6, "padding": 1})
    )),
    ("syntax_plain_background_theme", lambda: _uf_strip_ansi("".join(
        _cg_print(_cg_console(30), Syntax(_UF_CODE, "python", theme="monokai", **options))
        for options in _UF_SYNTAX_OPTIONS
    ))),
    # 7. Panel style / height
    ("panel_style", lambda: "".join([
        _cg_print(_cg_console(16), Panel("hi", style="on blue")),
        _cg_print(_cg_console(16), Panel("hi\nthere", style="red on blue", border_style="bold", title="[i]T[/]", subtitle="s")),
        _cg_print(_cg_console(16), Panel(Text("x", style="green"), style="on blue", padding=(1, 2))),
        _cg_print(_cg_console(16), Panel("h", height=5, style="on red")),
        _cg_print(_cg_console(16), Panel("h", height=2)),
        _cg_print(_cg_console(16), Panel("a\nb\nc\nd", height=4)),
        _cg_print(_cg_console(16), Panel("h", style="repr.number")),
        _cg_print(_cg_console(16), Panel.fit("h", style="on blue", border_style="red")),
    ])),
    # 11. print(justify=…) wraps a non-Text renderable in Align
    ("print_justify_renderables", lambda: "".join(
        _cg_print(_cg_console(20), renderable, justify=justify)
        for justify in ("left", "center", "right", "full", "default")
        for renderable in (Panel.fit("hi"), _uf_small_table(), Panel("wide"))
    )),
]


def capture_upstream_features() -> None:
    path = golden_dir() / "upstream_features.tsv"
    lines = [
        "# name\tjson(expected output) — see UPSTREAM_FEATURE_CASES in scripts/capture_golden.py"
    ]
    for name, build in UPSTREAM_FEATURE_CASES:
        lines.append(f"{name}\t{json.dumps(build(), ensure_ascii=False)}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(UPSTREAM_FEATURE_CASES)} upstream feature cases to {path}")



# --- API gaps (the last Rich options core lacked) ------------------------------
# One fixture, `api_gaps.tsv`: `name<TAB>json(output)`, built with the same
# `_cg_*` consoles. Table's width / footers / leading / row styles / sections /
# annotation styles, Panel's Text subtitle and safe_box, Syntax's signed
# `start_line` and `line_range`, and `Layout.refresh_screen`;
# `tests/golden_api_gaps.rs` has a Rust builder per name.


class _AsciiFile(io.StringIO):
    """A file whose encoding is ASCII, so the console is `ascii_only`."""

    @property
    def encoding(self) -> str:  # type: ignore[override]
        return "ascii"


def _ag_table(**options) -> Table:
    table = Table(**options)
    table.add_column("Name", "Total", footer_style="green")
    table.add_column("Qty", "12", justify="right")
    table.add_row("apple", "3")
    table.add_row("banana split", "4")
    table.add_row("cherry", "5")
    return table


def _ag_ratio_table(width: int) -> Table:
    table = Table(width=width)
    table.add_column("fixed")
    table.add_column("one", ratio=1)
    table.add_column("two", ratio=2)
    table.add_row("a", "b", "c")
    return table


def _ag_sections() -> Table:
    table = Table(title="Sections", show_footer=True)
    table.add_column("a", "A")
    table.add_column("b", "B")
    table.add_row("1", "one", end_section=True)
    table.add_row("2", "two", style="on blue")
    table.add_section()
    table.add_row("3", "three", style="bold")
    table.add_row("4", "four")
    return table


def _ag_extra_cells() -> Table:
    table = Table()
    table.add_column("x")
    table.add_row("1")
    table.add_row("2", "extra", "more")
    return table


def _ag_annotations(**options) -> Table:
    table = Table(title="The [b]title[/b]", caption="a caption", **options)
    table.add_column("column one")
    table.add_column("two")
    table.add_row("x", "y")
    return table


def _ag_print_all(console: Console, *renderables) -> str:
    return "".join(_cg_print(console, renderable) for renderable in renderables)


def _ag_syntax(**options) -> Syntax:
    return Syntax(_UF_CODE, "text", theme="ansi_dark", **options)


_AG_SYNTAX_OPTIONS = [
    {"line_numbers": True, "start_line": 0},
    {"line_numbers": True, "start_line": -3, "highlight_lines": {-2, 0}},
    {"line_numbers": True, "start_line": -12},
    {"line_numbers": True, "line_range": (0, 2)},
    {"line_numbers": True, "line_range": (-2, 3)},
    {"line_numbers": True, "line_range": (2, -1)},
    {"line_numbers": True, "line_range": (1, -2)},
    {"line_numbers": True, "line_range": (None, -1)},
    {"line_numbers": True, "line_range": (3, 0)},
    {"line_numbers": True, "line_range": (None, None)},
    {"line_numbers": True, "line_range": (4, 99)},
    {"line_range": (2, -1)},
    {"line_range": (-5, None), "word_wrap": True},
    {"line_numbers": True, "start_line": -1, "line_range": (2, 4), "word_wrap": True},
]


def _ag_stylized() -> Syntax:
    syntax = _ag_syntax(line_numbers=True)
    syntax.stylize_range("bold", (-1, 2), (2, 3))
    syntax.stylize_range("reverse", (2, -4), (3, 2))
    syntax.stylize_range("underline", (0, 1), (1, 3))
    syntax.stylize_range("italic", (-3, 0), (1, 1))
    syntax.stylize_range("on blue", (4, -30), (5, -1), style_before=True)
    return syntax


def _ag_layout() -> Layout:
    layout = Layout(name="root")
    layout.split_row(
        Layout(Panel("left"), name="a"),
        Layout(name="right"),
    )
    layout["right"].split_column(Layout("top", name="b"), Layout("bottom", name="c"))
    return layout


def _ag_refresh_screen() -> str:
    console = _cg_console(20, height=6, file=io.StringIO())
    layout = _ag_layout()
    out = []
    with console.capture() as capture:
        console.print(layout)
        try:
            layout.refresh_screen(console, "b")
        except Exception as error:  # upstream raises NoAltScreen
            out.append(f"<{type(error).__name__}>")
    out.append(capture.get())
    with console.capture() as capture:
        console.set_alt_screen(True)
        console.print(layout)
        layout["b"].update(Text("changed", style="bold"))
        layout.refresh_screen(console, "b")
        layout["a"].update(Panel("new", title="t"))
        layout.refresh_screen(console, "a")
        try:
            layout.refresh_screen(console, "right")
        except KeyError:
            out.append("<KeyError>")
        console.update_screen(Text("region"), region=Region(3, 1, 6, 2))
        console.set_alt_screen(False)
    out.append(capture.get())
    return "".join(out)


API_GAP_CASES = [
    # Table: width and min_width
    ("table_width", lambda: _ag_print_all(
        _cg_console(50),
        _ag_table(width=30),
        _ag_table(width=12),
        _ag_table(width=45, show_edge=False),
        _ag_table(width=10, box=None),
    )),
    ("table_width_ratio", lambda: _ag_print_all(_cg_console(50), _ag_ratio_table(40))),
    ("table_min_width", lambda: _ag_print_all(
        _cg_console(50),
        _ag_table(min_width=40),
        _ag_table(min_width=5),
        _ag_table(min_width=80),
        _ag_table(min_width=30, expand=True),
    )),
    ("table_width_measure", lambda: _ag_print_all(
        _cg_console(50),
        Panel.fit(_ag_table(width=28)),
        Panel.fit(_ag_table(min_width=36)),
        Columns([_ag_table(width=20), _ag_table(min_width=24)]),
    )),
    # Table: footers
    ("table_footer", lambda: _ag_print_all(
        _cg_console(40),
        _ag_table(show_footer=True),
        _ag_table(show_footer=True, show_edge=False),
        _ag_table(show_footer=True, show_lines=True),
        _ag_table(show_footer=True, box=None),
        _ag_table(show_footer=True, show_header=False, box=box.SIMPLE),
        _ag_table(show_footer=True, footer_style="italic red", box=box.DOUBLE_EDGE),
        _ag_table(show_footer=True, footer_style=None, padding=(1, 1)),
        _ag_table(show_footer=True, box=box.MINIMAL_DOUBLE_HEAD, pad_edge=False),
    )),
    # Table: leading and sections
    ("table_leading", lambda: _ag_print_all(
        _cg_console(40),
        _ag_table(leading=1),
        _ag_table(leading=2, width=18),
        _ag_table(leading=1, show_footer=True, show_edge=False),
        _ag_table(leading=1, box=box.SIMPLE),
    )),
    ("table_sections", lambda: _ag_print_all(_cg_console(40), _ag_sections())),
    # Table: row styles
    ("table_row_styles", lambda: _ag_print_all(
        _cg_console(40),
        _ag_table(row_styles=["", "on blue"]),
        _ag_table(row_styles=["red", "green", "italic"], box=box.SIMPLE),
        _ag_table(row_styles=["on red"], box=box.MINIMAL, show_footer=True),
    )),
    ("table_row_style_markup", lambda: _ag_print_all(
        _cg_console(40, theme=RichTheme({"zebra": "on magenta"})),
        _ag_table(row_styles=["zebra", "none"], header_style="zebra"),
    )),
    # Table: header / footer / title / caption styles and justification
    ("table_header_style", lambda: _ag_print_all(
        _cg_console(40),
        _ag_table(header_style="magenta"),
        _ag_table(header_style=None),
        _ag_table(header_style="bold on blue", show_footer=True, footer_style="underline"),
    )),
    ("table_annotation_styles", lambda: _ag_print_all(
        _cg_console(40),
        _ag_annotations(title_style="bold red", caption_style="green"),
        _ag_annotations(title_justify="left", caption_justify="right"),
        _ag_annotations(title_justify="right", caption_justify="left"),
        _ag_annotations(title_justify="full", caption_justify="full", width=16),
        _ag_annotations(title_justify="default"),
    )),
    ("table_text_annotations", lambda: _ag_print_all(
        _cg_console(40),
        Table("a", "b", title=Text("Text title", style="blue"), caption=Text("right", justify="right"), title_style="red"),
        Table("a", title=Text("t", justify="left"), title_justify="right", caption=Text("")),
    )),
    # Table: rows longer than the table add columns
    ("table_extra_cells", lambda: _ag_print_all(_cg_console(40), _ag_extra_cells())),
    # Table / Panel: safe_box on a legacy Windows console
    ("safe_box", lambda: _ag_print_all(
        _cg_console(30, legacy_windows=True, safe_box=True),
        _ag_table(),
        _ag_table(safe_box=False),
        Panel("p"),
        Panel("p", safe_box=False),
    ) + _ag_print_all(
        _cg_console(30, legacy_windows=True, safe_box=False),
        _ag_table(safe_box=True),
        Panel("p", safe_box=True),
        Panel("p", box=box.HEAVY),
    )),
    # Box substitution keeps ASCII boxes on an ASCII-only console
    ("ascii_boxes", lambda: _ag_print_all(
        _cg_console(30, file=_AsciiFile()),
        _ag_table(box=box.ASCII2),
        _ag_table(box=box.ASCII_DOUBLE_HEAD),
        _ag_table(box=box.MARKDOWN),
        _ag_table(box=box.ROUNDED),
        Panel("p", box=box.ASCII2),
    )),
    # Panel: Text subtitles
    ("panel_text_subtitle", lambda: _ag_print_all(
        _cg_console(30),
        Panel("body", subtitle=Text("sub", style="bold red")),
        Panel("body", subtitle=Text.assemble(("a", "green"), " b\nc"), subtitle_align="left", border_style="blue"),
        Panel("body", title=Text("T", style="italic"), subtitle=Text("S"), title_align="right", subtitle_align="right"),
        Panel.fit("body", subtitle=Text("a long subtitle here")),
        Panel("body", subtitle=Text("")),
    )),
    # Syntax: signed start_line and line_range
    ("syntax_signed_lines", lambda: "".join(
        _cg_print(_cg_console(30), _ag_syntax(**options)) for options in _AG_SYNTAX_OPTIONS
    )),
    ("syntax_signed_stylize", lambda: _cg_print(_cg_console(30), _ag_stylized())),
    ("syntax_highlight_range", lambda: "".join(
        _cg_print(_cg_console(40), repr(_ag_syntax().highlight(_UF_CODE, line_range=line_range).plain), markup=False)
        + _cg_print(_cg_console(40), _ag_syntax(background_color="red").highlight(_UF_CODE, line_range=line_range))
        for line_range in [None, (-1, -2), (2, -1), (0, 0), (None, -1), (3, None)]
    )),
    # Layout.refresh_screen and Console.update_screen
    ("layout_refresh_screen", _ag_refresh_screen),
]


def capture_api_gaps() -> None:
    path = golden_dir() / "api_gaps.tsv"
    lines = [
        "# name\tjson(expected output) — see API_GAP_CASES in scripts/capture_golden.py"
    ]
    for name, build in API_GAP_CASES:
        lines.append(f"{name}\t{json.dumps(build(), ensure_ascii=False)}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(API_GAP_CASES)} API gap cases to {path}")


# --- audit edges (second core audit) -------------------------------------------
# One fixture, `audit_edges.tsv`: `name<TAB>json(output)`, built with the same
# `_cg_*` consoles. Edge values upstream defines: Layout `size=0` (flexible),
# Syntax line numbers past 64 bits, LiveRender's ellipsis at height 0, a
# zero-width Panel, lone surrogates in JSON under `ensure_ascii`, and extreme
# SVG `font_aspect_ratio`s. `tests/golden_audit_edges.rs` has a Rust builder
# per name.

_I64_MAX = 2**63 - 1
_I64_MIN = -(2**63)


def _ae_layout(split: str) -> str:
    layout = Layout()
    children = [
        Layout(Text("a"), size=0),
        Layout(Text("b")),
        Layout(Text("c"), size=0),
    ]
    getattr(layout, split)(*children)
    return _cg_print(_cg_console(10, height=4), layout)


def _ae_syntax_extremes() -> str:
    options = [
        {"line_numbers": True, "start_line": _I64_MAX},
        {"line_numbers": True, "start_line": _I64_MAX, "highlight_lines": {_I64_MAX}},
        {"line_numbers": True, "start_line": _I64_MIN},
        {"line_numbers": True, "line_range": (_I64_MIN, None)},
        {"line_numbers": True, "line_range": (None, _I64_MAX)},
        {"line_numbers": True, "line_range": (_I64_MAX, None)},
        {"line_range": (_I64_MIN, _I64_MIN)},
        {"line_range": (2, _I64_MIN), "word_wrap": True},
    ]
    out = [_cg_print(_cg_console(30), _ag_syntax(**option)) for option in options]
    syntax = _ag_syntax(line_numbers=True)
    # A line far before the first raises `IndexError` upstream (the port
    # skips the range), and a column far before the start never finishes
    # rendering upstream, so only positions past the end are extreme.
    syntax.stylize_range("reverse", (1, 2), (2, _I64_MAX))
    syntax.stylize_range("bold", (2, _I64_MAX), (3, _I64_MAX))
    syntax.stylize_range("underline", (_I64_MAX, 0), (_I64_MAX, 1))
    out.append(_cg_print(_cg_console(30), syntax))
    return "".join(out)


def _ae_live(overflow: str) -> str:
    live = LiveRender(Text("1\n2\n3\n4"), vertical_overflow=overflow)
    return _cg_print(_cg_console(10, height=0), Panel(live))


def _ae_svg(ratio: float) -> str:
    console = _cg_console(20, record=True, file=io.StringIO())
    console.print("[red]hi[/] [b]x[/]")
    try:
        return console.export_svg(title="t", unique_id="U", font_aspect_ratio=ratio)
    except (OverflowError, ValueError) as error:
        return f"<{type(error).__name__}>"


AUDIT_EDGE_CASES = [
    ("layout_size_zero_row", lambda: _ae_layout("split_row")),
    ("layout_size_zero_column", lambda: _ae_layout("split_column")),
    ("syntax_extreme_lines", _ae_syntax_extremes),
    ("live_ellipsis_h0", lambda: _ae_live("ellipsis")),
    ("live_crop_h0", lambda: _ae_live("crop")),
    ("live_visible_h0", lambda: _ae_live("visible")),
    ("panel_width0", lambda: _ag_print_all(
        _cg_console(10),
        Panel("a", width=0),
        Panel.fit("a", width=0),
        Panel("a", width=0, title="T", subtitle="S"),
        Panel("a", width=1),
        Panel("a", width=2, border_style="red"),
    )),
    ("json_lone_surrogate_ascii", lambda: _cg_print(
        _cg_console(40),
        JSON(
            '["\\ud800", "\\udc00x\\ud83d\\ude00", "\\ud800\\u0041\\udbff",'
            ' {"\\ue000": 1, "\\ud800": 2, "\\ud7ff": 3}]',
            ensure_ascii=True,
            sort_keys=True,
        ),
    )),
    ("svg_font_aspect_ratio", lambda: "".join(
        _ae_svg(ratio) + "\n" for ratio in [1e300, 1e20, -1.0, 1e-7, 0.0, 2.5]
    )),
    ("svg_font_aspect_ratio_errors", lambda: "".join(
        _ae_svg(ratio) for ratio in [1e308, float("inf"), float("-inf"), float("nan")]
    )),
]


def capture_audit_edges() -> None:
    path = golden_dir() / "audit_edges.tsv"
    lines = [
        "# name\tjson(expected output) — see AUDIT_EDGE_CASES in scripts/capture_golden.py"
    ]
    for name, build in AUDIT_EDGE_CASES:
        lines.append(f"{name}\t{json.dumps(build(), ensure_ascii=False)}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(AUDIT_EDGE_CASES)} audit edge cases to {path}")


# --- audit 2 (renderables audit, core side) -----------------------------------
# One fixture, `audit2.tsv`: `name<TAB>json(output)`, built with the `_cg_*`
# consoles. Crop of zero-width characters, Markdown inheriting overflow and
# justify, the Windows palette, blank lines of empty renderables, U+2028 in
# measurement, an explicit `justify="default"`, GFM delimiter rows, markup
# error positions, bare `grey`, and span rendering over many lines.
# `tests/golden_audit2.rs` has a Rust builder per name.

from rich.color import Color as _A2Color, ColorParseError as _A2ColorParseError
from rich.console import Group as _A2Group
from rich.text import Span as _A2Span


def _a2_crop_zero_width() -> str:
    table = Table(show_header=False, box=None, padding=0, width=19)
    table.add_column()
    table.add_column()
    table.add_row("", "\u200b[dim]r[/dim]")
    return _cg_print(_cg_console(10), table)


def _a2_markdown_overflow() -> str:
    console = _cg_console(12)
    table = Table("h")
    table.add_row(Markdown("supercalifragilistic word"))
    out = _cg_print(console, table)
    out += _cg_print(console, Markdown("hello"), overflow="crop", width=3)
    out += _cg_print(console, Markdown("hello world"), no_wrap=True, overflow="ellipsis", width=8)
    out += _cg_print(console, Markdown("![alt](x)", hyperlinks=False), justify="right", width=12)
    out += _cg_print(console, Markdown("![alt](x)", hyperlinks=False), justify="center", width=12)
    return out


def _a2_windows_palette() -> str:
    console = _cg_console(20, color_system="windows")
    return _cg_print(
        console,
        "[#808080 on #82c9b0]x[/] [color(100)]y[/] [color(9) on color(200)]z[/] [red on bright_black]w",
    )


def _a2_empty_blank_lines() -> str:
    return _cg_print(
        _cg_console(10),
        Tree(""),
        Syntax("", "python", theme="ansi_dark"),
        _A2Group(Text("", justify="left", overflow="ignore"), "x"),
    )


def _a2_unicode_line_separators() -> str:
    console = _cg_console(12)
    return "".join(
        _cg_print(console, Panel(f"a{separator}o", expand=False))
        for separator in ["\u2028", "\u2029", "\x1c", "\x85", "\r"]
    )


def _a2_default_justify_column() -> str:
    table = Table()
    table.add_column("h", justify="right", width=6)
    table.add_row(Text("x", justify="default"))
    table.add_row(Text("y"))
    return _cg_print(_cg_console(20), table)


def _a2_markup_error_position() -> str:
    out = []
    for source in ["é中[/i]", ":smile: [/i]", "中[/]", ":smile:[b]:smile:[/i]"]:
        try:
            _cg_console(40).render_str(source)
            out.append("ok\n")
        except MarkupError as error:
            out.append(f"{error}\n")
    return "".join(out)


def _a2_grey() -> str:
    out = _cg_print(_cg_console(20), "[grey]x[/] [on gray]y [gray50]z")
    try:
        _A2Color.parse("grey")
    except _A2ColorParseError as error:
        out += f"{error}\n"
    return out


def _a2_many_spans() -> str:
    console = _cg_console(30, highlight=True)
    items = ", ".join(str(n) for n in range(60))
    out = _cg_print(console, f"[{items}]\n{{'a': 1, 'b': [True, None]}}")
    for spans in [
        [_A2Span(1, 1, "bold"), _A2Span(0, 4, "red")],
        [_A2Span(0, 5, "red"), _A2Span(2, 2, "bold"), _A2Span(3, 5, "blue")],
    ]:
        out += _cg_print(console, Text("ab cd", spans=spans))
        out += _cg_print(console, Text("ab\ncd", spans=spans))
    return out


AUDIT2_CASES = [
    ("crop_zero_width_past_edge", _a2_crop_zero_width),
    ("markdown_inherits_overflow", _a2_markdown_overflow),
    ("windows_palette", _a2_windows_palette),
    ("empty_blank_lines", _a2_empty_blank_lines),
    ("unicode_line_separators", _a2_unicode_line_separators),
    ("default_justify_column", _a2_default_justify_column),
    ("panel_width0_empty", lambda: _cg_print(_cg_console(5), Panel("", width=0))),
    ("gfm_invalid_delimiter_row", lambda: "".join(
        _cg_print(_cg_console(10), Markdown(source))
        for source in ["a||\n-|:", "a|b\n-|:", "a|b\n-|-:", "a|b\n:|-"]
    )),
    ("markup_error_position", _a2_markup_error_position),
    ("grey_is_not_a_colour", _a2_grey),
    ("brackets_and_tildes", lambda: _cg_print(
        _cg_console(30), Markdown("[[~~x~~]] a~[~b ~~[c]~~ [~~~d~~~]")
    )),
    ("many_spans", _a2_many_spans),
]


def capture_audit2() -> None:
    path = golden_dir() / "audit2.tsv"
    lines = ["# name\tjson(expected output) — see AUDIT2_CASES in scripts/capture_golden.py"]
    for name, build in AUDIT2_CASES:
        lines.append(f"{name}\t{json.dumps(build(), ensure_ascii=False)}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(AUDIT2_CASES)} audit 2 cases to {path}")


# --- parity: widgets and layout (0.0.22 workstream 4) --------------------------
# One fixture, `parity_widgets.tsv`: `name<TAB>json(output)`, built with the
# `_cg_*` consoles. The edges of `padding`, `panel`, `align`, `constrain`,
# `table`, `layout`, `screen`, `bar`, `box.substitute` and `_ratio`: names
# resolved through the theme, zero sizes that upstream's `or` treats as unset,
# out-of-range `Bar` ends, the legacy Windows box table, a custom `Box`'s
# `ascii` flag, overflowing layouts and `Screen`'s application mode and
# trailing line. `tests/golden_parity_widgets.rs` has a Rust builder per name.

from rich._ratio import (
    ratio_distribute as _pw_ratio_distribute,
    ratio_reduce as _pw_ratio_reduce,
    ratio_resolve as _pw_ratio_resolve,
)
from rich.console import Group as _PWGroup
from rich.screen import Screen as _PWScreen


def _pw_ascii_console(width: int, **overrides) -> Console:
    """A `_cg_console` writing to an ASCII stream, so `options.ascii_only`."""
    stream = io.TextIOWrapper(io.BytesIO(), encoding="ascii")
    return _cg_console(width, file=stream, **overrides)


def _pw_layout(width: int, height: int, build) -> str:
    layout = Layout()
    build(layout)
    return _cg_print(_cg_console(width, height=height), layout)


def _pw_leaf(renderable, width: int, height: int) -> str:
    """`renderable` as the only leaf of a layout: rendered with a height."""
    return _cg_print(_cg_console(width, height=height), Layout(renderable))


def _pw_table_boxes(console: Console) -> str:
    out = []
    for table_box in [
        box.SIMPLE_HEAVY,
        box.HEAVY_EDGE,
        box.MINIMAL_HEAVY_HEAD,
        box.ROUNDED,
        box.DOUBLE_EDGE,
        box.MARKDOWN,
    ]:
        table = Table("h", "i", box=table_box, show_footer=True)
        table.columns[0].footer = "f"
        table.add_row("a", "b")
        out.append(_cg_print(console, table))
    return "".join(out)


def _pw_custom_box() -> str:
    plain = box.Box("+-++\n| ||\n+-++\n| ||\n+-++\n+-++\n| ||\n+-++\n")
    flagged = box.Box("+-++\n| ||\n+-++\n| ||\n+-++\n+-++\n| ||\n+-++\n", ascii=True)
    console = _pw_ascii_console(10)
    return "".join(
        _cg_print(console, Panel("x", box=custom), Panel("y", box=custom, safe_box=False))
        for custom in [plain, flagged]
    )


def _pw_ratio() -> str:
    class Edge:
        def __init__(self, size=None, ratio=1, minimum_size=1):
            self.size, self.ratio, self.minimum_size = size, ratio, minimum_size

    out = []
    for total, edges in [
        (10, [Edge(), Edge(), Edge()]),
        (10, [Edge(minimum_size=8), Edge(minimum_size=8)]),
        (7, [Edge(ratio=0), Edge(), Edge(size=3)]),
        (5, [Edge(size=4), Edge(size=4), Edge()]),
        (100, [Edge(ratio=3, minimum_size=50), Edge(ratio=1), Edge(ratio=2)]),
        (3, [Edge(minimum_size=0), Edge(minimum_size=0)]),
        (0, [Edge(), Edge(size=2)]),
    ]:
        out.append(f"resolve {total} {_pw_ratio_resolve(total, edges)}")
    for total, ratios, maximums, values in [
        (5, [1, 1, 1], [3, 3, 3], [10, 10, 10]),
        (7, [1, 2, 0], [10, 10, 10], [8, 8, 8]),
        (4, [1, 1], [0, 5], [6, 6]),
        (3, [0, 0], [1, 1], [2, 2]),
        (5, [1, 3], [1, 9], [9, 9]),
    ]:
        out.append(
            f"reduce {total} {_pw_ratio_reduce(total, ratios, maximums, values)}"
        )
    for total, ratios, minimums in [
        (10, [1, 1, 1], None),
        (10, [1, 2, 3], [1, 1, 1]),
        (4, [1, 1, 1], [5, 1, 1]),
        (9, [2, 0, 1], [1, 0, 1]),
        (1, [1, 1, 1, 1], [1, 1, 1, 1]),
    ]:
        out.append(
            f"distribute {total} {_pw_ratio_distribute(total, ratios, minimums)}"
        )
    return "\n".join(out) + "\n"


def _pw_screen(*renderables, width=6, height=3, **options) -> str:
    return _cg_print(_cg_console(width, height=height), _PWScreen(*renderables, **options))


PARITY_WIDGET_CASES = [
    # constrain.py
    ("constrain_zero", lambda: _ag_print_all(
        _cg_console(8),
        Panel(Constrain(Text("abc"), 0)),
        Panel(_PWGroup(Constrain(Text("abc"), 0), "x")),
    )),
    ("constrain_none", lambda: _cg_print(_cg_console(5), Constrain(Text("abc def ghi"), None))),
    ("constrain_in_table", lambda: _cg_print(
        _cg_console(30), _pw_table_cell(Constrain(Text("hello world again"), 7))
    )),
    # padding.py
    ("padding_style_name", lambda: _ag_print_all(
        _cg_console(6),
        Padding("x", 1, style="repr.number"),
        Padding("y", (0, 1), style="bold on red"),
    )),
    ("padding_unpack", lambda: _ag_print_all(
        _cg_console(6),
        Padding("a", (1,), style="on blue"),
        Padding("b", (1, 2), style="on blue"),
        Padding("c", 1, style="on blue"),
        Padding("d", (0, 1, 1, 2), style="on blue"),
    )),
    ("padding_no_room", lambda: _ag_print_all(
        _cg_console(6),
        Padding(Text("abc"), (1, 5, 1, 5), style="on red"),
        Padding(Text("abc"), (1, 5, 1, 5), style="on red", expand=False),
        Padding(Text("abc"), (0, 3, 0, 3), style="on red"),
    )),
    ("padding_wide_fit", lambda: _ag_print_all(
        _cg_console(5),
        Padding(Text("界界"), (0, 1), style="on red", expand=False),
        Padding(Text("界界界"), (0, 1), style="on red", expand=False),
    )),
    ("padding_in_layout", lambda: "".join([
        _pw_leaf(Padding(Text("a\nb\nc"), (2, 0, 2, 0), style="on red"), 4, 3),
        _pw_leaf(Padding(Text("a\nb\nc"), (1, 1), style="on red"), 4, 4),
    ])),
    # panel.py
    ("panel_height_zero_in_layout", lambda: "".join([
        _pw_leaf(Panel("x", height=0), 8, 4),
        _pw_leaf(Panel("x", height=3), 8, 5),
    ])),
    ("panel_height_small", lambda: _ag_print_all(
        _cg_console(8),
        Panel(Text("a\nb\nc"), height=1),
        Panel(Text("a\nb\nc"), height=2),
        Panel(Text("a\nb\nc"), height=4, padding=(1, 1)),
        Panel(Text("a\nb\nc"), height=6, padding=(1, 1)),
    )),
    ("panel_title_wide", lambda: _ag_print_all(
        _cg_console(12),
        Panel("x", title="界界界界", width=9),
        Panel("x", title="界界界界", width=10),
        Panel("x", subtitle="a界b界c", subtitle_align="left", width=8),
    )),
    ("panel_title_text_options", lambda: _ag_print_all(
        _cg_console(14),
        Panel("x", title=Text("a long title", overflow="ellipsis"), width=12),
        Panel("x", title=Text("T", justify="right", style="bold"), title_align="left"),
        Panel("x", subtitle=Text("S", style="repr.number"), border_style="red"),
        Panel("x", title=Text("tab\there"), width=14),
    )),
    ("panel_title_newline_control", lambda: _ag_print_all(
        _cg_console(14),
        Panel("x", title="a\nb\x07c"),
        Panel("x", title="ab\x07c"),
        Panel("x", subtitle=Text("s\nt\x1b[1mu")),
    )),
    ("panel_boxes", lambda: _ag_print_all(
        _cg_console(10),
        *[
            Panel("x", box=panel_box, title="T", subtitle="S")
            for panel_box in [
                box.MARKDOWN,
                box.MINIMAL,
                box.SIMPLE,
                box.HORIZONTALS,
                box.HEAVY_EDGE,
                box.ASCII_DOUBLE_HEAD,
                box.SQUARE_DOUBLE_HEAD,
            ]
        ],
    )),
    ("panel_style_names", lambda: _ag_print_all(
        _cg_console(10),
        Panel("x", style="on red", border_style="repr.number"),
        Panel("x", style="repr.str", border_style="bold", title="T"),
    )),
    ("panel_padding", lambda: _ag_print_all(
        _cg_console(12),
        Panel("x", padding=(1, 2, 0, 3)),
        Panel.fit("xy", padding=(1, 2, 0, 3)),
        Panel.fit("xy", padding=(1,)),
        Panel("xy", padding=0, expand=False),
    )),
    ("panel_fit_title", lambda: _ag_print_all(
        _cg_console(12),
        Panel.fit("x", title="a very long title indeed"),
        Panel.fit("x", title="mid"),
        Panel("x", width=50),
        Panel.fit("x", width=6, title="title"),
    )),
    ("panel_highlight", lambda: _ag_print_all(
        _cg_console(14),
        Panel("1 'a' [x]", highlight=True),
        Panel("1 'a' [x]"),
    )),
    ("panel_measure", lambda: _cg_print(
        _cg_console(40),
        _pw_table_cell(Panel("hello there", title="a longer title"), Panel("x", width=8)),
    )),
    # box.substitute
    ("box_legacy_windows", lambda: _pw_table_boxes(
        _cg_console(20, legacy_windows=True, safe_box=True)
    )),
    ("box_legacy_windows_unsafe", lambda: _pw_table_boxes(
        _cg_console(20, legacy_windows=True, safe_box=False)
    ) + _ag_print_all(
        _cg_console(10, legacy_windows=True, safe_box=True),
        Panel("x", box=box.HEAVY_EDGE),
        Panel("y", box=box.HEAVY_EDGE, safe_box=False),
    )),
    ("box_ascii_only", lambda: _pw_table_boxes(_pw_ascii_console(20))
        + _ag_print_all(_pw_ascii_console(10), Panel("x"), Panel("y", box=box.MARKDOWN))),
    ("box_custom_ascii_flag", _pw_custom_box),
    # align.py
    ("align_width_zero", lambda: _ag_print_all(
        _cg_console(6),
        Align(Text("ab"), "center", width=0, vertical="middle", height=3, style="on red"),
        Align(Text("ab"), "right", width=0),
        Text("end"),
    )),
    ("align_height_zero_in_layout", lambda: "".join([
        _pw_leaf(Align(Text("a"), vertical="bottom", height=0), 4, 3),
        _pw_leaf(Align(Text("a"), vertical="middle", height=1), 4, 3),
    ])),
    ("align_vertical_overflow", lambda: _ag_print_all(
        _cg_console(4),
        Align(Text("a\nb\nc\nd"), vertical="middle", height=2),
        Align(Text("a\nb\nc\nd"), vertical="bottom", height=2),
        Align(Text("a\nb"), vertical="middle", height=5, pad=False, style="on red"),
    )),
    ("align_style_pad", lambda: _ag_print_all(
        _cg_console(8),
        Align(Text("ab"), "center", style="on red", pad=False, vertical="middle", height=3),
        Align(Text("ab"), "right", style="repr.number", width=4, vertical="top", height=2),
        Align(Text("a\nbcd"), "center", style="on blue"),
    )),
    ("vertical_center", lambda: "".join([
        _pw_leaf(VerticalCenter(Text("a"), style="on red"), 4, 4),
        _pw_leaf(VerticalCenter(Text("a\nb\nc\nd\ne")), 4, 3),
        _cg_print(_cg_console(4, height=3), VerticalCenter(Text("ab"), style="on red")),
    ])),
    # bar.py
    ("bar_clamp", lambda: _ag_print_all(
        _cg_console(8),
        HBar(10, -2, 20, width=8),
        HBar(10, 3, 30, width=8),
        HBar(10, 5, 5),
        HBar(10, 2.5, 7.75, color="red", bgcolor="blue"),
        HBar(10, 0, 10, width=20),
        HBar(10, 9, 3, width=4, color="green"),
    )),
    ("bar_measure", lambda: _cg_print(
        _cg_console(30), _pw_table_cell(HBar(10, 2, 8), HBar(10, 2, 8, width=3))
    )),
    # screen.py
    ("screen_print", lambda: _pw_screen(Text("hi"))),
    ("screen_application_mode", lambda: _pw_screen(Text("hi"), application_mode=True)),
    ("screen_style", lambda: _pw_screen(
        Text.from_markup("[bold]hi[/] x"), style="on blue", width=8, height=2
    )),
    ("screen_renderables", lambda: _pw_screen(Text("a"), Text("bb"), Text("ccc"), height=2)),
    ("screen_empty", lambda: _pw_screen(width=3, height=2)),
    ("screen_then_text", lambda: _ag_print_all(
        _cg_console(6, height=2), _PWScreen(Text("s")), Text("after")
    )),
    ("screen_in_panel", lambda: _cg_print(
        _cg_console(8, height=4), Panel(_PWScreen(Text("s"), style="on red"))
    )),
    # layout.py
    ("layout_minimum_overflow", lambda: "".join([
        _pw_layout(10, 2, lambda l: l.split_row(
            Layout(Text("aaaaaaaa"), minimum_size=8), Layout(Text("bbbbbbbb"), minimum_size=8)
        )),
        _pw_layout(4, 3, lambda l: l.split_column(
            Layout(Text("a"), size=2), Layout(Text("b"), size=2), Layout(Text("c"))
        )),
    ])),
    ("layout_ratio_zero", lambda: _pw_layout(9, 1, lambda l: l.split_row(
        Layout(Text("a"), ratio=0), Layout(Text("b")), Layout(Text("c"), ratio=2)
    ))),
    ("layout_invisible", lambda: _pw_layout(9, 2, lambda l: l.split_row(
        Layout(Text("a")), Layout(Text("b"), visible=False), Layout(Text("c"))
    ))),
    ("layout_nested", lambda: _pw_layout(12, 4, lambda l: (
        l.split_row(Layout(name="left"), Layout(name="right", ratio=2)),
        l["left"].split_column(Layout(Text("1"), size=1), Layout(Text("2"))),
        l["right"].split_column(Layout(Text("3"), minimum_size=3), Layout(Text("4"))),
    ))),
    ("layout_ratio", _pw_ratio),
    # table.py: a wrapping column squeezed to nothing (DIVERGENCES §7)
    ("table_squeezed_column", lambda: "".join(
        _cg_print(_cg_console(width), _pw_squeezed_table(**options))
        for options in [
            {},
            {"box": None},
            {"show_edge": False},
            {"pad_edge": False},
            {"padding": (0, 2)},
            {"collapse_padding": True, "box": box.SIMPLE},
        ]
        for width in range(1, 16)
    )),
    ("table_squeezed_three", lambda: "".join(
        _cg_print(_cg_console(width), _pw_squeezed_three(layout))
        for layout in ["nww", "wnw", "nnw", "nmw", "wwn"]
        for width in range(3, 26, 2)
    )),
    ("table_many_columns", lambda: "".join(
        _cg_print(_cg_console(width), _pw_many_columns(count, table_box))
        for count, width, table_box in [
            (20, 80, box.SQUARE),
            (29, 80, box.SQUARE),
            (40, 80, box.SQUARE),
            (12, 20, box.ROUNDED),
            (12, 20, None),
        ]
    )),
    # rule.py / live_render.py: output that ends without a line break
    ("rule_end", lambda: _ag_print_all(
        _cg_console(10),
        Rule("t", end=""),
        Rule("t", end="!"),
        Rule("t", end="\n\n"),
        Rule(end=""),
        Rule("t", align="left", end="x\ny"),
        Text("after"),
    ) + _ag_print_all(_cg_console(4), Rule("t", end=""), Rule("t", align="right", end=""), Text("z"))),
    ("live_render_print", lambda: _ag_print_all(
        _cg_console(10), LiveRender(Text("a\nb")), Text("after")
    )),
]


def _pw_table_cell(*renderables) -> Table:
    table = Table(*[f"c{index}" for index in range(len(renderables))])
    table.add_row(*renderables)
    return table


def _pw_squeezed_table(**options) -> Table:
    table = Table(**options)
    table.add_column("key", no_wrap=True)
    table.add_column("value")
    table.add_row("abcdefgh", "wrap me")
    return table


def _pw_many_columns(count: int, table_box) -> Table:
    table = Table(box=table_box)
    for index in range(count):
        table.add_column(f"c{index}")
    table.add_row(*[str(index) for index in range(count)])
    return table


def _pw_squeezed_three(layout: str) -> Table:
    """Three columns, `n` for a long `no_wrap` one and `w` for a wrapping one."""
    table = Table(padding=(0, 1))
    for index, kind in enumerate(layout):
        table.add_column(f"h{index}", no_wrap=kind == "n", min_width=1 if kind == "m" else None)
    table.add_row(*["abcdefghij" if kind == "n" else "ab cd" for kind in layout])
    return table


def capture_parity_widgets() -> None:
    path = golden_dir() / "parity_widgets.tsv"
    lines = [
        "# name\tjson(expected output) — see PARITY_WIDGET_CASES in scripts/capture_golden.py"
    ]
    for name, build in PARITY_WIDGET_CASES:
        lines.append(f"{name}\t{json.dumps(build(), ensure_ascii=False)}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(PARITY_WIDGET_CASES)} parity widget cases to {path}")

PARITY_LIVE_HEADER = """\
# Golden parity fixtures for workstream 5 of 0.0.22 (live display): Live's
# render hook, alternate screen and stdout/stderr redirect (FileProxy), and the
# live Progress and Status displays. Captured from real Python `rich` with
# auto_refresh=False. Regenerate with: python scripts/capture_golden.py
#
# Format: <name>\t<case JSON>\t<JSON [console bytes, bytes passed through to
#   stdout, bytes passed through to stderr]>
# Case keys: "kind" ("live" | "progress" | "status"), "width", "height"
#   (default 5), "terminal" (default true), "term" (TERM, default unchanged),
#   "options" (Live/Progress keyword arguments)
# Steps: ["start", refresh] | ["update", markup, refresh] | ["refresh"]
#   | ["stop"] | ["print", markup] | ["write", "stdout"|"stderr", text]
#   | ["flush", "stdout"|"stderr"] | ["time", t] | ["add", description, total,
#   completed] | ["advance", id, n] | ["status", {Status.update arguments}]
"""

PARITY_LIVE_CASES: list[tuple[str, dict]] = [
    ("hook_print", {"kind": "live", "width": 20, "markup": "frame one", "steps": [
        ["start", True], ["print", "hello"], ["update", "frame two", True],
        ["print", "[bold]x[/]\ny"], ["stop"]]}),
    ("hook_print_tall_frame", {"kind": "live", "width": 20, "markup": "a\nb\nc", "steps": [
        ["start", True], ["print", "above"], ["update", "d", True], ["print", "again"], ["stop"]]}),
    ("hook_print_transient", {"kind": "live", "width": 20, "markup": "a\nb",
                              "options": {"transient": True}, "steps": [
        ["start", True], ["print", "hi"], ["stop"]]}),
    ("hook_print_not_terminal", {"kind": "live", "width": 20, "terminal": False, "markup": "frame",
                                 "steps": [["start", True], ["print", "hello"], ["stop"]]}),
    ("hook_print_crop", {"kind": "live", "width": 20, "height": 2, "markup": "1\n2\n3",
                         "options": {"vertical_overflow": "crop"}, "steps": [
        ["start", True], ["print", "p"], ["stop"]]}),
    ("print_before_start_and_after_stop", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["print", "before"], ["start", True], ["stop"], ["print", "after"]]}),
    ("start_without_refresh", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["start", False], ["stop"]]}),
    ("update_without_refresh", {"kind": "live", "width": 20, "markup": "old", "steps": [
        ["start", True], ["update", "new", False], ["print", "p"], ["refresh"], ["stop"]]}),
    ("refresh_before_start", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["refresh"], ["start", True], ["stop"]]}),
    ("alt_screen", {"kind": "live", "width": 20, "height": 5, "markup": "frame one",
                    "options": {"screen": True}, "steps": [
        ["start", True], ["update", "frame two", True], ["print", "hello"], ["stop"]]}),
    ("alt_screen_tall", {"kind": "live", "width": 12, "height": 3, "markup": "1\n2\n3\n4\n5",
                         "options": {"screen": True}, "steps": [["start", True], ["stop"]]}),
    ("alt_screen_not_terminal", {"kind": "live", "width": 20, "terminal": False, "markup": "frame",
                                 "options": {"screen": True}, "steps": [
        ["start", True], ["print", "p"], ["stop"]]}),
    ("alt_screen_redirect", {"kind": "live", "width": 10, "height": 3, "markup": "x",
                             "options": {"screen": True}, "steps": [
        ["start", True], ["write", "stdout", "line\n"], ["stop"]]}),
    ("redirect_lines", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["start", True], ["write", "stdout", "part"], ["write", "stdout", "ial\nline2\nrest"],
        ["write", "stdout", "\u001b[31mred\u001b[0m\n"], ["stop"]]}),
    ("redirect_ansi_carries", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["start", True], ["write", "stdout", "\u001b[1mbold\nstill\u001b[0m\n"], ["stop"]]}),
    ("redirect_flush_is_markup", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["start", True], ["write", "stdout", "[bold]tail[/]"], ["flush", "stdout"], ["stop"]]}),
    ("redirect_partial_flushed_at_stop", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["start", True], ["write", "stdout", "never ended"], ["stop"], ["write", "stdout", "after\n"]]}),
    ("redirect_stderr", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["start", True], ["write", "stderr", "oops\n"], ["write", "stdout", "fine\n"], ["stop"]]}),
    ("redirect_off", {"kind": "live", "width": 20, "markup": "frame",
                      "options": {"redirect_stdout": False}, "steps": [
        ["start", True], ["write", "stdout", "raw\n"], ["write", "stderr", "err\n"], ["stop"]]}),
    ("redirect_not_terminal", {"kind": "live", "width": 20, "terminal": False, "markup": "frame",
                               "steps": [["start", True], ["write", "stdout", "raw\n"], ["stop"]]}),
    ("redirect_before_start", {"kind": "live", "width": 20, "markup": "frame", "steps": [
        ["write", "stdout", "early\n"], ["start", True], ["stop"]]}),
    ("dumb_terminal", {"kind": "live", "width": 20, "term": "dumb", "markup": "frame", "steps": [
        ["start", True], ["update", "two", True], ["print", "p"], ["write", "stdout", "w\n"], ["stop"]]}),
    ("dumb_terminal_transient", {"kind": "live", "width": 20, "term": "dumb", "markup": "frame",
                                 "options": {"transient": True}, "steps": [
        ["start", True], ["stop"]]}),
    ("progress_print_snapshot", {"kind": "progress", "width": 30,
                                 "columns": [["description"], ["mofn"]], "steps": [
        ["add", "copy", 4, 0], ["refresh"], ["advance", 0, 2], ["print", "note"], ["refresh"]]}),
    ("progress_redirect", {"kind": "progress", "width": 30,
                           "columns": [["description"], ["mofn"]], "steps": [
        ["add", "copy", 4, 0], ["write", "stdout", "copied a\n"], ["advance", 0, 1],
        ["write", "stderr", "warn\n"]]}),
    ("progress_redirect_off", {"kind": "progress", "width": 30,
                               "columns": [["description"], ["mofn"]],
                               "options": {"redirect_stdout": False, "redirect_stderr": False}, "steps": [
        ["add", "copy", 4, 0], ["write", "stdout", "raw\n"], ["write", "stderr", "raw\n"]]}),
    ("progress_disabled_print", {"kind": "progress", "width": 30,
                                 "columns": [["description"], ["mofn"]],
                                 "options": {"disable": True}, "steps": [
        ["add", "copy", 4, 0], ["print", "plain"], ["write", "stdout", "raw\n"]]}),
    ("progress_transient_print", {"kind": "progress", "width": 30,
                                  "columns": [["description"], ["mofn"]],
                                  "options": {"transient": True}, "steps": [
        ["add", "copy", 4, 0], ["print", "kept"], ["advance", 0, 4]]}),
    ("status_stream", {"kind": "status", "width": 30, "message": "Working", "spinner": "dots",
                       "steps": [
        ["time", 0], ["refresh"], ["time", 0.25], ["refresh"], ["status", {"status": "Next"}],
        ["print", "log line"], ["status", {"spinner": "line"}], ["time", 0.5], ["refresh"]]}),
    ("status_no_refresh", {"kind": "status", "width": 30, "message": "Quiet", "spinner": "dots",
                           "steps": [["time", 1.0]]}),
    ("status_redirect", {"kind": "status", "width": 30, "message": "Busy", "spinner": "line",
                         "steps": [["refresh"], ["write", "stdout", "out\n"], ["time", 0.2]]}),
    ("spinner_text_object", {"kind": "spinner", "width": 30, "name": "dots",
                             "text": ["text", "[b]literal[/b]"], "style": "green",
                             "steps": [["render", 0], ["render", 0.1]]}),
    ("spinner_renderable_table", {"kind": "spinner", "width": 20, "name": "line",
                                  "text": ["table", "boxed"], "style": "red",
                                  "steps": [["render", 0], ["render", 0.13], ["print", 0.26]]}),
    ("spinner_renderable_wraps", {"kind": "spinner", "width": 16, "name": "dots",
                                  "text": ["table", "a longer table cell"], "style": None,
                                  "steps": [["render", 0]]}),
    ("spinner_renderable_in_live", {"kind": "live_spinner", "width": 20, "name": "line",
                                    "text": ["table", "x"], "style": None,
                                    "steps": [["start", True], ["time", 0.13], ["refresh"], ["stop"]]}),
    ("status_renderable", {"kind": "status", "width": 30, "message": ["table", "job"], "spinner": "line",
                           "steps": [["refresh"], ["time", 0.13], ["status_text", "[b]literal[/b]"],
                                     ["refresh"]]}),
    ("status_text_object", {"kind": "status", "width": 30, "message": ["text", "[i]as is[/i]"],
                            "spinner": "line", "steps": [["refresh"], ["status_text", ""], ["refresh"]]}),
    ("status_not_terminal", {"kind": "status", "width": 30, "terminal": False, "message": "Busy",
                             "spinner": "dots", "steps": [["refresh"], ["print", "p"]]}),
]


def _parity_live_table(cell: str):
    from rich.table import Table

    table = Table()
    table.add_column("job")
    table.add_row(cell)
    return table


def run_parity_live_case(case) -> list[str]:
    import io
    import os

    from rich.live import Live
    from rich.progress import Progress
    from rich.status import Status

    saved_term = os.environ.get("TERM")
    if "term" in case:
        os.environ["TERM"] = case["term"]
    saved_streams = sys.stdout, sys.stderr
    now = [0.0]
    buffer, out, err = io.StringIO(), io.StringIO(), io.StringIO()
    try:
        terminal = case.get("terminal", True)
        console = Console(
            file=buffer, force_terminal=terminal, color_system="truecolor" if terminal else None,
            width=case["width"], height=case.get("height", 5), highlight=False, no_color=False,
            legacy_windows=False, get_time=lambda: now[0],
        )
        sys.stdout, sys.stderr = out, err
        options = case.get("options", {})
        kind = case["kind"]
        spinner = None
        if kind in ("spinner", "live_spinner"):
            from rich.spinner import Spinner

            text_kind, text_source = case["text"]
            text = {"markup": lambda: text_source, "text": lambda: Text(text_source),
                    "table": lambda: _parity_live_table(text_source)}[text_kind]()
            spinner = Spinner(case["name"], text=text, style=case["style"])
        if kind == "spinner":
            display = None
        elif kind == "live_spinner":
            display = Live(spinner, console=console, auto_refresh=False, **options)
        elif kind == "live":
            display = Live(Text.from_markup(case["markup"]), console=console, auto_refresh=False,
                           **options)
        elif kind == "progress":
            display = Progress(*progress_columns(case["columns"]), console=console,
                               auto_refresh=False, get_time=lambda: now[0], **options)
            display.start()
        else:
            message = case["message"]
            if isinstance(message, list):
                message = (_parity_live_table(message[1]) if message[0] == "table"
                           else Text(message[1]))
            display = Status(message, console=console, spinner=case["spinner"])
            display._live.auto_refresh = False
            display.start()
        for step in case["steps"]:
            op = step[0]
            if op == "start":
                display.start(refresh=step[1])
            elif op == "stop":
                display.stop()
            elif op == "update":
                display.update(Text.from_markup(step[1]), refresh=step[2])
            elif op == "refresh":
                (display._live if kind == "status" else display).refresh()
            elif op == "print" and kind != "spinner":
                console.print(step[1])
            elif op == "write":
                getattr(sys, step[1]).write(step[2])
            elif op == "flush":
                getattr(sys, step[1]).flush()
            elif op == "time":
                now[0] = float(step[1])
            elif op == "add":
                display.add_task(step[1], total=step[2], completed=step[3])
            elif op == "advance":
                display.advance(step[1], step[2])
            elif op == "status":
                display.update(**step[1])
            elif op == "status_text":
                display.update(Text(step[1]))
            elif op == "render":
                console.print(spinner.render(step[1]))
            elif op == "print" and kind == "spinner":
                now[0] = float(step[1])
                console.print(spinner)
            else:
                raise SystemExit(f"unknown parity live step {op!r}")
        if kind in ("progress", "status"):
            display.stop()
    finally:
        sys.stdout, sys.stderr = saved_streams
        if saved_term is None:
            os.environ.pop("TERM", None)
        else:
            os.environ["TERM"] = saved_term
    return [buffer.getvalue(), out.getvalue(), err.getvalue()]


def capture_parity_live() -> None:
    path = golden_dir() / "parity_live.tsv"
    lines = [PARITY_LIVE_HEADER.rstrip("\n")]
    for name, case in PARITY_LIVE_CASES:
        outputs = run_parity_live_case(case)
        lines.append(f"{name}\t{json.dumps(case, ensure_ascii=False)}\t{json.dumps(outputs, ensure_ascii=False)}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {len(PARITY_LIVE_CASES)} live display parity cases to {path}")


if __name__ == "__main__":
    main()
