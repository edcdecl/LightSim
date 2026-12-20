#![warn(clippy::pedantic)]

use std::io::{self, Write};
use std::num::NonZeroU64;
use std::process::ExitCode;
use std::time::Instant;

use light_sim::Simulation;

use self::args::Args;
use self::output::frame::PoolRef;
use self::output::{Error, Writers};

mod args;
mod output;

/// How many frames can be drawn or waiting to be written at once.
const FRAME_BUFFERS: usize = 4;

/// The exit code that shells give programs that were killed for writing to a closed pipe, which is 128 + SIGPIPE.
const CLOSED_PIPE: u8 = 141;

/// Draws and writes every frame. Fails if an output can't be opened, and otherwise returns what went wrong later.
fn run(args: &Args, start: Instant) -> Result<Vec<Error>, Error> {
    let pool_ref = PoolRef::new(FRAME_BUFFERS, args.size);

    // before creating the simulation, so that mistakes are reported right away
    let writers = Writers::new(&args.outputs, &pool_ref)?;

    let mut simulation = match args.threads {
        Some(threads) => Simulation::with_threads(args.size, threads, args.as_settings()),
        None => Simulation::new(args.size, args.as_settings()),
    };

    for index in 0..args.frames.map_or(u64::MAX, NonZeroU64::get) {
        // this also fails if an output ended early
        let Ok(mut frame) = pool_ref.take() else {
            break;
        };

        simulation.advance(args.batch.get());
        simulation.render(frame.pixels_mut());

        let frame_ref = frame.share(index, start.elapsed());

        writers.send(&frame_ref);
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

        // unlike eprintln, this doesn't panic if stderr is what was closed
        let _ = writeln!(io::stderr(), "{prefix}{error}");
    }

    if errors.is_empty() {
        ExitCode::SUCCESS
    } else if errors.iter().all(is_closed) {
        CLOSED_PIPE.into()
    } else {
        ExitCode::FAILURE
    }
}
