//! Opens the places that outputs write to. This doesn't know what gets written.

use std::fs::File;
use std::io::{self, ErrorKind, IsTerminal, Stdout, Write};

use super::Error;
use super::spec::Stream;

/// A [`Stream`] that's ready to be written to.
pub struct OpenStream {
    stream: Stream,
    destination: Destination,
}
impl OpenStream {
    /// Replaces the file if it already exists.
    pub fn open(stream: Stream) -> Result<Self, Error> {
        let handle = match &stream {
            Stream::Stdout => Handle::Stdout(io::stdout()),

            Stream::Path(path) => match File::create(path) {
                Ok(file) => Handle::File(file),
                Err(source) => return Err(Error::Open { stream, source }),
            },
        };

        Ok(Self {
            stream,
            destination: Destination { handle, written: 0 },
        })
    }

    pub fn is_terminal(&self) -> bool {
        match &self.destination.handle {
            Handle::Stdout(stdout) => stdout.is_terminal(),
            Handle::File(file) => file.is_terminal(),
        }
    }

    /// Writes something and makes sure it isn't held back, so that whoever reads it gets it right away.
    pub fn write(&mut self, write: impl FnOnce(&mut Destination) -> io::Result<()>) -> Result<(), Error> {
        write(&mut self.destination)
            .and_then(|()| self.destination.flush())
            .map_err(|source| {
                let stream = self.stream.clone();
                let written = self.destination.written;

                match source.kind() {
                    ErrorKind::BrokenPipe => Error::Closed { stream, written },
                    _ => Error::Write { stream, written, source },
                }
            })
    }
}

/// Counts the bytes that are written to it.
pub struct Destination {
    handle: Handle,

    /// For pipes, some of these might not have been read yet.
    written: u64,
}

enum Handle {
    Stdout(Stdout),
    File(File),
}

impl Write for Destination {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = match &mut self.handle {
            Handle::Stdout(stdout) => stdout.write(bytes),
            Handle::File(file) => file.write(bytes),
        }?;

        self.written += written as u64;

        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        match &mut self.handle {
            Handle::Stdout(stdout) => stdout.flush(),
            Handle::File(file) => file.flush(),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::fd::OwnedFd;

    use super::*;

    #[test]
    fn closed_pipe_is_told_apart() {
        let (reader, writer) = io::pipe().unwrap();

        let mut stream = OpenStream {
            stream: Stream::Path("pipe".into()),
            destination: Destination {
                handle: Handle::File(OwnedFd::from(writer).into()),
                written: 0,
            },
        };

        stream.write(|to| to.write_all(b"abc")).unwrap();
        stream.write(|to| to.write_all(b"def")).unwrap();
        drop(reader);

        let error = stream.write(|to| to.write_all(b"ghi")).unwrap_err();
        assert!(matches!(error, Error::Closed { written: 6, .. }), "{error:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn full_disk_is_an_error() {
        let mut stream = OpenStream::open(Stream::Path("/dev/full".into())).unwrap();

        let error = stream.write(|to| to.write_all(b"abc")).unwrap_err();
        assert!(matches!(error, Error::Write { written: 0, .. }), "{error:?}");
    }
}
