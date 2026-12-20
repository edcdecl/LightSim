//! Everything the program writes.

use std::io;
use std::panic;
use std::thread::{self, JoinHandle};

use crossbeam::channel::{self, Receiver, Sender, TrySendError};
use triomphe::Arc;

use self::encoder::{OutputGroup, Job};
use self::format::ImageFormat;
use self::frame::{FramePool, FrameRef};
use self::image::{ImageBuffers, ImageRef};
use self::spec::{Output, PathTemplate, Stream, Target};
use self::target::OpenStream;

mod archive;
mod encoder;
pub mod format;
pub mod frame;
mod image;
mod pool;
pub mod spec;
mod target;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("images can't be shown in a terminal; pipe them into another program, or write them to a file")]
    Terminal,

    #[error("can't open {stream}: {source}")]
    Open { stream: Stream, source: io::Error },

    #[error("can't write to {stream} after {written} bytes: {source}")]
    Write {
        stream: Stream,
        written: u64,
        source: io::Error,
    },

    /// The program reading our output exited, either on purpose, like when ffplay is closed, or because it failed.
    #[error("stopped early: {stream} was closed after {written} bytes")]
    Closed { stream: Stream, written: u64 },
}

fn open_for_images(stream: &Stream) -> Result<OpenStream, Error> {
    let stream = OpenStream::open(stream.clone())?;

    if stream.is_terminal() {
        Err(Error::Terminal)
    } else {
        Ok(stream)
    }
}

/// Writes every image to the same place.
fn write_to_stream(mut stream: OpenStream, images: Receiver<ImageRef>) -> Result<(), Error> {
    for image_ref in images {
        stream.write(|to| image_ref.write(to))?;
    }

    Ok(())
}

/// Writes each image to its own file.
fn write_to_files(template: &PathTemplate, images: Receiver<ImageRef>) -> Result<(), Error> {
    for image_ref in images {
        let frame = image_ref.frame();
        let path = template.path(frame.index, frame.time);

        OpenStream::open(Stream::Path(path))?.write(|to| image_ref.write(to))?;
    }

    Ok(())
}

/// Starts a thread that stops the pool when it ends. The name is shown if it panics, and by tools like htop, where Linux
/// cuts it to 15 characters.
///
/// Threads only end early if they fail, panic, or have nobody to write to anymore, and then there's no point in drawing
/// more frames. When they end normally, the last frame has already been drawn.
fn spawn(
    name: String,
    frame_pool: &FramePool,
    write: impl FnOnce() -> Result<(), Error> + Send + 'static,
) -> JoinHandle<Result<(), Error>> {
    struct StopOnDrop(FramePool);
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            self.0.stop();
        }
    }

    let stop_on_drop = StopOnDrop(frame_pool.clone());

    thread::Builder::new()
        .name(name)
        .spawn(move || {
            let _stop_on_drop = stop_on_drop;

            write()
        })
        .expect("failed to start a thread")
}

/// Threads that encode images, shared by all outputs. With the default settings, this is enough to encode PNGs almost as fast
/// as frames are drawn, and more didn't help.
const ENCODER_THREADS: usize = 4;

/// Writes frames to every output.
///
/// Frames are turned into images once for each different format, on the encoder threads if that's slow. Each output has its
/// own thread that only writes them.
pub struct Writers {
    groups: Vec<Arc<OutputGroup>>,

    /// Has room for a job of every group for every frame that can exist at once, so it can never be full.
    jobs: Sender<Job>,

    /// Memory that the encoded images share.
    buffers: ImageBuffers,

    /// How many frames there have been.
    frames: u64,

