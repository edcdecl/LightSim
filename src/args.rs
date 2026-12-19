//! Command line parsing.

#![expect(dead_code, reason = "parsed options aren't used until outputs are implemented")]

use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, ValueEnum};
use light_sim::{CLEAR_MASS, DEFAULT_SETTINGS, Settings};

const FORMATS: &str = "png, ppm, raw, progress";

/// Waves with shorter periods than this are too fast for the grid to carry.
const MIN_LIGHT_PERIOD: f64 = 4.0;

/// Waves grow without limit when anything is heavier than this.
const MAX_MASS: f32 = 2.0;

const OUTPUT_HELP: &str = "\
Where to write frames, as [FORMAT[,KEY=VALUE]...:]TARGET. Can be given more than once.

Formats:
  png       compression=none|fastest|fast|balanced|high (default: fast)
  ppm       uncompressed, with a small header on each frame
  raw       uncompressed 8-bit RGB with no headers
  progress  lines like \"frame=420 fps=390 time=1077\" instead of images, with time in milliseconds
            interval=SECONDS between lines, or 0 for every frame (default: 0.5)

Without a format, the target's extension decides, or ppm for stdout.

Targets:
  -                stdout
  out/{:05}.png    one file per frame (see below)
  anything else    one file or pipe that every frame is written to

File names:
  To write each frame to its own file, put the frame number in the path. These are replaced for every frame:

  {} or {frame}    frame number, starting from 0
  {time}           milliseconds from the start of the program to when the frame was drawn. Needs the frame number
                   in the path too, because frames can have the same time
  {{ and }}        plain { and }

  Add :0 and a number of digits to pad with zeros, as in {:05}, {frame:05} or {time:08}.

Examples:
  -o out/{:05}.png                       out/00042.png
  -o out/{frame:05}_{time:08}.png        out/00042_00000107.png
  -o png,compression=high:out/{}.png     out/42.png, compressed as much as possible
  -o ppm:-                               every frame to stdout, for piping into other programs
  -o progress:/dev/stderr                progress in the terminal";

/// Simulates light as waves passing through a glass disc.
#[derive(Debug, Parser)]
pub struct Args {
    /// Where to write frames, as [FORMAT[,KEY=VALUE]...:]TARGET
    #[arg(short, long = "output", value_name = "OUTPUT", required = true, long_help = OUTPUT_HELP)]
    pub outputs: Vec<Output>,

    /// Width and height of the image in pixels
    #[arg(long, default_value = "800")]
    pub size: NonZeroU32,

    /// Number of frames to write
    #[arg(long, default_value = "1500")]
    pub frames: NonZeroU64,

    /// Simulation steps per frame. Frame N shows the light after (N + 1) * BATCH steps
    #[arg(long, default_value = "16")]
    pub batch: NonZeroU32,

    /// Simulation threads [default: one per physical core]
    #[arg(long)]
    pub threads: Option<NonZeroUsize>,

    /// Number of steps the light stays on for
    #[arg(long, default_value_t = DEFAULT_SETTINGS.light_steps)]
    pub light_steps: u32,

    /// Steps per cycle of the light's wave
    #[arg(long, default_value_t = DEFAULT_SETTINGS.light_period, value_parser = positive::<f64>)]
    pub light_period: f64,

    /// How much light each step adds to the image
    #[arg(long, default_value_t = DEFAULT_SETTINGS.exposure, value_parser = positive::<f32>)]
    pub exposure: f32,

    /// Mass of the glass, where clear areas are 1. The further from 1, the more it bends light
    #[arg(long, default_value_t = DEFAULT_SETTINGS.glass_mass, value_parser = positive::<f32>)]
    pub glass_mass: f32,

    /// Brightness added inside the glass to make it visible, from 0 to 255
    #[arg(long, default_value_t = DEFAULT_SETTINGS.glass_tint, value_parser = parse_tint)]
    pub glass_tint: f32,

    /// Added to the mass for each color, so that glass bends them differently
    #[arg(
        long,
        value_name = "RED,GREEN,BLUE",
        default_value = "0.06,0,-0.06",
        allow_hyphen_values = true,
        value_parser = parse_color_shifts
    )]
    pub color_shifts: [f32; 3],
}
impl Args {
    pub fn as_settings(&self) -> Settings {
        Settings {
            light_steps: self.light_steps,
            light_period: self.light_period,
            exposure: self.exposure,
            glass_mass: self.glass_mass,
            glass_tint: self.glass_tint,
            color_shifts: self.color_shifts,
        }
    }

