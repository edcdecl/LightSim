//! Parsing of `-o`, as `[tar[,name=NAME]:][FORMAT[,KEY=VALUE]...:]TARGET`.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use strum::VariantNames;

use super::archive;
use super::format::{ImageFormat, ImageFormatName, OptionError, PpmFormat};

/// Every name that can come before the target. None can be a single letter, because `split_format` takes those as Windows
/// drives.
const FORMAT_NAMES: &str = const_str::concat!(const_str::join!(ImageFormatName::VARIANTS, ", "), ", tar");

pub const HELP: &str = "\
Where to write frames, as [FORMAT[,KEY=VALUE]...:]TARGET. Can be given more than once.

Formats:
  png       compression=none|fastest|fast|balanced|high (default: fast)
  ppm       uncompressed, with a small header on each frame
  raw       uncompressed 8-bit RGB with no headers
  tar       separate images in one file or pipe. Goes in front of another format, as in tar:png:frames.tar
            name=NAME of the images (default: {:05}.png for PNGs, and so on)

Without a format, the target's extension decides, or ppm for stdout. A tar has PNGs in it then.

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
  -o tar:png:- | tar x -C out            the same files as with out/{:05}.png";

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

    #[error("say what kind of images go in the tar, like tar:png:{0}")]
    NoTarFormat(String),

    #[error("'{0}' needs the frame number, like {{:05}}, because images in a tar can't have the same name")]
    TarNameWithoutFrame(String),

    #[error("'{name}' can't be used as a name in a tar: {reason}")]
    InvalidTarName { name: String, reason: String },

    #[error("a tar can't be split into one file per frame")]
    TarFiles,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub format: ImageFormat,
    pub target: Target,
}
impl FromStr for Output {
    type Err = OutputError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (format, target) = match split_format(text) {
            Some((tar, rest)) if is_tar(tar) => return parse_tar(tar, rest),
            Some((format, target)) => (parse_format(format)?, target),
            None if text == "-" => (ImageFormat::Ppm(PpmFormat), text),
            None => {
                let extension = Path::new(text)
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or_default();

                if is_tar(extension) {
                    return tar_output(ImageFormatName::Png.into(), None, text);
                }

                let name: ImageFormatName = extension
                    .parse()
                    .map_err(|_| OutputError::NoFormat(text.to_owned()))?;

                (name.into(), text)
            }
        };

        Ok(Self {
            format,
            target: target.parse()?,
        })
    }
}

/// Splits off the format if there is one. Text before the first colon that can't be a format name is part of the
/// path, and so is a single letter, because that's a Windows drive. Colons inside braces don't count, so that options can
/// have placeholders like `{:05}`.
fn split_format(text: &str) -> Option<(&str, &str)> {
    let mut depth = 0_usize;

    let colon = text.find(|c| {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }

        c == ':' && depth == 0
    })?;

    let (format, target) = (&text[..colon], &text[colon + 1..]);
    let name = format.split(',').next()?;

    if name.len() > 1 && name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        Some((format, target))
    } else {
        None
    }
}

fn split_option(option: &str) -> Result<(&str, &str), OutputError> {
    option
        .split_once('=')
        .ok_or_else(|| OutputError::MalformedOption(option.to_owned()))
}

/// Whether this is `tar`, with or without options.
fn is_tar(text: &str) -> bool {
    text.split(',').next().is_some_and(|name| name.eq_ignore_ascii_case("tar"))
}

/// Parses `tar[,name=NAME]`, and the `FORMAT[,KEY=VALUE]...:TARGET` after it. The format is required, so everything after it
/// is always the target.
fn parse_tar(tar: &str, rest: &str) -> Result<Output, OutputError> {
    let mut name = None;

    for option in tar.split(',').skip(1) {
        match split_option(option)? {
            ("name", value) => {
                let template: PathTemplate = value.parse()?;

                if !template.has_frame() {
                    return Err(OutputError::TarNameWithoutFrame(value.to_owned()));
                }

                name = Some(template);
            }

            (key, _) => return Err(OptionError::unknown("tar", key).into()),
        }
    }

    match split_format(rest) {
        Some((format, target)) if !is_tar(format) => tar_output(parse_format(format)?, name, target),
        _ => Err(OutputError::NoTarFormat(rest.to_owned())),
    }
}

/// Names are used exactly as they're given, like paths.
fn tar_output(format: ImageFormat, name: Option<PathTemplate>, target: &str) -> Result<Output, OutputError> {
    let Target::Stream(stream) = target.parse()? else {
        return Err(OutputError::TarFiles);
    };

    let name = name.unwrap_or_else(|| PathTemplate::tar_default(&format));

    // find out now if the names are too long or go outside of the folder, even for the longest numbers
    let longest = name.path(u64::MAX, Duration::MAX);

    if let Err(error) = archive::header(&longest, 0) {
        let reason = error.to_string();

        return Err(OutputError::InvalidTarName {
            name: name.path(0, Duration::ZERO).display().to_string(),
            // the rest is about the header that we tried to make
            reason: reason.split(" when setting path").next().unwrap_or_default().to_owned(),
        });
    }

    Ok(Output {
        format,
        target: Target::Tar { name, stream },
    })
}

