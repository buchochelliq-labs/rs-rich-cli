"""``rich.filesize``: file sizes in SI units, formatted by core."""

from ._native import filesize_decimal as decimal
from ._native import filesize_pick_unit_and_suffix as pick_unit_and_suffix

__all__ = ["decimal", "pick_unit_and_suffix"]