    /// Checks the rules that involve more than one option.
    fn validate(&self) -> Result<(), ArgsError> {
        for (area, mass) in [("clear", CLEAR_MASS), ("glass", self.glass_mass)] {
            for (color, shift) in ["red", "green", "blue"].into_iter().zip(self.color_shifts) {
                let shifted = mass + shift;

                if shifted <= 0.0 || shifted > MAX_MASS {
                    return Err(ArgsError::InvalidMass { area, color, mass: shifted, });
                }
            }
        }

        if self.outputs.iter().filter(|output| output.target == Target::Stdout).count() > 1 {
            return Err(ArgsError::MultipleStdout);
        }

        Ok(())
    }
}

/// Options that don't work together.
#[derive(Debug, PartialEq, thiserror::Error)]
enum ArgsError {
    #[error("the mass of {area} areas for {color} is {mass}, but it must be above 0 and at most {MAX_MASS}")]
    InvalidMass {
        area: &'static str,
        color: &'static str,
        mass: f32,
    },

    #[error("only one output can go to stdout")]
    MultipleStdout,
}

/// An option's value that isn't allowed.
#[derive(Debug, PartialEq, thiserror::Error)]
enum ValueError {
    #[error("must be a number above 0")]
    NotPositive,

    #[error("must be a number from 0 to 255")]
    InvalidTint,

    #[error("must be three numbers separated by commas")]
    InvalidColorShifts,
}

fn positive<T: FromStr + PartialOrd + Default + Into<f64> + Copy>(text: &str) -> Result<T, ValueError> {
    text.parse()
        .ok()
        .filter(|&value: &T| value > T::default() && value.into().is_finite())
        .ok_or(ValueError::NotPositive)
}

fn parse_tint(text: &str) -> Result<f32, ValueError> {
    text.parse()
        .ok()
        .filter(|tint| (0.0..=255.0).contains(tint))
        .ok_or(ValueError::InvalidTint)
}

