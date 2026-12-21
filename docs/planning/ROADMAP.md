# Roadmap

## 1. Speed at large sizes

Pictures don't have to stay the same bit for bit, as long as they look about the same.
See `docs/planning/notes/NOTES.md`.

- [x] Temporal blocking: run several steps on a few rows at a time while they're still in the cache.
      This more than doubled the speed at 1920x1080, and made it over 5 times as fast at 3840x2160
- [x] Try ways to store `mass` in less memory than a float for each pixel.
      The results are in `docs/planning/notes/measurements.md`, and the palette won
- [x] Palette: up to 8 masses for each row, and a byte per pixel that says which one it has.
      AVX2 only, through `fearless_simd`.
      Rows with more masses, and CPUs without AVX2, keep the array
- [x] Add a scene with many objects to `cargo bench`
- [x] Use `spin`'s fair lock, so that threads can't get stuck at the barrier.
      It's also faster for small pictures
- [x] Measure `pass_steps()` again.
      It depends on the pixels in each band now, not only on its rows.
      With 16 threads, that took 22% less time at 2560x1440, 34% less at 3840x720 and 46% less at 640x2160, and made no difference at 1920x1080 and 4K

## Next: tidying up the simulation

Changes that only move code around, so the pictures must stay the same bit for bit.
Check each with the checksums, and the ones that touch the order with identical pictures from `--dump-schedule` too.

- [ ] Move `LightColumns` from `band.rs` to `waves.rs`.
      Only `Band` builds it and only `Channel` reads it, and then `waves.rs` doesn't import anything from `band.rs`
- [x] Write `PassScheduler` as plain loops that call a closure for each action, instead of a hand-written `Iterator` that keeps its position in fields.
      The order must stay exactly the same, which its test checks
- [ ] `Simulation` keeps its own `width` and `height`, although its `Schedule` already has the size.
      Keep it in one place

## 2. Saving and resuming

Two flags that do what they sound like, at the start and the end of the program.
No streaming, and no saving in between.

The file only has the waves, not the scene.
To continue, run the same command again with `--sim-resume`.
That way, there's no need to save objects and settings, or to decide whether the file or the command line wins, and anything can be changed in between.
Giving the same scene again is up to the user, and the README has to say so.

- [x] In the library: `Simulation::into_state` ends a simulation and returns a `SimulationState` for the whole grid, and `Simulation::from_state` continues from one, with any schedule.
      The padding isn't saved, because it's copied from the neighbors before every pass anyway
- [x] `--sim-save FILE` saves at the end of the run, also after the first Ctrl-C or when an output is closed
- [x] `--sim-resume FILE` continues from there.
      A different size is an error for now.
      Allowing it is under "Maybe later"
- [x] The file has a version, the size, the number of steps and frames, and the height, velocity and accumulated light of the whole grid as 32-bit floats.
      Nothing about bands or threads, so the CPU and the GPU can read each other's files
- [x] Frame numbers continue, so that a resumed run doesn't overwrite its first images
- [x] Write to a temporary file from `tempfile` in the same folder, and rename it, so that a crash can't destroy the file that was resumed from.
      Give it normal permissions, because `tempfile` makes files that only the user can read
- [x] Test that a resumed run matches an uninterrupted one, with different numbers of threads
- [x] README.
      Compressing with `zstd` isn't in it, because it only made a file 9% smaller

## 3. What a grid is

The proposal for how to build it, with the order of the rewrite, is in `docs/planning/v3/DESIGN.md`.

The grid is only the picture now, and several jobs are mixed into how it's stored.
The padding of a band holds copies of its neighbors' rows, but at the top and bottom of the grid it's also the edge, because it's never written and stays 0.
At the sides, the edge comes from rows lying next to each other in memory, and `reflect` computes the first and last pixel of each row again.
The accumulated light is stored without padding, so it has its own row numbers.
The order of a pass has to know which padding is an edge.
Each of these leaks into code that should only be about one thing, and `wrap` and `bye` would make it worse.

