//! Writes every frame to one file or pipe.

use std::fs::File;
use std::io::{self, ErrorKind, IsTerminal, Stdout, Write};

use super::Error;
use super::frame::FrameRef;
use super::image::ImageWriter;
use super::spec::Stream;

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
    writer: &mut ImageWriter,
    frames: impl IntoIterator<Item = FrameRef>,
    to: &mut impl Write,
) -> io::Result<()> {
    for frame_ref in frames {
        match writer.write(&frame_ref, to) {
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

    use light_sim::Size;

    use super::*;
    use crate::output::frame::PoolRef;
    use crate::output::spec::ImageFormat;

    fn write(to: &mut impl Write) -> io::Result<()> {
        let size = Size::square(1.try_into().unwrap());
        let pool_ref = PoolRef::new(2, 3);

        let frames: Vec<_> = [*b"abc", *b"def"]
            .into_iter()
            .map(|pixels| {
                let mut frame = pool_ref.take().unwrap();
                frame.pixels_mut().copy_from_slice(&pixels);
                frame.share(0, Duration::ZERO)
            })
            .collect();

        write_images(&mut ImageWriter::new(ImageFormat::Raw, size), frames, to)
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
    fn frames_follow_each_other() {
        let mut written = Vec::new();
        write(&mut written).unwrap();
        assert_eq!(written, b"abcdef");
    }

    #[test]
    fn only_a_closed_pipe_is_a_normal_end() {
        assert!(write(&mut Broken(ErrorKind::BrokenPipe)).is_ok());

        let error = write(&mut Broken(ErrorKind::StorageFull)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::StorageFull);
    }
}
