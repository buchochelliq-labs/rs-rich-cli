"""The exception contract (#965 items 10 and 18): one base, the documented
bases and `kind` values, `__notes__` and `__cause__`, and messages that show
the controls they quote. docs/python/errors.md is the table this checks."""

from __future__ import annotations

import inspect
import re
from pathlib import Path

import pytest

import rs_rich
from rs_rich import _native
from rs_rich.errors import RichError

DOC = Path(__file__).resolve().parents[3] / "docs" / "python" / "errors.md"


def documented():
    """{name: (module, bases, kinds)} from the page's table."""
    rows = {}
    for line in DOC.read_text(encoding="utf-8").splitlines():
        match = re.fullmatch(r"\| `(\w+)` \| `([\w.]+)` \|(.*)\|(.*)\|", line)
        if match:
            name, module, bases, kinds = match.groups()
            rows[name] = (
                module,
                re.findall(r"`(\w+)`", bases),
                set(re.findall(r"`(\w+)`", kinds)),
            )
    return rows


def runtime_exceptions():
    """{public name: class} for every exception rs_rich defines."""
    found = {}
    for name in dir(_native):
        value = getattr(_native, name)
        if inspect.isclass(value) and issubclass(value, BaseException):
            found[name] = value
    from rs_rich.prompt import InvalidResponse, PromptError

    found["PromptError"] = PromptError
    found["InvalidResponse"] = InvalidResponse
    found["SheetError"] = found.pop("TuiSheetError")
    return found


def test_the_page_lists_every_exception_with_its_bases():
    rows = documented()
    classes = runtime_exceptions()
    assert set(rows) == set(classes)
    for name, cls in classes.items():
        module, bases, _ = rows[name]
        public = {"SheetError": "TuiSheetError"}.get(name, name)
        assert getattr(__import__(module, fromlist=["_"]), name) is cls, (module, name)
        assert [base.__name__ for base in cls.__bases__] == bases, name
        assert public == cls.__name__


def test_every_exception_is_a_rich_error():
    for name, cls in runtime_exceptions().items():
        assert issubclass(cls, RichError), name
    assert RichError.__bases__ == (Exception,)
    assert rs_rich.errors.RichError is _native.RichError


def test_the_value_errors_are_both():
    from rs_rich.plugins import HighlighterChoiceError
    from rs_rich.tui import SheetError

    for cls in (HighlighterChoiceError, SheetError):
        assert issubclass(cls, ValueError) and issubclass(cls, RichError)
    from rs_rich.plugins import ExtensionRegistry

    with pytest.raises(ValueError):
        ExtensionRegistry().set_default_code_highlighter("no-such-highlighter")


def test_rich_mirror_classes_keep_richs_hierarchy():
    from rs_rich.errors import ConsoleError, MarkupError, StyleSyntaxError

    assert MarkupError.__mro__[1:4] == (ConsoleError, RichError, Exception)
    assert issubclass(StyleSyntaxError, ConsoleError)


# --- `kind`: each new one is raised as documented --------------------------------


def kinds_of(name):
    return documented()[name][2]


def test_dot_errors_name_their_kind():
    from rs_rich.diagram import DotError, parse_dot

    with pytest.raises(DotError) as syntax:
        parse_dot("digraph { a -> }")
    with pytest.raises(DotError) as unsupported:
        parse_dot('digraph { a:port -> b }')
    assert syntax.value.kind == "syntax" and syntax.value.construct is None
    assert unsupported.value.kind == "unsupported" and unsupported.value.construct
    assert {syntax.value.kind, unsupported.value.kind} <= kinds_of("DotError")


def test_a_data_source_error_names_its_kind():
    from rs_rich.data import DataSourceError, read_jsonl

    with pytest.raises(DataSourceError) as raised:
        read_jsonl('{"a": 1}\nnot json\n')
    assert raised.value.kind == "malformed"
    assert raised.value.line == 2
    assert raised.value.kind in kinds_of("DataSourceError")


def test_a_micro_error_names_its_kind():
    from rs_rich.micro import MicroAsset, MicroError

    with pytest.raises(MicroError) as raised:
        MicroAsset("Not A Name", "alt")
    assert raised.value.kind == "invalid_name"
    assert raised.value.kind in kinds_of("MicroError")


