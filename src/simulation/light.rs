//! Where light comes from.

use super::object::Point;
use super::scene::to_f64;
use super::settings::Size;

/// A line that shines to both sides, or a point if it starts where it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub from: Point,
    pub to: Point,
}
impl Light {
    #[must_use]
    pub fn point(point: Point) -> Self {
        Self { from: point, to: point }
    }

    /// The light that's used if nothing else is asked for: a flat line at the top left of the largest square that fits in the
    /// middle of the grid.
    #[must_use]
    pub fn default_for(size: Size) -> Self {
        let (left, top, square) = size.square_in_the_middle();

        let start = left + square / 5;
        let y = to_f64(top + square / 5);

        // a sixth of the square, rounded to nearest
        let len = (square + 3) / 6;

        Self {
            from: Point { x: to_f64(start), y },
            to: Point { x: to_f64(start + len), y },
        }
    }

    /// The rows and columns of every pixel on the line that's in the grid.
    pub(super) fn pixels(&self, width: usize, height: usize) -> Vec<(usize, usize)> {
        let Self { from, to } = self;
        let mut pixels = Vec::new();

        // there's one pixel in each column if the line is more flat than steep, and one in each row otherwise
        if (to.x - from.x).abs() >= (to.y - from.y).abs() {
            for column in 0..width {
                if let Some(row) = other_coordinate(column, (from.x, from.y), (to.x, to.y), height) {
                    pixels.push((row, column));
                }
            }
        } else {
            for row in 0..height {
                if let Some(column) = other_coordinate(row, (from.y, from.x), (to.y, to.x), width) {
                    pixels.push((row, column));
                }
            }
        }

        pixels
    }
}

/// Where a line is at a pixel of its longer direction, which comes first in `from` and `to`. `None` if it isn't there, or if
/// that's outside of the grid.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "it's in the grid")]
fn other_coordinate(position: usize, from: (f64, f64), to: (f64, f64), len: usize) -> Option<usize> {
    let position = to_f64(position);

    if position < from.0.min(to.0).round() || position > from.0.max(to.0).round() {
        return None;
    }

    let distance = to.0 - from.0;

    let part = if distance == 0.0 {
        0.0
    } else {
        ((position - from.0) / distance).clamp(0.0, 1.0)
    };

    let other = (from.1 + (to.1 - from.1) * part).round();

    if other >= 0.0 && other < to_f64(len) {
        Some(other as usize)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of text for each row of pixels.
    fn draw(from: [f64; 2], to: [f64; 2]) -> Vec<String> {
        let [from, to] = [from, to].map(|[x, y]| Point { x, y });
        let mut lines = vec![vec!['.'; 8]; 5];

        for (row, column) in (Light { from, to }).pixels(8, 5) {
            lines[row][column] = '#';
        }

        lines.into_iter().map(|line| line.into_iter().collect()).collect()
    }

    #[test]
    fn lines_have_the_right_pixels() {
        assert_eq!(
            draw([1.0, 1.0], [5.0, 1.0]),
            ["........", ".#####..", "........", "........", "........"]
        );
        assert_eq!(
            draw([6.0, 3.0], [0.0, 0.0]),
            ["#.......", ".##.....", "...##...", ".....##.", "........"]
        );
        assert_eq!(
            draw([2.0, 4.0], [3.0, 0.0]),
            ["...#....", "...#....", "...#....", "..#.....", "..#....."]
        );
        assert_eq!(
            draw([3.4, 2.0], [3.4, 2.0]),
            ["........", "........", "...#....", "........", "........"]
        );

        // only the part that's in the grid, however long the line is
        assert_eq!(
            draw([-1e300, 2.0], [2.0, 2.0]),
            ["........", "........", "###.....", "........", "........"]
        );
        assert_eq!(draw([-5.0, 2.0], [-3.0, 2.0]).concat(), ".".repeat(40));
    }
}
