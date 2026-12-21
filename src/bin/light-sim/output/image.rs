//! Images that are ready to be written.

use std::io::{self, Write};
use std::ops::Deref;

use triomphe::Arc;

use super::frame::{Frame, FrameRef};
use super::pool::{PoolRef, Pooled};

enum Contents {
    /// Everything there is to write.
    Encoded(Pooled<Vec<u8>>),

    /// The frame's pixels, after a header.
    Pixels { header: String },
}

pub struct EncodedImage {
    /// This keeps the frame's buffer in use, so the frame pool also limits how many images can be waiting to be written.
    frame_ref: FrameRef,

    contents: Contents,
}
impl EncodedImage {
    pub fn encoded(frame_ref: FrameRef, bytes: Pooled<Vec<u8>>) -> Self {
        Self {
            frame_ref,
            contents: Contents::Encoded(bytes),
        }
    }

    /// An image that's just the frame's pixels after a header, which doesn't copy them.
    pub fn pixels(frame_ref: FrameRef, header: String) -> Self {
        Self {
            frame_ref,
            contents: Contents::Pixels { header },
        }
    }

    /// The frame that this is an image of.
    pub fn frame(&self) -> &Frame {
        &self.frame_ref
    }

    /// Number of bytes that [`EncodedImage::write`] writes.
    pub fn len(&self) -> usize {
        match &self.contents {
            Contents::Encoded(bytes) => bytes.len(),
            Contents::Pixels { header } => header.len() + self.frame_ref.pixels.len(),
        }
    }

    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        match &self.contents {
            Contents::Encoded(bytes) => to.write_all(bytes),

            Contents::Pixels { header } => {
                to.write_all(header.as_bytes())?;
                to.write_all(&self.frame_ref.pixels)
            }
        }
    }
}

/// Memory for encoded images, which is reused once they've been written.
///
/// All formats share it, so there are only as many buffers as there have been images at the same time.
#[derive(Clone)]
pub struct ImageBuffers(PoolRef<Vec<u8>>);
impl ImageBuffers {
    pub fn new() -> Self {
        Self(PoolRef::new(vec![]))
    }

    /// Takes an empty buffer, which usually has room for an image already.
    pub fn take(&self) -> Pooled<Vec<u8>> {
        let mut buffer = self.0.take_or_default();
        buffer.clear();

        buffer
    }
}

/// Shares an image between the outputs that write it.
#[derive(Clone)]
pub struct ImageRef(Arc<EncodedImage>);
impl ImageRef {
    pub fn new(image: EncodedImage) -> Self {
        Self(Arc::new(image))
    }
}
impl Deref for ImageRef {
    type Target = EncodedImage;

    fn deref(&self) -> &EncodedImage {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reused_buffers_are_empty() {
        let buffers = ImageBuffers::new();

        let mut buffer = buffers.take();
        buffer.extend([1; 1000]);
        let address = buffer.as_ptr();
        drop(buffer);

        // the same memory, but without what was in it
        let buffer = buffers.take();
        assert_eq!((buffer.as_ptr(), buffer.len()), (address, 0));
    }
}
