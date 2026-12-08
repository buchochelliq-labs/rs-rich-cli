"""``rich.protocol``: ``is_renderable`` and ``rich_cast``.

``is_renderable`` also knows the bindings' own renderable classes, which
render natively and have no ``__rich_console__``.
"""

from __future__ import annotations

from typing import Any

from ._native import _is_native_renderable

# Rich's guard against objects that claim every attribute (`__getattr__`).
_GIBBERISH = """aihwerij235234ljsdnp34ksodfipwoe234234jlskjdf"""


def is_renderable(check_object: Any) -> bool:
    """Check if an object may be rendered by Rich."""
    return (
        _is_native_renderable(check_object)
        or hasattr(check_object, "__rich__")
        or hasattr(check_object, "__rich_console__")
    )


def rich_cast(renderable: object) -> Any:
    """Cast an object to a renderable by calling ``__rich__`` while it has one."""
    visited: set[type] = set()
    while hasattr(renderable, "__rich__") and not isinstance(renderable, type):
        if hasattr(renderable, _GIBBERISH):
            return repr(renderable)
        renderable = renderable.__rich__()
        renderable_type = type(renderable)
        if renderable_type in visited:
            break
        visited.add(renderable_type)
    return renderable


__all__ = ["is_renderable", "rich_cast"]
