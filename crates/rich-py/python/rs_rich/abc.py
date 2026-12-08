"""``rich.abc``: ``RichRenderable``, for ``isinstance`` checks of the render protocol."""

from __future__ import annotations

from abc import ABC

from ._native import _is_native_renderable_class


class RichRenderable(ABC):
    """An abstract base class for Rich renderables.

    There is no need to extend it: ``isinstance(obj, RichRenderable)`` checks
    whether ``obj`` supports the render protocol (``__rich_console__`` or
    ``__rich__``), or is one of rs_rich's own renderable classes.
    """

    @classmethod
    def __subclasshook__(cls, other: type) -> bool:
        """Check if this class supports the rich render protocol."""
        return (
            hasattr(other, "__rich_console__")
            or hasattr(other, "__rich__")
            or _is_native_renderable_class(other)
        )


__all__ = ["RichRenderable"]
