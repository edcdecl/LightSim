//! Parsing of `--object`, as `SHAPE[,KEY=VALUE]...` or `none`.

use std::str::FromStr;

use light_sim::{Material, Object, Point, Shape};

pub const HELP: &str = "\
Something for the light to shine on, as SHAPE[,KEY=VALUE]... Can be given more than once. Without this, there's a glass
disc in the middle, and --object none leaves it out.

Shapes, in pixels from the top left corner. x and y are always the center:
  circle     x, y, radius
  ellipse    x, y, width, height
  rectangle  x, y, width, height
  polygon    points=X/Y/X/Y/... with at least three corners

Materials:
  material=glass|mirror|black (default: glass, with --glass-mass and --glass-tint)

  These change the material:
  mass       how much light is slowed down and bent, where 1 isn't at all and 0.75 is glass
  absorb     how much light is swallowed in each step, from 0 to 1, or RED/GREEN/BLUE for each color
  tint       brightness added to make the object visible, a whole number from 0 to 255

Examples:
  --object circle,x=400,y=400,radius=200
  --object rectangle,x=400,y=700,width=600,height=20,material=mirror
  --object polygon,points=400/300/600/650/200/650,mass=0.7
  --object circle,x=400,y=400,radius=100,absorb=0/0.02/0.02";

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum ObjectError {
    #[error("unknown shape '{0}' (expected circle, ellipse, rectangle, polygon or none)")]
    UnknownShape(String),

    #[error("unknown material '{0}' (expected glass, mirror or black)")]
    UnknownMaterial(String),

    #[error("'{0}' should be KEY=VALUE")]
    MalformedOption(String),

    #[error("{shape} has no option '{key}'")]
    UnknownOption { shape: String, key: String },

    #[error("{0} is given more than once")]
    RepeatedOption(String),

    #[error("{shape} needs {key}")]
    MissingOption { shape: String, key: &'static str },

    #[error("{key} must be {expected}, not '{value}'")]
    InvalidValue {
        key: &'static str,
        expected: &'static str,
        value: String,
    },
}

/// One `--object`.
#[derive(Clone, Debug, PartialEq)]
pub enum ObjectSpec {
    /// Leaves out the default object.
    None,

    Object { shape: Shape, material: MaterialSpec },
}
impl ObjectSpec {
    /// `glass` is what the material of that name is made of.
    pub fn to_object(&self, glass: Material) -> Option<Object> {
        match self {
            Self::None => None,

            Self::Object { shape, material } => Some(Object {
                shape: shape.clone(),
                material: material.to_material(glass),
            }),
        }
    }
}
impl FromStr for ObjectSpec {
    type Err = ObjectError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut options = Options::parse(text)?;

        let shape = match options.shape {
            "none" => {
                options.finish()?;
                return Ok(Self::None);
            }

            "circle" => Shape::circle(options.center()?, options.length("radius")?),

            "ellipse" => Shape::Ellipse {
                center: options.center()?,
                width: options.length("width")?,
                height: options.length("height")?,
            },

            "rectangle" => {
                Shape::rectangle(options.center()?, options.length("width")?, options.length("height")?)
            }

            "polygon" => Shape::Polygon {
                corners: options.corners()?,
            },

            shape => return Err(ObjectError::UnknownShape(shape.to_owned())),
        };

        let material = options.material()?;
        options.finish()?;

        Ok(Self::Object { shape, material })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MaterialName {
    Glass,
    Mirror,
    Black,
}

/// A material with a name, and what's different about it.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialSpec {
    name: MaterialName,
    mass: Option<f32>,
    absorption: Option<[f32; 3]>,
    tint: Option<u8>,
}
impl MaterialSpec {
    fn to_material(&self, glass: Material) -> Material {
        let base = match self.name {
            MaterialName::Glass => glass,

            MaterialName::Mirror => Material {
                absorption: [1.0; 3],
                tint: glass.tint,
                ..Material::CLEAR
            },

            MaterialName::Black => Material {
                absorption: [0.1; 3],
                tint: glass.tint,
                ..Material::CLEAR
            },
        };

        Material {
            mass: self.mass.unwrap_or(base.mass),
            absorption: self.absorption.unwrap_or(base.absorption),
            tint: self.tint.unwrap_or(base.tint),
        }
    }
}

/// The options of an object that haven't been used yet.
struct Options<'a> {
    shape: &'a str,
    values: Vec<(&'a str, &'a str)>,
}
impl<'a> Options<'a> {
    fn parse(text: &'a str) -> Result<Self, ObjectError> {
        let mut parts = text.split(',');
        let shape = parts.next().unwrap_or_default();

        let mut values = Vec::new();

        for part in parts {
            let Some((key, value)) = part.split_once('=') else {
                return Err(ObjectError::MalformedOption(part.to_owned()));
            };

            if values.iter().any(|&(other, _)| other == key) {
                return Err(ObjectError::RepeatedOption(key.to_owned()));
            }

            values.push((key, value));
        }

        Ok(Self { shape, values })
    }

