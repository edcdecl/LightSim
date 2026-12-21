//! Turns frames into images, and delivers them to outputs in order.

use crossbeam::channel::{Receiver, Sender, TrySendError};
use parking_lot::{Condvar, Mutex};
use triomphe::Arc;

use super::format::ImageFormat;
use super::frame::FrameRef;
use super::image::{ImageBuffers, ImageRef};

/// How far a group is. Frames are numbered in the order that they're drawn, starting from 0.
///
/// Threads can miss changes while they're waiting, but that's fine, because nothing here ever goes back to an earlier
/// value. `next` only goes up, and it stays at an image's number until that image is delivered. `missing` only goes down
/// once it's set. So once a thread can continue or has to give up, that stays true until it wakes up and notices.
struct Progress {
    /// The number of the next image to deliver.
    next: u64,

    /// The first image that will never be delivered, because something went wrong.
    missing: Option<u64>,
}

/// Outputs that get the same images, because they have the same format and options.
pub struct OutputGroup {
    pub format: ImageFormat,

    /// The queue of each output. They have room for every image that can exist at once, so they can never be full.
    outputs: Vec<Sender<ImageRef>>,

    progress: Mutex<Progress>,

    /// Notified when the progress changes.
    changed: Condvar,
}
impl OutputGroup {
    pub fn new(format: ImageFormat, outputs: Vec<Sender<ImageRef>>) -> Self {
        Self {
            format,
            outputs,
            progress: Mutex::new(Progress { next: 0, missing: None }),
            changed: Condvar::new(),
        }
    }

    /// Queues an image for every output, after waiting for all images before it. Does nothing if one of those is missing.
    ///
    /// Outputs that have already ended don't get it. The frame pool is stopped by then, so there won't be many more.
    pub fn deliver(&self, number: u64, image_ref: &ImageRef) {
        let mut progress = self.progress.lock();

        while progress.next != number {
            if progress.missing.is_some_and(|missing| missing < number) {
                return;
            }

            self.changed.wait(&mut progress);
        }

        for output in &self.outputs {
            match output.try_send(image_ref.clone()) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}

                // the queue has room for an image of every frame that the pool can have
                Err(TrySendError::Full(_)) => unreachable!(),
            }
        }

        progress.next += 1;
        self.changed.notify_all();
    }

    /// Lets go of everything that's waiting for this image.
    fn skip(&self, number: u64) {
        let mut progress = self.progress.lock();

        progress.missing = Some(progress.missing.map_or(number, |missing| missing.min(number)));

        self.changed.notify_all();
    }
}

/// A frame to encode for a group.
pub struct Job {
    group: Arc<OutputGroup>,
    number: u64,
    frame_ref: FrameRef,
    is_done: bool,
}
impl Job {
    pub fn new(group: Arc<OutputGroup>, number: u64, frame_ref: FrameRef) -> Self {
        Self {
            group,
            number,
            frame_ref,
            is_done: false,
        }
    }

    fn run(mut self, buffers: &ImageBuffers) {
        let image = self.group.format.encode(self.frame_ref.clone(), buffers);

        self.group.deliver(self.number, &ImageRef::new(image));

        self.is_done = true;
    }
}
impl Drop for Job {
    /// If the job couldn't be finished, for example because its thread panicked, nothing should wait for its image.
    fn drop(&mut self) {
        if !self.is_done {
            self.group.skip(self.number);
        }
    }
}

/// Runs jobs until there are no more. Several threads can do this with the same queue.
///
/// Jobs have to be queued in order, so that a thread only ever waits for images that other threads are working on.
pub fn run_jobs(jobs: Receiver<Job>, buffers: &ImageBuffers) {
    for job in jobs {
        job.run(buffers);
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::thread;
    use std::time::Duration;

    use crossbeam::channel;
    use light_sim::Size;

    use super::*;
    use crate::output::format::RawFormat;
    use crate::output::frame::FramePool;

    const FRAMES: usize = 4;

    fn group() -> (Arc<OutputGroup>, Receiver<ImageRef>) {
        let (output, receiver) = channel::bounded(FRAMES);

        (Arc::new(OutputGroup::new(ImageFormat::Raw(RawFormat), vec![output])), receiver)
    }

    fn jobs(group: &Arc<OutputGroup>) -> Vec<Job> {
        let frame_pool = FramePool::new(FRAMES, Size::square(NonZeroU32::MIN));

        (0..FRAMES as u64)
            .map(|number| {
                let frame_ref = frame_pool.take().unwrap().share(number, Duration::ZERO);
                Job::new(Arc::clone(group), number, frame_ref)
            })
            .collect()
    }

    /// The numbers of every image that was delivered, once the group is gone.
    fn delivered(group: Arc<OutputGroup>, images: &Receiver<ImageRef>) -> Vec<u64> {
        drop(group);
        images.iter().map(|image_ref| image_ref.frame().index).collect()
    }

    #[test]
    fn images_are_delivered_in_order() {
        let (group, images) = group();

        thread::scope(|scope| {
            // later images are finished first
            for job in jobs(&group).into_iter().rev() {
                scope.spawn(|| job.run(&ImageBuffers::new()));
                thread::sleep(Duration::from_millis(5));
            }
        });

        assert_eq!(delivered(group, &images), [0, 1, 2, 3]);
    }

    #[test]
    fn nothing_waits_for_an_image_that_never_comes() {
        let (group, images) = group();
        let mut jobs = jobs(&group);

        thread::scope(|scope| {
            let skipped = jobs.remove(2);
            let first = jobs.remove(0);

            // these are images 1 and 3, and both have to wait
            for job in jobs {
                scope.spawn(|| job.run(&ImageBuffers::new()));
            }

            thread::sleep(Duration::from_millis(5));
            drop(skipped);

            // image 1 can still be delivered, because it comes before the one that's missing
            thread::sleep(Duration::from_millis(5));
            first.run(&ImageBuffers::new());
        });

        assert_eq!(delivered(group, &images), [0, 1]);
    }
}
