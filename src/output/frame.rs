//! Frames that are shared between outputs, and the buffers they reuse.

use std::mem;
use std::ops::Deref;
use std::time::Duration;

use light_sim::Size;
use parking_lot::{Condvar, Mutex};
use triomphe::{Arc, UniqueArc};

/// One image. Its buffer goes back to the pool when this is dropped.
pub struct Frame {
    /// Starts from 0.
    pub index: u64,

    /// When the frame was drawn, since the start of the program.
    pub time: Duration,

    pub size: Size,

    /// Red, green and blue bytes for each pixel, row by row from the top.
    pub pixels: Box<[u8]>,

    pool: Arc<Pool>,
}
impl Drop for Frame {
    fn drop(&mut self) {
        self.pool.state.lock().free.push(mem::take(&mut self.pixels));
        self.pool.changed.notify_one();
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

struct State {
    /// The most recently returned buffer is last, and gets used first because it's the most likely to be in the cache.
    free: Vec<Box<[u8]>>,

    stopped: bool,
}

struct Pool {
    state: Mutex<State>,

    /// Notified when a buffer is returned or the pool is stopped.
    changed: Condvar,

    capacity: usize,

    size: Size,
}

/// The pool was stopped, so no more frames should be drawn.
#[derive(Debug, PartialEq, thiserror::Error)]
#[error("the frame pool was stopped")]
pub struct Stopped;

/// A fixed number of pixel buffers. This limits how far the simulation can get ahead of the slowest output.
#[derive(Clone)]
pub struct PoolRef(Arc<Pool>);
impl PoolRef {
    /// Creates buffers for `count` frames of this size.
    pub fn new(count: usize, size: Size) -> Self {
        let len = size.width.get() as usize * size.height.get() as usize * 3;

        Self(Arc::new(Pool {
            state: Mutex::new(State {
                free: vec![vec![0; len].into(); count],
                stopped: false,
            }),

            changed: Condvar::new(),
            capacity: count,
            size,
        }))
    }

    /// The most frames that can exist at once.
    pub fn capacity(&self) -> usize {
        self.0.capacity
    }

    /// Takes a buffer to draw a frame in, sleeping until one is returned if they're all in use. It still has the pixels
    /// of an older frame in it.
    ///
    /// Once the pool is stopped, this always fails, even if there are free buffers.
    pub fn take(&self) -> Result<FrameMut, Stopped> {
        let mut state = self.0.state.lock();

        let pixels = loop {
            if state.stopped {
                return Err(Stopped);
            }

            match state.free.pop() {
                Some(pixels) => break pixels,
                None => self.0.changed.wait(&mut state),
            }
        };

        Ok(FrameMut(UniqueArc::new(Frame {
            index: 0,
            time: Duration::ZERO,
            size: self.0.size,
            pixels,
            pool: Arc::clone(&self.0),
        })))
    }

    /// Makes every [`PoolRef::take`] fail from now on, including ones that are already waiting. Frames that have been
    /// taken aren't affected.
    pub fn stop(&self) {
        self.0.state.lock().stopped = true;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::sync::mpsc;
    use std::thread;

    use super::*;

    const PIXEL: Size = Size::square(NonZeroU32::MIN);

    fn free(pool_ref: &PoolRef) -> usize {
        pool_ref.0.state.lock().free.len()
    }

    #[test]
    fn buffer_returns_after_the_last_reference() {
        let pool_ref = PoolRef::new(2, PIXEL);

        let mut frame = pool_ref.take().unwrap();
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
        let pool_ref = PoolRef::new(1, PIXEL);

        drop(pool_ref.take().unwrap());
        assert_eq!(free(&pool_ref), 1);
    }

    #[test]
    fn last_returned_buffer_is_used_first() {
        let pool_ref = PoolRef::new(3, PIXEL);
        let frames = [pool_ref.take().unwrap(), pool_ref.take().unwrap(), pool_ref.take().unwrap()];

        for (value, mut frame) in (1..).zip(frames) {
            frame.pixels_mut()[0] = value;
        }

        assert_eq!(pool_ref.take().unwrap().pixels_mut()[0], 3);
    }

    #[test]
    fn take_waits_for_a_buffer() {
        let pool_ref = PoolRef::new(1, PIXEL);
        let frame_ref = pool_ref.take().unwrap().share(0, Duration::ZERO);
        let (sender, receiver) = mpsc::channel();

        thread::scope(|scope| {
            scope.spawn(|| {
                let _frame = pool_ref.take().unwrap();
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
    fn stopping_wakes_a_waiting_take() {
        let pool_ref = PoolRef::new(1, PIXEL);
        let frame_ref = pool_ref.take().unwrap().share(0, Duration::ZERO);
        let (sender, receiver) = mpsc::channel();

        // not scoped, so that a take that never wakes up fails the test instead of hanging it
        thread::spawn({
            let pool_ref = pool_ref.clone();
            move || sender.send(pool_ref.take().err())
        });

        assert!(
            receiver.recv_timeout(Duration::from_millis(50)).is_err(),
            "there was no buffer to take"
        );

        pool_ref.stop();
        assert_eq!(receiver.recv_timeout(Duration::from_secs(10)), Ok(Some(Stopped)));

        // the frame that was already taken still works
        assert_eq!(*frame_ref.pixels, [0; 3]);
        drop(frame_ref);
        assert_eq!(free(&pool_ref), 1);
    }

    #[test]
    fn stopped_pool_has_no_frames_even_with_free_buffers() {
        let pool_ref = PoolRef::new(2, PIXEL);

        pool_ref.stop();
        assert_eq!(free(&pool_ref), 2);
        assert_eq!(pool_ref.take().err(), Some(Stopped));
    }

    #[test]
    fn frames_can_outlive_the_pool() {
        let pool_ref = PoolRef::new(1, PIXEL);
        let frame_ref = pool_ref.take().unwrap().share(0, Duration::ZERO);

        drop(pool_ref);
        assert_eq!(*frame_ref.pixels, [0; 3]);
    }
}
