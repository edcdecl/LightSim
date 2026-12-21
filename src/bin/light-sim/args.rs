//! Command line parsing.

use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use light_sim::{CLEAR_MASS, DEFAULT_SETTINGS, Edge, Light, Material, Object, Point, Scene, SceneError, Settings, Size};

use crate::object_spec::{self, ObjectSpec};
use crate::output::spec::{self, Output, Stream};

/// Waves with shorter periods than this are too fast for the grid to carry.
const MIN_LIGHT_PERIOD: f64 = 4.0;

/// More outputs than this are probably a mistake, for example in a script that builds the command.
const MAX_EXPECTED_OUTPUTS: usize = 16;

/// Waves grow without limit when anything is heavier than this.
const MAX_MASS: f32 = 2.0;

/// Simulates light as waves passing through a glass disc.
#[derive(Debug, Parser)]
pub struct Args {
    /// Where to write frames, as [FORMAT[,KEY=VALUE]...:]TARGET
    #[arg(short, long = "output", value_name = "OUTPUT", required_unless_present = "dump_schedule", long_help = spec::HELP)]
    pub outputs: Vec<Output>,

    /// Print lines like "frame=420 fps=390 time=1077" to stderr, with the time in milliseconds. SECONDS is the time
    /// between lines, or 0 for every frame [default: 0.5]
    #[arg(
        long,
        value_name = "SECONDS",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "0.5",
        value_parser = parse_interval
    )]
    pub status: Option<Duration>,

    /// Size of the image in pixels. A single number makes it square
    #[arg(long, value_name = "WIDTHxHEIGHT", default_value = "800", value_parser = parse_size)]
    pub size: Size,

    /// Number of frames to write [default: keep going until stopped]
    #[arg(long)]
    pub frames: Option<NonZeroU64>,

    /// Simulation steps per frame. Frame N shows the light after (N + 1) * BATCH steps
    #[arg(long, default_value = "16")]
    pub batch: NonZeroU32,

    /// Simulation threads [default: one per physical core]
    #[arg(long)]
    pub threads: Option<NonZeroUsize>,

    /// Where light comes from, in pixels from the top left corner: a point, or a line that shines to both sides. Can be given more
    /// than once [default: a line at the top left]
    #[arg(
        long = "light",
        value_name = "X/Y[/X/Y]",
        allow_hyphen_values = true,
        value_parser = parse_light
    )]
    pub lights: Vec<Light>,

    /// Number of steps the light stays on for
    #[arg(long, default_value_t = DEFAULT_SETTINGS.light_steps)]
    pub light_steps: u32,

    /// Steps per cycle of the light's wave
    #[arg(long, default_value_t = DEFAULT_SETTINGS.light_period, value_parser = positive::<f64>)]
    pub light_period: f64,

    /// How much light each step adds to the image
    #[arg(long, default_value_t = DEFAULT_SETTINGS.exposure, value_parser = positive::<f32>)]
    pub exposure: f32,

    /// Something for the light to shine on, as SHAPE[,KEY=VALUE]... [default: a glass disc in the middle]
    #[arg(long = "object", value_name = "OBJECT", long_help = object_spec::HELP)]
    pub objects: Vec<ObjectSpec>,

    /// Mass of the glass, where clear areas are 1. The further from 1, the more it bends light
    #[arg(long, default_value_t = Material::GLASS.mass, value_parser = positive::<f32>)]
    pub glass_mass: f32,

    /// Brightness added inside the glass to make it visible, from 0 to 255
    #[arg(long, default_value_t = Material::GLASS.tint)]
    pub glass_tint: u8,

    /// Added to the mass for each color, so that glass bends them differently
    #[arg(
        long,
        value_name = "RED,GREEN,BLUE",
        default_value = "0.06,0,-0.06",
        allow_hyphen_values = true,
        value_parser = parse_color_shifts
    )]
    pub color_shifts: [f32; 3],

    /// What happens to light at the edges of the picture
    #[arg(long, value_enum, default_value_t = DEFAULT_SETTINGS.edge)]
    pub edge: Edge,

    /// Instead of simulating, draw how the threads split up the work of one frame into this PNG file, and quit. Each thread has a
    /// strip, with a row of pixels for each row of the picture that it works on, and time goes from left to right. Where a
    /// row moves, it has the color of its step, and where it accelerates, a darker one. White columns are where threads wait
    /// for each other. Gray rows belong to the thread, blue ones are copies of its neighbors' rows
    #[arg(long, value_name = "FILE")]
    pub dump_schedule: Option<PathBuf>,

    /// Save the simulation into this file when the run ends, also after Ctrl-C or when an output is closed, to continue it later
    /// with --sim-resume. A second Ctrl-C quits without saving
    #[arg(long, value_name = "FILE")]
    pub sim_save: Option<PathBuf>,

    /// Continue a simulation that was saved with --sim-save. Give the same options as before, because the scene isn't saved.
    /// The size has to be the same, and frame numbers continue where it stopped. It can be saved to the same file again
    #[arg(long, value_name = "FILE")]
    pub sim_resume: Option<PathBuf>,
}
impl Args {
    pub fn as_settings(&self) -> Settings {
        Settings {
            light_steps: self.light_steps,
            light_period: self.light_period,
            exposure: self.exposure,
            color_shifts: self.color_shifts,
            edge: self.edge,
        }
    }

