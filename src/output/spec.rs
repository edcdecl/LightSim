//! Parsing of `-o`, as `[FORMAT[,KEY=VALUE]...:]TARGET`.

#![expect(dead_code, reason = "parsed outputs aren't used until the writers are implemented")]

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use strum::VariantNames;

use super::format::{ImageFormat, ImageFormatName, OptionError, PpmFormat};

/// Every name that can come before the target.
const FORMAT_NAMES: &str = const_str::concat!(const_str::join!(ImageFormatName::VARIANTS, ", "), ", status, saved");

pub const HELP: &str = "\
Where to write frames, or text about them, as [FORMAT[,KEY=VALUE]...:]TARGET. Can be given more than once.

Formats:
  png       compression=none|fastest|fast|balanced|high (default: fast)
  ppm       uncompressed, with a small header on each frame
  raw       uncompressed 8-bit RGB with no headers
  status    lines like \"frame=420 fps=390 time=1077\" instead of images, with time in milliseconds
            interval=SECONDS between lines, or 0 for every frame (default: 0.5)
  saved     the path of each image file, one per line, as soon as it's completely written. Needs another output that
            writes one file per frame

Without a format, the target's extension decides, or ppm for stdout.

Targets:
  -                stdout
  out/{:05}.png    one file per frame (see below), only for images
  anything else    one file or pipe that everything is written to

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
  -o status:/dev/stderr                  status in the terminal
  -o out/{:05}.png -o saved:-            images, and their paths to stdout for tools like xargs";

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum OutputError {
    #[error("unknown format '{0}' (expected one of: {FORMAT_NAMES})")]
    UnknownFormat(String),

    #[error("can't tell the format of '{0}' from its extension; put one of these and a colon in front: {FORMAT_NAMES}")]
    NoFormat(String),

    #[error(transparent)]
    Option(#[from] OptionError),

    #[error("'{0}' should be KEY=VALUE")]
    MalformedOption(String),

    #[error("the target is empty")]
    EmptyTarget,

    #[error("'{{{0}}}' isn't a valid placeholder (use {{}}, {{:05}}, {{frame:05}} or {{time:08}})")]
    InvalidPlaceholder(String),

    #[error("unmatched brace in '{0}' (write {{{{ or }}}} for a plain brace)")]
    UnmatchedBrace(String),

    #[error("'{0}' needs the frame number as well, because frames can have the same time")]
    TimeWithoutFrame(String),

    #[error("{0} can't be split into one file per frame")]
    NotImages(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Images { format: ImageFormat, target: ImageTarget },

    /// A line of text about a frame, at most once per interval.
    Status { interval: Duration, stream: Stream },

    /// The paths of finished files from every [`ImageTarget::Files`] output.
    Saved { stream: Stream },
}
impl Output {
    /// Where everything is written, unless there's one file per frame.
    pub fn stream(&self) -> Option<&Stream> {
        match self {
            Self::Images {
                target: ImageTarget::Stream(stream),
                ..
            }
            | Self::Status { stream, .. }
            | Self::Saved { stream } => Some(stream),
            Self::Images {
                target: ImageTarget::Files(_),
                ..
            } => None,
        }
    }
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
            None if target == "-" => Format::Image(ImageFormat::Ppm(PpmFormat)),
            None => Path::new(target)
                .extension()
                .and_then(|extension| extension.to_str()?.parse::<ImageFormatName>().ok())
                .map(|name| Format::Image(name.into()))
                .ok_or_else(|| OutputError::NoFormat(target.to_owned()))?,
        };

        let name = format.name();

        let target: ImageTarget = target.parse()?;

        let stream = |target| match target {
            ImageTarget::Stream(stream) => Ok(stream),
            ImageTarget::Files(_) => Err(OutputError::NotImages(name)),
        };

        Ok(match format {
            Format::Image(format) => Self::Images { format, target },
            Format::Status { interval } => Self::Status {
                interval,
                stream: stream(target)?,
            },
            Format::Saved => Self::Saved {
                stream: stream(target)?,
            },
        })
    }
}

