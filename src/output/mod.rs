//! Everything the program writes.

use std::io::{self, ErrorKind};
use std::panic;
use std::thread::{self, JoinHandle};

use crossbeam::channel::{self, Receiver, Sender, TrySendError};

use self::format::ImageFormat;
use self::frame::{FrameRef, PoolRef};
use self::spec::{ImageTarget, Output, PathTemplate, Stream};
use self::target::OpenStream;

pub mod format;
pub mod frame;
pub mod spec;
mod status;
mod target;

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

    /// These all take frames from the same queue.
    threads: Vec<JoinHandle<Result<(), Error>>>,
}

/// Threads for each output that writes one file per frame. With the default settings, this is enough for PNGs to be
/// saved almost as fast as they're drawn, and more didn't help.
const FILE_THREADS: usize = 3;

/// Writes frames to every output, each on its own thread.
pub struct Writers(Vec<Writer>);
impl Writers {
    /// Opens every output and starts its thread. Every frame that's sent has to come from this pool.
    pub fn new(outputs: &[Output], pool_ref: &PoolRef) -> Result<Self, Error> {
        outputs
            .iter()
            .map(|output| {
                let (frames, receiver) = channel::bounded(pool_ref.capacity());

                let threads = match output {
                    Output::Images {
                        format,
                        target: ImageTarget::Stream(stream),
                    } => {
                        let format = format.clone();
                        let stream = OpenStream::open(stream.clone())?;

                        if stream.is_terminal() {
                            return Err(Error::Terminal);
                        }

                        vec![spawn(pool_ref, move || write_to_stream(format, stream, receiver))]
                    }

                    Output::Images {
                        format,
                        target: ImageTarget::Files(template),
                    } => {
                        (0..FILE_THREADS)
                            .map(|_| {
                                let format = format.clone();
                                let template = template.clone();
                                let receiver = receiver.clone();

                                spawn(pool_ref, move || write_to_files(format, &template, receiver))
                            })
                            .collect()
                    }

                    Output::Status { interval, stream } => {
                        let interval = *interval;
                        let stream = OpenStream::open(stream.clone())?;

                        vec![spawn(pool_ref, move || status::write(interval, stream, receiver))]
                    }

                    Output::Saved { .. } => return Err(Error::NotImplemented("saved")),
                };

                Ok(Writer { frames, threads })
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// Queues a frame for every output, without waiting.
    ///
    /// Outputs that have already ended don't get it. The pool is stopped by then, so it's the last one anyway.
    pub fn send(&self, frame_ref: &FrameRef) {
        for writer in &self.0 {
            match writer.frames.try_send(frame_ref.clone()) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}

                // the queue has room for every frame that the pool can have
                Err(TrySendError::Full(_)) => unreachable!(),
            }
        }
    }

    /// Waits for every output to write the frames it has left, and returns everything that went wrong.
    pub fn finish(self) -> Vec<Error> {
        // close every queue first, so that they all finish at the same time
        let writers: Vec<_> = self.0.into_iter().map(|writer| writer.threads).collect();

        writers
            .into_iter()
            .filter_map(|threads| {
                let errors: Vec<_> = threads
                    .into_iter()
                    .filter_map(|thread| {
                        thread
                            .join()
                            .unwrap_or_else(|payload| panic::resume_unwind(payload))
                            .err()
                    })
                    .collect();

                // threads of the same output usually fail for the same reason, so one error is enough
                errors.into_iter().next()
            })
            .collect()
    }
}

/// Writes every image to the same place.
fn write_to_stream(
    mut format: ImageFormat,
    mut stream: OpenStream,
    frames: Receiver<FrameRef>,
) -> Result<(), Error> {
    for frame_ref in frames {
        stream.write(|to| format.write(&frame_ref, to))?;
    }

    Ok(())
}

/// Writes each image to its own file. Several threads can do this with the same queue.
fn write_to_files(
    mut format: ImageFormat,
    template: &PathTemplate,
    frames: Receiver<FrameRef>,
) -> Result<(), Error> {
    for frame_ref in frames {
        let path = template.path(frame_ref.index, frame_ref.time);

        OpenStream::open(Stream::Path(path))?.write(|to| format.write(&frame_ref, to))?;
    }

    Ok(())
}

/// Starts a thread that stops the pool when it ends.
///
/// Threads only end early if they fail, panic, or have nobody to write to anymore, and then there's no point in drawing
/// more frames. When they end normally, the last frame has already been drawn.
fn spawn(
    pool_ref: &PoolRef,
    write: impl FnOnce() -> Result<(), Error> + Send + 'static,
) -> JoinHandle<Result<(), Error>> {
    struct StopOnDrop(PoolRef);
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            self.0.stop();
        }
    }

    let stop_on_drop = StopOnDrop(pool_ref.clone());

    thread::spawn(move || {
        let _stop_on_drop = stop_on_drop;

        match write() {
            // this is how programs like ffplay say that they've seen enough
            Err(Error::Write { source, .. }) if source.kind() == ErrorKind::BrokenPipe => Ok(()),
            result => result,
        }
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::num::NonZeroU32;
    use std::time::Duration;

    use light_sim::Size;

    use super::*;

    const PIXEL: Size = Size::square(NonZeroU32::MIN);

    /// One writer that never takes a frame from its queue.
    fn stuck_writer(max_frames: usize) -> (Writers, Receiver<FrameRef>) {
        let (frames, receiver) = channel::bounded(max_frames);

        (Writers(vec![Writer { frames, threads: vec![] }]), receiver)
    }

    fn send(writers: &Writers, pool_ref: &PoolRef) {
        writers.send(&pool_ref.take().unwrap().share(0, Duration::ZERO));
    }

    /// Draws up to `frames` single-pixel frames, and returns how many there were before the pool was stopped.
    fn draw(output: &str, frames: u8) -> (u8, Vec<Error>) {
        let pool_ref = PoolRef::new(4, PIXEL);
        let writers = Writers::new(&[output.parse().unwrap()], &pool_ref).unwrap();

        let drawn = (0..frames)
            .map_while(|index| {
                let mut frame = pool_ref.take().ok()?;
                frame.pixels_mut().fill(index);
                writers.send(&frame.share(index.into(), Duration::ZERO));
                Some(())
            })
            .count();

        (drawn.try_into().unwrap(), writers.finish())
    }

    #[test]
    fn queue_has_room_for_every_buffer() {
        let pool_ref = PoolRef::new(3, PIXEL);
        let (writers, receiver) = stuck_writer(3);

        for _ in 0..3 {
            send(&writers, &pool_ref);
        }

        assert_eq!(receiver.len(), 3);
    }

    #[test]
    #[should_panic(expected = "unreachable")]
    fn too_many_frames_are_a_bug() {
        let pool_ref = PoolRef::new(2, PIXEL);
        let (writers, _receiver) = stuck_writer(1);

        for _ in 0..2 {
            send(&writers, &pool_ref);
        }
    }

    #[test]
    fn every_frame_gets_its_own_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();

        let (drawn, errors) = draw(&format!("raw:{path}/{{:03}}"), 50);
        assert_eq!((drawn, errors.len()), (50, 0));

        assert_eq!(fs::read_dir(path).unwrap().count(), 50);

        for index in 0..50 {
            assert_eq!(fs::read(format!("{path}/{index:03}")).unwrap(), [index; 3]);
        }
    }

    #[test]
    fn stream_has_every_frame_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("frames");

        let (drawn, errors) = draw(&format!("raw:{}", path.display()), 50);
        assert_eq!((drawn, errors.len()), (50, 0));

        let expected: Vec<u8> = (0..50).flat_map(|index| [index; 3]).collect();
        assert_eq!(fs::read(path).unwrap(), expected);
    }

    #[test]
    fn only_a_closed_pipe_is_a_normal_end() {
        let pool_ref = PoolRef::new(1, PIXEL);

        let fail_with = |kind: ErrorKind| {
            let stream = Stream::Stdout;
            let source = kind.into();

            spawn(&pool_ref, || Err(Error::Write { stream, source })).join().unwrap()
        };

        assert!(fail_with(ErrorKind::BrokenPipe).is_ok());
        assert!(fail_with(ErrorKind::StorageFull).is_err());
    }

    #[test]
    fn one_failing_thread_stops_the_pool() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();

        // only frame 5 fails, because its path is a folder
        fs::create_dir(format!("{path}/5")).unwrap();

        let (drawn, errors) = draw(&format!("raw:{path}/{{}}"), 250);
        assert!((6..250).contains(&drawn), "{drawn} frames were drawn");
        assert!(matches!(errors.as_slice(), [Error::Open { .. }]), "{errors:?}");
    }

    #[test]
    fn panicking_thread_stops_the_pool() {
        let pool_ref = PoolRef::new(1, PIXEL);

        assert!(spawn(&pool_ref, || panic!("this panic is part of the test")).join().is_err());
        assert!(pool_ref.take().is_err());
    }
}
