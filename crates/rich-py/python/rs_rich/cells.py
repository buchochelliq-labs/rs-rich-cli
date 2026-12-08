"""``rich.cells``: how many terminal cells text takes, measured by core.

``unicode_version`` takes ``"auto"`` only: core measures with the table the
``UNICODE_VERSION`` environment variable picks, as Rich's ``"auto"`` does.
"""

from ._native import cell_len, chop_cells, set_cell_size, split_graphemes, split_text

__all__ = ["cell_len", "chop_cells", "set_cell_size", "split_graphemes", "split_text"]
