//! Image formats. Each has its own type with an `encode` that turns a frame into an image, and doesn't know where it goes.

use clap::ValueEnum;
use light_sim::Size;
use strum::{EnumDiscriminants, EnumString, IntoStaticStr, VariantNames};

use super::frame::FrameRef;
use super::image::{EncodedImage, ImageBuffers};

/// This also generates `ImageFormatName`, which has the same variants without their data. Names can be parsed, turned into
/// text and listed.
#[derive(Clone, Debug, PartialEq, EnumDiscriminants)]
#[strum_discriminants(name(ImageFormatName))]
#[strum_discriminants(derive(EnumString, IntoStaticStr, VariantNames))]
#[strum_discriminants(strum(serialize_all = "lowercase", ascii_case_insensitive))]
pub enum ImageFormat {
    Png(PngFormat),
    Ppm(PpmFormat),
    Raw(RawFormat),
}
impl ImageFormat {
    /// Sets an option from the command line.
    pub fn set_option(&mut self, key: &str, value: &str) -> Result<(), OptionError> {
        match self {
            Self::Png(format) => format.set_option(key, value),
            Self::Ppm(_) | Self::Raw(_) => Err(OptionError::unknown(ImageFormatName::from(&*self), key)),
        }
    }

    /// What file names end with, without the dot.
    pub fn extension(&self) -> &'static str {
        ImageFormatName::from(self).into()
    }

    /// Whether encoding takes long enough to do it on other threads.
    pub fn is_encoding_slow(&self) -> bool {
        match self {
            Self::Png(_) => true,
            Self::Ppm(_) | Self::Raw(_) => false,
        }
    }

    /// Takes memory for the image from `buffers` if it needs any.
    pub fn encode(&self, frame_ref: FrameRef, buffers: &ImageBuffers) -> EncodedImage {
        match self {
            Self::Png(format) => format.encode(frame_ref, buffers),
            Self::Ppm(PpmFormat) => PpmFormat::encode(frame_ref),
            Self::Raw(RawFormat) => RawFormat::encode(frame_ref),
        }
    }
}
impl From<ImageFormatName> for ImageFormat {
    fn from(name: ImageFormatName) -> Self {
        match name {
            ImageFormatName::Png => Self::Png(PngFormat::new(Compression::Fast)),
            ImageFormatName::Ppm => Self::Ppm(PpmFormat),
            ImageFormatName::Raw => Self::Raw(RawFormat),
        }
    }
}

/// An option from the command line that couldn't be set.
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum OptionError {
    #[error("{format} has no option '{key}'")]
    Unknown { format: &'static str, key: String },

    #[error("'{value}' isn't a valid value for {key}")]
    InvalidValue { key: String, value: String },
}
impl OptionError {
    pub fn unknown(format: impl Into<&'static str>, key: &str) -> Self {
        Self::Unknown {
            format: format.into(),
            key: key.to_owned(),
        }
    }

    pub fn invalid_value(key: &str, value: &str) -> Self {
        Self::InvalidValue {
            key: key.to_owned(),
            value: value.to_owned(),
        }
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
pub struct PngFormat {
    compression: Compression,
}
impl PngFormat {
    pub fn new(compression: Compression) -> Self {
        Self { compression }
    }

    fn set_option(&mut self, key: &str, value: &str) -> Result<(), OptionError> {
        match key {
            "compression" => {
                self.compression = Compression::from_str(value, true).map_err(|_| OptionError::invalid_value(key, value))?;

                Ok(())
            }

            _ => Err(OptionError::unknown(ImageFormatName::Png, key)),
        }
    }

    fn encode(&self, frame_ref: FrameRef, buffers: &ImageBuffers) -> EncodedImage {
        let Size { width, height } = frame_ref.size;

        let mut bytes = buffers.take();

        let mut encoder = png::Encoder::new(&mut *bytes, width.get(), height.get());
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(match self.compression {
            Compression::None => png::Compression::NoCompression,
            Compression::Fastest => png::Compression::Fastest,
            Compression::Fast => png::Compression::Fast,
            Compression::Balanced => png::Compression::Balanced,
            Compression::High => png::Compression::High,
        });

        encoder
            .write_header()
            .and_then(|mut writer| {
                writer.write_image_data(&frame_ref.pixels)?;
                writer.finish()
            })
            .expect("writing to memory can't fail, and frames always have the right number of pixels");

        EncodedImage::encoded(frame_ref, bytes)
    }
}

/// Uncompressed, with a small header.
#[derive(Clone, Debug, PartialEq)]
pub struct PpmFormat;
impl PpmFormat {
    fn encode(frame_ref: FrameRef) -> EncodedImage {
        let Size { width, height } = frame_ref.size;

        EncodedImage::pixels(frame_ref, format!("P6\n{width} {height}\n255\n"))
    }
}

/// Only the pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct RawFormat;
impl RawFormat {
    fn encode(frame_ref: FrameRef) -> EncodedImage {
        EncodedImage::pixels(frame_ref, String::new())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::time::Duration;

    use super::*;
    use crate::output::frame::FramePool;

    const PIXELS: &[u8] = b"abcdefghijklmnopqr";

    fn write(format: &ImageFormat) -> Vec<u8> {
        let size = Size {
            width: 3.try_into().unwrap(),
            height: 2.try_into().unwrap(),
        };

        let mut frame = FramePool::new(1, size).take().unwrap();
        frame.pixels_mut().copy_from_slice(PIXELS);
        let frame_ref = frame.share(0, Duration::ZERO);

        let mut written = Vec::new();
        format.encode(frame_ref, &ImageBuffers::new()).write(&mut written).unwrap();
        written
    }

    #[test]
    fn uncompressed() {
        assert_eq!(write(&ImageFormat::Raw(RawFormat)), PIXELS);
        assert_eq!(write(&ImageFormat::Ppm(PpmFormat)), [b"P6\n3 2\n255\n", PIXELS].concat());
    }

    #[test]
    fn png() {
        for &compression in Compression::value_variants() {
            let written = write(&ImageFormat::Png(PngFormat::new(compression)));

            let mut reader = png::Decoder::new(Cursor::new(written)).read_info().unwrap();
            assert_eq!(reader.info().size(), (3, 2));
            assert_eq!(reader.output_color_type(), (png::ColorType::Rgb, png::BitDepth::Eight));

            let mut pixels = vec![0; PIXELS.len()];
            reader.next_frame(&mut pixels).unwrap();
            assert_eq!(pixels, PIXELS, "{compression:?}");
        }
    }
}