What the grid has to support: three colors, maybe more wavelengths later, per-pixel materials, all four edges on both axes, several steps per pass on many threads, saving the whole grid, maybe other sizes when resuming, and a GPU version with the same layout if possible.

What it should be:

- **The picture** is what's drawn.
  **The grid** is what's simulated: the picture, and maybe an absorbing layer around it for `bye`
- **Edge cells**, one all around the grid, are the only place where `--edge` does anything.
  They're filled right before they're read: `reflect` keeps them at 0, `wrap` copies from the opposite side, and `classic` from the rows next to it
- **Copies of neighbors** are only kept between bands that are really neighbors, which the `Schedule` decides.
  With `wrap`, the first and last band are neighbors too
- **Every row starts at an aligned address**, and is rounded up to whole AVX2 registers, like `rowBytes` in image libraries.
  That wastes 2-3% of the memory at 1920x1080.
  Loops can run over whole registers, so the scalar ends of the loops and `RowMass::accelerate_pixel()` go away.
  Rows whose length is a multiple of 4 KB can compete for the same places in the cache, so the stride should avoid that
- **One layout for everything with a value for each pixel**, also the accumulated light, instead of `grid_rows()`, `assigned_rows()` and their arithmetic
- **Each band's work in a pass fits into its share of the cache**, about 4 MB of L3 per core on a 5950X.
  Now a band at 1920x1080 is about 6 MB, so every pass reads it from memory again.
  See the profile in `docs/planning/notes/measurements.md`

Steps:

- [x] Write down the words and what each part is for in `docs/planning/notes/simulation.md`: picture, grid, edge cells, copies, stride
- [x] Measure aligned rows in a copy first: the same simulation with a stride rounded up, against now.
      That decides whether alignment is only simpler or also faster.
      It's both: 6-12% faster with one thread, and the same or faster with 16
- [ ] Copy rows between bands once, straight from a neighbor's rows into a band's copies, between two barriers, instead of into `Edges` and out again. `Edges` goes away.
      That took 9-15% less time at large sizes, and up to 24% with pinned threads
- [ ] A type for the layout of a row, which replaces `GridWidth`: where the grid's cells start in a row, the stride, and the edge cells.
      Everything with a value for each pixel uses it, also the accumulated light
- [ ] Edge cells at the sides, filled by `--edge`. `accelerate_row()` no longer does the first and last pixel again, and `RowMass::accelerate_pixel()` goes away
- [ ] Edge rows at the top and bottom, separate from the copies of neighbors.
      The order of a pass no longer has to know whether a band has neighbors
- [ ] Measure every step, because rows start at other addresses and the hot loop changes.
      Small changes to it have cost 3-25% before
- [ ] Make a band's work in a pass fit into the cache: fewer bytes for each cell, all colors in one sweep, or splitting bands into tiles.
      Then choose the number of threads and steps per pass together, from the size of the bands and the cache, instead of `pass_steps()`'s table, which was only measured with 16 threads.
      With 14 threads, 1920x1080 is already 10% faster than with 16
- [x] Find out why some bands take longer.
      It's not their work: threads that aren't pinned are moved and preempted, drawing makes threads lose their cache, and the first and last band have less to do.
      See `docs/planning/notes/measurements.md`
- [ ] Draw each band on its own thread, instead of whichever is free.
      That took 3-14% less time when pinned
- [ ] Size bands by their cost, about `rows + pass_steps / 2` for each neighbor: the first and last band get about `pass_steps / 2` more rows, and leftover rows are spread out instead of making the last band shorter
- [ ] A barrier that lets threads go quickly, where waiters only read a counter, like `hurdles`, and that sleeps after spinning for about 150 µs.
      Sleeping costs about 5 µs, and longer waits are mostly preemption, where sleeping frees the core for the late thread.
      Trace it first, like `spin::Barrier` was: how quickly it lets threads go, and with busy loops alongside and with `taskset`, where `spin::Barrier` stalled for up to 36 ms
