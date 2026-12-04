//! Port of upstream `rich/region.py`: a rectangular area of the screen.

/// A rectangular region, as `(x, y, width, height)`. Ordered as upstream's
/// `NamedTuple` compares: by `x`, then `y`, `width` and `height`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Region {
    /// The column of the left edge.
    pub x: usize,
    /// The row of the top edge.
    pub y: usize,
    /// The width in cells.
    pub width: usize,
    /// The height in rows.
    pub height: usize,
}

impl Region {
    /// A region at `(x, y)` of `width` by `height` cells.
    pub fn new(x: usize, y: usize, width: usize, height: usize) -> Self {
        Region {
            x,
            y,
            width,
            height,
        }
    }
}
