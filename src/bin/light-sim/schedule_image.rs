//! `--dump-schedule`: a picture of how the threads split up the work of one frame.

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};

use light_sim::{Action, BandAssignment, Pass, Schedule};

/// Rows assigned to a band.
const ASSIGNED: [u8; 3] = [48, 48, 48];

/// Copies of the neighbors' rows.
const COPY: [u8; 3] = [24, 32, 80];

/// Padding outside of the grid, and lines between bands.
const NOTHING: [u8; 3] = [0, 0, 0];

/// Where all threads wait for each other.
const BARRIER: [u8; 3] = [255, 255, 255];

#[derive(Debug, thiserror::Error)]
pub enum ScheduleImageError {
    #[error("can't create {}: {source}", path.display())]
    Create { path: PathBuf, source: io::Error },

    #[error("can't write {}: {source}", path.display())]
    Write { path: PathBuf, source: png::EncodingError },
}

/// What one band does in a call to [`light_sim::Simulation::advance`].
struct BandActions<'a> {
    assignment: &'a BandAssignment,
    passes: Vec<PassActions>,
}

/// What one band does in one pass.
struct PassActions {
    pass: Pass,
    actions: Vec<Action>,
}

/// Draws what each thread does in a call to [`light_sim::Simulation::advance`] with this many steps into a PNG file. The name
/// is used as it's given.
pub fn write(path: &Path, schedule: &Schedule, steps: u32) -> Result<(), ScheduleImageError> {
    let (width, height, pixels) = draw(&band_actions(schedule, steps), steps);

    let file = File::create(path).map_err(|source| ScheduleImageError::Create { path: path.to_owned(), source })?;
    let write_error = |source| ScheduleImageError::Write { path: path.to_owned(), source };

    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);

    let mut writer = encoder.write_header().map_err(write_error)?;
    writer.write_image_data(&pixels).map_err(write_error)?;
    writer.finish().map_err(write_error)
}

fn band_actions(schedule: &Schedule, steps: u32) -> Vec<BandActions<'_>> {
    let mut bands = vec![];

    for assignment in schedule.bands() {
        let passes = schedule.passes(steps)
            .map(|pass| {
                let mut actions = vec![];
                pass.for_each_action(assignment, |action| actions.push(action));

                PassActions { pass, actions }
            })
            .collect();

        bands.push(BandActions { assignment, passes });
    }

    bands
}

/// Returns the width, the height and the pixels, as red, green and blue bytes.
fn draw(bands: &[BandActions], steps: u32) -> (u32, u32, Vec<u8>) {
    // a column for each action, and one before each pass for waiting
    let columns = |band: &BandActions| band.passes.iter().map(|pass| pass.actions.len() + 1).sum::<usize>();

    let width = bands.iter().map(columns).max().unwrap_or(0).max(1);
    let height = bands.iter().map(|band| band.assignment.total()).sum::<usize>() + bands.len().saturating_sub(1);

    let mut pixels = vec![NOTHING; width * height];
    let mut top = 0;

    for band in bands {
        let assignment = band.assignment;
        let rows = assignment.total();
        let assigned = assignment.assigned_rows();

        for row in 0..rows {
            let is_copy = (assignment.padding_above().contains(&row) && assignment.band_above().is_some())
                || (assignment.padding_below().contains(&row) && assignment.band_below().is_some());

            let background = if assigned.contains(&row) {
                ASSIGNED
            } else if is_copy {
                COPY
            } else {
                NOTHING
            };

            pixels[(top + row) * width..][..width].fill(background);
        }

        let mut column = 0;

        for PassActions { pass, actions } in &band.passes {
            for row in 0..rows {
                pixels[(top + row) * width + column] = BARRIER;
            }

            column += 1;

            let first_step = pass.first_step as usize;

            for action in actions {
                let (row, color) = match *action {
                    Action::Move { row, step } => (row, step_color(first_step + step, steps, 1.0)),
                    Action::Accelerate { row, step } => (row, step_color(first_step + step, steps, 0.5)),
                };

                pixels[(top + row) * width + column] = color;
                column += 1;
            }
        }

        top += rows + 1;
    }

    let width = u32::try_from(width).expect("the picture is too wide");
    let height = u32::try_from(height).expect("the picture is too tall");

    (width, height, pixels.into_flattened())
}

/// A different color for each step, from red through green to purple.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn step_color(step: usize, steps: u32, brightness: f32) -> [u8; 3] {
    let hue = step as f32 / steps.max(1) as f32 * 5.0;

    let channel = |offset: f32| {
        let k = (offset + hue) % 6.0;
        let value = 1.0 - (k.min(4.0 - k)).clamp(0.0, 1.0);

        (value * brightness * 255.0).round() as u8
    };

    [channel(5.0), channel(3.0), channel(1.0)]
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use light_sim::{Schedule, Size};

    use super::*;

    /// A schedule for 30 rows and 3 threads.
    fn schedule() -> Schedule {
        Schedule::new(Size::from_u32(50, 30), NonZeroUsize::new(3).unwrap())
    }

    /// What each band does in 16 steps, and the picture of it, as rows of colors.
    fn picture(schedule: &Schedule) -> (Vec<BandActions<'_>>, Vec<Vec<[u8; 3]>>) {
        let bands = band_actions(schedule, 16);
        let (width, _, pixels) = draw(&bands, 16);

        let rows = pixels.as_chunks::<3>().0
            .chunks(width as usize)
            .map(<[_]>::to_vec)
            .collect();

        (bands, rows)
    }

    #[test]
    fn every_pass_starts_with_a_white_column() {
        let schedule = schedule();
        let (bands, rows) = picture(&schedule);
        let mut top = 0;

        for band in &bands {
            let mut column = 0;

            for pass in &band.passes {
                for row in &rows[top..top + band.assignment.total()] {
                    assert_eq!(row[column], BARRIER, "the pass at column {column} doesn't start with a white column");
                }

                column += pass.actions.len() + 1;
            }

            top += band.assignment.total() + 1;
        }
    }

    #[test]
    fn rows_have_the_background_of_what_they_are() {
        let schedule = schedule();
        let (bands, rows) = picture(&schedule);
        let mut top = 0;

        for band in &bands {
            let assignment = band.assignment;

            for (row, pixels) in rows[top..top + assignment.total()].iter().enumerate() {
                let is_assigned = assignment.assigned_rows().contains(&row);

                assert!(!is_assigned || !pixels.contains(&COPY), "assigned row {row} has the color of copies");
                assert!(is_assigned || !pixels.contains(&ASSIGNED), "row {row} of the padding has the color of assigned rows");
            }

            top += assignment.total() + 1;
        }

        let own_rows: usize = bands.iter().map(|band| band.assignment.grid_rows().iter().len()).sum();
        assert_eq!(own_rows, 30, "every row of the picture belongs to one band");
    }
}
