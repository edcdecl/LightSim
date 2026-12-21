//! Who does what and when: how the rows are split between threads, how many steps run between the times they wait for each
//! other, and in which order a band's rows are simulated.

use std::num::NonZeroUsize;
use std::range::Range;

use super::settings::Size;

/// The most steps in one pass.
pub const MAX_PASS_STEPS: usize = 16;

/// Some steps that each band runs without waiting for the others.
#[derive(Clone, Copy, Debug)]
pub struct Pass {
    /// Counted from the first pass of a call to [`crate::Simulation::advance`].
    pub index: usize,

    /// Counted from the start of the call to [`crate::Simulation::advance`].
    pub first_step: u32,

    pub steps: usize,
}
impl Pass {
    /// Calls `act` for everything a band does in this pass, in order. Steps in the actions are counted from the start of the
    /// pass. A pass runs several steps in a single sweep over the rows, so that a row is still in the cache when the next step
    /// needs it.
    ///
    /// Each step follows two rows behind the one before it, which is as close as it can be. A row can be accelerated once the
    /// rows around it have moved, and only then can the next step move it:
    ///
    /// ```text
    /// row 5   step 0 moves it
    /// row 4   step 0 accelerates it
    /// row 3   step 1 moves it
    /// row 2   step 1 accelerates it
    /// ```
    ///
    /// The copies of other bands' rows get outdated from the outside in, by one row per step, because the rows next to them are
    /// missing. Each step leaves out the rows that the steps after it don't need anymore.
    pub fn for_each_action(self, assignment: &BandAssignment, mut act: impl FnMut(Action)) {
        let steps = self.steps;

        // the row of the first step. The other steps are behind it
        let first_front = assignment.with_margin(steps).start;
        let last_front = assignment.assigned_rows().end + 2 * (steps - 1);

        for front in first_front..=last_front {
            for step in 0..steps {
                // this step and the ones after it are so far behind that they haven't started yet
                let Some(row) = front.checked_sub(2 * step) else {
                    break;
                };

                let steps_after = steps - 1 - step;

                if assignment.with_margin(steps_after + 1).contains(&row) {
                    act(Action::Move { row, step });
                }

                if row > 0 && assignment.with_margin(steps_after).contains(&(row - 1)) {
                    act(Action::Accelerate { row: row - 1, step });
                }
            }
        }
    }
}

/// What the schedule gives one band: which rows of the grid it simulates, how many copies of its neighbors' rows it keeps
/// around them, and which bands those copies come from.
///
/// ```text
///   padding above   copies of the last rows of the band above
/// ┌ assigned rows   the band itself. Its first and last rows are shared with the bands above and below
/// └
///   padding below   copies of the first rows of the band below
/// ```
///
/// A band's rows are numbered from the first row of its padding above. Where there's no band above or below, the padding is
/// outside of the grid, and waves there always stay at zero.
#[derive(Clone, Debug)]
pub struct BandAssignment {
    /// The rows of the grid that belong to it.
    grid_rows: Range<usize>,

    /// Rows of copies on each side.
    padding: usize,

    /// The bands that the copies come from, if any.
    band_above: Option<usize>,
    band_below: Option<usize>,
}
impl BandAssignment {
    /// The rows of the grid that belong to it.
    #[must_use]
    pub fn grid_rows(&self) -> Range<usize> {
        self.grid_rows
    }

    /// Rows of copies on each side.
    #[must_use]
    pub fn padding(&self) -> usize {
        self.padding
    }

    /// The band that the copies above come from, if any.
    #[must_use]
    pub fn band_above(&self) -> Option<usize> {
        self.band_above
    }

    /// The band that the copies below come from, if any.
    #[must_use]
    pub fn band_below(&self) -> Option<usize> {
        self.band_below
    }

    /// Number of rows with the padding.
    #[must_use]
    pub fn total(&self) -> usize {
        self.grid_rows.iter().len() + 2 * self.padding
    }

    /// The rows assigned to the band, numbered from the first row of its padding above. [`BandAssignment::grid_rows`]
    /// has the same rows, numbered in the whole grid.
    #[must_use]
    pub fn assigned_rows(&self) -> Range<usize> {
        Range { start: self.padding, end: self.padding + self.grid_rows.iter().len() }
    }

    #[must_use]
    pub fn padding_above(&self) -> Range<usize> {
        Range { start: 0, end: self.padding }
    }

    #[must_use]
    pub fn padding_below(&self) -> Range<usize> {
        Range { start: self.assigned_rows().end, end: self.total() }
    }

    /// The rows that the band above needs copies of.
    #[must_use]
    pub fn first_shared(&self) -> Range<usize> {
        let start = self.assigned_rows().start;

        Range { start, end: start + self.padding }
    }

    /// The rows that the band below needs copies of.
    #[must_use]
    pub fn last_shared(&self) -> Range<usize> {
        let end = self.assigned_rows().end;

        Range { start: end - self.padding, end }
    }

    /// The band and this many rows around it, without the ones that are outside of the grid.
    #[must_use]
    pub fn with_margin(&self, margin: usize) -> Range<usize> {
        let assigned = self.assigned_rows();

        let above = if self.band_above.is_some() { margin } else { 0 };
        let below = if self.band_below.is_some() { margin } else { 0 };

        Range { start: assigned.start - above, end: assigned.end + below }
    }
}

/// Every step first moves a row's waves, and then accelerates them. Steps are counted from the start of the pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Move { row: usize, step: usize },

    /// This needs the rows above and below to have moved in the same step, but not in the next one.
    Accelerate { row: usize, step: usize },
}

/// How the rows are split into bands, one for each thread, and how many steps run in each pass. It's chosen once and doesn't
/// change.
#[derive(Clone, Debug)]
pub struct Schedule {
    size: Size,

