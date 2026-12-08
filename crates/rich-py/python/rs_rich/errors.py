"""``rich.errors``: the exceptions rs_rich raises, with Rich's hierarchy.

``RichError`` is rs_rich's own: the base of every exception it defines, Rich's
included (docs/python/errors.md).
"""

from ._native import (
    ConsoleError,
    LiveError,
    MarkupError,
    MissingStyle,
    NoAltScreen,
    NotRenderableError,
    RichError,
    StyleError,
    StyleStackError,
    StyleSyntaxError,
)

__all__ = [
    "RichError",
    "ConsoleError",
    "StyleError",
    "StyleSyntaxError",
    "MissingStyle",
    "StyleStackError",
    "NotRenderableError",
    "MarkupError",
    "LiveError",
    "NoAltScreen",
]
