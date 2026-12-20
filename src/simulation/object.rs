//! Things that are in the way of the light.

use std::range::Range;

use super::scene::to_f64;
use super::settings::{CLEAR_MASS, Size};

/// Something with a shape and a material.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub shape: Shape,
    pub material: Material,
}
impl Object {
    /// The object that's used if nothing else is asked for: a disc in the largest square that fits in the middle of the grid.
    /// Very small grids don't have one.
    #[must_use]
    pub fn default_for(size: Size, material: Material) -> Option<Self> {
        let (left, top, square) = size.square_in_the_middle();

        if square < 4 {
            return None;
        }

        // the disc sits one pixel right of center
        let center = Point {
            x: to_f64(left + square / 2 + 1),
            y: to_f64(top + square / 2),
        };

        Some(Self {
            shape: Shape::circle(center, to_f64(square / 4)),
            material,
        })
    }
}

/// All numbers are in pixels, from the top left corner of the picture.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Ellipse { center: Point, width: f64, height: f64 },

    /// Has at least three corners.
    Polygon { corners: Vec<Point> },
}
impl Shape {
    #[must_use]
    pub fn circle(center: Point, radius: f64) -> Self {
        Self::Ellipse {
            center,
            width: 2.0 * radius,
            height: 2.0 * radius,
        }
    }

    #[must_use]
    pub fn rectangle(center: Point, width: f64, height: f64) -> Self {
        let left = center.x - width / 2.0;
        let right = center.x + width / 2.0;
        let top = center.y - height / 2.0;
        let bottom = center.y + height / 2.0;

        Self::Polygon {
            corners: vec![
                Point { x: left, y: top },
                Point { x: right, y: top },
                Point { x: right, y: bottom },
                Point { x: left, y: bottom },
            ],
        }
    }

    /// Whether this point is inside.
    pub(super) fn contains(&self, x: f64, y: f64) -> bool {
        match self {
            // without dividing, this is exact for whole numbers
            Self::Ellipse { center, width, height } => {
                let x = (x - center.x) * height;
                let y = (y - center.y) * width;

                x * x + y * y < (width * height / 2.0).powi(2)
            }

            // a point is inside if a line from there to the right crosses an odd number of edges
            Self::Polygon { corners } => {
                let mut is_inside = false;
                let mut from = corners[corners.len() - 1];

                for &to in corners {
                    if (from.y > y) != (to.y > y) {
                        let crossing = from.x + (to.x - from.x) * (y - from.y) / (to.y - from.y);

                        if x < crossing {
                            is_inside = !is_inside;
                        }
                    }

                    from = to;
                }

                is_inside
            }
        }
    }

    /// The columns and rows of a grid that this can be in.
    pub(super) fn bounds(&self, grid_width: usize, grid_height: usize) -> (Range<usize>, Range<usize>) {
        let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut top, mut bottom) = (f64::INFINITY, f64::NEG_INFINITY);

        let mut include = |x: f64, y: f64| {
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        };

        match self {
            Self::Ellipse { center, width, height } => {
                include(center.x - width / 2.0, center.y - height / 2.0);
                include(center.x + width / 2.0, center.y + height / 2.0);
            }

            Self::Polygon { corners } => {
                for corner in corners {
                    include(corner.x, corner.y);
                }
            }
        }

        (pixels_between(left, right, grid_width), pixels_between(top, bottom, grid_height))
    }
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "numbers outside of the grid are clamped")]
fn pixels_between(start: f64, end: f64, len: usize) -> Range<usize> {
    Range {
        start: (start.floor() as usize).min(len),
        end: (end.ceil() as usize).saturating_add(1).min(len),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// How strongly waves are pulled back, before the color shift. Less than [`crate::CLEAR_MASS`] makes light slower, which
    /// bends it.
    pub mass: f32,

    /// How much of the waves' speed is lost in each step, for red, green and blue. 0 is clear. At 1, waves can't move at all,
    /// so they're reflected.
    pub absorption: [f32; 3],

    /// Added to every color to make the object visible.
    pub tint: u8,
}
impl Material {
    /// Nothing at all.
    pub const CLEAR: Self = Self {
        mass: CLEAR_MASS,
        absorption: [0.0; 3],
        tint: 0,
    };

    pub const GLASS: Self = Self {
        mass: 0.75,
        absorption: [0.0; 3],
        tint: 25,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon(corners: &[[f64; 2]]) -> Shape {
        Shape::Polygon {
            corners: corners.iter().map(|&[x, y]| Point { x, y }).collect(),
        }
    }

    /// A row of text for each row of pixels.
    fn draw(shape: &Shape) -> Vec<String> {
        let mut lines = Vec::new();

        for y in 0..6 {
            lines.push((0..8).map(|x| if shape.contains(f64::from(x), f64::from(y)) { '#' } else { '.' }).collect());
        }

        lines
    }

    #[test]
    fn shapes_contain_the_right_pixels() {
        let center = Point { x: 3.0, y: 3.0 };

        assert_eq!(
            draw(&Shape::circle(center, 2.0)),
            ["........", "........", "..###...", "..###...", "..###...", "........"]
        );
        assert_eq!(
            draw(&Shape::Ellipse { center, width: 7.0, height: 3.0 }),
            ["........", "........", ".#####..", "#######.", ".#####..", "........"]
        );
        assert_eq!(
            draw(&Shape::rectangle(center, 4.0, 2.0)),
            ["........", "........", ".####...", ".####...", "........", "........"]
        );
        assert_eq!(
            draw(&polygon(&[[0.0, 0.0], [6.0, 0.0], [0.0, 6.0]])),
            ["######..", "#####...", "####....", "###.....", "##......", "#......."]
        );

        // a notch from the top
        assert_eq!(
            draw(&polygon(&[[0.0, 0.0], [3.0, 3.0], [6.0, 0.0], [6.0, 5.0], [0.0, 5.0]])),
            ["........", "#....#..", "##..##..", "######..", "######..", "........"]
        );
    }

    #[test]
    fn bounds_stay_in_the_grid() {
        let bounds = |x, y, width, height| Shape::rectangle(Point { x, y }, width, height).bounds(100, 50);

        assert_eq!(bounds(-50.0, 1000.0, 10.0, 10.0), (Range::from(0..1), Range::from(50..50)));
        assert_eq!(bounds(50.0, 25.0, 1e300, 1e300), (Range::from(0..100), Range::from(0..50)));

        let (columns, rows) = bounds(50.0, 25.0, 10.0, 4.0);
        assert!(columns.start <= 45 && columns.end >= 55 && columns.iter().len() < 15, "{columns:?}");
        assert!(rows.start <= 23 && rows.end >= 27 && rows.iter().len() < 9, "{rows:?}");
    }
}
