# Roadmap

## 4. `--edge`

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
- [ ] `wrap`: light comes back on the opposite edge, in the same row or column. The first and last band become neighbors
- [ ] `bye`: light leaves and never comes back. Measure how much is still reflected, and how much slower it is
- [ ] Make `bye` the default, with new pictures and checksums

## 5. Saving and resuming

Two flags that do what they sound like, at the start and the end of the program. No streaming, and no saving in between.

- [ ] `--sim-save FILE` saves at the end of the run, also after the first Ctrl-C or when an output is closed
- [ ] `--sim-resume FILE` continues from there
- [ ] The file has the size, height, velocity and accumulated light of the whole grid (not of bands, so the number of threads
      doesn't matter), the number of steps and frames, and the settings, objects, lights and `--edge`
- [ ] Anything that's given on the command line replaces what's in the file. `clap` can tell what was given with
      `value_source()`
- [ ] Frame numbers continue, so that a resumed run doesn't overwrite its first images
- [ ] Write to a temporary file and rename it, with normal permissions (`tempfile` makes files that only the user can read).
      Saving to the file that was resumed from has to work
- [ ] Test that a resumed run matches an uninterrupted one exactly, with different numbers of threads
- [ ] README, including compressing the file with `zstd`
- [ ] Second step: resume at a different size, as more or less room around the same scene. Waves go in the middle, and
      objects and lights move with them. No zooming, because waves are only a few pixels long. An error if the scene
      doesn't fit

## 6. Speed at large sizes

- [x] Temporal blocking: run several steps on a few rows at a time while they're still in the cache. This more than doubled
      the speed at 1920x1080, and made it over 5 times as fast at 3840x2160
- [ ] Store `mass` in less memory than a float for each pixel. The pictures have to stay exactly the same, with any custom
      materials. First results are in `NOTES.md`
  - [x] Try runs of pixels with the same mass: 20-30% less time at 1920x1080 in simple scenes, but much slower in busy ones
  - [ ] Try a byte per pixel that chooses between two masses, for each row that has at most two
  - [ ] Try a byte per pixel that's an index into a table of up to 8 masses, with intrinsics through `fearless_simd`
  - [ ] Choose one, and keep the array for rows that it can't do or where it's slower. An enum for each row, not generics
  - [ ] Add a scene with many objects to `cargo bench`
- [ ] Measure `pass_steps()` again after that, because longer passes may fit into the cache
- [ ] Try the same for `remaining_speed`

## 7. GPU version

- [ ] Simulate and draw with `wgpu`, behind the same `advance()` and `render()`
- [ ] Option to choose between CPU and GPU
- [ ] Compare the pictures with the CPU version's. Small rounding differences are fine
- [ ] Resume simulations from the CPU on the GPU, and the other way around
- [ ] Measure it against the CPU, especially at large sizes
- [ ] Only then decide if using Vulkan directly with `ash` is worth it

## Maybe later

- [ ] More image formats: JPEG, WebP, TIFF, BMP and QOI
- [ ] Read format options like `compression=` with `serde` once there are more than a few
- [ ] More wavelengths than red, green and blue, for a smooth rainbow. They'd be mixed down to sRGB when drawing, and the time
      grows with their number: 8 would take about 2.7 times as long
- [ ] Objects from an image, like `--object-image lens.png`
- [ ] Outputs that start a command, like `'ppm:|ffplay -'`. The command's exit code tells whether it failed or was closed
      on purpose
- [ ] Pin threads to cores

## After this is done: `imgtee`

`src/output/` could become a project of its own: `tee` for images, which reads them from any program and writes them to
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

**Dependencies that aren't used yet:** `image`, `bytemuck` and `tempfile`. `image` should only get the formats that are needed.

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