    /// What the material called glass is made of.
    fn glass(&self) -> Material {
        Material {
            mass: self.glass_mass,
            absorption: [0.0; 3],
            tint: self.glass_tint,
        }
    }

    /// Checks the rules that involve more than one option, and works out the scene that they describe.
    fn validate(&self) -> Result<Scene, ArgsError> {
        let mut masses = vec![("clear areas".to_owned(), CLEAR_MASS), ("glass".to_owned(), self.glass_mass)];

        let mut objects: Vec<Object> = Vec::new();

        for (number, spec) in (1..).zip(&self.objects) {
            match spec.to_object(self.glass()) {
                Some(object) => {
                    masses.push((format!("object {number}"), object.material.mass));
                    objects.push(object);
                }

                None if self.objects.len() > 1 => return Err(ArgsError::NoneAndObjects),
                None => {}
            }
        }

        for (area, mass) in masses {
            for (color, shift) in ["red", "green", "blue"].into_iter().zip(self.color_shifts) {
                let shifted = mass + shift;

                if shifted <= 0.0 || shifted > MAX_MASS {
                    return Err(ArgsError::InvalidMass {
                        area,
                        color,
                        mass: shifted,
                    });
                }
            }
        }

        if self.outputs.iter().filter(|output| output.target.stream() == Some(&Stream::Stdout)).count() > 1 {
            return Err(ArgsError::MultipleStdout);
        }

        if !self.edge.is_supported() {
            return Err(ArgsError::UnsupportedEdge);
        }

        if self.objects.is_empty() {
            objects.extend(Object::default_for(self.size, self.glass()));
        }

        let mut lights = self.lights.clone();

        if lights.is_empty() {
            lights.push(Light::default_for(self.size));
        }

        Ok(Scene::new(self.size, &objects, &lights)?)
    }
}

/// Options that don't work together.
#[derive(Debug, PartialEq, thiserror::Error)]
enum ArgsError {
    #[error("the mass of {area} for {color} is {mass}, but it must be above 0 and at most {MAX_MASS}")]
    InvalidMass {
        area: String,
        color: &'static str,
        mass: f32,
    },

    #[error("only one output can go to stdout")]
    MultipleStdout,

    #[error("--object none can't be used together with other objects")]
    NoneAndObjects,

    #[error("this --edge doesn't work yet, only classic and reflect do")]
    UnsupportedEdge,

    #[error(transparent)]
    Scene(#[from] SceneError),
}

/// An option's value that isn't allowed.
#[derive(Debug, PartialEq, thiserror::Error)]
enum ValueError {
    #[error("must be a width and height like 1920x1080, or one number above 0")]
    InvalidSize,

    #[error("must be a number of seconds, at least 0")]
    InvalidInterval,

    #[error("must be a number above 0")]
    NotPositive,

