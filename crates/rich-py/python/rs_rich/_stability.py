"""Which ``rs_rich`` names are provisional (#965 items 1 to 3).

A name is **stable** when every crate it exposes is in rs-rich's stable set,
and **provisional** otherwise. A stable name follows SemVer: it changes or
goes only in a major release, after a ``DeprecationWarning``. A provisional
name may change or go in a minor release; the change is listed in the
release notes. When its crate reaches 1.0, the name becomes stable in the
next minor release.

``PROVISIONAL`` is the one list: a module whose value is ``None`` is
provisional as a whole (and says so with ``__stability__ = "provisional"``);
otherwise the module is stable except for the names given. Everything else
public is stable. ``rs_rich._native`` is private: none of its names are
promised, even where they are spelled differently from the public ones.
docs/python/stability.md shows this table, and the API reference marks
each provisional page; ``tests/test_stability.py`` holds the three equal.
"""

from __future__ import annotations

PROVISIONAL: dict[str, tuple[str, ...] | None] = {
    # rs-rich-data (0.x).
    "rs_rich.data": None,
    # rs-rich-diagram (0.x).
    "rs_rich.diagram": None,
    # rs-rich-mermaid (0.x); also `Markdown(fences=[MermaidFences])` and the
    # `mermaid` built-in plugin.
    "rs_rich.mermaid": None,
    # rs-rich-web (0.x): serving apps to a browser. The rest of the module
    # (intuiTUIve and rs-rich-embed) is stable.
    "rs_rich.tui": ("Server", "ServerHandle", "serve", "XTERM_VERSION", "DEFAULT_MAX_SESSIONS"),
    # rs-rich-lumis (0.x), in wheels built with the `lumis` feature only.
    "rs_rich.plugins": ("LumisPlugin",),
}


def is_provisional(module: str, name: str | None = None) -> bool:
    """Whether ``module`` (or ``module.name``) is provisional."""
    if module not in PROVISIONAL:
        return False
    names = PROVISIONAL[module]
    return names is None or (name is not None and name in names)
