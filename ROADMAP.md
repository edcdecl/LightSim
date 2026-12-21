# Roadmap

## 1. Speed at large sizes

Pictures don't have to stay the same bit for bit, as long as they look about the same. See `NOTES.md`.

- [x] Temporal blocking: run several steps on a few rows at a time while they're still in the cache. This more than doubled
      the speed at 1920x1080, and made it over 5 times as fast at 3840x2160
- [x] Try ways to store `mass` in less memory than a float for each pixel. The results are in `NOTES.md`, and the palette won
- [x] Palette: up to 8 masses for each row, and a byte per pixel that says which one it has. AVX2 only, through
      `fearless_simd`. Rows with more masses, and CPUs without AVX2, keep the array
- [x] Add a scene with many objects to `cargo bench`
- [x] Use `spin`'s fair lock, so that threads can't get stuck at the barrier. It's also faster for small pictures
- [x] Measure `pass_steps()` again. It depends on the pixels in each band now, not only on its rows. With 16 threads, that took
      22% less time at 2560x1440, 34% less at 3840x720 and 46% less at 640x2160, and made no difference at 1920x1080 and 4K

## Next: tidying up the simulation

Changes that only move code around, so the pictures must stay the same bit for bit. Check each with the checksums, and the ones
that touch the order with identical pictures from `--dump-schedule` too.

- [ ] Move `GridWidth` from `band.rs` to `simulation/mod.rs`. It's about the whole grid, and `band.rs` and `waves.rs` then
      don't depend on each other for it
- [ ] Move `LightColumns` from `band.rs` to `waves.rs`. Only `Band` builds it and only `Channel` reads it, and then `waves.rs`
      doesn't import anything from `band.rs`
- [x] Write `PassScheduler` as plain loops that call a closure for each action, instead of a hand-written `Iterator` that keeps
      its position in fields. The order must stay exactly the same, which its test checks
- [ ] `Simulation` keeps its own `width` and `height`, although its `Schedule` already has the size. Keep it in one place

## 2. Saving and resuming

Two flags that do what they sound like, at the start and the end of the program. No streaming, and no saving in between.

The file only has the waves, not the scene. To continue, run the same command again with `--sim-resume`. That way, there's no
need to save objects and settings, or to decide whether the file or the command line wins, and anything can be changed in
between. Giving the same scene again is up to the user, and the README has to say so.

- [x] In the library: `Simulation::into_state` ends a simulation and returns a `SimulationState` for the whole grid, and
      `Simulation::from_state` continues from one, with any schedule. The padding isn't saved, because it's copied from the
      neighbors before every pass anyway
- [ ] `--sim-save FILE` saves at the end of the run, also after the first Ctrl-C or when an output is closed
- [ ] `--sim-resume FILE` continues from there. A different size is an error for now. Allowing it is under "Maybe later"
- [ ] The file has a version, the size, the number of steps and frames, and the height, velocity and accumulated light of the whole
      grid as 32-bit floats. Nothing about bands or threads, so the CPU and the GPU can read each other's files
- [ ] Frame numbers continue, so that a resumed run doesn't overwrite its first images
- [ ] Write to a temporary file from `tempfile` in the same folder, and rename it, so that a crash can't destroy the file that was
      resumed from. Give it normal permissions, because `tempfile` makes files that only the user can read
- [x] Test that a resumed run matches an uninterrupted one, with different numbers of threads
- [ ] README, including compressing the file with `zstd`

## 3. `--edge`

Waves leaked from the left side to the right one and back, shifted by a row, because `accelerate_row()` treated the grid as one
long line. The C++ version does this too. It was hard to see until lights could be near the sides.

- [x] Off by default: the missing neighbor of the first and last pixel of a row is 0, like above and below the grid. Handle
      those two pixels separately, so that the loop for the rest stays vectorized
- [x] `--edge classic` turns the old behavior on. This was `--wrap-sides` at first
- [x] The reference test turns it on, so it can keep comparing with the C++ version
- [x] Test that nothing gets from one side to the other without it, also for grids that are 1 or 2 pixels wide
- [x] README: remove the black strip from the double slit, and make both pictures with lights and objects again if they change
- [x] Parse `--edge bye|wrap|classic|reflect`. `reflect` is the default until `bye` works, and the ones that
      don't work yet are errors
- [ ] An extra pixel at each end of every row of heights. The edge setting only decides what goes in there, just before a row
      is accelerated, so `accelerate_row()` no longer does the first and last pixel again, and `RowMass::accelerate_pixel()` can
      go. `RowHeights` gets a constructor at the same time. Measure it, because rows no longer start at aligned addresses