    #[error("must be X/Y for a point, or X/Y/X/Y for a line")]
    InvalidLight,

    #[error("must be three numbers separated by commas")]
    InvalidColorShifts,
}

fn parse_size(text: &str) -> Result<Size, ValueError> {
    let side = |text: &str| text.parse().map_err(|_| ValueError::InvalidSize);

    match text.split_once(['x', 'X']) {
        Some((width, height)) => Ok(Size::new(side(width)?, side(height)?)),

        None => side(text).map(Size::square),
    }
}

fn parse_interval(text: &str) -> Result<Duration, ValueError> {
    if let Ok(seconds) = text.parse()
        && let Ok(interval) = Duration::try_from_secs_f64(seconds)
    {
        Ok(interval)
    } else {
        Err(ValueError::InvalidInterval)
    }
}

fn parse_light(text: &str) -> Result<Light, ValueError> {
    let mut numbers = Vec::new();

    for number in text.split('/') {
        match number.parse::<f64>() {
            Ok(number) if number.is_finite() => numbers.push(number),
            _ => return Err(ValueError::InvalidLight),
        }
    }

    match numbers[..] {
        [x, y] => Ok(Light::point(Point { x, y })),

        [from_x, from_y, to_x, to_y] => Ok(Light {
            from: Point { x: from_x, y: from_y },
            to: Point { x: to_x, y: to_y },
        }),

        _ => Err(ValueError::InvalidLight),
    }
}

fn positive<T: FromStr + PartialOrd + Default + Into<f64> + Copy>(text: &str) -> Result<T, ValueError> {
    match text.parse::<T>() {
        Ok(value) if value > T::default() && value.into().is_finite() => Ok(value),
        _ => Err(ValueError::NotPositive),
    }
}

fn parse_color_shifts(text: &str) -> Result<[f32; 3], ValueError> {
    let mut shifts = [0.0; 3];
    let mut parts = text.split(',');

    for shift in &mut shifts {
        let part = parts.next().ok_or(ValueError::InvalidColorShifts)?;

        *shift = match part.trim().parse::<f32>() {
            Ok(value) if value.is_finite() => value,
            _ => return Err(ValueError::InvalidColorShifts),
        };
    }

    if parts.next().is_some() {
        return Err(ValueError::InvalidColorShifts);
    }

    Ok(shifts)
}

/// Parses the command line and works out the scene, or exits with a message if there's a problem with it.
pub fn parse() -> (Args, Scene) {
    let args = Args::parse();

    let scene = match args.validate() {
        Ok(scene) => scene,
        Err(error) => Args::command().error(ErrorKind::ValueValidation, error).exit(),
    };

    if args.light_period < MIN_LIGHT_PERIOD {
        eprintln!(
            "warning: with a light period under {MIN_LIGHT_PERIOD} steps, the light will barely leave its source"
        );
    }

    if args.outputs.len() > MAX_EXPECTED_OUTPUTS {
        eprintln!(
            "warning: there are {} outputs; each has its own thread, and the slowest one holds up the rest",
            args.outputs.len()
        );
    }

    (args, scene)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This looks like it compares the defaults with themselves, but each check can fail:
    /// - clap only finds mistakes in the option definitions, such as two sharing a name, when the program runs.
    /// - The default settings have to pass our own validation.
    /// - The default for `--color-shifts` is written separately as text, so it can drift from `DEFAULT_SETTINGS`.
    ///   `as_settings` could also mix up fields, since several have the same type.
    #[test]
    fn arguments_are_consistent() {
        Args::command().debug_assert();

        let args = Args::parse_from(["light-sim", "-o", "-"]);

        args.validate().unwrap();

        assert_eq!(args.as_settings(), DEFAULT_SETTINGS);
        assert_eq!(args.glass(), Material::GLASS);
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("800"), Ok(Size::from_u32(800, 800)));
        assert_eq!(parse_size("1920x1080"), Ok(Size::from_u32(1920, 1080)));
        assert_eq!(parse_size("1X2"), Ok(Size::from_u32(1, 2)));

        for text in ["", "x", "0", "800x", "x600", "0x600", "800x0", "1x2x3", "-1", "800 x 600"] {
            assert_eq!(parse_size(text), Err(ValueError::InvalidSize), "{text}");
        }
    }