    /// Fails if there are options that nothing has asked for.
    fn finish(&self) -> Result<(), ObjectError> {
        match self.values.first() {
            Some((key, _)) => Err(ObjectError::UnknownOption {
                shape: self.shape.to_owned(),
                key: (*key).to_owned(),
            }),

            None => Ok(()),
        }
    }

    fn take(&mut self, key: &str) -> Option<&'a str> {
        let index = self.values.iter().position(|&(other, _)| other == key)?;

        Some(self.values.swap_remove(index).1)
    }

    fn require(&mut self, key: &'static str) -> Result<&'a str, ObjectError> {
        self.take(key).ok_or_else(|| ObjectError::MissingOption {
            shape: self.shape.to_owned(),
            key,
        })
    }

    fn center(&mut self) -> Result<Point, ObjectError> {
        Ok(Point {
            x: self.position("x")?,
            y: self.position("y")?,
        })
    }

    fn position(&mut self, key: &'static str) -> Result<f64, ObjectError> {
        let value = self.require(key)?;

        match value.parse::<f64>() {
            Ok(position) if position.is_finite() => Ok(position),
            _ => Err(invalid(key, "a number", value)),
        }
    }

    fn length(&mut self, key: &'static str) -> Result<f64, ObjectError> {
        let value = self.require(key)?;

        match value.parse::<f64>() {
            Ok(length) if length > 0.0 && length.is_finite() => Ok(length),
            _ => Err(invalid(key, "a number above 0", value)),
        }
    }

    fn corners(&mut self) -> Result<Vec<Point>, ObjectError> {
        let value = self.require("points")?;
        let error = || invalid("points", "X/Y/X/Y/... with at least three corners", value);

        let mut numbers = Vec::new();

        for number in value.split('/') {
            match number.parse::<f64>() {
                Ok(number) if number.is_finite() => numbers.push(number),
                _ => return Err(error()),
            }
        }

        let (corners, rest) = numbers.as_chunks();

        if corners.len() < 3 || !rest.is_empty() {
            return Err(error());
        }

        Ok(corners.iter().map(|&[x, y]| Point { x, y }).collect())
    }

    fn material(&mut self) -> Result<MaterialSpec, ObjectError> {
        let name = match self.take("material") {
            Some("glass") | None => MaterialName::Glass,
            Some("mirror") => MaterialName::Mirror,
            Some("black") => MaterialName::Black,
            Some(name) => return Err(ObjectError::UnknownMaterial(name.to_owned())),
        };

        Ok(MaterialSpec {
            name,
            mass: self.mass()?,
            absorption: self.absorption()?,
            tint: self.tint()?,
        })
    }

    fn mass(&mut self) -> Result<Option<f32>, ObjectError> {
        let Some(value) = self.take("mass") else {
            return Ok(None);
        };

        match value.parse() {
            Ok(mass) if mass > 0.0 && mass <= 2.0 => Ok(Some(mass)),
            _ => Err(invalid("mass", "a number above 0 and at most 2", value)),
        }
    }

    fn tint(&mut self) -> Result<Option<u8>, ObjectError> {
        let Some(value) = self.take("tint") else {
            return Ok(None);
        };

        match value.parse() {
            Ok(tint) => Ok(Some(tint)),
            Err(_) => Err(invalid("tint", "a whole number from 0 to 255", value)),
        }
    }

    fn absorption(&mut self) -> Result<Option<[f32; 3]>, ObjectError> {
        let Some(value) = self.take("absorb") else {
            return Ok(None);
        };

        let mut numbers = Vec::new();

        for number in value.split('/') {
            match number.parse::<f32>() {
                Ok(number) if (0.0..=1.0).contains(&number) => numbers.push(number),
                _ => return Err(invalid("absorb", "from 0 to 1, or RED/GREEN/BLUE", value)),
            }
        }

        match numbers[..] {
            [all] => Ok(Some([all; 3])),
            [red, green, blue] => Ok(Some([red, green, blue])),
            _ => Err(invalid("absorb", "from 0 to 1, or RED/GREEN/BLUE", value)),
        }
    }
}