    encoders: Vec<JoinHandle<Result<(), Error>>>,
    outputs: Vec<JoinHandle<Result<(), Error>>>,
}
impl Writers {
    /// Opens every output and starts the threads. Every frame that's sent has to come from this pool.
    pub fn new(outputs: &[Output], frame_pool: &FramePool) -> Result<Self, Error> {
        let mut queues: Vec<(&ImageFormat, Vec<Sender<ImageRef>>)> = Vec::new();
        let mut threads = Vec::with_capacity(outputs.len());

        for (number, Output { format, target }) in (1..).zip(outputs) {
            let name = format!("output {number}");
            let (images, receiver) = channel::bounded(frame_pool.capacity());

            threads.push(match target {
                Target::Stream(stream) => {
                    let stream = open_for_images(stream)?;

                    spawn(name, frame_pool, move || write_to_stream(stream, receiver))
                }

                Target::Tar { name: image_name, stream } => {
                    let image_name = image_name.clone();
                    let stream = open_for_images(stream)?;

                    spawn(name, frame_pool, move || archive::write(&image_name, stream, receiver))
                }

                Target::Files(template) => {
                    let template = template.clone();

                    spawn(name, frame_pool, move || write_to_files(&template, receiver))
                }
            });

            // outputs with the same format and options share their images
            match queues.iter_mut().find(|(other, _)| *other == format) {
                Some((_, queues)) => queues.push(images),
                None => queues.push((format, vec![images])),
            }
        }

        let groups: Vec<_> = queues
            .into_iter()
            .map(|(format, queues)| Arc::new(OutputGroup::new(format.clone(), queues)))
            .collect();

        let (jobs, receiver) = channel::bounded(frame_pool.capacity() * groups.len());

        let encoder_count = if groups.iter().any(|group| group.format.is_encoding_slow()) {
            ENCODER_THREADS
        } else {
            0
        };

        let buffers = ImageBuffers::new();

        let encoders = (1..=encoder_count)
            .map(|number| {
                let receiver = receiver.clone();
                let buffers = buffers.clone();

                spawn(format!("encoder {number}"), frame_pool, move || {
                    encoder::run_jobs(receiver, &buffers);
                    Ok(())
                })
            })
            .collect();

        Ok(Self {
            groups,
            jobs,
            buffers,
            frames: 0,
            encoders,
            outputs: threads,
        })
    }

