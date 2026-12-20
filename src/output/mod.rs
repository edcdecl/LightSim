//! Everything the program writes.

use std::io;
use std::panic;
use std::thread::{self, JoinHandle};

use crossbeam::channel::{self, Sender, TrySendError};
use light_sim::Size;

use self::frame::{FrameRef, PoolRef};
use self::spec::{ImageFormat, ImageTarget, Output, Stream};

pub mod frame;
pub mod spec;
mod stream;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} isn't implemented yet")]
    NotImplemented(&'static str),

    #[error("images can't be shown in a terminal; pipe them into another program, or write them to a file")]
    Terminal,

    #[error("can't open {stream}: {source}")]
    Open { stream: Stream, source: io::Error },

    #[error("can't write to {stream}: {source}")]
    Write { stream: Stream, source: io::Error },
}

struct Writer {
    /// Has room for every frame that can exist at once, so it can never be full. [`Writers::send`] checks that.
    frames: Sender<FrameRef>,

    thread: JoinHandle<Result<(), Error>>,
}

/// An output stopped early, either because it failed or because nobody is reading it anymore.
#[derive(Debug, thiserror::Error)]
#[error("an output stopped")]
pub struct Closed;

/// Writes frames to every output, each on its own thread.
pub struct Writers(Vec<Writer>);
impl Writers {
    /// Opens every output and starts its thread. Every frame that's sent has to come from this pool.
    pub fn new(outputs: &[Output], size: Size, pool_ref: &PoolRef) -> Result<Self, Error> {
        outputs
            .iter()
            .map(|output| match output {
                Output::Images {
                    format: ImageFormat::Png { .. },
                    ..
                } => Err(Error::NotImplemented("png")),

                Output::Images {
                    target: ImageTarget::Files(_),
                    ..
                } => Err(Error::NotImplemented("one file per frame")),

                Output::Progress { .. } => Err(Error::NotImplemented("progress")),

                Output::Saved { .. } => Err(Error::NotImplemented("saved")),

                Output::Images {
                    format,
                    target: ImageTarget::Stream(stream),
                } => {
                    let mut file = stream::open(stream)?;

                    let format = format.clone();

                    let stream = stream.clone();

                    let (frames, receiver) = channel::bounded(pool_ref.capacity());

                    let thread = thread::spawn(move || {
                        stream::write_images(&format, size, receiver, &mut file)
                            .map_err(|source| Error::Write { stream, source })
                    });

                    Ok(Writer { frames, thread })
                }
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// Queues a frame for every output, without waiting.
    ///
    /// # Panics
    ///
    /// Panics if there are more frames than the pool given to [`Writers::new`] can have.
    pub fn send(&self, frame_ref: &FrameRef) -> Result<(), Closed> {
        for writer in &self.0 {
            match writer.frames.try_send(frame_ref.clone()) {
                Ok(()) => {}
                Err(TrySendError::Disconnected(_)) => return Err(Closed),
                Err(TrySendError::Full(_)) => panic!("there are more frames than buffers in the pool"),
            }
        }

        Ok(())
    }

    /// Waits for every output to write the frames it has left, and returns everything that went wrong.
    pub fn finish(self) -> Vec<Error> {
        // close every queue first, so that they all finish at the same time
        let threads: Vec<_> = self.0.into_iter().map(|writer| writer.thread).collect();

        threads
            .into_iter()
            .filter_map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|payload| panic::resume_unwind(payload))
                    .err()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crossbeam::channel::Receiver;

    use super::*;

    /// One writer that never takes a frame from its queue.
    fn stuck_writer(max_frames: usize) -> (Writers, Receiver<FrameRef>) {
        let (frames, receiver) = channel::bounded(max_frames);
        let thread = thread::spawn(|| Ok(()));

        (Writers(vec![Writer { frames, thread }]), receiver)
    }

    fn send(writers: &Writers, pool_ref: &PoolRef) -> Result<(), Closed> {
        writers.send(&pool_ref.take().unwrap().share(0, Duration::ZERO))
    }

    #[test]
    fn queue_has_room_for_every_buffer() {
        let pool_ref = PoolRef::new(3, 1);
        let (writers, receiver) = stuck_writer(3);

        for _ in 0..3 {
            send(&writers, &pool_ref).unwrap();
        }

        assert_eq!(receiver.len(), 3);
    }

    #[test]
    #[should_panic(expected = "more frames than buffers")]
    fn too_many_frames_are_a_bug() {
        let pool_ref = PoolRef::new(2, 1);
        let (writers, _receiver) = stuck_writer(1);

        for _ in 0..2 {
            send(&writers, &pool_ref).unwrap();
        }
    }

    #[test]
    fn sending_to_a_stopped_writer_fails() {
        let pool_ref = PoolRef::new(1, 1);
        let (writers, receiver) = stuck_writer(1);

        drop(receiver);
        assert!(send(&writers, &pool_ref).is_err());
    }
}
