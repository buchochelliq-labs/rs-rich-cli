"""Shared fixtures for the rs_rich tests."""

from __future__ import annotations

import io
import os
import threading

import pytest

from rs_rich.console import Console

# The tui tests assert the cells of the 16-colour `dark` preset, the default
# look before 0.1.1. A headless driver draws an app that sets no theme in the
# theme this names (as the Rust suites' .cargo/config.toml does); the design
# language's own themes are tested in crates/rich-intuituive/tests/tide_theme.rs.
os.environ.setdefault("INTUITUIVE_TEST_THEME", "dark")

# Rich, the reference, on a modern terminal on every platform. On Windows,
# Rich 15.0.0 asks the console handle for virtual terminal processing and,
# without it (a pipe, a CI runner), runs in legacy-Windows mode: square
# boxes for rounded and heavy ones, ASCII progress bars, no hyperlinks or
# alternate screen, and one column less. The port never detects that console
# (docs/DIVERGENCES.md §6 and §38), so the tests compare it with Rich on a
# terminal that has VT processing and truecolor, as Windows 10 and later do.
# Rich caches what it detected in `rich.console._windows_console_features`;
# setting the cache is the one switch. A test that runs Rich in a child
# process puts this source at the top of the child's program.
RICH_ON_A_MODERN_TERMINAL = (
    "import sys\n"
    "if sys.platform == 'win32':\n"
    "    import rich._windows, rich.console\n"
    "    rich.console._windows_console_features = rich._windows.WindowsConsoleFeatures(\n"
    "        vt=True, truecolor=True\n"
    "    )\n"
)
exec(RICH_ON_A_MODERN_TERMINAL)


@pytest.fixture(autouse=True)
def _no_ambient_terminal_settings(monkeypatch):
    # Width and colour must come from each test's own arguments.
    for name in ("COLUMNS", "NO_COLOR", "FORCE_COLOR", "COLORTERM"):
        monkeypatch.delenv(name, raising=False)


def render(*objects, width: int = 40, color: bool = False, **print_options) -> str:
    """Print objects to a fresh in-memory console and return the output."""
    out = io.StringIO()
    console = Console(
        file=out,
        width=width,
        force_terminal=color,
        color_system="truecolor" if color else None,
    )
    console.print(*objects, **print_options)
    return out.getvalue()


def in_thread(fn):
    """Run fn on a new thread; return what it raised (None if nothing)."""
    raised = {}

    def run():
        try:
            fn()
        except BaseException as error:  # noqa: BLE001 - a Rust panic is a BaseException
            raised["error"] = error

    worker = threading.Thread(target=run)
    worker.start()
    worker.join()
    return raised.get("error")
