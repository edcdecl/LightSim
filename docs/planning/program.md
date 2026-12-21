# The program

How the program around the simulation is built, and what users can rely on.

## Files

```
src/
  lib.rs, simulation/   the library
  bin/light-sim/        the program, which only uses the library through its public interface
    main.rs             the loop: take a buffer, advance, render, send
    args.rs             command line. parse() returns the options and the Scene
    object_spec.rs      --object
    schedule_image.rs   --dump-schedule
    status.rs           --status lines, printed by the main loop
    output/             everything that writes images. Uses nothing from the simulation except Size
```

## Outputs

```
main loop ──> FrameRef ──> encoder threads ──> ImageRef, in order ──> one thread per output
    ^                                                                        │
    └───────────── buffers go back when the last reference is dropped ───────┘
```

- **The frame pool is the only place where the simulation waits.** There are 6 buffers.
  Everything after it has queues that are big enough for every frame that can exist, so a full queue is a bug and `unreachable!()`.
- **The frame pool is also how everything stops.** Every thread stops the pool when it ends, for whatever reason, even a panic.
  Then `take()` fails and the main loop ends.
  Ctrl-C does the same.
  There's no other "please stop" flag.
- `EncodedImage` holds on to its frame, so waiting images count as used buffers.
- Outputs with equal formats, including options, share an `OutputGroup`, and nothing is encoded twice.
- Images of a group are delivered in order.
  This can't deadlock because jobs are *taken* in order: a thread only waits for images that others are already working on.
  That's also why work stealing would be wrong here.
- If a job is dropped without finishing, its `Drop` lets go of everything that waits for it.
- `ppm` and `raw` skip the encoder and write straight from the frame's pixels.
- `OpenStream` is the only place that opens, writes, counts bytes, and turns a closed pipe into `Error::Closed`.
- A `tar` is written with headers from the `tar` crate, but without its `Builder`, which copies in 8 KB pieces, wants to own the output, and writes the end marker when it's dropped.

## What users can rely on

- Exit codes: 0 if all frames were written, 1 for errors, 2 for mistakes on the command line, 130 after Ctrl-C, and 141 if a reader closed the pipe.
  A real error wins over the others.
- A closed pipe always prints a line, because closing `ffplay` and `zstd` failing look the same from here.
- Names and paths are used exactly as they're given.
  Only defaults get an extension added.
- In `-o`, a single letter before `:` is always a Windows drive, so no format can have a name with one letter.
  Colons inside braces don't count.
- Options that take a value after `=` only, like `--status`, can't swallow the next option.
- Missing folders are an error, and existing files are replaced.
- `--sim-save` writes to a temporary file next to the target and renames it, so a crash can't destroy the file that a run continued from.
  A second Ctrl-C quits without saving.
- A saved file starts with `lightsim` and a version.
  Files of other versions are an error, so change the version whenever the format changes.
