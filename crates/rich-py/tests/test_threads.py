"""The thread-sharing rules of docs/python/threads.md, one test per row (#965
items 8 and 17). Under a free-threaded interpreter (3.14t) the same tests run
with no GIL: the `free-threaded` job in python.yml."""

from __future__ import annotations

import io
import sys
import sysconfig
import threading

import pytest

from conftest import in_thread
from rs_rich import _native
from rs_rich.box import ROUNDED
from rs_rich.color import Color
from rs_rich.console import Console
from rs_rich.panel import Panel
from rs_rich.segment import Segment
from rs_rich.style import Style
from rs_rich.text import Text

THREADS = 8


def run_together(target, count=THREADS):
    """Start `count` threads on `target(n)` at once; re-raise the first error."""
    barrier = threading.Barrier(count)
    errors = []

    def body(n):
        try:
            barrier.wait()
            target(n)
        except BaseException as error:  # noqa: BLE001 - a Rust panic is a BaseException
            errors.append(error)

    threads = [threading.Thread(target=body, args=(n,)) for n in range(count)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(60)
    if errors:
        raise errors[0]


def test_the_module_says_it_runs_without_the_gil():
    # PyO3 reads `gil_used = false`; a free-threaded interpreter then keeps
    # the GIL off after importing `_native`.
    assert _native is not None
    if sysconfig.get_config_var("Py_GIL_DISABLED"):
        assert sys._is_gil_enabled() is False


def test_a_console_shared_by_eight_threads_never_interleaves_prints():
    out = io.StringIO()
    console = Console(file=out, width=30)

    def work(n):
        for _ in range(20):
            console.print(Panel(f"worker {n}\nsecond line"))

    run_together(work)
    lines = out.getvalue().splitlines()
    assert len(lines) == THREADS * 20 * 4
    # Each print is a whole panel: top, two lines, bottom, in order.
    for start in range(0, len(lines), 4):
        top, first, second, bottom = lines[start : start + 4]
        assert top.startswith("╭") and bottom.startswith("╰")
        assert first.startswith("│ worker ") and second.startswith("│ second line")


def test_frozen_objects_are_shared():
    style = Style.parse("bold red on blue")
    color = Color.parse("#ff8800")
    segment = Segment("x", style)
    results = []

    def work(_n):
        for _ in range(200):
            results.append((str(style + Style(italic=True)), color.get_truecolor(), segment.cell_length, repr(ROUNDED)))

    run_together(work)
    assert len(set(results)) == 1


def test_a_mutable_object_moves_between_threads():
    text = Text("made here")
    text.stylize("bold", 0, 4)
    out = io.StringIO()
    console = Console(file=out, width=20, force_terminal=True, color_system="standard")
    assert in_thread(lambda: console.print(text)) is None
    assert out.getvalue() == "\x1b[1mmade\x1b[0m here\n"


def test_concurrent_mutation_raises_or_completes():
    # Mutation is not locked: PyO3's borrow flag turns a race into
    # RuntimeError ("Already borrowed") instead of corrupting the object.
    text = Text()

    def work(n):
        for _ in range(200):
            try:
                text.append(str(n))
            except RuntimeError as error:
                assert "borrow" in str(error).lower()

    run_together(work)
    assert set(text.plain) <= {str(n) for n in range(THREADS)}


@pytest.mark.parametrize("how", ["log", "justify"])
def test_a_render_hook_item_holding_a_core_renderable_prints_on_another_thread(how):
    # Core renderables are `Send + Sync` (#977), so the items `log` and
    # `print(justify=...)` collect as core renderables print on any thread.
    kept = []

    class Keep:
        def process_renderables(self, renderables):
            kept.extend(renderables)
            return renderables

    out = io.StringIO()
    console = Console(file=out, width=40, log_time=False, log_path=False)
    console.push_render_hook(Keep())
    if how == "log":
        console.log("logged")
    else:
        console.print("right", justify="right")
    console.pop_render_hook()
    assert kept
    before = out.getvalue()
    out.truncate(0)
    out.seek(0)
    assert in_thread(lambda: console.print(*kept)) is None
    assert out.getvalue().strip() == before.strip()


def test_a_tui_object_belongs_to_its_thread():
    tui = pytest.importorskip("rs_rich.tui")
    kept = {}

    def build():
        kept["signal"] = tui.signal(1)
        return tui.label("x")

    tui.App(build)
    raised = in_thread(lambda: kept["signal"].get())
    assert isinstance(raised, RuntimeError)