/// Splits off the format if there is one. Text before the first colon that can't be a format name is part of the
/// path, and so is a single letter, because that's a Windows drive.
fn split_format(text: &str) -> Option<(&str, &str)> {
    let (format, target) = text.split_once(':')?;
    let name = format.split(',').next()?;

    (name.len() > 1 && name.chars().all(|c| c.is_ascii_alphanumeric())).then_some((format, target))
}

/// What comes before the target. No name can be a single letter, because `split_format` takes those as Windows drives.
#[derive(Debug)]
enum Format {
    Image(ImageFormat),
    Status { interval: Duration },
    Saved,
}
impl Format {
    /// The format with default options.
    fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "status" => Some(Self::Status {
                interval: Duration::from_millis(500),
            }),
            "saved" => Some(Self::Saved),
            name => Some(Self::Image(name.parse::<ImageFormatName>().ok()?.into())),
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Image(format) => ImageFormatName::from(format).into(),
            Self::Status { .. } => "status",
            Self::Saved => "saved",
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

    fn set_option(&mut self, key: &str, value: &str) -> Result<(), OptionError> {
        match (&mut *self, key) {
            (Self::Image(format), _) => format.set_option(key, value),

            (Self::Status { interval }, "interval") => {
                *interval = value
                    .parse()
                    .ok()
                    .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
                    .ok_or_else(|| OptionError::invalid_value(key, value))?;

                Ok(())
            }

            _ => Err(OptionError::unknown(self.name(), key)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stream {
    Stdout,

    /// A file or pipe.
    Path(PathBuf),
}
impl fmt::Display for Stream {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Stdout => f.write_str("stdout"),
            Self::Path(path) => path.display().fmt(f),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImageTarget {
    /// Every frame is written to the same place.
    Stream(Stream),

    /// A separate file for each frame.
    Files(PathTemplate),
}
impl FromStr for ImageTarget {
    type Err = OutputError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "" => Err(OutputError::EmptyTarget),
            "-" => Ok(Self::Stream(Stream::Stdout)),
            _ => {
                let template: PathTemplate = text.parse()?;

                Ok(match template.0.as_slice() {
                    [PathPart::Text(path)] => Self::Stream(Stream::Path(path.into())),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::format::{Compression, PngFormat, RawFormat};

    fn png(compression: Compression) -> ImageFormat {
        ImageFormat::Png(PngFormat::new(compression))
    }

    fn fast_png() -> ImageFormat {
        png(Compression::Fast)
    }

    const PPM: ImageFormat = ImageFormat::Ppm(PpmFormat);
    const RAW: ImageFormat = ImageFormat::Raw(RawFormat);

    fn parse(text: &str) -> Result<Output, OutputError> {
        text.parse()
    }

    /// The format, and the path of frame 7, drawn after 1.234 seconds.
    fn files(text: &str) -> (ImageFormat, String) {
        let Output::Images {
            format,
            target: ImageTarget::Files(template),
        } = parse(text).unwrap()
        else {
            panic!("{text} isn't one file per frame");
        };

        (format, template.path(7, Duration::from_millis(1234)).to_str().unwrap().to_owned())
    }

    fn path(path: &str) -> Stream {
        Stream::Path(path.into())
    }

    fn stream(format: ImageFormat, to: &str) -> Output {
        Output::Images {
            format,
            target: ImageTarget::Stream(path(to)),
        }
    }

    #[test]
    fn format_names_are_consistent() {
        assert_eq!(FORMAT_NAMES, "png, ppm, raw, status, saved");

        for name in FORMAT_NAMES.split(", ") {
            assert!(name.len() > 1, "{name} would be taken as a Windows drive");
            assert_eq!(Format::from_name(name).unwrap().name(), name);
            assert!(HELP.contains(&format!("\n  {name} ")), "{name} isn't in the help");
        }
    }

    #[test]
    fn format_comes_from_extension() {
        assert_eq!(files("out/{:05}.png"), (fast_png(), "out/00007.png".to_owned()));
        assert_eq!(files("out/{:05}.PPM"), (PPM, "out/00007.PPM".to_owned()));
        assert_eq!(parse("video.raw"), Ok(stream(RAW, "video.raw")));
        assert_eq!(parse("/dev/null"), Err(OutputError::NoFormat("/dev/null".to_owned())));
    }

    #[test]
    fn explicit_format_overrides_extension() {
        assert_eq!(parse("png:image.ppm"), Ok(stream(fast_png(), "image.ppm")));
        assert_eq!(parse("raw:/dev/null"), Ok(stream(RAW, "/dev/null")));
        assert_eq!(parse("pgn:out.png"), Err(OutputError::UnknownFormat("pgn".to_owned())));
        assert_eq!(parse("./pgn:out.png"), Ok(stream(fast_png(), "./pgn:out.png")));
    }

    #[test]
    fn stdout() {
        for (text, format) in [("-", PPM), ("ppm:-", PPM), ("png:-", fast_png())] {
            assert_eq!(
                parse(text),
                Ok(Output::Images {
                    format,
                    target: ImageTarget::Stream(Stream::Stdout)
                })
            );
        }
    }

    #[test]
    fn windows_drives() {
        assert_eq!(files(r"C:\out\{:05}.png"), (fast_png(), r"C:\out\00007.png".to_owned()));
        assert_eq!(files(r"raw:C:\out\{:05}.png"), (RAW, r"C:\out\00007.png".to_owned()));
        assert_eq!(parse("c:image.png"), Ok(stream(fast_png(), "c:image.png")));
    }

    #[test]
    fn format_options() {
        let high = png(Compression::High);

        assert_eq!(parse("png,compression=high:a"), Ok(stream(high, "a")));
        assert!(matches!(parse("png,compression=11:a"), Err(OutputError::Option(OptionError::InvalidValue { .. }))));
        assert!(matches!(parse("png,compression:a"), Err(OutputError::MalformedOption(_))));
        assert!(matches!(parse("png,size=2:a"), Err(OutputError::Option(OptionError::Unknown { .. }))));
        assert!(matches!(parse("ppm,compression=high:a"), Err(OutputError::Option(OptionError::Unknown { .. }))));
    }

    #[test]
    fn status() {
        for (text, milliseconds) in [
            ("status:log", 500),
            ("status,interval=0:log", 0),
            ("status,interval=1.5:log", 1500),
        ] {
            let interval = Duration::from_millis(milliseconds);
            let stream = path("log");
            assert_eq!(parse(text), Ok(Output::Status { interval, stream }));
        }

        for value in ["-1", "nan", "inf", "fast", ""] {
            let text = format!("status,interval={value}:log");
            assert!(matches!(parse(&text), Err(OutputError::Option(OptionError::InvalidValue { .. }))), "{text}");
        }

        assert_eq!(parse("status:{}.txt"), Err(OutputError::NotImages("status")));
    }

    #[test]
    fn saved() {
        assert_eq!(parse("saved:list"), Ok(Output::Saved { stream: path("list") }));
        assert_eq!(parse("saved:-"), Ok(Output::Saved { stream: Stream::Stdout }));
        assert_eq!(parse("saved:{}.txt"), Err(OutputError::NotImages("saved")));
        assert!(matches!(parse("saved,interval=1:list"), Err(OutputError::Option(OptionError::Unknown { .. }))));
    }

    #[test]
    fn text_formats_need_a_name() {
        for text in ["log.status", "log.saved"] {
            assert_eq!(parse(text), Err(OutputError::NoFormat(text.to_owned())));
        }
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

        assert_eq!(parse("{{a}}.png"), Ok(stream(fast_png(), "{a}.png")));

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
}