- [ ] Pin each thread to a core, with neighboring bands on the same CCD, but only together with that barrier.
      Pinning made 1920x1080 14% faster, but a pinned thread that has to share its core has nowhere else to go
- [ ] Don't wake the threads again for every call of `advance()`, which takes 180-260 µs at 1920x1080
- [ ] Choose the number of threads, where to pin them and how big bands are from the hardware: which cores are physical, which share an L3 cache, and how big it is. `hwlocality`, a wrapper around `hwloc`, reports all of it and pins threads on every operating system.
      Keep defaults that work without it, and options to override it. `--threads` already exists

## 4. Stopping when the picture is full

After the redesign in section 3, not before.
Light adds up, so a long run eventually turns the picture white, and there's no point in going on after that.

- [ ] `--stop-at-brightness 99` stops once the average brightness of the picture reaches that many percent.
      It's measured on the drawn picture, after brightness and tint, because that's what people see.
      It only has to be roughly right, so it can look at a sample of the pixels of every frame, or of every few frames.
      Average brightness, because that's what "99% bright" makes people expect.
      A share of fully white pixels would sound like `FFFFFF`, which colors that bend differently or filters can keep from happening for a long time
- [ ] It's off unless the option is given
- [ ] It stops like the first Ctrl-C does, so the frames that are drawn are still written, and `--sim-save` still saves.
      The frame that reached the brightness is the last one, and it's written
- [ ] Exit code 0, and one line on stderr that says why it stopped, like `stopped at frame 1234: the picture is 99% bright`
- [ ] It works together with `--frames`: whichever is reached first ends the run
- [ ] The same command always stops at the same frame.
      Check every frame or every Nth frame, never every so many seconds, so it doesn't depend on the speed of the computer, the number of threads or the outputs
- [ ] 0 and more than 100 are errors, like other wrong values
- [ ] The help text and README say that dark areas can keep the average from ever getting there, for example a black object or a corner that light doesn't reach, and that `--frames` is the safety net
- [ ] After `--edge bye`, maybe also stopping once the picture stops changing.
      With edges that reflect, waves never leave, so the picture only stops changing when it's white

## 5. `--edge`

Waves leaked from the left side to the right one and back, shifted by a row, because `accelerate_row()` treated the grid as one long line.
The C++ version does this too.
It was hard to see until lights could be near the sides.

- [x] Off by default: the missing neighbor of the first and last pixel of a row is 0, like above and below the grid.
      Handle those two pixels separately, so that the loop for the rest stays vectorized
- [x] `--edge classic` turns the old behavior on.
      This was `--wrap-sides` at first
- [x] The reference test turns it on, so it can keep comparing with the C++ version
- [x] Test that nothing gets from one side to the other without it, also for grids that are 1 or 2 pixels wide
- [x] README: remove the black strip from the double slit, and make both pictures with lights and objects again if they change
- [x] Parse `--edge bye|wrap|classic|reflect`. `reflect` is the default until `bye` works, and the ones that don't work yet are errors
- [ ] `wrap`: light comes back on the opposite edge, in the same row or column.
      At the sides, that's done by the edge cells from section 3.
      At the top and bottom, the first and last band become neighbors, which only `Schedule` has to decide
- [ ] `bye`: light leaves and never comes back.
      Measure how much is still reflected, and how much slower it is.
      Once it works, the picture can stop changing, so stopping when it stops changing becomes possible.
      See section 4
- [ ] Make `bye` the default, with new pictures and checksums

## 6. GPU version

- [ ] Simulate and draw with `wgpu`, behind the same `advance()` and `render()`
- [ ] Option to choose between CPU and GPU
- [ ] All edges, not only `reflect`
- [ ] Compare the pictures with the CPU version's.
      Small rounding differences are fine
- [ ] Resume simulations from the CPU on the GPU, and the other way around
- [ ] Try 16-bit floats for the waves and `mass`, and check that waves still look right after thousands of steps
- [ ] Measure it against the CPU, especially at large sizes
- [ ] Only then decide if using Vulkan directly with `ash` is worth it