    #[test]
    fn status() {
        let interval = |arguments: &[&str]| {
            Args::try_parse_from(["light-sim", "-o", "-"].iter().chain(arguments))
                .map(|args| args.status.map(|interval| interval.as_millis()))
                .ok()
        };

        assert_eq!(interval(&[]), Some(None));
        assert_eq!(interval(&["--status"]), Some(Some(500)));
        assert_eq!(interval(&["--status=0"]), Some(Some(0)));
        assert_eq!(interval(&["--status=1.5"]), Some(Some(1500)));

        // the interval needs an equals sign, so that this can't be taken for one
        assert_eq!(interval(&["--status", "--size", "8"]), Some(Some(500)));

        for value in ["-1", "nan", "inf", "fast", ""] {
            assert_eq!(interval(&[&format!("--status={value}")]), None, "{value}");
        }
    }

    #[test]
    fn lights() {
        let [a, b] = [[1.0, -2.5], [3.0, 4.0]].map(|[x, y]| Point { x, y });

        assert_eq!(parse_light("1/-2.5"), Ok(Light::point(a)));
        assert_eq!(parse_light("1/-2.5/3/4"), Ok(Light { from: a, to: b }));

        for text in ["", "1", "1/2/3", "1/2/3/4/5", "1/", "1/nan", "1,2"] {
            assert_eq!(parse_light(text), Err(ValueError::InvalidLight), "{text}");
        }

        let args = Args::parse_from(["light-sim", "-o", "-", "--light", "-5/5/5/5", "--light", "900/5"]);
        assert_eq!(args.lights.len(), 2);
        assert_eq!(args.validate().unwrap_err(), ArgsError::Scene(SceneError::NoLight(2)));
    }

    #[test]
    fn objects() {
        let validate = |arguments: &[&str]| {
            Args::try_parse_from(["light-sim", "-o", "-"].iter().chain(arguments)).unwrap().validate()
        };

        let circle = "circle,x=100,y=100,radius=10";
        let heavy = format!("{circle},mass=1.95");

        assert!(validate(&["--object", circle]).is_ok());
        assert!(validate(&["--object", "none"]).is_ok());

        let error = validate(&["--object", circle, "--object", "none"]).unwrap_err();
        assert_eq!(error, ArgsError::NoneAndObjects);

        let mirror = format!("{circle},material=mirror");
        let error = validate(&["--object", circle, "--object", &mirror]).unwrap_err();
        assert_eq!(error, ArgsError::Scene(SceneError::Overlap { first: 1, second: 2 }));

        let error = validate(&["--object", circle, "--size", "50"]).unwrap_err();
        assert_eq!(error, ArgsError::Scene(SceneError::Nothing(1)));

        // this is only too much together with the color shift
        let error = validate(&["--object", circle, "--object", &heavy]).unwrap_err();
        assert!(matches!(error, ArgsError::InvalidMass { area, color: "red", .. } if area == "object 2"));
    }

    #[test]
    fn rejected_settings() {
        for arguments in [
            vec!["--color-shifts", "-1,0,0"],
            vec!["--glass-mass", "1.95"],
            vec!["-o", "ppm:-"],
            vec!["-o", "tar:png:-"],
        ] {
            let args = Args::try_parse_from(["light-sim", "-o", "-"].into_iter().chain(arguments.clone())).unwrap();
            assert!(args.validate().is_err(), "{arguments:?}");
        }

        for arguments in [
            ["--size", "0"],
            ["--frames", "0"],
            ["--exposure", "nan"],
            ["--light-period", "inf"],
            ["--glass-tint", "256"],
            ["--color-shifts", "1,2"],
            ["--color-shifts", "0,0,0,0"],
            ["--color-shifts", "0,nan,0"],
        ] {
            assert!(
                Args::try_parse_from(["light-sim", "-o", "-"].into_iter().chain(arguments)).is_err(),
                "{arguments:?}"
            );
        }
    }
}
