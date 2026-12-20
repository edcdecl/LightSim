//! `--dump-schedule`: a picture of how the threads split up the work of one frame.

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};

use light_sim::{Action, BandSchedule};

/// Rows that belong to a band.
const OWN: [u8; 3] = [48, 48, 48];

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

/// Draws the schedule into a PNG file. The name is used as it's given.
pub fn write(path: &Path, schedule: &[BandSchedule]) -> Result<(), ScheduleImageError> {
    let (width, height, pixels) = draw(schedule);

    let file = File::create(path).map_err(|source| ScheduleImageError::Create { path: path.to_owned(), source })?;
    let write_error = |source| ScheduleImageError::Write { path: path.to_owned(), source };

    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);

    let mut writer = encoder.write_header().map_err(write_error)?;
    writer.write_image_data(&pixels).map_err(write_error)?;
    writer.finish().map_err(write_error)
}

/// Returns the width, the height and the pixels, as red, green and blue bytes.
fn draw(schedule: &[BandSchedule]) -> (u32, u32, Vec<u8>) {
    // a column for each action, and one before each pass for waiting
    let columns = |band: &BandSchedule| band.passes.iter().map(|pass| pass.len() + 1).sum::<usize>();
    let rows = |band: &BandSchedule| band.rows + 2 * band.padding;

    let width = schedule.iter().map(columns).max().unwrap_or(0).max(1);
    let height = schedule.iter().map(rows).sum::<usize>() + schedule.len().saturating_sub(1);
    let steps = schedule.first().map_or(0, |band| band.passes.iter().map(|pass| steps_in(pass)).sum::<usize>());

    let mut pixels = vec![NOTHING; width * height];
    let mut top = 0;

    for band in schedule {
        for row in 0..rows(band) {
            let background = if (band.padding..band.padding + band.rows).contains(&row) {
                OWN
            } else if (row < band.padding && band.has_band_above) || (row >= band.padding + band.rows && band.has_band_below) {
                COPY
            } else {
                NOTHING
            };

            pixels[(top + row) * width..][..width].fill(background);
        }

        let mut column = 0;
        let mut first_step = 0;

        for pass in &band.passes {
            for row in 0..rows(band) {
                pixels[(top + row) * width + column] = BARRIER;
            }

            column += 1;

            // the step that last moved each row, which is the step that accelerates it next
            let mut moved_in = vec![0; rows(band)];

            for action in pass {
                let (row, color) = match *action {
                    Action::Move { row, step } => {
                        moved_in[row] = step;
                        (row, step_color(first_step + step, steps, 1.0))
                    }

                    Action::Accelerate { row } => (row, step_color(first_step + moved_in[row], steps, 0.5)),
                };

                pixels[(top + row) * width + column] = color;
                column += 1;
            }

            first_step += steps_in(pass);
        }

        top += rows(band) + 1;
    }

    let width = u32::try_from(width).expect("the picture is too wide");
    let height = u32::try_from(height).expect("the picture is too tall");

    (width, height, pixels.into_flattened())
}

/// How many steps a pass runs.
fn steps_in(pass: &[Action]) -> usize {
    let mut steps = 0;

    for action in pass {
        if let Action::Move { step, .. } = action {
            steps = steps.max(step + 1);
        }
    }

    steps
}

/// A different color for each step, from red through green to purple.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn step_color(step: usize, steps: usize, brightness: f32) -> [u8; 3] {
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

    use light_sim::{Size, schedule};

    use super::*;

    #[test]
    fn picture_has_a_row_for_every_row_and_a_column_for_every_action() {
        let threads = NonZeroUsize::new(3).unwrap();
        let schedule = schedule(Size::from_u32(50, 30), threads, 16);
        let (width, height, pixels) = draw(&schedule);

        let rows: usize = schedule.iter().map(|band| band.rows + 2 * band.padding).sum();
        let columns = schedule.iter().map(|band| band.passes.iter().map(|pass| pass.len() + 1).sum::<usize>()).max().unwrap();

        assert_eq!(height as usize, rows + schedule.len() - 1);
        assert_eq!(width as usize, columns);
        assert_eq!(pixels.len(), (width * height * 3) as usize);
        assert_eq!(schedule.iter().map(|band| band.rows).sum::<usize>(), 30);
    }
}