/// Parses `NAME[,KEY=VALUE]...`.
fn parse_format(text: &str) -> Result<ImageFormat, OutputError> {
    let mut parts = text.split(',');
    let name = parts.next().unwrap_or_default();

    let mut format: ImageFormat = name
        .parse::<ImageFormatName>()
        .map_err(|_| OutputError::UnknownFormat(name.to_owned()))?
        .into();

    for option in parts {
        let (key, value) = split_option(option)?;
        format.set_option(key, value)?;
    }

    Ok(format)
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
pub enum Target {
    /// Every frame is written to the same place.
    Stream(Stream),

    /// A separate file for each frame.
    Files(PathTemplate),

    /// Separate images in one place.
    Tar { name: PathTemplate, stream: Stream },
}
impl Target {
    /// Where everything is written, unless each frame has its own file.
    pub fn stream(&self) -> Option<&Stream> {
        match self {
            Self::Stream(stream) | Self::Tar { stream, .. } => Some(stream),
            Self::Files(_) => None,
        }
    }
}
impl FromStr for Target {
    type Err = OutputError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "" => Err(OutputError::EmptyTarget),
            "-" => Ok(Self::Stream(Stream::Stdout)),
            _ => {
                let template: PathTemplate = text.parse()?;

                Ok(match template.0.as_slice() {
                    [PathPart::Text(path)] => Self::Stream(Stream::Path(path.into())),
                    _ if !template.has_frame() => return Err(OutputError::TimeWithoutFrame(text.to_owned())),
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
    /// Names for images of this format in a tar, if there's no `name` option.
    fn tar_default(format: &ImageFormat) -> Self {
        Self(vec![
            PathPart::Frame { digits: 5 },
            PathPart::Text(format!(".{}", format.extension())),
        ])
    }

    fn has_frame(&self) -> bool {
        self.0.iter().any(|part| matches!(part, PathPart::Frame { .. }))
    }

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
        let Output {
            format,
            target: Target::Files(template),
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
        Output {
            format,
            target: Target::Stream(path(to)),
        }
    }

    #[test]
    fn format_names_are_consistent() {
        assert_eq!(FORMAT_NAMES, "png, ppm, raw, tar");

        for name in FORMAT_NAMES.split(", ") {
            assert!(name.len() > 1, "{name} would be taken as a Windows drive");
            assert!(is_tar(name) || name.parse::<ImageFormatName>().is_ok_and(|format| <&str>::from(format) == name));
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
                Ok(Output {
                    format,
                    target: Target::Stream(Stream::Stdout)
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

    /// The format, the name of frame 7, drawn after 1.234 seconds, and where the tar goes.
    fn tar(text: &str) -> (ImageFormat, String, Stream) {
        let Output {
            format,
            target: Target::Tar { name, stream },
        } = parse(text).unwrap()
        else {
            panic!("{text} isn't a tar");
        };

        (format, name.path(7, Duration::from_millis(1234)).to_str().unwrap().to_owned(), stream)
    }

    #[test]
    fn tars() {
        for (text, format, name, stream) in [
            ("frames.tar", fast_png(), "00007.png", path("frames.tar")),
            (r"C:\out\frames.TAR", fast_png(), "00007.png", path(r"C:\out\frames.TAR")),
            ("tar:png:-", fast_png(), "00007.png", Stream::Stdout),
            ("TAR:ppm:frames", PPM, "00007.ppm", path("frames")),
            ("tar:png,compression=high:a", png(Compression::High), "00007.png", path("a")),
            // names are used exactly as they're given
            ("tar,name={:03}:raw:a", RAW, "007", path("a")),
            ("tar,name=a/{frame:03}_{time}.png:png:a", fast_png(), "a/007_1234.png", path("a")),
            ("tar,name={}.ppm:png:a", fast_png(), "7.ppm", path("a")),
            // everything after the format is the target
            (r"tar:png:C:\out\a", fast_png(), "00007.png", path(r"C:\out\a")),
            ("tar:png:frames:old.tar", fast_png(), "00007.png", path("frames:old.tar")),
            // the format that's given decides, not the extension
            ("tar:ppm:a.png", PPM, "00007.ppm", path("a.png")),
        ] {
            assert_eq!(tar(text), (format, name.to_owned(), stream), "{text}");
        }

        // this is one PNG after another, even though it's called a tar
        assert_eq!(parse("png:frames.tar"), Ok(stream(fast_png(), "frames.tar")));
    }

    #[test]
    fn invalid_tars() {
        for text in ["tar:frames.tar", "tar:-", r"tar:C:\out\a.tar", "tar:", "tar:tar:png:a"] {
            assert!(matches!(parse(text), Err(OutputError::NoTarFormat(_))), "{text}");
        }

        for text in ["tar:png:out/{}.tar", "out/{}.tar"] {
            assert_eq!(parse(text), Err(OutputError::TarFiles), "{text}");
        }

        for text in ["tar,name=a:png:a", "tar,name={time}:png:a", "tar,name=:png:a"] {
            assert!(matches!(parse(text), Err(OutputError::TarNameWithoutFrame(_))), "{text}");
        }

        for name in ["../{}".to_owned(), "/{}".to_owned(), "{:0101}".to_owned(), format!("{}{{}}", "a".repeat(90))] {
            let text = format!("tar,name={name}:png:a");
            assert!(matches!(parse(&text), Err(OutputError::InvalidTarName { .. })), "{text}");
        }

        // this is the longest that a name can be
        assert!(parse("tar,name={:0100}:png:a").is_ok());

        assert!(matches!(parse("tar,size=1:png:a"), Err(OutputError::Option(OptionError::Unknown { .. }))));
        assert!(matches!(parse("tar,name:png:a"), Err(OutputError::MalformedOption(_))));
        assert_eq!(parse("tar:pgn:a"), Err(OutputError::UnknownFormat("pgn".to_owned())));
        assert_eq!(parse("tar:png:"), Err(OutputError::EmptyTarget));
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
