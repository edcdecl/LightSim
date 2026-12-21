# Cargo, Rust and techniques

## Cargo and Rust

- Cargo uses **one** source of `rustflags`: `CARGO_ENCODED_RUSTFLAGS`, then `RUSTFLAGS`, then all matching `target.*.rustflags` joined together, then `build.rustflags`.
  The global config on this computer sets `target` flags (`mold`, `-Z threads=0`), so `build.rustflags` in the project is silently ignored. `run.fish` uses `--config 'target."cfg(all())".rustflags=...'`, which is added to the global ones.
- `-Z threads=0` only works on nightly.
  To try another version: `RUSTFLAGS="..." cargo +stable check`, which skips the global flags.
- The global config also puts builds into `/bld/cargo/target`.
  Builds with other settings need their own `CARGO_TARGET_DIR`, or they wait for each other.
- Rust 1.95 is needed because of `parking_lot`.
  Only nightly and 1.99 were really tried.
- `eprintln!` panics if stderr is closed, and panicking twice aborts the program. `print()` in `main.rs` doesn't.
- Opening `/dev/stderr` as a file empties the file that stderr is redirected to.
  Every program does that.
- A bare `{:05}` needs no quotes in bash or fish. `|`, `(` and `!` do.
- `triomphe` has `serde` on by default, and `image` every format it knows, so turn default features off.

## Techniques that worked

- **`Drop` for giving things back**, with one generic pool (`PoolRef`, `Pooled`).
  It covers errors and panics without extra code.
- **Make mistakes impossible to write down** instead of checking for them. `FrameMut` can be drawn to and `FrameRef` can be shared, and nothing is both.
- **Check assumptions** that can't be expressed in types with `unreachable!()`, and a test that gets there on purpose.
- **Separate the order of things from the things themselves**, like `Pass::for_each_action`.
  Then the order can be tested alone.
- **Separate what from where**, like formats and targets.
  When code was awkward to name, it usually mixed two jobs.
- **Find every mistake before the run starts.** Objects, names in a tar and masses are all checked while parsing.
- **Alternate between two buffers** to need one barrier instead of two.
- **Generate lists from the code**, like `ImageFormatName` with `strum`, and test the rest: that every format and every example in `--help` really works.
- **Do refactoring and changes in behavior separately.** Then "everything is identical" is a complete check.
- **Run every command that goes into the README.** Two were wrong.
