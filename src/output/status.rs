//! Writes a line of text about the current frame now and then.

use std::io::Write;
use std::time::Duration;

use crossbeam::channel::Receiver;

use super::Error;
use super::frame::FrameRef;
use super::target::OpenStream;

pub fn write(interval: Duration, mut stream: OpenStream, frames: Receiver<FrameRef>) -> Result<(), Error> {
    let mut status = Status::new(interval);

    let mut write_line = |line: Option<String>| match line {
        Some(line) => stream.write(|to| to.write_all(line.as_bytes())),
        None => Ok(()),
    };

    for frame_ref in frames {
        let now = Moment {
            frame: frame_ref.index,
            time: frame_ref.time,
        };

        // writing can take a while, and the simulation might need the buffer
        drop(frame_ref);

        write_line(status.update(now))?;
    }

    write_line(status.finish())
}

/// A point in the run, right after a frame was drawn.
#[derive(Clone, Copy)]
struct Moment {
    frame: u64,
    time: Duration,
}

/// Decides when there should be a line, and what it says.
struct Status {
    interval: Duration,

    /// What the last line was about.
    written: Option<Moment>,

    /// The latest frame, if it hasn't had a line.
    skipped: Option<Moment>,
}
impl Status {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            written: None,
            skipped: None,
        }
    }

    /// Returns a line if this is the first frame, or if it's been long enough since the last line.
    fn update(&mut self, now: Moment) -> Option<String> {
        let is_due = self
            .written
            .is_none_or(|written| now.time.saturating_sub(written.time) >= self.interval);

        if is_due {
            Some(self.line(now))
        } else {
            self.skipped = Some(now);
            None
        }
    }

    /// Returns a line about the last frame, unless it already had one.
    fn finish(&mut self) -> Option<String> {
        self.skipped.map(|last| self.line(last))
    }

    fn line(&mut self, now: Moment) -> String {
        // the first line counts every frame since the start of the program
        let (frames, time) = match self.written {
            Some(written) => (now.frame - written.frame, now.time.saturating_sub(written.time)),
            None => (now.frame + 1, now.time),
        };

        #[expect(clippy::cast_precision_loss, reason = "it's rounded to a whole number anyway")]
        let fps = if time.is_zero() {
            0.0
        } else {
            frames as f64 / time.as_secs_f64()
        };

        self.written = Some(now);
        self.skipped = None;

        format!("frame={} fps={fps:.0} time={}\n", now.frame, now.time.as_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every line for frames that were drawn at these times, in milliseconds.
    fn lines(interval: u64, times: &[u64]) -> Vec<String> {
        let mut status = Status::new(Duration::from_millis(interval));

        let mut lines: Vec<_> = (0..)
            .zip(times)
            .filter_map(|(frame, &time)| {
                status.update(Moment {
                    frame,
                    time: Duration::from_millis(time),
                })
            })
            .collect();

        lines.extend(status.finish());
        lines
    }

    #[test]
    fn lines_are_an_interval_apart() {
        assert_eq!(
            lines(500, &[20, 270, 519, 520, 900, 1100, 1200]),
            [
                "frame=0 fps=50 time=20\n",
                // 3 frames in 500 ms
                "frame=3 fps=6 time=520\n",
                // 2 frames in 580 ms
                "frame=5 fps=3 time=1100\n",
                // the last frame, even though it's too early
                "frame=6 fps=10 time=1200\n",
            ]
        );
    }

    #[test]
    fn last_frame_is_not_repeated() {
        assert_eq!(lines(500, &[10]), ["frame=0 fps=100 time=10\n"]);
        assert_eq!(lines(500, &[10, 510]).len(), 2);
        assert_eq!(lines(500, &[]), [""; 0]);
    }

    #[test]
    fn no_interval_means_every_frame() {
        assert_eq!(
            lines(0, &[10, 10, 12]),
            [
                "frame=0 fps=100 time=10\n",
                // there's no speed if no time has passed
                "frame=1 fps=0 time=10\n",
                "frame=2 fps=500 time=12\n",
            ]
        );
    }
}