## Maybe later

- [ ] Store `remaining_speed` like `mass`
- [ ] Choose the steps per pass from the hardware instead of a table: from the cache sizes, if the measurements show that the best choice follows them, or by timing a few passes at the start, which works because the result is the same for any number
- [ ] Palettes with more than 8 masses, for scenes with many kinds of glass in a row. `Avx2Palette` and its loop get a const generic for the number of registers: look up the index in each one, and blend the results.
      Each number needs a variant in `Storage`, so only 1, 2 and 4, for 8, 16 and 32 masses.
      Measure when the array is faster.
      Gather has no limit, but it's slow and needs `unsafe`
- [ ] Palettes for other CPUs, with a type like `Avx2Palette` and a loop for each: NEON, and AVX-512, which could look up 16 masses instead of 8.
      Both need a computer to measure them on
- [ ] Resume at a different size, as more or less room around the same scene
- [ ] More image formats: JPEG, WebP, TIFF, BMP and QOI
- [ ] Read format options like `compression=` with `serde` once there are more than a few
- [ ] More wavelengths than red, green and blue, for a smooth rainbow.
      They'd be mixed down to sRGB when drawing, and the time grows with their number: 8 would take about 2.7 times as long
- [ ] Lights that turn on and off at their own times, with their own period and phase, like `--light 100/300,start=0,stop=500`.
      Now one `--light-steps` and one wave are shared by all lights.
      Each `Light` would need the timing, and the light heights would have to be worked out for each light instead of once for all.
      Easiest in the new core, where `LightColumns` is rebuilt anyway
- [ ] Objects from an image, like `--object-image lens.png`
- [ ] Outputs that start a command, like `'ppm:|ffplay -'`.
      The command's exit code tells whether it failed or was closed on purpose

## After this is done: `imgtee`

`src/bin/light-sim/output/` could become a project of its own: `tee` for images, which reads them from any program and writes them to several places at once.
It needs its own plan first, because what's here now is only what a simulator needs.

```sh
light-sim | imgtee out/{:05}.png frames.tar '|ffplay -'
```

- Read `ppm` from stdin, including when the size changes
- Outputs are arguments without `-o`.
  Unlike `tee`, only write to stdout if `-` is given, so that images can't fill up a log
- `imgtee OUTPUT... -- COMMAND` starts the program that makes the images, because older versions of PowerShell corrupt binary data in pipes
- Not `see` as the name: Debian and Ubuntu already have that command

## Notes

How everything works, how to check and measure changes, and what was learned along the way is in the notes.
`docs/planning/notes/NOTES.md` lists the other files.

**Dependencies that aren't used yet:** `image`.
It should only get the formats that are needed.

## Decided against

- **Printing the path of each finished image:** it would need its own kind of queue, and only works together with another output.
  Reading images from a `tar` does the same job.
- **`zip` output:** its index is at the end, so it's hard to read from a pipe, and useless if the run is killed.
- **Creating missing output folders:** a missing folder is an error.
- **`status` and `saved` as outputs:** neither is an image. `--status` is a flag, and a `tar` can be read while it's written.
- **A hash set for finding outputs with the same format:** there are only ever a few outputs.
- **Work stealing for the encoders:** they share one queue, and images can only be delivered in order if jobs are taken in order.
- **Moving and exposing a row in one loop:** it isn't faster than two.
- **CMYK:** it describes ink, not light.
  Finished images can be converted.
- **A built-in window:** `ffplay` can show frames from a pipe.
- **Compression or other image processing in the program:** pipes cover it, without adding C or C++ libraries like `zstd` or `zlib`, which aren't memory safe.
- **Running a command for every frame:** starting processes is too slow. `tar --to-command` can do it for a `tar` output.
- **Packing the glass mask into bits:** it made `render()` about 30% slower and would save under 2% of the memory.