- [ ] `wrap`: light comes back on the opposite edge, in the same row or column. The first and last band become neighbors,
      which only `Schedule` has to decide, since `advance_band()` reads the neighbors from each `BandAssignment`
- [ ] `bye`: light leaves and never comes back. Measure how much is still reflected, and how much slower it is
- [ ] Make `bye` the default, with new pictures and checksums

## 4. GPU version

- [ ] Simulate and draw with `wgpu`, behind the same `advance()` and `render()`
- [ ] Option to choose between CPU and GPU
- [ ] All edges, not only `reflect`
- [ ] Compare the pictures with the CPU version's. Small rounding differences are fine
- [ ] Resume simulations from the CPU on the GPU, and the other way around
- [ ] Try 16-bit floats for the waves and `mass`, and check that waves still look right after thousands of steps
- [ ] Measure it against the CPU, especially at large sizes
- [ ] Only then decide if using Vulkan directly with `ash` is worth it

## Maybe later

- [ ] Store `remaining_speed` like `mass`
- [ ] Choose the steps per pass from the hardware instead of a table: from the cache sizes, if the measurements show that the best
      choice follows them, or by timing a few passes at the start, which works because the result is the same for any number
- [ ] Palettes with more than 8 masses, for scenes with many kinds of glass in a row. `Avx2Palette` and its loop get a const
      generic for the number of registers: look up the index in each one, and blend the results. Each number needs a variant in
      `Storage`, so only 1, 2 and 4, for 8, 16 and 32 masses. Measure when the array is faster. Gather has no limit, but it's
      slow and needs `unsafe`
- [ ] Palettes for other CPUs, with a type like `Avx2Palette` and a loop for each: NEON, and AVX-512, which could look up 16
      masses instead of 8. Both need a computer to measure them on
- [ ] Resume at a different size, as more or less room around the same scene
- [ ] More image formats: JPEG, WebP, TIFF, BMP and QOI
- [ ] Read format options like `compression=` with `serde` once there are more than a few
- [ ] More wavelengths than red, green and blue, for a smooth rainbow. They'd be mixed down to sRGB when drawing, and the time
      grows with their number: 8 would take about 2.7 times as long
- [ ] Objects from an image, like `--object-image lens.png`
- [ ] Outputs that start a command, like `'ppm:|ffplay -'`. The command's exit code tells whether it failed or was closed
      on purpose
- [ ] Pin threads to cores

## After this is done: `imgtee`

`src/bin/light-sim/output/` could become a project of its own: `tee` for images, which reads them from any program and writes them to
several places at once. It needs its own plan first, because what's here now is only what a simulator needs.

```sh
light-sim | imgtee out/{:05}.png frames.tar '|ffplay -'
```

- Read `ppm` from stdin, including when the size changes
- Outputs are arguments without `-o`. Unlike `tee`, only write to stdout if `-` is given, so that images can't fill up a log
- `imgtee OUTPUT... -- COMMAND` starts the program that makes the images, because older versions of PowerShell corrupt
  binary data in pipes
- Not `see` as the name: Debian and Ubuntu already have that command

## Notes

How everything works, how to check and measure changes, and what was learned along the way is in `NOTES.md`.

**Dependencies that aren't used yet:** `image`, `bytemuck` and `tempfile`. `bytemuck` and `tempfile` are for saving. `image`
should only get the formats that are needed.

## Decided against

- **Printing the path of each finished image:** it would need its own kind of queue, and only works together with
  another output. Reading images from a `tar` does the same job.
- **`zip` output:** its index is at the end, so it's hard to read from a pipe, and useless if the run is killed.
- **Creating missing output folders:** a missing folder is an error.
- **`status` and `saved` as outputs:** neither is an image. `--status` is a flag, and a `tar` can be read while it's written.
- **A hash set for finding outputs with the same format:** there are only ever a few outputs.
- **Work stealing for the encoders:** they share one queue, and images can only be delivered in order if jobs are taken in order.
- **Moving and exposing a row in one loop:** it isn't faster than two.
- **CMYK:** it describes ink, not light. Finished images can be converted.
- **A built-in window:** `ffplay` can show frames from a pipe.
- **Compression or other image processing in the program:** pipes cover it, without adding large C or C++ libraries.
- **Running a command for every frame:** starting processes is too slow. `tar --to-command` can do it for a `tar` output.
- **Packing the glass mask into bits:** it made `render()` about 30% slower and would save under 2% of the memory.
