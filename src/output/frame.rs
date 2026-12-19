//! Frames that are shared between outputs, and the buffers they reuse.

#![cfg_attr(
    not(test),
    expect(dead_code, reason = "frames aren't drawn until the outputs are implemented")
)]

use std::mem;
use std::ops::Deref;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use triomphe::{Arc, UniqueArc};

/// One image. Its buffer goes back to the pool when this is dropped.
pub struct Frame {
    /// Starts from 0.
    pub index: u64,

    /// When the frame was drawn, since the start of the program.
    pub time: Duration,

    /// Red, green and blue bytes for each pixel, row by row from the top.
    pub pixels: Box<[u8]>,

    pool: Arc<Pool>,
}
impl Drop for Frame {
    fn drop(&mut self) {
        self.pool.free.lock().push(mem::take(&mut self.pixels));
        self.pool.returned.notify_one();
    }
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

struct Pool {
    /// The most recently returned buffer is last, and gets used first because it's the most likely to be in the cache.
    free: Mutex<Vec<Box<[u8]>>>,

    returned: Condvar,
}

/// A fixed number of pixel buffers. This limits how far the simulation can get ahead of the slowest output.
pub struct PoolRef(Arc<Pool>);
impl PoolRef {
    /// Creates `count` buffers of `len` bytes each.
    pub fn new(count: usize, len: usize) -> Self {
        Self(Arc::new(Pool {
            free: Mutex::new(vec![vec![0; len].into(); count]),
            returned: Condvar::new(),
        }))
    }

    /// Takes a buffer to draw a frame in, sleeping until one is returned if they're all in use. It still has the pixels
    /// of an older frame in it.
    pub fn take(&self) -> FrameMut {
        let mut free = self.0.free.lock();

        let pixels = loop {
            match free.pop() {
                Some(pixels) => break pixels,
                None => self.0.returned.wait(&mut free),
            }
        };

        FrameMut(UniqueArc::new(Frame {
            index: 0,
            time: Duration::ZERO,
            pixels,
            pool: Arc::clone(&self.0),
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use super::*;

    fn free(pool_ref: &PoolRef) -> usize {
        pool_ref.0.free.lock().len()
    }

    #[test]
    fn buffer_returns_after_the_last_reference() {
        let pool_ref = PoolRef::new(2, 3);

        let mut frame = pool_ref.take();
        frame.pixels_mut().copy_from_slice(&[1, 2, 3]);

        let frame_ref = frame.share(7, Duration::from_millis(5));
        let other = frame_ref.clone();
        assert_eq!(free(&pool_ref), 1);

        drop(frame_ref);
        assert_eq!(free(&pool_ref), 1);
        assert_eq!((other.index, other.time), (7, Duration::from_millis(5)));
        assert_eq!(*other.pixels, [1, 2, 3]);

        drop(other);
        assert_eq!(free(&pool_ref), 2);
    }

    #[test]
    fn unfinished_frame_returns_its_buffer() {
        let pool_ref = PoolRef::new(1, 3);

        drop(pool_ref.take());
        assert_eq!(free(&pool_ref), 1);
    }

    #[test]
    fn last_returned_buffer_is_used_first() {
        let pool_ref = PoolRef::new(3, 1);
        let frames = [pool_ref.take(), pool_ref.take(), pool_ref.take()];

        for (value, mut frame) in (1..).zip(frames) {
            frame.pixels_mut()[0] = value;
        }

        assert_eq!(pool_ref.take().pixels_mut(), [3]);
    }

    #[test]
    fn take_waits_for_a_buffer() {
        let pool_ref = PoolRef::new(1, 1);
        let frame_ref = pool_ref.take().share(0, Duration::ZERO);
        let (sender, receiver) = mpsc::channel();

        thread::scope(|scope| {
            scope.spawn(|| {
                let _frame = pool_ref.take();
                sender.send(()).unwrap();
            });

            assert!(
                receiver.recv_timeout(Duration::from_millis(50)).is_err(),
                "there was no buffer to take"
            );

            drop(frame_ref);
            receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        });
    }

    #[test]
    fn frames_can_outlive_the_pool() {
        let pool_ref = PoolRef::new(1, 1);
        let frame_ref = pool_ref.take().share(0, Duration::ZERO);

        drop(pool_ref);
        assert_eq!(*frame_ref.pixels, [0]);
    }
}
