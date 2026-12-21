#![warn(clippy::pedantic)]

use std::io::{self, Write};
use std::num::NonZeroU64;
use std::process::{self, ExitCode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use light_sim::{Schedule, Scene, Simulation};

use self::args::Args;
use self::output::frame::FramePool;
use self::output::{Error, Writers};
use self::status::Status;

mod args;
mod object_spec;
mod output;
mod schedule_image;
mod status;

/// How many frames can be drawn, encoded or waiting to be written at once. More than this didn't help.
const FRAME_BUFFERS: usize = 6;

/// The exit code that shells give programs that were killed for writing to a closed pipe, which is 128 + SIGPIPE.
const CLOSED_PIPE: u8 = 141;

/// The exit code that shells give programs that were stopped with Ctrl-C, which is 128 + SIGINT.
const INTERRUPTED: u8 = 130;

static IS_INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// Makes the first Ctrl-C stop the frame pool, so that the frames that are already drawn can still be written. The second one
/// quits right away, because an output can be stuck writing to a pipe that nobody reads.
fn handle_ctrl_c(frame_pool: FramePool) {
    ctrlc::set_handler(move || {
        if IS_INTERRUPTED.swap(true, Ordering::Relaxed) {
            process::exit(INTERRUPTED.into());
        }

        frame_pool.stop();
        print("finishing the last frames, press Ctrl-C again to quit now\n");
    })
    .expect("failed to set the Ctrl-C handler");
}

/// Writes to stderr. Unlike `eprint!`, this doesn't panic if stderr was closed.
fn print(text: &str) {
    let _ = io::stderr().write_all(text.as_bytes());
}

/// Draws and writes every frame, numbered from `first_frame`. Fails if an output can't be opened, and otherwise returns what
/// went wrong later.
fn run(args: &Args, scene: &Scene, first_frame: u64, start: Instant) -> Result<Vec<Error>, Error> {
    let frame_pool = FramePool::new(FRAME_BUFFERS, args.size);

    // before creating the simulation, so that mistakes are reported right away
    let mut writers = Writers::new(&args.outputs, &frame_pool)?;

    // after opening the outputs, because that can wait for the other end of a pipe, and there's nothing to finish yet
    handle_ctrl_c(frame_pool.clone());

    let mut simulation = match args.threads {
        Some(threads) => Simulation::with_threads(scene, threads, args.as_settings()),
        None => Simulation::new(scene, args.as_settings()),
    };

    let mut status = args.status.map(|interval| Status::new(interval, first_frame));

    let end = first_frame.saturating_add(args.frames.map_or(u64::MAX, NonZeroU64::get));

    for index in first_frame..end {
        // this fails after Ctrl-C, or if an output ended early
        let Ok(mut frame) = frame_pool.take() else {
            break;
        };

        simulation.advance(args.batch.get());
        simulation.render(frame.pixels_mut());

        let frame_ref = frame.share(index, start.elapsed());

        writers.send(&frame_ref);

        if let Some(status) = &mut status
            && let Some(line) = status.update(frame_ref.index, frame_ref.time)
        {
            print(&line);
        }
    }

    if let Some(status) = &mut status
        && let Some(line) = status.finish()
    {
        print(&line);
    }

    Ok(writers.finish())
}

fn is_closed(error: &Error) -> bool {
    matches!(error, Error::Closed { .. })
}

/// Errors matter the most, because they can't be on purpose. A pipe that's closed after Ctrl-C probably is, since the program
/// that was reading it got the same Ctrl-C.
fn exit_code(errors: &[Error], is_interrupted: bool) -> u8 {
    if !errors.iter().all(is_closed) {
        1
    } else if is_interrupted {
        INTERRUPTED
    } else if errors.is_empty() {
        0
    } else {
        CLOSED_PIPE
    }
}

fn main() -> ExitCode {
    let start = Instant::now();
    let (args, scene) = args::parse();

    if let Some(path) = &args.dump_schedule {
        let threads = args.threads.unwrap_or_else(Simulation::default_threads);
        let schedule = Schedule::new(args.size, threads);

        return match schedule_image::write(path, &schedule, args.batch.get()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                print(&format!("error: {error}\n"));
                ExitCode::FAILURE
            }
        };
    }

    let errors = run(&args, &scene, 0, start).unwrap_or_else(|error| vec![error]);

    for error in &errors {
        let prefix = if is_closed(error) { "" } else { "error: " };

        print(&format!("{prefix}{error}\n"));
    }

    exit_code(&errors, IS_INTERRUPTED.load(Ordering::Relaxed)).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::spec::Stream;

    #[test]
    fn most_important_exit_code_wins() {
        let closed = || Error::Closed {
            stream: Stream::Stdout,
            written: 0,
        };

        assert_eq!(exit_code(&[], false), 0);
        assert_eq!(exit_code(&[], true), 130);
        assert_eq!(exit_code(&[closed()], false), 141);
        assert_eq!(exit_code(&[closed()], true), 130);
        assert_eq!(exit_code(&[closed(), Error::Terminal], false), 1);
        assert_eq!(exit_code(&[Error::Terminal], true), 1);
    }
}
