//! Writes single images in any format.

use std::io::{self, Write};

use light_sim::Size;

use super::frame::Frame;
use super::spec::{Compression, ImageFormat};

/// Writes images of one format and size, reusing its memory between them.
#[derive(Clone)]
pub struct ImageWriter {
    format: ImageFormat,
    size: Size,
    encoded: Vec<u8>,
}
impl ImageWriter {
    pub fn new(format: ImageFormat, size: Size) -> Self {
        Self {
            format,
            size,
            encoded: Vec::new(),
        }
    }

    pub fn write(&mut self, frame: &Frame, to: &mut impl Write) -> io::Result<()> {
        let Size { width, height } = self.size;

        match self.format {
            ImageFormat::Png { compression } => {
                self.encoded.clear();

                let mut encoder = png::Encoder::new(&mut self.encoded, width.get(), height.get());
                encoder.set_color(png::ColorType::Rgb);
                encoder.set_depth(png::BitDepth::Eight);

                encoder.set_compression(match compression {
                    Compression::None => png::Compression::NoCompression,
                    Compression::Fastest => png::Compression::Fastest,
                    Compression::Fast => png::Compression::Fast,
                    Compression::Balanced => png::Compression::Balanced,
                    Compression::High => png::Compression::High,
                });

                let mut writer = encoder.write_header()?;

                writer.write_image_data(&frame.pixels)?;
                writer.finish()?;

                to.write_all(&self.encoded)?;
            }

            ImageFormat::Ppm => {
                write!(to, "P6\n{width} {height}\n255\n")?;
                to.write_all(&frame.pixels)?;
            }

            ImageFormat::Raw => to.write_all(&frame.pixels)?,
        }

        to.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::time::Duration;

    use super::*;
    use crate::output::frame::PoolRef;

    const PIXELS: &[u8] = b"abcdefghijklmnopqr";

    fn write(format: ImageFormat) -> Vec<u8> {
        let size = Size {
            width: 3.try_into().unwrap(),
            height: 2.try_into().unwrap(),
        };

        let mut frame = PoolRef::new(1, PIXELS.len()).take().unwrap();
        frame.pixels_mut().copy_from_slice(PIXELS);
        let frame_ref = frame.share(0, Duration::ZERO);

        let mut writer = ImageWriter::new(format, size);

        // the second image can't have anything left over from the first
        writer.write(&frame_ref, &mut Vec::new()).unwrap();

        let mut written = Vec::new();
        writer.write(&frame_ref, &mut written).unwrap();
        written
    }

    #[test]
    fn uncompressed() {
        assert_eq!(write(ImageFormat::Raw), PIXELS);
        assert_eq!(write(ImageFormat::Ppm), [b"P6\n3 2\n255\n", PIXELS].concat());
    }

    #[test]
    fn png() {
        for compression in [
            Compression::None,
            Compression::Fastest,
            Compression::Fast,
            Compression::Balanced,
            Compression::High,
        ] {
            let written = write(ImageFormat::Png { compression });

            let mut reader = png::Decoder::new(Cursor::new(written)).read_info().unwrap();
            assert_eq!(reader.info().size(), (3, 2));
            assert_eq!(reader.output_color_type(), (png::ColorType::Rgb, png::BitDepth::Eight));

            let mut pixels = vec![0; PIXELS.len()];
            reader.next_frame(&mut pixels).unwrap();
            assert_eq!(pixels, PIXELS, "{compression:?}");
        }
    }
}