fn parse_color_shifts(text: &str) -> Result<[f32; 3], ValueError> {
    text.split(',')
        .map(|shift| shift.trim().parse().ok().filter(|shift: &f32| shift.is_finite()))
        .collect::<Option<Vec<_>>>()
        .and_then(|shifts| shifts.try_into().ok())
        .ok_or(ValueError::InvalidColorShifts)
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum OutputError {
    #[error("unknown format '{0}' (expected one of: {FORMATS})")]
    UnknownFormat(String),

    #[error("can't tell the format of '{0}' from its extension; put one of these and a colon in front: {FORMATS}")]
    NoFormat(String),

    #[error("{format} has no option '{key}'")]
    UnknownOption { format: &'static str, key: String },

    #[error("'{0}' should be KEY=VALUE")]
    MalformedOption(String),

    #[error("'{value}' isn't a valid value for {key}")]
    InvalidValue { key: String, value: String },

    #[error("the target is empty")]
    EmptyTarget,

    #[error("'{{{0}}}' isn't a valid placeholder (use {{}}, {{:05}}, {{frame:05}} or {{time:08}})")]
    InvalidPlaceholder(String),

    #[error("unmatched brace in '{0}' (write {{{{ or }}}} for a plain brace)")]
    UnmatchedBrace(String),

    #[error("'{0}' needs the frame number as well, because frames can have the same time")]
    TimeWithoutFrame(String),

    #[error("progress can't be split into one file per frame")]
    ProgressFiles,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub format: Format,
    pub target: Target,
}
impl FromStr for Output {
    type Err = OutputError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (format, target) = match split_format(text) {
            Some((format, target)) => (Some(Format::parse(format)?), target),
            None => (None, text),
        };

        let format = match format {
            Some(format) => format,
            None if target == "-" => Format::Ppm,
            None => Path::new(target)
                .extension()
                .and_then(|extension| Format::from_name(extension.to_str()?))
                .ok_or_else(|| OutputError::NoFormat(target.to_owned()))?,
        };

        let target = target.parse()?;

        if matches!((&format, &target), (Format::Progress { .. }, Target::Files(_))) {
            return Err(OutputError::ProgressFiles);
        }

        Ok(Self { format, target })
    }
}

/// Splits off the format if there is one. Text before the first colon that can't be a format name is part of the
/// path, and so is a single letter, because that's a Windows drive.
fn split_format(text: &str) -> Option<(&str, &str)> {
    let (format, target) = text.split_once(':')?;
    let name = format.split(',').next()?;

    (name.len() > 1 && name.chars().all(|c| c.is_ascii_alphanumeric())).then_some((format, target))
}

/// No name can be a single letter, because `split_format` takes those as Windows drives.
#[derive(Clone, Debug, PartialEq)]
pub enum Format {
    Png { compression: Compression },
    Ppm,
    Raw,

    /// Text about each frame instead of its pixels.
    Progress { interval: Duration },
}
impl Format {
    /// The format with default options.
    fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png {
                compression: Compression::Fast,
            }),
            "ppm" => Some(Self::Ppm),
            "raw" => Some(Self::Raw),
            "progress" => Some(Self::Progress {
                interval: Duration::from_millis(500),
            }),
            _ => None,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Png { .. } => "png",
            Self::Ppm => "ppm",
            Self::Raw => "raw",
            Self::Progress { .. } => "progress",
        }
    }

    /// Parses `NAME[,KEY=VALUE]...`.
    fn parse(text: &str) -> Result<Self, OutputError> {
        let mut parts = text.split(',');
        let name = parts.next().unwrap_or_default();
        let mut format = Self::from_name(name).ok_or_else(|| OutputError::UnknownFormat(name.to_owned()))?;

        for option in parts {
            let (key, value) = option
                .split_once('=')
                .ok_or_else(|| OutputError::MalformedOption(option.to_owned()))?;

            format.set_option(key, value)?;
        }

        Ok(format)
    }

    fn set_option(&mut self, key: &str, value: &str) -> Result<(), OutputError> {
        let invalid = || OutputError::InvalidValue {
            key: key.to_owned(),
            value: value.to_owned(),
        };

        match (&mut *self, key) {
            (Self::Png { compression }, "compression") => {
                *compression = Compression::from_str(value, true).map_err(|_| invalid())?;
            }

            (Self::Progress { interval }, "interval") => {
                *interval = value
                    .parse()
                    .ok()
                    .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
                    .ok_or_else(invalid)?;
            }

            _ => {
                return Err(OutputError::UnknownOption {
                    format: self.name(),
                    key: key.to_owned(),
                });
            }
        }

        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum Compression {
    None,
    Fastest,
    Fast,
    Balanced,
    High,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Stdout,

    /// One file or pipe that every frame is written to.
    Stream(PathBuf),

    /// A separate file for each frame.
    Files(PathTemplate),
}
impl FromStr for Target {
    type Err = OutputError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "" => Err(OutputError::EmptyTarget),
            "-" => Ok(Self::Stdout),
            _ => {
                let template: PathTemplate = text.parse()?;

                Ok(match template.0.as_slice() {
                    [PathPart::Text(path)] => Self::Stream(path.into()),
                    parts if !parts.iter().any(|part| matches!(part, PathPart::Frame { .. })) => {
                        return Err(OutputError::TimeWithoutFrame(text.to_owned()));
                    }
                    _ => Self::Files(template),
                })
            }
        }
    }
}

/// A path with the frame number in it. Neighboring text is always joined into one part.
#[derive(Clone, Debug, PartialEq)]
pub struct PathTemplate(Vec<PathPart>);

#[derive(Clone, Debug, PartialEq)]
pub enum PathPart {
    Text(String),

    /// The frame number, padded with zeros to at least this many digits.
    Frame { digits: u8 },

    /// When the frame was drawn, in milliseconds since the start, padded the same way.
    Time { digits: u8 },
}

impl PathTemplate {
    pub fn path(&self, frame: u64, time: Duration) -> PathBuf {
        let pad = |number: u128, digits: u8| format!("{number:0digits$}", digits = usize::from(digits));

        self.0
            .iter()
            .map(|part| match part {
                PathPart::Text(text) => text.clone(),
                PathPart::Frame { digits } => pad(frame.into(), *digits),
                PathPart::Time { digits } => pad(time.as_millis(), *digits),
            })
            .collect::<String>()
            .into()
    }
}
impl FromStr for PathTemplate {
    type Err = OutputError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let unmatched = || OutputError::UnmatchedBrace(text.to_owned());

