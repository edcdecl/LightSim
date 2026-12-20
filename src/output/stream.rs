//! Writes every frame to one file or pipe.

use std::fs::File;
use std::io::{self, ErrorKind, IsTerminal, Stdout, Write};

use light_sim::Size;

use super::Error;
use super::frame::FrameRef;
use super::spec::{ImageFormat, Stream};

/// A [`Stream`] that's ready to be written to.
pub enum OpenStream {
    Stdout(Stdout),
    File(File),
}
impl Write for OpenStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Stdout(stdout) => stdout.write(bytes),
            Self::File(file) => file.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Stdout(stdout) => stdout.flush(),
            Self::File(file) => file.flush(),
        }
    }
}

pub fn open(stream: &Stream) -> Result<OpenStream, Error> {
    match stream {
        Stream::Stdout if io::stdout().is_terminal() => Err(Error::Terminal),

        Stream::Stdout => Ok(OpenStream::Stdout(io::stdout())),

        Stream::Path(path) => match File::create(path) {
            Ok(file) => Ok(OpenStream::File(file)),

            Err(source) => Err(Error::Open {
                stream: stream.clone(),
                source,
            }),
        },
    }
}

/// Writes frames until there are no more, or until the other end of the pipe is closed.
pub fn write_images(
    format: &ImageFormat,
    size: Size,
    frames: impl IntoIterator<Item = FrameRef>,
    to: &mut impl Write,
) -> io::Result<()> {
    let header = match format {
        ImageFormat::Ppm => format!("P6\n{} {}\n255\n", size.width, size.height),
        ImageFormat::Raw => String::new(),
        ImageFormat::Png { .. } => unreachable!("png streams are rejected before this"),
    };

    for frame_ref in frames {
        let result = to
            .write_all(header.as_bytes())
            .and_then(|()| to.write_all(&frame_ref.pixels))
            .and_then(|()| to.flush());

        match result {
            // this is how programs like ffplay say that they've seen enough
            Err(error) if error.kind() == ErrorKind::BrokenPipe => return Ok(()),
            result => result?,
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::output::frame::PoolRef;

    fn size() -> Size {
        Size {
            width: 2.try_into().unwrap(),
            height: 1.try_into().unwrap(),
        }
    }

    fn frames() -> Vec<FrameRef> {
        let pool_ref = PoolRef::new(2, 6);

        (0..2u8)
            .map(|index| {
                let mut frame = pool_ref.take().unwrap();
                frame.pixels_mut().fill(b'a' + index);
                frame.share(index.into(), Duration::ZERO)
            })
            .collect()
    }

    /// Fails every write with the given error.
    struct Broken(ErrorKind);
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(self.0.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn formats() {
        for (format, expected) in [
            (ImageFormat::Ppm, "P6\n2 1\n255\naaaaaaP6\n2 1\n255\nbbbbbb"),
            (ImageFormat::Raw, "aaaaaabbbbbb"),
        ] {
            let mut written = Vec::new();
            write_images(&format, size(), frames(), &mut written).unwrap();
            assert_eq!(written, expected.as_bytes());
        }
    }

    #[test]
    fn only_a_closed_pipe_is_a_normal_end() {
        let write = |kind| write_images(&ImageFormat::Ppm, size(), frames(), &mut Broken(kind));

        assert!(write(ErrorKind::BrokenPipe).is_ok());
        assert_eq!(write(ErrorKind::StorageFull).unwrap_err().kind(), ErrorKind::StorageFull);
    }
}
