#![warn(clippy::pedantic)]

use std::io::{self, Write};
use std::num::NonZeroU64;
use std::process::ExitCode;
use std::time::Instant;

use light_sim::Simulation;

use self::args::Args;
use self::output::frame::FramePool;
use self::output::{Error, Writers};
use self::status::Status;

mod args;
mod output;
mod status;

/// How many frames can be drawn, encoded or waiting to be written at once. More than this didn't help.
const FRAME_BUFFERS: usize = 6;

/// The exit code that shells give programs that were killed for writing to a closed pipe, which is 128 + SIGPIPE.
const CLOSED_PIPE: u8 = 141;

/// Writes to stderr. Unlike `eprint!`, this doesn't panic if stderr was closed.
fn print(text: &str) {
    let _ = io::stderr().write_all(text.as_bytes());
}

/// Draws and writes every frame. Fails if an output can't be opened, and otherwise returns what went wrong later.
fn run(args: &Args, start: Instant) -> Result<Vec<Error>, Error> {
    let frame_pool = FramePool::new(FRAME_BUFFERS, args.size);

    // before creating the simulation, so that mistakes are reported right away
    let mut writers = Writers::new(&args.outputs, &frame_pool)?;

    let mut simulation = match args.threads {
        Some(threads) => Simulation::with_threads(args.size, threads, args.as_settings()),
        None => Simulation::new(args.size, args.as_settings()),
    };

    let mut status = args.status.map(Status::new);

    for index in 0..args.frames.map_or(u64::MAX, NonZeroU64::get) {
        // this also fails if an output ended early
        let Ok(mut frame) = frame_pool.take() else {
            break;
        };

        simulation.advance(args.batch.get());
        simulation.render(frame.pixels_mut());

        let frame_ref = frame.share(index, start.elapsed());

        writers.send(&frame_ref);

        if let Some(line) = status.as_mut().and_then(|status| status.update(frame_ref.index, frame_ref.time)) {
            print(&line);
        }
    }

    if let Some(line) = status.as_mut().and_then(Status::finish) {
        print(&line);
    }

    Ok(writers.finish())
}

fn is_closed(error: &Error) -> bool {
    matches!(error, Error::Closed { .. })
}

fn main() -> ExitCode {
    let start = Instant::now();
    let args = args::parse();

    let errors = run(&args, start).unwrap_or_else(|error| vec![error]);

    for error in &errors {
        let prefix = if is_closed(error) { "" } else { "error: " };

        print(&format!("{prefix}{error}\n"));
    }

    if errors.is_empty() {
        ExitCode::SUCCESS
    } else if errors.iter().all(is_closed) {
        CLOSED_PIPE.into()
    } else {
        ExitCode::FAILURE
    }
}