        let mut parts = Vec::new();
        let mut plain = String::new();
        let mut rest = text;

        while let Some(brace) = rest.find(['{', '}']) {
            plain.push_str(&rest[..brace]);
            rest = &rest[brace..];

            if let Some(after) = rest.strip_prefix("{{") {
                plain.push('{');
                rest = after;
            } else if let Some(after) = rest.strip_prefix("}}") {
                plain.push('}');
                rest = after;
            } else {
                let (placeholder, after) = rest
                    .strip_prefix('{')
                    .and_then(|rest| rest.split_once('}'))
                    .ok_or_else(unmatched)?;

                if !plain.is_empty() {
                    parts.push(PathPart::Text(std::mem::take(&mut plain)));
                }

                parts.push(
                    parse_placeholder(placeholder)
                        .ok_or_else(|| OutputError::InvalidPlaceholder(placeholder.to_owned()))?,
                );

                rest = after;
            }
        }

        plain.push_str(rest);

        if !plain.is_empty() {
            parts.push(PathPart::Text(plain));
        }

        Ok(Self(parts))
    }
}

/// Parses what's between the braces: `frame`, `time` or nothing, then optionally `:0` and a digit count.
fn parse_placeholder(text: &str) -> Option<PathPart> {
    let (name, digits) = match text.split_once(':') {
        Some((name, padding)) => {
            let digits = padding.strip_prefix('0')?;

            if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }

            (name, digits.parse().ok()?)
        }
        None => (text, 0),
    };

    match name {
        "" | "frame" => Some(PathPart::Frame { digits }),
        "time" => Some(PathPart::Time { digits }),
        _ => None,
    }
}

