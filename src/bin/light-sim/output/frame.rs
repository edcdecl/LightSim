//! Frames that are shared between outputs, and the buffers they reuse.

use std::ops::Deref;
use std::time::Duration;

use light_sim::Size;
use triomphe::{Arc, UniqueArc};

use super::pool::{PoolRef, Pooled, Stopped};

/// One image. Its buffer goes back to the frame pool when this is dropped.
pub struct Frame {
    /// Starts from 0.
    pub index: u64,

    /// When the frame was drawn, since the start of the program.
    pub time: Duration,

    pub size: Size,

    /// Red, green and blue bytes for each pixel, row by row from the top.
    pub pixels: Pooled<Box<[u8]>>,
}

/// A frame that's still being drawn, so it can't be shared yet.
pub struct FrameMut(UniqueArc<Frame>);
impl FrameMut {
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.0.pixels
    }

    /// Finishes the frame. It can't be changed after this.
    pub fn share(mut self, index: u64, time: Duration) -> FrameRef {
        self.0.index = index;
        self.0.time = time;

        FrameRef(self.0.shareable())
    }
}

/// A finished frame. Clones share the same pixels.
#[derive(Clone)]
pub struct FrameRef(Arc<Frame>);
impl Deref for FrameRef {
    type Target = Frame;

    fn deref(&self) -> &Frame {
        &self.0
    }
}

/// A fixed number of pixel buffers. This limits how far the simulation can get ahead of the slowest output.
#[derive(Clone)]
pub struct FramePool {
    buffers: PoolRef<Box<[u8]>>,
    capacity: usize,
    size: Size,
}
impl FramePool {
    /// Creates buffers for `count` frames of this size.
    pub fn new(count: usize, size: Size) -> Self {
        let len = size.width.get() as usize * size.height.get() as usize * 3;

        Self {
            buffers: PoolRef::new(vec![vec![0; len].into(); count]),
            capacity: count,
            size,
        }
    }

    /// The most frames that can exist at once.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Takes a buffer to draw a frame in, sleeping until one is returned if they're all in use. It still has the pixels
    /// of an older frame in it. Fails once the pool is stopped.
    pub fn take(&self) -> Result<FrameMut, Stopped> {
        Ok(FrameMut(UniqueArc::new(Frame {
            index: 0,
            time: Duration::ZERO,
            size: self.size,
            pixels: self.buffers.take()?,
        })))
    }

    /// Makes every [`FramePool::take`] fail from now on, including ones that are already waiting.
    pub fn stop(&self) {
        self.buffers.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;

    const PIXEL: Size = Size::square(NonZeroU32::MIN);

    #[test]
    fn buffer_returns_after_the_last_reference() {
        let frame_pool = FramePool::new(2, PIXEL);

        let mut frame = frame_pool.take().unwrap();
        frame.pixels_mut().copy_from_slice(&[1, 2, 3]);

        let frame_ref = frame.share(7, Duration::from_millis(5));
        let other = frame_ref.clone();
        assert_eq!(frame_pool.buffers.free(), 1);

        drop(frame_ref);
        assert_eq!(frame_pool.buffers.free(), 1);
        assert_eq!((other.index, other.time), (7, Duration::from_millis(5)));
        assert_eq!(other.pixels[..], [1, 2, 3]);

        drop(other);
        assert_eq!(frame_pool.buffers.free(), 2);
    }

    #[test]
    fn unfinished_frame_returns_its_buffer() {
        let frame_pool = FramePool::new(1, PIXEL);

        drop(frame_pool.take().unwrap());
        assert_eq!(frame_pool.buffers.free(), 1);
    }

    #[test]
    fn frames_can_outlive_the_pool() {
        let frame_pool = FramePool::new(1, PIXEL);
        let frame_ref = frame_pool.take().unwrap().share(0, Duration::ZERO);

        drop(frame_pool);
        assert_eq!(frame_ref.pixels[..], [0; 3]);
    }
}