fn invalid(key: &'static str, expected: &'static str, value: &str) -> ObjectError {
    ObjectError::InvalidValue {
        key,
        expected,
        value: value.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLASS: Material = Material {
        mass: 0.75,
        absorption: [0.0; 3],
        tint: 25,
    };

    fn parse(text: &str) -> Object {
        text.parse::<ObjectSpec>().unwrap().to_object(GLASS).unwrap()
    }

    fn error(text: &str) -> String {
        text.parse::<ObjectSpec>().unwrap_err().to_string()
    }

    #[test]
    fn shapes() {
        let center = Point { x: 400.0, y: -1.5 };
        let corners = |corners: &[[f64; 2]]| Shape::Polygon {
            corners: corners.iter().map(|&[x, y]| Point { x, y }).collect(),
        };

        for (text, shape) in [
            (
                "circle,x=400,y=-1.5,radius=20",
                Shape::Ellipse { center, width: 40.0, height: 40.0 },
            ),
            (
                "ellipse,height=3,width=2,y=-1.5,x=400",
                Shape::Ellipse { center, width: 2.0, height: 3.0 },
            ),
            (
                "rectangle,x=400,y=-1.5,width=2,height=3",
                corners(&[[399.0, -3.0], [401.0, -3.0], [401.0, 0.0], [399.0, 0.0]]),
            ),
            (
                "polygon,points=400/-1.5/0/1/2/3",
                corners(&[[400.0, -1.5], [0.0, 1.0], [2.0, 3.0]]),
            ),
        ] {
            assert_eq!(parse(text), Object { shape, material: GLASS }, "{text}");
        }

        assert_eq!("none".parse(), Ok(ObjectSpec::None));
        assert_eq!(ObjectSpec::None.to_object(GLASS), None);
    }

    #[test]
    fn materials() {
        let material = |options: &str| parse(&format!("circle,x=0,y=0,radius=1{options}")).material;

        assert_eq!(material(",material=glass"), GLASS);
        assert_eq!(material(",mass=0.5,tint=0"), Material { mass: 0.5, tint: 0, ..GLASS });
        assert_eq!(material(",absorb=0.1"), Material { absorption: [0.1; 3], ..GLASS });
        assert_eq!(material(",absorb=0/0.5/1"), Material { absorption: [0.0, 0.5, 1.0], ..GLASS });

        let mirror = material(",material=mirror");
        assert_eq!((mirror.mass, mirror.absorption), (1.0, [1.0; 3]));
        assert_eq!(material(",material=mirror,tint=7"), Material { tint: 7, ..mirror });
    }

    #[test]
    fn errors() {
        for (text, message) in [
            ("", "unknown shape ''"),
            ("square,x=1", "unknown shape 'square'"),
            ("circle", "circle needs x"),
            ("circle,x=1,y=1", "circle needs radius"),
            ("circle,x=1,y=1,radius=1,width=1", "circle has no option 'width'"),
            ("none,x=1", "none has no option 'x'"),
            ("circle,x=1,x=2,y=1,radius=1", "x is given more than once"),
            ("circle,x=1,y,radius=1", "'y' should be KEY=VALUE"),
            ("circle,x=nan,y=1,radius=1", "x must be a number, not 'nan'"),
            ("circle,x=1,y=1,radius=0", "radius must be a number above 0, not '0'"),
            ("circle,x=1,y=1,radius=1,material=wood", "unknown material 'wood'"),
            ("circle,x=1,y=1,radius=1,mass=2.1", "mass must be"),
            ("circle,x=1,y=1,radius=1,tint=256", "tint must be"),
            ("circle,x=1,y=1,radius=1,absorb=1.1", "absorb must be"),
            ("circle,x=1,y=1,radius=1,absorb=0/0", "absorb must be"),
            ("polygon", "polygon needs points"),
            ("polygon,points=1/2/3/4", "points must be"),
            ("polygon,points=1/2/3/4/5/6/7", "points must be"),
            ("polygon,points=1/2/3/4/5/", "points must be"),
        ] {
            assert!(error(text).starts_with(message), "{text}: {}", error(text));
        }
    }

    #[test]
    fn examples_in_the_help_are_valid() {
        let mut examples = 0;

        for line in HELP.lines() {
            if let Some(object) = line.strip_prefix("  --object ") {
                object.parse::<ObjectSpec>().unwrap();
                examples += 1;
            }
        }

        assert_eq!(examples, 4);
    }
}
