//! Lines of text about how the run is going.

use std::time::Duration;

/// A point in the run, right after a frame was drawn.
#[derive(Clone, Copy)]
struct Moment {
    frame: u64,
    time: Duration,
}

/// Decides when there should be a line, and what it says.
pub struct Status {
    interval: Duration,

    /// The number of the first frame of this run, which is more than 0 after continuing a saved simulation.
    first_frame: u64,

    /// What the last line was about.
    written: Option<Moment>,

    /// The latest frame, if it hasn't had a line.
    skipped: Option<Moment>,
}
impl Status {
    pub fn new(interval: Duration, first_frame: u64) -> Self {
        Self {
            interval,
            first_frame,
            written: None,
            skipped: None,
        }
    }

    /// Returns a line if this is the first frame, or if it's been long enough since the last line.
    pub fn update(&mut self, frame: u64, time: Duration) -> Option<String> {
        let now = Moment { frame, time };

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
    pub fn finish(&mut self) -> Option<String> {
        self.skipped.map(|last| self.line(last))
    }

    fn line(&mut self, now: Moment) -> String {
        // the first line counts every frame since the start of the program
        let (frames, time) = match self.written {
            Some(written) => (now.frame - written.frame, now.time.saturating_sub(written.time)),
            None => (now.frame - self.first_frame + 1, now.time),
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
        lines_from(0, interval, times)
    }

    /// Like `lines`, but for a run whose frames start at this number.
    fn lines_from(first_frame: u64, interval: u64, times: &[u64]) -> Vec<String> {
        let mut status = Status::new(Duration::from_millis(interval), first_frame);

        let mut lines: Vec<_> = (first_frame..)
            .zip(times)
            .filter_map(|(frame, &time)| status.update(frame, Duration::from_millis(time)))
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

    /// After continuing a saved simulation, only the frames of this run count for the speed.
    #[test]
    fn continued_runs_count_their_own_frames() {
        assert_eq!(
            lines_from(1000, 500, &[20, 270, 520]),
            [
                "frame=1000 fps=50 time=20\n",
                // 2 frames in 500 ms
                "frame=1002 fps=4 time=520\n",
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
