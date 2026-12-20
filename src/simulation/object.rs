//! Things that are in the way of the light.

/// Something with a shape and a material.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub shape: Shape,
    pub material: Material,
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

    /// Added to every color to make the object visible, from 0 to 255.
    pub tint: f32,
}