    /// Rows in each band, except that the last one can be shorter.
    band_rows: usize,

    /// The most steps in one pass, which is also how many rows of padding each band has.
    pass_steps: usize,

    /// From the top.
    bands: Vec<BandAssignment>,
}
impl Schedule {
    /// Chooses the fastest schedule for this size and number of threads.
    #[must_use]
    pub fn new(size: Size, threads: NonZeroUsize) -> Self {
        Self::with_steps(size, threads, None)
    }

    /// Like [`Schedule::new`], but with at most this many steps in each pass, for measuring. It can't be more than
    /// [`MAX_PASS_STEPS`] or the rows of the smallest band.
    #[must_use]
    pub fn with_pass_steps(size: Size, threads: NonZeroUsize, pass_steps: NonZeroUsize) -> Self {
        Self::with_steps(size, threads, Some(pass_steps.get()))
    }

    fn with_steps(size: Size, threads: NonZeroUsize, pass_steps: Option<usize>) -> Self {
        let width = size.width.get() as usize;
        let height = size.height.get() as usize;

        let band_rows = height.div_ceil(threads.get());
        let band_count = height.div_ceil(band_rows);

        // the last band can be shorter, and the copies can't reach past a band's direct neighbors
        let last_band_rows = height - (band_count - 1) * band_rows;
        let pass_steps = pass_steps.unwrap_or(Self::best_pass_steps(band_rows * width)).min(MAX_PASS_STEPS).min(last_band_rows);

        let bands = (0..band_count)
            .map(|index| {
                let is_last = index == band_count - 1;

                let first_row = index * band_rows;
                let rows = if is_last { last_band_rows } else { band_rows };

                BandAssignment {
                    grid_rows: Range { start: first_row, end: first_row + rows },
                    padding: pass_steps,
                    band_above: if index > 0 { Some(index - 1) } else { None },
                    band_below: if is_last { None } else { Some(index + 1) },
                }
            })
            .collect();

        Self { size, band_rows, pass_steps, bands }
    }

    /// Chooses how many steps to run in one pass, for bands with this many pixels.
    ///
    /// More steps use the cache better, which matters for large bands. But bands also overlap more, so for small ones, a lot of
    /// the work would be done twice. It depends on the pixels and not only on the rows: with the same rows, wider bands need
    /// more steps. These numbers were the fastest on a Ryzen 9 5950X.
    fn best_pass_steps(band_pixels: usize) -> usize {
        match band_pixels {
            0..100_000 => 4,
            100_000..150_000 => 8,
            _ => MAX_PASS_STEPS,
        }
    }

    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    /// The bands from the top, one for each thread.
    #[must_use]
    pub fn bands(&self) -> &[BandAssignment] {
        &self.bands
    }

    /// Rows in each band, except that the last one can be shorter.
    #[must_use]
    pub fn band_rows(&self) -> usize {
        self.band_rows
    }

    /// The most steps in one pass.
    #[must_use]
    pub fn pass_steps(&self) -> usize {
        self.pass_steps
    }

    /// Splits some steps into passes. Before each pass, all threads wait for each other.
    pub fn passes(&self, steps: u32) -> impl Iterator<Item = Pass> + use<> {
        let pass_steps = self.pass_steps;

        (0..steps).step_by(pass_steps)
            .enumerate()
            .map(move |(index, first_step)| Pass {
                index,
                first_step,
                steps: (first_step..steps).take(pass_steps).count(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Follows a schedule, and checks that everything an action needs is ready.
    fn check(assignment: &BandAssignment, steps: usize) {
        let grid = assignment.with_margin(assignment.padding);

        // how often each row has been moved and accelerated
        let mut moved = vec![0; assignment.total()];
        let mut accelerated = vec![0; assignment.total()];

        let pass = Pass { index: 0, first_step: 0, steps };

        pass.for_each_action(assignment, |action| {
            match action {
                Action::Move { row, step } => {
                    assert!(grid.contains(&row), "{action:?} is outside of the grid");
                    assert_eq!((moved[row], accelerated[row]), (step, step), "{action:?} is too early or late");
                    moved[row] += 1;
                }

                Action::Accelerate { row, step } => {
                    assert!(grid.contains(&row), "{action:?} is outside of the grid");
                    assert_eq!(accelerated[row], step, "{action:?} has the wrong step");
                    accelerated[row] += 1;

                    for needed in [row.checked_sub(1), Some(row), Some(row + 1)].into_iter().flatten() {
                        // waves outside of the grid never change
                        if needed < assignment.total() && (grid.contains(&needed) || needed == row) {
                            assert_eq!(moved[needed], accelerated[row], "row {needed} isn't ready for {action:?}");
                        } else {
                            let is_padding_missing = needed >= assignment.total() && assignment.band_below.is_some();
                            assert!(!is_padding_missing, "there's no copy of row {needed} for {action:?}");
                        }
                    }
                }
            }
        });

        for row in assignment.assigned_rows() {
            assert_eq!((moved[row], accelerated[row]), (steps, steps), "row {row} isn't finished");
        }
    }

    #[test]
    fn everything_is_ready_when_it_is_needed() {
        for padding in 1..=MAX_PASS_STEPS {
            for count in [padding, padding + 1, 2 * padding, 50] {
                for (has_band_above, has_band_below) in [(false, false), (false, true), (true, false), (true, true)] {
                    let assignment = BandAssignment {
                        grid_rows: Range { start: 0, end: count.max(padding) },
                        padding,
                        band_above: if has_band_above { Some(0) } else { None },
                        band_below: if has_band_below { Some(1) } else { None },
                    };

                    for steps in 1..=padding {
                        check(&assignment, steps);
                    }
                }
            }
        }
    }
}