/// Parses the command line, or exits with a message if there's a problem with it.
pub fn parse() -> Args {
    let args = Args::parse();

    if let Err(error) = args.validate() {
        Args::command().error(ErrorKind::ValueValidation, error).exit();
    }

    if args.light_period < MIN_LIGHT_PERIOD {
        eprintln!(
            "warning: with a light period under {MIN_LIGHT_PERIOD} steps, the light will barely leave its source"
        );
    }

    args
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST_PNG: Format = Format::Png {
        compression: Compression::Fast,
    };

    fn parse(text: &str) -> Result<Output, OutputError> {
        text.parse()
    }

    /// The format, and the path of frame 7, drawn after 1.234 seconds.
    fn files(text: &str) -> (Format, String) {
        let output = parse(text).unwrap();
        let Target::Files(template) = output.target else {
            panic!("{text} isn't one file per frame");
        };

        (output.format, template.path(7, Duration::from_millis(1234)).to_str().unwrap().to_owned())
    }

    fn stream(format: Format, path: &str) -> Output {
        Output {
            format,
            target: Target::Stream(path.into()),
        }
    }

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
    }

    #[test]
    fn format_names() {
        for name in FORMATS.split(", ") {
            assert!(name.len() > 1, "{name} would be taken as a Windows drive");
            assert_eq!(Format::from_name(name).unwrap().name(), name);
        }
    }

    #[test]
    fn format_comes_from_extension() {
        assert_eq!(files("out/{:05}.png"), (FAST_PNG, "out/00007.png".to_owned()));
        assert_eq!(files("out/{:05}.PPM"), (Format::Ppm, "out/00007.PPM".to_owned()));
        assert_eq!(parse("video.raw"), Ok(stream(Format::Raw, "video.raw")));
        assert_eq!(parse("/dev/null"), Err(OutputError::NoFormat("/dev/null".to_owned())));
    }

    #[test]
    fn explicit_format_overrides_extension() {
        assert_eq!(parse("png:image.ppm"), Ok(stream(FAST_PNG, "image.ppm")));
        assert_eq!(parse("raw:/dev/null"), Ok(stream(Format::Raw, "/dev/null")));
        assert_eq!(parse("pgn:out.png"), Err(OutputError::UnknownFormat("pgn".to_owned())));
        assert_eq!(parse("./pgn:out.png"), Ok(stream(FAST_PNG, "./pgn:out.png")));
    }

    #[test]
    fn stdout() {
        for (text, format) in [("-", Format::Ppm), ("ppm:-", Format::Ppm), ("png:-", FAST_PNG)] {
            assert_eq!(parse(text), Ok(Output { format, target: Target::Stdout }));
        }
    }

    #[test]
    fn windows_drives() {
        assert_eq!(files(r"C:\out\{:05}.png"), (FAST_PNG, r"C:\out\00007.png".to_owned()));
        assert_eq!(files(r"raw:C:\out\{:05}.png"), (Format::Raw, r"C:\out\00007.png".to_owned()));
        assert_eq!(parse("c:image.png"), Ok(stream(FAST_PNG, "c:image.png")));
    }

    #[test]
    fn format_options() {
        let high = Format::Png {
            compression: Compression::High,
        };

        assert_eq!(parse("png,compression=high:a"), Ok(stream(high, "a")));
        assert!(matches!(parse("png,compression=11:a"), Err(OutputError::InvalidValue { .. })));
        assert!(matches!(parse("png,compression:a"), Err(OutputError::MalformedOption(_))));
        assert!(matches!(parse("png,size=2:a"), Err(OutputError::UnknownOption { .. })));
        assert!(matches!(parse("ppm,compression=high:a"), Err(OutputError::UnknownOption { .. })));
    }

    #[test]
    fn progress() {
        for (text, milliseconds) in [
            ("progress:log", 500),
            ("progress,interval=0:log", 0),
            ("progress,interval=1.5:log", 1500),
        ] {
            let interval = Duration::from_millis(milliseconds);
            assert_eq!(parse(text), Ok(stream(Format::Progress { interval }, "log")));
        }

        for value in ["-1", "nan", "inf", "fast", ""] {
            let text = format!("progress,interval={value}:log");
            assert!(matches!(parse(&text), Err(OutputError::InvalidValue { .. })), "{text}");
        }

        assert_eq!(parse("progress:{}.txt"), Err(OutputError::ProgressFiles));
    }

    #[test]
    fn placeholders() {
        for (text, path) in [
            ("{}.png", "7.png"),
            ("{frame}.png", "7.png"),
            ("{frame:03}.png", "007.png"),
            ("{{{}}}.png", "{7}.png"),
            ("{}/{:02}.png", "7/07.png"),
            ("{frame:03}_{time:08}.png", "007_00001234.png"),
            ("{time}-{}.png", "1234-7.png"),
        ] {
            assert_eq!(files(text).1, path);
        }

        assert_eq!(parse("{{a}}.png"), Ok(stream(FAST_PNG, "{a}.png")));

        for text in ["{batch}.png", "{:5}.png", "{:0}.png", "{:0+5}.png", "{:0999}.png"] {
            assert!(matches!(parse(text), Err(OutputError::InvalidPlaceholder(_))), "{text}");
        }

        for text in ["{.png", "}.png", "{:05.png"] {
            assert!(matches!(parse(text), Err(OutputError::UnmatchedBrace(_))), "{text}");
        }

        for text in ["{time}.png", "out/{time:08}.png"] {
            assert!(matches!(parse(text), Err(OutputError::TimeWithoutFrame(_))), "{text}");
        }

        assert_eq!(parse("png:"), Err(OutputError::EmptyTarget));
    }

    #[test]
    fn rejected_settings() {
        for arguments in [
            vec!["--color-shifts", "-1,0,0"],
            vec!["--glass-mass", "1.95"],
            vec!["-o", "ppm:-"],
        ] {
            let args = Args::try_parse_from(["light-sim", "-o", "-"].into_iter().chain(arguments.clone())).unwrap();
            assert!(args.validate().is_err(), "{arguments:?}");
        }

        for arguments in [
            ["--size", "0"],
            ["--exposure", "nan"],
            ["--light-period", "inf"],
            ["--glass-tint", "256"],
            ["--color-shifts", "1,2"],
        ] {
            assert!(
                Args::try_parse_from(["light-sim", "-o", "-"].into_iter().chain(arguments)).is_err(),
                "{arguments:?}"
            );
        }
    }
}