    /// Queues a frame for every output, without waiting.
    pub fn send(&mut self, frame_ref: &FrameRef) {
        let number = self.frames;
        self.frames += 1;

        for group in &self.groups {
            if !group.format.is_encoding_slow() {
                group.deliver(number, &ImageRef::new(group.format.encode(frame_ref.clone(), &self.buffers)));
                continue;
            }

            match self.jobs.try_send(Job::new(Arc::clone(group), number, frame_ref.clone())) {
                // if the encoders have ended, the pool is stopped, so this is the last frame anyway
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}

                Err(TrySendError::Full(_)) => unreachable!(),
            }
        }
    }

    /// Waits for every output to write the frames it has left, and returns everything that went wrong.
    pub fn finish(self) -> Vec<Error> {
        // without more jobs, the encoders end. The queue of each output is closed after that, when its group is dropped by
        // the last job that uses it
        drop(self.jobs);
        drop(self.groups);

        self.encoders
            .into_iter()
            .chain(self.outputs)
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
    use std::fs;
    use std::io::Read;
    use std::num::NonZeroU32;
    use std::time::Duration;

    use light_sim::Size;

    use super::*;
    use crate::output::format::RawFormat;

    const PIXEL: Size = Size::square(NonZeroU32::MIN);

    /// One output that never takes an image from its queue.
    fn stuck_output(max_frames: usize) -> (Writers, Receiver<ImageRef>) {
        let (images, receiver) = channel::bounded(max_frames);

        let writers = Writers {
            groups: vec![Arc::new(OutputGroup::new(ImageFormat::Raw(RawFormat), vec![images]))],
            jobs: channel::bounded(0).0,
            buffers: ImageBuffers::new(),
            frames: 0,
            encoders: vec![],
            outputs: vec![],
        };

        (writers, receiver)
    }

    fn outputs(outputs: &[&str]) -> Vec<Output> {
        outputs.iter().map(|output| output.parse().unwrap()).collect()
    }

    fn send(writers: &mut Writers, frame_pool: &FramePool) {
        writers.send(&frame_pool.take().unwrap().share(0, Duration::ZERO));
    }

    /// Draws up to `frames` single-pixel frames, and returns how many there were before the pool was stopped.
    fn draw(to: &[&str], frames: u8) -> (u8, Vec<Error>) {
        let frame_pool = FramePool::new(4, PIXEL);
        let mut writers = Writers::new(&outputs(to), &frame_pool).unwrap();

        let drawn = (0..frames)
            .map_while(|index| {
                let mut frame = frame_pool.take().ok()?;
                frame.pixels_mut().fill(index);
                writers.send(&frame.share(index.into(), Duration::ZERO));
                Some(())
            })
            .count();

        (drawn.try_into().unwrap(), writers.finish())
    }

    #[test]
    fn queue_has_room_for_every_buffer() {
        let frame_pool = FramePool::new(3, PIXEL);
        let (mut writers, receiver) = stuck_output(3);

        for _ in 0..3 {
            send(&mut writers, &frame_pool);
        }

        assert_eq!(receiver.len(), 3);
    }

    #[test]
    #[should_panic(expected = "unreachable")]
    fn too_many_frames_are_a_bug() {
        let frame_pool = FramePool::new(2, PIXEL);
        let (mut writers, _receiver) = stuck_output(1);

        for _ in 0..2 {
            send(&mut writers, &frame_pool);
        }
    }

    #[test]
    fn every_frame_gets_its_own_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();

        let (drawn, errors) = draw(&[&format!("raw:{path}/{{:03}}")], 50);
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

        let (drawn, errors) = draw(&[&format!("raw:{}", path.display())], 50);
        assert_eq!((drawn, errors.len()), (50, 0));

        let expected: Vec<u8> = (0..50).flat_map(|index| [index; 3]).collect();
        assert_eq!(fs::read(path).unwrap(), expected);
    }

    #[test]
    fn png_stream_is_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();

        let (drawn, errors) = draw(&[&format!("png:{path}/stream"), &format!("png:{path}/{{:03}}")], 200);
        assert_eq!((drawn, errors.len()), (200, 0));

        let files: Vec<u8> = (0..200)
            .flat_map(|index| fs::read(format!("{path}/{index:03}")).unwrap())
            .collect();

        assert!(fs::read(format!("{path}/stream")).unwrap() == files);
    }

    #[test]
    fn tar_has_the_same_images_as_separate_files() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();

        for format in ["png", "ppm", "raw"] {
            let (drawn, errors) = draw(
                &[&format!("tar:{format}:{path}/tar"), &format!("{format}:{path}/{{:05}}.{format}")],
                50,
            );
            assert_eq!((drawn, errors.len()), (50, 0));

            let mut archive = tar::Archive::new(fs::File::open(format!("{path}/tar")).unwrap());

            let names: Vec<_> = archive
                .entries()
                .unwrap()
                .map(|entry| {
                    let mut entry = entry.unwrap();
                    let name = entry.path().unwrap().to_str().unwrap().to_owned();

                    let mut image = Vec::new();
                    entry.read_to_end(&mut image).unwrap();
                    assert!(image == fs::read(format!("{path}/{name}")).unwrap(), "{name} is different");

                    name
                })
                .collect();

            let expected: Vec<_> = (0..50).map(|index| format!("{index:05}.{format}")).collect();
            assert_eq!(names, expected);
        }
    }

    #[test]
    fn same_images_are_only_encoded_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();
        let frame_pool = FramePool::new(1, PIXEL);

        let groups = |formats: [&str; 3]| {
            let to: Vec<_> = (0..).zip(formats).map(|(i, format)| format!("{format}:{path}/{i}")).collect();
            let to: Vec<_> = to.iter().map(String::as_str).collect();

            Writers::new(&outputs(&to), &frame_pool).unwrap().groups.len()
        };

        assert_eq!(groups(["png", "png,compression=fast", "PNG"]), 1);
        assert_eq!(groups(["png", "ppm", "png"]), 2);
        assert_eq!(groups(["png", "png,compression=high", "raw"]), 3);
    }

    #[test]
    fn one_failing_thread_stops_the_pool() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();

        // only frame 5 fails, because its path is a folder
        fs::create_dir(format!("{path}/5")).unwrap();

        let (drawn, errors) = draw(&[&format!("raw:{path}/{{}}")], 250);
        assert!((6..250).contains(&drawn), "{drawn} frames were drawn");
        assert!(matches!(errors.as_slice(), [Error::Open { .. }]), "{errors:?}");
    }

    #[test]
    fn panicking_thread_stops_the_pool() {
        let frame_pool = FramePool::new(1, PIXEL);

        let thread = spawn("test".to_owned(), &frame_pool, || panic!("this panic is part of the test"));
        assert_eq!(thread.thread().name(), Some("test"));
        assert!(thread.join().is_err());
        assert!(frame_pool.take().is_err());
    }
}
