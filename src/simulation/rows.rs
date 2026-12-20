//! Which rows a band has, and what they're for.

use std::ops::Range;

/// The rows of a band, with padding on both sides:
///
/// ```text
///   above    copies of the last rows of the band above
/// ┌ own      the band itself. Its first and last rows are shared with the bands above and below
/// └
///   below    copies of the first rows of the band below
/// ```
///
/// Rows are numbered from the first row of the padding. At the top and bottom of the grid, the padding is outside of the grid.
/// Waves there always stay at zero.
pub struct BandRows {
    /// Rows in the band itself.
    pub count: usize,

    /// Rows of padding on each side, which is also how many rows are shared.
    pub padding: usize,

    pub has_band_above: bool,
    pub has_band_below: bool,
}
impl BandRows {
    /// Number of rows with the padding.
    pub fn total(&self) -> usize {
        self.count + 2 * self.padding
    }

    pub fn own(&self) -> Range<usize> {
        self.padding..self.padding + self.count
    }

    pub fn above(&self) -> Range<usize> {
        0..self.padding
    }

    pub fn below(&self) -> Range<usize> {
        self.own().end..self.total()
    }

    /// The rows that the band above needs copies of.
    pub fn first_shared(&self) -> Range<usize> {
        let start = self.own().start;

        start..start + self.padding
    }

    /// The rows that the band below needs copies of.
    pub fn last_shared(&self) -> Range<usize> {
        let end = self.own().end;

        end - self.padding..end
    }

    /// The band and this many rows around it, without the ones that are outside of the grid.
    pub fn with_margin(&self, margin: usize) -> Range<usize> {
        let own = self.own();

        let above = if self.has_band_above { margin } else { 0 };
        let below = if self.has_band_below { margin } else { 0 };

        own.start - above..own.end + below
    }
}

/// The pixels in some rows of a grid.
pub fn pixels(rows: Range<usize>, width: usize) -> Range<usize> {
    rows.start * width..rows.end * width
}
