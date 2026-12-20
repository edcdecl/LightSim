//! The order in which a band's rows are simulated.

use super::rows::BandRows;

/// The most steps in one pass.
pub const MAX_PASS_STEPS: usize = 16;

/// Chooses how many steps to run in one pass, for bands with this many pixels.
///
/// More steps use the cache better, which matters for large bands. But bands also overlap more, so for small ones, a lot of the
/// work would be done twice. It depends on the pixels and not only on the rows: with the same rows, wider bands need more
/// steps. These numbers were the fastest on a Ryzen 9 5950X.
pub fn pass_steps(band_pixels: usize) -> usize {
    match band_pixels {
        0..100_000 => 4,
        100_000..150_000 => 8,
        _ => MAX_PASS_STEPS,
    }
}

/// Every step first moves a row's waves, and then accelerates them.
#[derive(Clone, Copy, Debug)]
pub enum Action {
    Move { row: usize, step: usize },

    /// This needs the rows above and below to have moved in the same step, but not in the next one.
    Accelerate { row: usize },
}

/// Lists what to do in one pass, in order. A pass runs several steps in a single sweep over the rows, so that a row is still in
/// the cache when the next step needs it.
///
/// Each step follows two rows behind the one before it, which is as close as it can be. A row can be accelerated once the rows
/// around it have moved, and only then can the next step move it:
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
pub struct PassScheduler<'a> {
    rows: &'a BandRows,
    steps: usize,

    /// The row of the first step. The other steps are behind it.
    front: usize,
    last_front: usize,

    step: usize,

    /// Comes before anything else, if a step has two actions.
    next: Option<Action>,
}
impl<'a> PassScheduler<'a> {
    pub fn new(rows: &'a BandRows, steps: usize) -> Self {
        Self {
            rows,
            steps,
            front: rows.with_margin(steps).start,
            last_front: rows.own().end + 2 * (steps - 1),
            step: 0,
            next: None,
        }
    }
}
impl Iterator for PassScheduler<'_> {
    type Item = Action;

    fn next(&mut self) -> Option<Action> {
        if let Some(action) = self.next.take() {
            return Some(action);
        }

        while self.front <= self.last_front {
            let step = self.step;
            let row = self.front.checked_sub(2 * step);

            self.step += 1;

            if self.step == self.steps {
                self.step = 0;
                self.front += 1;
            }

            // some steps are so far behind that they haven't started yet
            let Some(row) = row else {
                continue;
            };

            let steps_after = self.steps - 1 - step;

            if row > 0 && self.rows.with_margin(steps_after).contains(&(row - 1)) {
                self.next = Some(Action::Accelerate { row: row - 1 });
            }

            if self.rows.with_margin(steps_after + 1).contains(&row) {
                return Some(Action::Move { row, step });
            }

            if let Some(action) = self.next.take() {
                return Some(action);
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Follows a schedule, and checks that everything an action needs is ready.
    fn check(rows: &BandRows, steps: usize) {
        let grid = rows.with_margin(rows.padding);

        // how often each row has been moved and accelerated
        let mut moved = vec![0; rows.total()];
        let mut accelerated = vec![0; rows.total()];

        for action in PassScheduler::new(rows, steps) {
            match action {
                Action::Move { row, step } => {
                    assert!(grid.contains(&row), "{action:?} is outside of the grid");
                    assert_eq!((moved[row], accelerated[row]), (step, step), "{action:?} is too early or late");
                    moved[row] += 1;
                }

                Action::Accelerate { row } => {
                    assert!(grid.contains(&row), "{action:?} is outside of the grid");
                    accelerated[row] += 1;

                    for needed in [row.checked_sub(1), Some(row), Some(row + 1)].into_iter().flatten() {
                        // waves outside of the grid never change
                        if needed < rows.total() && (grid.contains(&needed) || needed == row) {
                            assert_eq!(moved[needed], accelerated[row], "row {needed} isn't ready for {action:?}");
                        } else {
                            let is_padding_missing = needed >= rows.total() && rows.has_band_below;
                            assert!(!is_padding_missing, "there's no copy of row {needed} for {action:?}");
                        }
                    }
                }
            }
        }

        for row in rows.own() {
            assert_eq!((moved[row], accelerated[row]), (steps, steps), "row {row} isn't finished");
        }
    }

    #[test]
    fn everything_is_ready_when_it_is_needed() {
        for padding in 1..=MAX_PASS_STEPS {
            for count in [padding, padding + 1, 2 * padding, 50] {
                for (has_band_above, has_band_below) in [(false, false), (false, true), (true, false), (true, true)] {
                    let rows = BandRows {
                        count: count.max(padding),
                        padding,
                        has_band_above,
                        has_band_below,
                    };

                    for steps in 1..=padding {
                        check(&rows, steps);
                    }
                }
            }
        }
    }
}
