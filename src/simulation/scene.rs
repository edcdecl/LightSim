//! Where the glass and the light are.

use std::ops::Range;

use super::settings::Size;

/// Both are laid out in the largest square that fits in the middle of the grid.
pub struct Scene {
    pub width: usize,
    pub height: usize,

    glass_center: (usize, usize),
    glass_radius: usize,

    /// The light source lies along a single row.
    pub light_row: usize,
    pub light_columns: Range<usize>,
}
impl Scene {
    pub fn new(size: Size) -> Self {
        let width = size.width.get() as usize;
        let height = size.height.get() as usize;

        let square = width.min(height);
        let left = (width - square) / 2;
        let top = (height - square) / 2;

        let light_start = left + square / 5;

        // a sixth of the square, rounded to nearest, plus one
        let light_len = (square + 3) / 6 + 1;

        Self {
            width,
            height,
            // the disc sits one pixel right of center
            glass_center: (top + square / 2, left + square / 2 + 1),
            glass_radius: square / 4,
            light_row: top + square / 5,
            light_columns: light_start..light_start + light_len,
        }
    }

    pub fn is_glass(&self, row: usize, column: usize) -> bool {
        let (center_row, center_column) = self.glass_center;

        row.abs_diff(center_row).pow(2) + column.abs_diff(center_column).pow(2) < self.glass_radius.pow(2)
    }
}
