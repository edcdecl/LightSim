//! What every pixel is made of, and where the light is.

use std::range::Range;

use super::light::Light;
use super::object::{Material, Object};
use super::settings::Size;

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum SceneError {
    #[error("objects {first} and {second} overlap, but they're made of different materials")]
    Overlap { first: usize, second: usize },

    #[error("object {0} doesn't cover any pixels of the picture")]
    Nothing(usize),

    #[error("light {0} isn't in the picture")]
    NoLight(usize),

    #[error("there are too many different materials")]
    TooManyMaterials,
}

/// A grid with objects and lights in it.
#[derive(Clone, Debug)]
pub struct Scene {
    size: Size,

    /// The first one is for pixels without an object.
    pub(super) materials: Vec<Material>,

    /// For each pixel, which of the materials it's made of.
    pub(super) pixels: Box<[u16]>,

    /// For each row, the columns that light comes from.
    pub(super) lights: Vec<Vec<Range<usize>>>,
}
impl Scene {
    /// Creates a scene of this size, with these objects and lights. Objects can overlap if they're made of the same material.
    ///
    /// # Errors
    ///
    /// Fails if objects with different materials overlap, if an object doesn't cover any pixels, if a light isn't in the picture,
    /// or if there are too many different materials. Errors about an object or a light have its number, starting from 1.
    pub fn new(size: Size, objects: &[Object], lights: &[Light]) -> Result<Self, SceneError> {
        let mut scene = Self::empty(size);

        for index in 0..objects.len() {
            if !scene.add(index, objects)? {
                return Err(SceneError::Nothing(index + 1));
            }
        }

        for (index, light) in lights.iter().enumerate() {
            if !scene.add_light(light) {
                return Err(SceneError::NoLight(index + 1));
            }
        }

        Ok(scene)
    }

    /// The size of the grid.
    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    /// Width of the grid in pixels.
    pub(super) fn width(&self) -> usize {
        self.size.width.get() as usize
    }

    /// Height of the grid in pixels.
    pub(super) fn height(&self) -> usize {
        self.size.height.get() as usize
    }

    /// The scene that's used if nothing else is asked for.
    #[must_use]
    pub fn with_disc(size: Size, material: Material) -> Self {
        let disc = Object::default_for(size, material);

        let Ok(scene) = Self::new(size, disc.as_slice(), &[Light::default_for(size)]) else {
            unreachable!("there's only one object, and both are in the picture");
        };

        scene
    }

    fn empty(size: Size) -> Self {
        let width = size.width.get() as usize;
        let height = size.height.get() as usize;

        Self {
            size,
            materials: vec![Material::CLEAR],
            pixels: vec![0; width * height].into(),
            lights: vec![vec![]; height],
        }
    }

    /// Returns whether any of it is in the picture.
    fn add_light(&mut self, light: &Light) -> bool {
        let pixels = light.pixels(self.width(), self.height());

        for &(row, column) in &pixels {
            match self.lights[row].last_mut() {
                // pixels next to each other become one range
                Some(columns) if columns.end == column => columns.end += 1,
                _ => self.lights[row].push(Range { start: column, end: column + 1 }),
            }
        }

        !pixels.is_empty()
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
        let (columns, rows) = shape.bounds(self.width(), self.height());
        let mut covers_anything = false;

        for row in rows {
            for column in columns {
                let (x, y) = (to_f64(column), to_f64(row));

                if !shape.contains(x, y) {
                    continue;
                }

                let pixel = &mut self.pixels[row * self.width() + column];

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
pub(super) fn to_f64(pixels: usize) -> f64 {
    pixels as f64
}

#[cfg(test)]
mod tests {
    use super::super::object::{Point, Shape};
    use super::*;

    const SIZE: Size = Size::from_u32(40, 30);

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
        Scene::new(SIZE, objects, &[]).unwrap().pixels.iter().filter(|&&pixel| pixel != 0).count()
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

        let error = Scene::new(SIZE, &[glass.clone(), more_glass, mirror], &[]).unwrap_err();
        assert_eq!(error, SceneError::Overlap { first: 2, second: 3 });

        let outside = rectangle(-10.0, 10.0, 4.0, 6.0, Material::GLASS);
        assert_eq!(Scene::new(SIZE, &[glass, outside], &[]).unwrap_err(), SceneError::Nothing(2));

        let [inside, outside] = [10.0, 40.0].map(|x| Light::point(Point { x, y: 5.0 }));
        assert_eq!(Scene::new(SIZE, &[], &[inside, outside]).unwrap_err(), SceneError::NoLight(2));
    }
}