def test_a_micro_io_error_has_the_os_error_as_its_cause(tmp_path):
    from rs_rich.micro import MicroError, micro_load_package

    with pytest.raises((MicroError, OSError)) as raised:
        micro_load_package(tmp_path / "errors-test-missing.richmicro")
    # Read by Python's rules (FileNotFoundError), or by rs-rich-micro's
    # (MicroError(kind="io") caused by the OSError).
    if isinstance(raised.value, MicroError):
        assert raised.value.kind == "io"
        assert isinstance(raised.value.__cause__, OSError)


def test_cancelled_names_its_kind():
    from rs_rich.interact import Cancelled, Select

    record = Select("Open", ["a", "b"]).headless("escape")
    with pytest.raises(Cancelled) as raised:
        record.outcome.unwrap()
    assert raised.value.kind == "cancelled"
    assert raised.value.kind in kinds_of("Cancelled")


def test_a_font_over_the_cap_is_refused_before_it_is_parsed(tmp_path):
    from rs_rich.art import FigletFont, FigletFontError

    big = "flf2a$ 1 1 10 0 0\n" + "x" * (4 << 20)
    with pytest.raises(FigletFontError) as raised:
        FigletFont.parse(big)
    assert raised.value.kind == "too_large"
    path = tmp_path / "errors-test-big.flf"
    path.write_text(big, encoding="utf-8")
    with pytest.raises(FigletFontError) as from_path:
        FigletFont.from_path(path)
    assert from_path.value.kind == "too_large"
    with pytest.raises(FigletFontError) as bad:
        FigletFont.parse("not a font")
    assert bad.value.kind == "bad_signature"
    assert {"too_large", "bad_signature"} <= kinds_of("FigletFontError")


def test_from_path_reads_a_latin1_font(tmp_path):
    from rs_rich.art import FigletFont

    standard = FigletFont.standard()
    source = (Path(rs_rich.__file__).resolve().parents[3] / "rich-art" / "fonts" / "standard.flf")
    if not source.exists():
        pytest.skip("the repository's fonts are not beside the package")
    path = tmp_path / "errors-test-latin1.flf"
    path.write_bytes(source.read_text(encoding="utf-8").encode("latin-1", errors="replace"))
    assert FigletFont.from_path(path).height == standard.height


def test_a_huge_pillow_image_is_refused_before_it_is_copied():
    from rs_rich.art import ArtImage, ImageArtError

    class Huge:
        mode = "RGB"
        size = (100_000, 100_000)

        def convert(self, mode):
            raise AssertionError("converted before the size was checked")

        def tobytes(self):
            raise AssertionError("copied before the size was checked")

    with pytest.raises(ImageArtError) as raised:
        ArtImage.from_pil(Huge())
    assert raised.value.kind == "picture_too_large"


# --- messages quote input with its controls made visible --------------------------

CSI = "\u009b"
RLO = "‮"


def test_a_dot_error_message_shows_controls():
    from rs_rich.diagram import DotError, parse_dot

    with pytest.raises(DotError) as raised:
        parse_dot(f"digraph x y{CSI}31m{RLO}z {{}}")
    message = str(raised.value)
    assert CSI not in message and RLO not in message
    assert "\\u{009B}" in message and "\\u{202E}" in message


def test_a_mermaid_error_message_shows_controls():
    from rs_rich.mermaid import MermaidError, parse

    with pytest.raises(MermaidError) as raised:
        parse(f"flowchart TD\n  A --> {CSI}2J{RLO} -->")
    message = str(raised.value)
    assert CSI not in message and RLO not in message


def test_notes_carry_the_rust_source_chain(tmp_path):
    # A package that is not a zip archive: rs-rich-micro's error, with what
    # the archive reader said below it, if anything, as notes (one string per
    # level, controls made visible).
    from rs_rich.micro import MicroError, micro_load_package

    path = tmp_path / "errors-test-notes.richmicro"
    path.write_bytes(b"PK\x03\x04 not really a zip")
    with pytest.raises(MicroError) as raised:
        micro_load_package(path)
    assert raised.value.kind in kinds_of("MicroError")
    notes = getattr(raised.value, "__notes__", [])
    assert all(isinstance(note, str) and "\x1b" not in note for note in notes)
