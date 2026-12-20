//! Opens the places that outputs write to. This doesn't know what gets written.

use std::fs::File;
use std::io::{self, IsTerminal, Stdout, Write};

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
        let destination = match &stream {
            Stream::Stdout => Destination::Stdout(io::stdout()),

            Stream::Path(path) => match File::create(path) {
                Ok(file) => Destination::File(file),
                Err(source) => return Err(Error::Open { stream, source }),
            },
        };

        Ok(Self { stream, destination })
    }

    pub fn is_terminal(&self) -> bool {
        match &self.destination {
            Destination::Stdout(stdout) => stdout.is_terminal(),
            Destination::File(file) => file.is_terminal(),
        }
    }

    /// Writes something and makes sure it isn't held back, so that whoever reads it gets it right away.
    pub fn write(&mut self, write: impl FnOnce(&mut Destination) -> io::Result<()>) -> Result<(), Error> {
        write(&mut self.destination)
            .and_then(|()| self.destination.flush())
            .map_err(|source| Error::Write {
                stream: self.stream.clone(),
                source,
            })
    }
}

pub enum Destination {
    Stdout(Stdout),
    File(File),
}
impl Write for Destination {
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
