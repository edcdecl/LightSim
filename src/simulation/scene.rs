//! What every pixel is made of, and where the light is.

use std::ops::Range;

use super::object::{Material, Object, Point, Shape};
use super::settings::Size;

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum SceneError {
    #[error("objects {first} and {second} overlap, but they're made of different materials")]
    Overlap { first: usize, second: usize },

    #[error("object {0} doesn't cover any pixels of the picture")]
    Nothing(usize),

    #[error("there are too many different materials")]
    TooManyMaterials,
}

/// A grid with objects in it.
///
/// The light is laid out in the largest square that fits in the middle of the grid.
#[derive(Clone, Debug)]
pub struct Scene {
    pub(super) width: usize,
    pub(super) height: usize,

    /// The first one is for pixels without an object.
    pub(super) materials: Vec<Material>,

    /// For each pixel, which of the materials it's made of.
    pub(super) pixels: Box<[u16]>,

    /// The light source lies along a single row.
    pub(super) light_row: usize,
    pub(super) light_columns: Range<usize>,
}
impl Scene {
    /// Objects can overlap if they're made of the same material. Errors have the number of the object, starting from 1.
    ///
    /// # Errors
    ///
    /// Fails if objects with different materials overlap, or if one isn't in the picture.
    pub fn new(size: Size, objects: &[Object]) -> Result<Self, SceneError> {
        let mut scene = Self::empty(size);

        for index in 0..objects.len() {
            if !scene.add(index, objects)? {
                return Err(SceneError::Nothing(index + 1));
            }
        }

        Ok(scene)
    }

    /// A scene with a disc in the same square as the light.
    #[must_use]
    pub fn with_disc(size: Size, material: Material) -> Self {
        let mut scene = Self::empty(size);
        let (left, top, square) = scene.square();

        // the disc sits one pixel right of center
        let center = Point {
            x: to_f64(left + square / 2 + 1),
            y: to_f64(top + square / 2),
        };

        let disc = Object {
            shape: Shape::circle(center, to_f64(square / 4)),
            material,
        };

        // in very small grids, it doesn't cover anything, and that's fine
        let Ok(_) = scene.add(0, &[disc]) else {
            unreachable!("there's nothing else to overlap with");
        };

        scene
    }

    fn empty(size: Size) -> Self {
        let width = size.width.get() as usize;
        let height = size.height.get() as usize;

        let mut scene = Self {
            width,
            height,
            materials: vec![Material::CLEAR],
            pixels: vec![0; width * height].into(),
            light_row: 0,
            light_columns: 0..0,
        };

        let (left, top, square) = scene.square();
        let light_start = left + square / 5;

        // a sixth of the square, rounded to nearest, plus one
        let light_len = (square + 3) / 6 + 1;

        scene.light_row = top + square / 5;
        scene.light_columns = light_start..light_start + light_len;

        scene
    }

    /// Left, top and side of the largest square that fits in the middle of the grid.
    fn square(&self) -> (usize, usize, usize) {
        let side = self.width.min(self.height);

        ((self.width - side) / 2, (self.height - side) / 2, side)
    }

    /// Adds the object at this index, after the ones before it. Returns whether it covers any pixels.
    fn add(&mut self, index: usize, objects: &[Object]) -> Result<bool, SceneError> {
        let Object { shape, material } = &objects[index];

        let number = if let Some(number) = self.materials.iter().position(|other| other == material) {
            number
        } else {
            self.materials.push(*material);
            self.materials.len() - 1
        };

        let number = u16::try_from(number).map_err(|_| SceneError::TooManyMaterials)?;
        let (columns, rows) = shape.bounds(self.width, self.height);
        let mut covers_anything = false;

        for row in rows {
            for column in columns.clone() {
                let (x, y) = (to_f64(column), to_f64(row));

                if !shape.contains(x, y) {
                    continue;
                }

                let pixel = &mut self.pixels[row * self.width + column];

                if *pixel != 0 && *pixel != number {
                    let is_in_the_way =
                        |other: &Object| other.material != *material && other.shape.contains(x, y);

                    let first = objects[..index].iter().position(is_in_the_way).unwrap_or_default();

                    return Err(SceneError::Overlap {
                        first: first + 1,
                        second: index + 1,
                    });
                }

                *pixel = number;
                covers_anything = true;
            }
        }

        Ok(covers_anything)
    }
}

#[expect(clippy::cast_precision_loss, reason = "grids are never anywhere near that large")]
fn to_f64(pixels: usize) -> f64 {
    pixels as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        width: std::num::NonZeroU32::new(40).unwrap(),
        height: std::num::NonZeroU32::new(30).unwrap(),
    };

    const MIRROR: Material = Material {
        absorption: [1.0; 3],
        ..Material::CLEAR
    };

    fn rectangle(x: f64, y: f64, width: f64, height: f64, material: Material) -> Object {
        Object {
            shape: Shape::rectangle(Point { x, y }, width, height),
            material,
        }
    }

    /// How many pixels are made of something.
    fn covered(objects: &[Object]) -> usize {
        Scene::new(SIZE, objects).unwrap().pixels.iter().filter(|&&pixel| pixel != 0).count()
    }

    #[test]
    fn objects_cover_pixels() {
        let a = rectangle(10.0, 10.0, 4.0, 6.0, Material::GLASS);

        assert_eq!(covered(&[]), 0);
        assert_eq!(covered(std::slice::from_ref(&a)), 24);

        // only the part that's in the picture counts
        assert_eq!(covered(&[rectangle(0.0, 0.0, 4.0, 6.0, Material::GLASS)]), 2 * 3);
        assert_eq!(covered(&[rectangle(0.0, 0.0, 1000.0, 1000.0, Material::GLASS)]), 40 * 30);

        // half of this one is on top of the other
        let b = rectangle(12.0, 10.0, 4.0, 6.0, Material::GLASS);
        assert_eq!(covered(&[a.clone(), b]), 36);

        // neighbors don't overlap
        assert_eq!(covered(&[a, rectangle(14.0, 10.0, 4.0, 6.0, MIRROR)]), 48);
    }

    #[test]
    fn mistakes() {
        let glass = rectangle(10.0, 10.0, 4.0, 6.0, Material::GLASS);
        let more_glass = rectangle(30.0, 10.0, 4.0, 6.0, Material::GLASS);
        let mirror = rectangle(31.0, 10.0, 4.0, 6.0, MIRROR);

        let error = Scene::new(SIZE, &[glass.clone(), more_glass, mirror]).unwrap_err();
        assert_eq!(error, SceneError::Overlap { first: 2, second: 3 });

        let outside = rectangle(-10.0, 10.0, 4.0, 6.0, Material::GLASS);
        assert_eq!(Scene::new(SIZE, &[glass, outside]).unwrap_err(), SceneError::Nothing(2));
    }
}
