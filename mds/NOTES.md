# Notes

What was learned while working on this, so that nobody has to find it out twice. Plans are in `ROADMAP.md`, and how to use the
program is in `README.md`.

## What matters

This is for watching waves move, because it looks cool. It isn't for science. **Pictures only have to look about the same after a
change, not be the same bit for bit**, so rounding differently is fine if it makes something faster or simpler. What isn't fine is
anything that can be seen by looking: noise, stripes, seams between bands, waves that grow, or light that moves differently.

Checksums and exact comparisons are tools for changes that aren't *supposed* to change anything. They aren't a goal, and a
different checksum is no reason to reject an idea. The number of threads still shouldn't change the picture, because that's the
easiest way to find mistakes between bands.

## The simulation

### The rule

Every pixel has a height and a velocity, for each color. One step does this:

```
height   += velocity
light    += |height| * exposure
velocity += (average of the 4 neighbors - height) * mass
velocity *= 1 - absorption                                  only where something absorbs
```

The light source is a set of pixels whose height is overwritten with a sine wave before each step, for the first
`light_steps` steps. Colors never affect each other, and only differ in their mass (`color_shifts`) and absorption.

### Physics that was worked out

- **Stability:** waves grow without limit if a mass is above 2, including the color shift. That's why it's checked.
- **How waves travel:** with `w = 2π / light_period`, waves follow `4 sin²(w/2) = mass * (1 - (cos kx + cos ky) / 2)`.
  - Going straight along an axis, waves only exist if `mass >= 4 sin²(w/2)`. At the default period of 7.85 steps, that's
    about 0.61. Below that, light mostly bounces off. `--glass-mass 0.5` looks broken for that reason, and is fine with
    `--light-period 16`.
  - Below a period of about 4 steps, light barely leaves its source.
  - Waves are about 3.5 pixels long at the default period. Single points shine in a square pattern then, and slanted lines
    scatter. Both look good from a period of about 16 to 24.
- **Real glass** (refractive index 1.5) has a mass of about 1 / 1.5² = 0.44, and needs a long period.
- **Absorption of 1 is a perfect mirror**, not black, because the height can never change from 0. Black needs a small number
  like 0.1, so that waves get in and fade out.
- **Amplitude and exposure do the same thing**, because everything is linear until it's drawn. That's why there's only
  `--exposure`.
- **The edges of the grid are mirrors**, because everything outside is always 0, like a pixel with an absorption of 1. A test uses
  this: a grid has to look the same as a wider one with mirrors at its sides. With `--edge classic`, the left and right are
  connected instead, shifted by a row, like in the C++ version.
- At most one pixel per step is how far anything can travel. Tests use this to know that nothing has reached an edge yet.

### Where it came from

- The C++ version is on the `cxx` branch and tagged `v1.1`. `v1` and `v1.0.1` are older.
- It had red and blue swapped: `RGB()` and bitmaps use opposite byte orders. The Rust version keeps the colors that were
  *seen*, so `color_shifts` are in the opposite order of `COLOR_SHIFT`.
- The disc is one pixel right of the center, and the light is a sixth of the square plus one pixel long. Both are only there to
  match the C++ version.
- Compared with C++ over 60 frames at 800x800, 505 of 153.6 million bytes differ, each by 1. That was the normal result of
  every comparison, so more than that means a mistake.

### `tests/reference.png`

It's drawn by the **original** C++ code with DirectXMath, at 200x200 after 464 steps, so it's independent of the Rust code. To
make another one, the old `render.cpp` and `render.hpp` (from before DirectXMath was replaced) were compiled together with a
small `main` that creates `Renderer(nullptr, 2)`, calls `Calculate()` 16 times and `Render()` once per frame, and ends with
`ExitProcess(0)`. It writes `out/s02/t00028.bmp`.

- Compiler: llvm-mingw. Mingw's own `directxmath.h` is only a stub, so the real one from
  `github.com/microsoft/DirectXMath` is needed.
- `omp_llvm.h`, `Windows.h` and `DirectXMath.h` need one-line files that include the real headers.
- It runs without a window under Wine. `libomp.dll` has to be next to the program.

## How the program is built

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

### Simulation

- The grid is split into **bands** of rows, one per thread. Each band owns its memory, so there's no `unsafe`.
- Each band has **padding**: copies of the rows around it. It runs several steps (a **pass**) before it needs new copies.
  The outdated part of the padding grows by one row per step, so the padding has as many rows as a pass has steps.
- **`Schedule` holds every decision about who does what and when**: each band's `BandAssignment` with its rows and neighbors, the steps per pass, and through `Pass` the order
  within a pass. It's chosen once. `Simulation` carries it out, and `--dump-schedule` draws the same one, so the picture can't
  differ from a real run. `Simulation::with_schedule` takes one that was chosen in advance, for example with fewer steps per pass
  for measuring.
- `Pass::for_each_action` decides the order of rows in a pass: each step follows two rows behind the one before it. This is the tricky
  part, and it has its own test, which follows the order and checks that everything needed is ready. Change it only together
  with that test.
- Before each pass, a band copies its edge rows into one of **two sets** of `Edges` and waits at the barrier. Then it reads its
  neighbors' copies. With two sets, nobody writes one that's still being read, so one barrier per pass is enough.
- The padding can't have more rows than the smallest band, because only direct neighbors are copied.
- `rayon` only starts the threads: `broadcast` wakes them once per `advance()`. The barrier spins, so one `advance(16)` is
  faster than 16 times `advance(1)`, and more threads than cores are very slow.
- Shapes are turned into pixels once, at the start. Their number and complexity don't matter for speed.

### Words for the grid

These are for the redesign in section 3 of `ROADMAP.md`. Not all of them exist in the code yet.

- **Picture**: what's drawn, `--size` pixels.
- **Grid**: what's simulated. Now it's the same as the picture. With `bye`, it may be bigger: the picture and an absorbing layer
  around it.
- **Cell**: one place in the grid, with a height, a velocity, a mass and maybe how much it absorbs, for each color.
- **Edge cells**: one row and column of cells all around the grid. They aren't simulated. `--edge` decides what's in them right
  before they're read, and that's the only place where it does anything.
- **Band**: the rows of the grid that one thread simulates.
- **Copies**: rows of a neighboring band that a band keeps next to its own, so that it can run several steps before the threads
  wait for each other. Only bands that are really neighbors have them. Now this is called padding, and the padding of the first
  and last band is also the top and bottom edge.
- **Stride**: how many cells apart two rows are in memory. It's more than the width, so that every row starts at a 64-byte
  boundary and has room for its edge cells, and it's never a multiple of 4 KB.


```
main loop ──> FrameRef ──> encoder threads ──> ImageRef, in order ──> one thread per output
    ^                                                                        │
    └───────────── buffers go back when the last reference is dropped ───────┘
```

- **The frame pool is the only place where the simulation waits.** There are 6 buffers. Everything after it has queues that are
  big enough for every frame that can exist, so a full queue is a bug and `unreachable!()`.
- **The frame pool is also how everything stops.** Every thread stops the pool when it ends, for whatever reason, even a panic.
  Then `take()` fails and the main loop ends. Ctrl-C does the same. There's no other "please stop" flag.
- `EncodedImage` holds on to its frame, so waiting images count as used buffers.
- Outputs with equal formats, including options, share an `OutputGroup`, and nothing is encoded twice.
- Images of a group are delivered in order. This can't deadlock because jobs are *taken* in order: a thread only waits for images
  that others are already working on. That's also why work stealing would be wrong here.
- If a job is dropped without finishing, its `Drop` lets go of everything that waits for it.
- `ppm` and `raw` skip the encoder and write straight from the frame's pixels.
- `OpenStream` is the only place that opens, writes, counts bytes, and turns a closed pipe into `Error::Closed`.
- A `tar` is written with headers from the `tar` crate, but without its `Builder`, which copies in 8 KB pieces, wants to own the
  output, and writes the end marker when it's dropped.

### What users can rely on

- Exit codes: 0 if all frames were written, 1 for errors, 2 for mistakes on the command line, 130 after Ctrl-C, and 141 if a
  reader closed the pipe. A real error wins over the others.
- A closed pipe always prints a line, because closing `ffplay` and `zstd` failing look the same from here.
- Names and paths are used exactly as they're given. Only defaults get an extension added.
- In `-o`, a single letter before `:` is always a Windows drive, so no format can have a name with one letter. Colons inside
  braces don't count.
- Options that take a value after `=` only, like `--status`, can't swallow the next option.
- Missing folders are an error, and existing files are replaced.
- `--sim-save` writes to a temporary file next to the target and renames it, so a crash can't destroy the file that a run
  continued from. A second Ctrl-C quits without saving.
- A saved file starts with `lightsim` and a version. Files of other versions are an error, so change the version whenever
  the format changes.

## Checking changes

```sh
cargo clippy --all-targets
cargo test
cargo test --test reference       # not part of cargo test, because it has test = false
```

**The quickest check that nothing changed** is a checksum. It takes a second and covers the simulation, drawing and encoding:

```sh
light-sim --frames 60 -o png:- | sha256sum                      # starts with 5259ffbae93ea84a
light-sim --frames 60 --edge classic -o png:- | sha256sum       # starts with 4d18d43fec3ab710
```

A change that rounds differently gives new checksums, and that's fine. Then compare the pictures: look at them, and check that
colors are only off by a little. `tests/reference.rs` allows 1, which can be raised if there's a reason to.

Write down the new ones whenever the pictures change. The second one is from before `--edge` existed.

**For changes to `advance()` that shouldn't change the result**, build a small program that depends on the old and the
new library, and compare every pixel. Two crates can't have the same name *and* version, so give the old copy another name.
These cases have found mistakes, or would have:

- all heights from 1 to 40 and a few larger ones, with widths of 1, 2, 7, 33 and 64
- 1, 2, 3, 5, 8 and 13 threads, so also more threads than rows
- uneven batches, like 1, 2, 0, 3, 7, 8, 9, 16, 15, 17, 40, that go past the step where the light turns off

**To find out if a test is any good**, break a copy of the code on purpose and see if the test fails. That was done for the
reference test (glass mass 0.751 instead of 0.75) and for the order of a pass.

**Keep the old binary before a change.** Copy `light-sim` from the release build first, and compare the output of both on a few
command lines: several lights, objects of different shapes and materials, uneven batches like `--batch 5` and `--batch 33` with
the light turning off in the middle of a pass. That covers much more than the two checksums, and takes seconds.

**Compare against the last commit exactly** with `git archive HEAD | tar -x -C <folder>`, which gives a clean copy to build and
measure, whatever is uncommitted.

**For changes to scheduling**, compare the pictures from `--dump-schedule` byte for byte, before and after, at a few sizes,
numbers of threads and batches, also 1x1 and something like `--size 7x40 --threads 5 --batch 33`. If they're identical, every
decision about bands, passes and the order is the same.

**When replacing code that's hard to get right**, keep the old one next to it under `#[cfg(test)]` for a while, with a test that
compares both over every case, and delete it only after that passes. That's how the old `PassScheduler` was replaced by the loops
in `Pass::for_each_action`: over 2,000 configurations, with identical actions.

**Test what the command line can't reach in a copy of the project.** To check that saving in the middle of a run and continuing
changes nothing, a copy got environment variables that made it save after a number of frames, continue from the saved state, and
write every frame. Its frames and its last saved state were then compared byte for byte with a run that resumed from the file.

**Check the code for other CPUs** with `cargo check --lib --target aarch64-apple-darwin`, which compiles the library without the
x86 parts. Code behind `#[cfg(target_arch = "x86_64")]` hides mistakes and warnings that only show up there. The target is
installed on this computer.

**For tests with threads**, run the test program itself 40 to 60 times in a loop. Use `recv_timeout` and threads that aren't
scoped, so that a deadlock fails the test instead of hanging it.

**For pipes and signals**, a short Python script works best: start the program, read `--status=0` lines from stderr until a
certain frame, then send the signal or close the pipe. That needs no guessing with `sleep`. Cases worth trying: nobody reads, the
reader leaves early, `/dev/full`, a missing folder, Ctrl-C once and twice, and stderr itself being closed.

Don't use `timeout -s INT` for Ctrl-C. Without `--foreground`, it sends the signal to the program and then again to its process
group, which counts as a second Ctrl-C, so the program quits without saving. Send it with `kill -INT` instead.

**Saved simulations hardly compress:** `zstd` made a file at 800x800 only 9% smaller, from 23.0 to 20.9 MB. The waves are full of
small differences that look like noise to a compressor.

**To look at the schedule**, `--dump-schedule schedule.png` draws what each thread does in one frame and quits, with the
same `--size`, `--threads` and `--batch` as a real run. Each step is a diagonal line of dots, two rows behind the one before it.
Small sizes are easier to read, like `--size 120x60 --threads 3`, enlarged.

**To look at pictures**, draw one frame with many steps (`--frames 1 --batch 2000`), and put several next to each other with
`ffmpeg`'s `tile` or `hstack` filter. Looking at them has shown problems that no test would have.

**The pictures in the README** are frames with many steps: 2096 for `light.jpg`, 2000 for `objects.jpg`, and 1300 and 1800 for
`lights.jpg`. They're scaled and put together by `ffmpeg`, with `-q:v 2`.

## Measuring speed

This went wrong more often than anything else. Every one of these led to a wrong conclusion at some point:

- **Only one thing at a time.** Building or testing in the background ruins a measurement.
- **Alternate** between old and new, and take the median of several rounds. Never measure all of one and then all of the other.
- **Pin to a core** for small differences: `taskset -c 4`. Cores boost differently, and the same program varied by 12% from one
  start to the next. Pinned, it's about 1%.
- **Compare inside one program** if possible. Two separately compiled programs can differ by 10% because code is arranged
  differently, without any real change. `cargo bench` once said 8% slower for a change that made no difference.
- With 16 threads at 800x800, results vary by up to 10%. Use one thread and 50 rows (`--size 800x50 --threads 1`), which is what
  one thread gets there.
- **Don't use `timeout=` in Python's `subprocess.run`** while measuring. It only checks every 50 ms. Put `timeout 60` in front of
  the command.
- **Build with the real flags:** `RUSTFLAGS="-C target-cpu=native"`. Without them, there's no AVX2.
- If an explanation sounds good, test it. "RGB is faster because red and green are packed together", "two loops cost 8%" and
  "it's the cache" were all wrong.

The only differences worth acting on are above about 5%, or ones that show up in a pinned, alternating comparison.

### What's fast and what isn't

On a Ryzen 9 5950X (16 cores, 512 KB L2 each, 2x 32 MB L3), for 16 steps:

| Size | One step at a time | Now |
|---|---|---|
| 800x800 | 1.5-1.9 ms | 1.4-1.6 ms |
| 1920x1080 | 40 ms | 15 ms |
| 3840x2160 | 393 ms | 46-50 ms |

- Large grids are limited by memory, not by calculating. That's why several steps per pass help so much. Intrinsics
  only make sense where they save memory or do something that the compiler can't, like looking up masses in a table.
- **Storing `mass` as runs** of equal pixels instead of an array was tried in a copy, with the same pictures. How much time
  `advance()` takes compared to the array, for different average lengths of the runs:

  | Pixels per run | 800x50, 1 thread | 1920x1080, 16 threads |
  |---|---|---|
  | 4 | +255 to +279% | +12 to +48% |
  | 16 | +58 to +83% | -4 to -11% |
  | 64 | -1 to +22% | -19 to -30% |
  | 256 | -4 to +7% | -19 to -29% |

  Short runs are slow, and where it starts to be worth it depends on the size of the grid. The array's speed doesn't depend on
  the scene.
- **Storing `mass` as a byte per pixel** was tried next: one that chooses between two masses, and a palette, where it's an index
  into up to 8 masses that AVX2 looks up with one instruction. Compared to the array, at 1920x1080 with 16 threads, in two rounds:

  | Scene | Runs | Two masses | Palette |
  |---|---|---|---|
  | One disc | -22 / -24% | -14 / -15% | -15 / -14% |
  | Circles, 4 pixels wide | +27 / +25% | -19 / -17% | -19 / -19% |
  | Rows with 5 masses | -17 / -17% | -1 / -1% | -21 / -20% |

  The palette is the only one that helps in all of them, so that's what `mass/` does. Rows with more than 8 masses still use
  the array. The finished version, compared to the array, for scenes with up to 8 masses in a row, in two rounds:

  | Size | `target-cpu=native` | Normal build |
  |---|---|---|
  | 800x50, 1 thread | -17 to +1% | -25 to -21% |
  | 800x800 | -11 to +2% | -19 to -15% |
  | 1920x1080 | -27 to -20% | -27 to -22% |
  | 3840x2160 | -15 to -5% | -16 to -3% |

  Normal builds gain more on small grids because the palette always uses AVX2, and the array only does with the right flags.
- **`Avx2Palette` proves that the CPU has AVX2**, because its `f32x8<Avx2>` can't be made without it. So nothing has to be checked
  while simulating, and a palette can't exist on a CPU that would crash. `RowMass` hides how the masses are stored.
- **Steps per pass depend on the pixels in each band**, not only on its rows. Longer passes use the cache better, but bands also
  overlap more, so more work is done twice. With 68 rows per band, 960x1080 was fastest with 2 steps, 1920x1080 with 8 and
  3840x1080 with 16. The fastest choices, in ms for 16 steps with 16 threads unless it says otherwise:

  | Picture | Pixels per band | 2 | 4 | 8 | 16 |
  |---|---|---|---|---|---|
  | 400x400 | 10,000 | 0.46 | **0.45** | 0.54 | 0.67 |
  | 800x800 | 40,000 | **1.29** | 1.32 | 1.87 | 2.22 |
  | 1280x720 | 58,000 | 1.99 | **1.89** | 2.47 | 4.02 |
  | 960x1080 | 65,000 | **2.02** | 2.28 | 3.14 | 3.82 |
  | 640x2160 | 86,000 | **2.48** | 2.83 | 3.54 | 4.34 |
  | 1920x1080 | 130,000 | 16.9 | 11.0 | **10.8** | 11.2 |
  | 3840x720 | 173,000 | 35.8 | 31.8 | 23.4 | **19.8** |
  | 2560x1440 | 230,000 | 51.2 | 33.1 | 25.8 | **19.2** |
  | 3840x2160 | 520,000 | 152.6 | 90.2 | 52.7 | **40.2** |
  | 3840x2160, 8 threads | 1,040,000 | 162.8 | 83.0 | 45.2 | **32.3** |

  The scene with many circles needed the same as the disc. 6 and 12 steps were never the fastest, and 12 leaves a short pass of
  4 for every 16 steps. Below 100,000 pixels, 2 and 4 are close, so it stays at 4. With 16 threads, 200,000 pixels are about
  2.6 MB per color, close to the 4 MB of L3 that each core gets here, which might mean something on other CPUs too.

  Small sizes vary a lot between runs: 960x1080 with 8 steps took anywhere from 2.0 to 3.2 ms. Two programs that chose the same
  steps differed by up to 5% at 800x800 and 1920x1080, so smaller differences aren't real.
- **Measure threads in separate programs.** Several simulations in one program made 800x800 look over twice as slow, probably
  because threads that just finished keep spinning while the next simulation is measured.
- Using all 32 hardware threads was over twice as slow as 16, because the barrier waits for the slowest one. But the second
  hardware threads cost nothing when they're used instead: simulation threads on CPUs 16-31 were as fast as on 0-15.
- **`spin` needs its `use_ticket_mutex` feature.** Threads that wait at its barrier keep taking a lock, and the last one needs the
  same lock to arrive. Without a fair lock, it sometimes hardly got a turn: debug builds with 16 threads got stuck for many
  seconds in about a third of the runs. The fair lock also takes 41% less time at 100x100 and 16% less at 400x400. From 800x800
  up, there's no clear difference. The downside is that more threads than CPUs are even slower: 40 threads
  on 32 CPUs took 8.5 seconds instead of 1.7.
- Other barriers that were tried: `std`'s and `hurdles` also work. `usync`'s got stuck and gave wrong pictures.
- `rayon`'s parallel iterators were slower than a single thread here: two loops per step that take less than 0.1 ms each are
  too short for handing out work. `orx-parallel` was better, but the barrier was twice as fast as that.
- **Aligned rows were measured** for the redesign, in a copy where every row of heights and velocities starts at a 64-byte
  boundary and ends with at least one cell that's always 0, which is the edge for `reflect`. "Simpler" also lets the
  acceleration loop run over whole AVX2 registers, through those cells, so its scalar end and the second pass for the first and
  last pixel go away. All three drew the same pictures in 66 cases. Time compared to now:

  | | Aligned | Aligned and simpler |
  |---|---|---|
  | 800x50 to 3840x135, 1 thread, pinned, one program | -6 to -10% | -6 to -12% |
  | 800x800, 16 threads | +1% | -14% |
  | 1920x1080, 16 threads | -1 to +1% | -2 to 0% |
  | 3840x2160, 16 threads | -4% | -3% |

  So aligned rows are at least as fast, and with one thread clearly faster. The simpler loop is never slower.
- **A profile with `perf`** showed where the time goes, with the disc scene. "Copying" is `memmove` in `Waves::copy_rows`:

  | | 1920x1080, 16 threads | 3840x2160, 16 threads | 1920x68, 1 thread |
  |---|---|---|---|
  | Acceleration loop | 23% | 36% | 54% |
  | `move_row` | 19% | 21% | 19% |
  | `expose_row` | 15% | 15% | 20% |
  | Copying rows between bands | 23% | 18% | almost none |
  | Waiting at the barrier | 13% | 2% | none |
  | Instructions per cycle | 0.40 | 0.82 | 1.9 |

  - **Copying is done twice:** each band copies its edge rows into `Edges` before every pass, and its neighbors copy them out
    again. With 16 threads at once, from rows that have left the cache, each thread only gets about 1 GB/s, against 40 GB/s
    alone. A copy where each band copies straight from its neighbors' rows, between two barriers, took 9-15% less time, and
    12-24% less with threads pinned to cores. `Edges` is also 24 MB at 1920x1080, which competes for the cache.
  - **Most of the waiting comes from threads being moved between cores**, not from uneven bands. Pinned, it drops from about
    10% to 1-5%, and 1920x1080 took 14% less time. Spreading leftover rows evenly would only gain about 1.5%. But a process
    restricted to exactly 16 CPUs with `taskset` got 2-4 times slower, because a spinning thread that gets preempted holds up
    all the others. Pinning needs a barrier that sleeps after spinning briefly.
  - **The cache is too small at 1920x1080:** a band with its copies is about 6 MB, and each core gets about 4 MB of L3, so every
    pass reads it from memory again. That's why there are only 0.4 instructions per cycle. When a band fits into 4 MB, 16
    threads are almost as fast per band as one thread alone.
  - **Moving and adding up the light in one loop** gained nothing: the same or 2% slower.
- **When threads arrive at the barrier** was traced for every pass, with 16 threads and 16 steps for each call of `advance()`:

  | Case | Computing in a pass | Waiting for the last thread, median / 99th / 99.9th percentile | Letting them go after it |
  |---|---|---|---|
  | 800x800, pinned | 196 µs | 22 / 185 / 201 µs | 8 µs |
  | 800x800, not pinned | 223 µs | 192 / 351 / 555 µs | 8 µs |
  | 1920x1080, pinned | 3.4 ms | 1.4 / 2.2 / 14 ms | 9 µs |
  | 1920x1080, not pinned | 3.9 ms | 2.8 / 5.0 / 5.5 ms | 13 µs |
  | 1920x1080, pinned, 5 busy loops alongside | 3.6 ms | 1.5 / 2.2 / 36 ms | 9 µs |
  | 1920x1080, `taskset -c 0-15` | 3.4 ms | 7.3 / 21 / 27 ms | 5.6 ms |

  - **Most of the waiting is uneven work, not preemption.** At 1920x1080, threads wait about 1.4 ms for the last one, on 3.4 ms
    of computing. Pinned, it's the same bands almost every time: the bands through the glass disc at 800x800, band 5 in 80% of
    passes at 4K. Bands on the first CCD arrived about 170 µs later than on the second, and the last band, which is shorter,
    usually first. Not pinned, the last one is almost random. The rows are nearly even, so some rows or cores cost more.
  - **Long waits predict long waits.** Not pinned at 800x800, there's a separate group of waits of 1-5 ms, which is preemption.
    Once a wait was longer than 500 µs, half of them were longer than 1.8 ms.
  - **`spin::Barrier` lets threads go slowly:** 8-13 µs after the last one arrives, because waiters keep taking the fair lock and
    the last one queues behind them. When a waiter that holds a place in that queue is preempted, everyone stalls, which is the
    5.6 ms with `taskset`. Waking a sleeping thread takes 3-6 µs on the same computer.
  - **Pinning alone makes competition worse:** with busy loops alongside, a pinned thread has nowhere else to run, so the rare
    worst waits reached 36 ms.
  - **Waking rayon's threads** at the start of every `advance()` call takes 180-260 µs at 1920x1080.
  - 14 threads were again faster than 16: 3% pinned, 14% not pinned.

  Counter barriers, where waiters only read, like `hurdles`, weren't traced. The earlier comparison only measured whole steps:
  they never got stuck and were the fastest, but nobody measured how quickly they let threads go, or how they behave with
  competition.
- **Why some bands take longer:** not their work. Every band in the middle ran the same number of instructions, within 0.1%,
  and a scene without objects had the same pattern, so it's not the glass. Threads waiting for the slowest one, at 1920x1080:

  | Setup | Waiting |
  |---|---|
  | Not pinned | 21% of a call |
  | Pinned | 10-11% |
  | Pinned, and each band drawn by its own thread | about 6% |

  - **Not pinned, threads are moved and preempted,** randomly from pass to pass. That's most of it.
  - **Drawing makes threads lose their cache.** `render()` lets rayon draw each band on whichever thread is free, so afterwards
    threads have another band's rows in their cache. Drawing each band on its own thread took 3% less time at 1920x1080 and
    14% less at 800x800, when pinned. Not pinned, it made no difference.
  - **The first and last band finish early,** because they have only one neighbor, so fewer copied rows to compute again in
    every pass: 5-8% for the first, and 17-20% for the last one at 1920x1080, which also has fewer rows. That fits a cost of
    about `rows + pass_steps / 2` for each neighbor.
  - **CPU 5 on this computer is interrupted** about 190 times per second, against 2-10 for the others, even when nothing else
    runs. Whatever thread runs there gets slower, and the effect moves with the CPU. Finding out why needs root.
  - About half of what's left when pinned is random from pass to pass, so moving band boundaries while running could only
    recover a small part.
  - Memory touched first by each band's own thread made no difference. The light was off in all of these measurements, so rows
    with a light source weren't tested.
  - "Band 5 is last 80% of the time" was mostly an artifact: when bands are this close, a difference of 1% decides who's last.
- **For waiting long, sleep, don't yield.** `sched_yield()` only lets other threads on the same CPU run, and on Linux's EEVDF it
  pushes the yielding thread's deadline back every time. After a long wait full of yields, that thread is the one that loses
  its CPU to other work after the barrier, so it becomes the next late one. A sleeping thread leaves its CPU idle, and an idle
  CPU pulls in threads that wait elsewhere, like the late one. Yield is fine in short spins. This was reasoned from how the
  kernel works, not measured. On Windows, time slices are about 30 ms instead of a few, so a preempted thread costs even more,
  and threads woken from waiting get a short priority boost. Windows has a barrier that spins and then sleeps,
  `EnterSynchronizationBarrier`.
- **Not settled yet:**
  - With 16 steps per pass at 1920x1080, one profile spent 25% of its time outside `advance_band`. That looks like a measuring
    artifact, but wasn't checked.
  - With 8 threads on a single CCD, one CCD took 10-14% longer than the other. The cause wasn't found.
  - The first pass of every call to `advance()` includes rayon waking the threads, 180-260 µs at 1920x1080, which makes the
    waiting at the first barrier look longer than it is. Traces of waiting should leave out first passes.

  How it was done: `perf` from `/usr/lib/linux-tools-*/perf`, because the `perf` command is for another kernel, with
  `perf_event_paranoid` at 1. `perf report` puts samples in the innermost inlined function, which is mostly the standard library,
  so each sample's chain of inlined calls was resolved with `nm` and `addr2line -i` to find which of our functions it was in.
  Call graphs with `--call-graph dwarf` showed who calls `memmove`.
- **The number of threads interacts with the cache.** Frames per second of the whole program:

  | Size, output | 16 threads | 15 | 14 | 12 | 8 |
  |---|---|---|---|---|---|
  | 800x800, PNG | **346** | 336 | 337 | 333 | 270 |
  | 800x800, raw | 401 | 421 | **440** | 411 | 361 |
  | 1920x1080, PNG | 63 | 67 | **69** | 50 | 63 |
  | 1920x1080, raw | 66 | 69 | **75** | 61 | 68 |

  Fewer threads help just as much without encoder threads (`raw`), so it's not mainly the encoders. 12 threads at 1920x1080 is
  slower than both 14 and 8: with 90 rows per band, `pass_steps()` switches to 16 steps, and the band's work no longer fits into
  its share of the cache. `pass_steps()` was only measured with 16 threads.
- Drawing is about 3% of a frame. Encoding PNGs with `fast` takes about as long as simulating. `balanced` takes up to 30 times as
  long and makes busy frames only 5-10% smaller.

### Vectorization

- `color_bytes()` is fragile. Array `.map()` instead of plain loops made it 3 times slower, and so did `round() as u8`: the range
  checks of `as` are done one by one. It adds 2^23 instead, and reads the number from the lowest bits. That's the same for every
  float from 0 to 255, which was checked for all of them.
- Once, naming the threads made `render()` almost 3 times slower, without touching it: the crate was split into compile units
  differently. `codegen-units = 1` prevents that. Keep it.
- `accelerate_row()` first accelerates the whole row, and then does the first and last pixel again if the edge isn't `Classic`.
  Leaving them out of the loop was 3-11% slower at widths from 800 to 3840, and up to 25% at 33.
- Cut slices to the same length before a loop, so that the bounds checks disappear.
- To look at the assembly: `cargo rustc --release --lib -- --emit asm`. Instructions that end in `ps` with `ymm` registers are
  good, and `ss` means one number at a time. `llvm-mca -mcpu=znver3` estimates cycles.

## Cargo and Rust

- Cargo uses **one** source of `rustflags`: `CARGO_ENCODED_RUSTFLAGS`, then `RUSTFLAGS`, then all matching `target.*.rustflags`
  joined together, then `build.rustflags`. The global config on this computer sets `target` flags (`mold`, `-Z threads=0`), so
  `build.rustflags` in the project is silently ignored. `run.fish` uses `--config 'target."cfg(all())".rustflags=...'`,
  which is added to the global ones.
- `-Z threads=0` only works on nightly. To try another version: `RUSTFLAGS="..." cargo +stable check`, which skips the global
  flags.
- The global config also puts builds into `/bld/cargo/target`. Builds with other settings need their own `CARGO_TARGET_DIR`, or
  they wait for each other.
- Rust 1.95 is needed because of `parking_lot`. Only nightly and 1.99 were really tried.
- `eprintln!` panics if stderr is closed, and panicking twice aborts the program. `print()` in `main.rs` doesn't.
- Opening `/dev/stderr` as a file empties the file that stderr is redirected to. Every program does that.
- A bare `{:05}` needs no quotes in bash or fish. `|`, `(` and `!` do.
- `triomphe` has `serde` on by default, and `image` every format it knows, so turn default features off.

## Techniques that worked

- **`Drop` for giving things back**, with one generic pool (`PoolRef`, `Pooled`). It covers errors and panics without extra
  code.
- **Make mistakes impossible to write down** instead of checking for them. `FrameMut` can be drawn to and `FrameRef` can be
  shared, and nothing is both.
- **Check assumptions** that can't be expressed in types with `unreachable!()`, and a test that gets there on purpose.
- **Separate the order of things from the things themselves**, like `Pass::for_each_action`. Then the order can be tested alone.
- **Separate what from where**, like formats and targets. When code was awkward to name, it usually mixed two jobs.
- **Find every mistake before the run starts.** Objects, names in a tar and masses are all checked while parsing.
- **Alternate between two buffers** to need one barrier instead of two.
- **Generate lists from the code**, like `ImageFormatName` with `strum`, and test the rest: that every format and every example
  in `--help` really works.
- **Do refactoring and changes in behavior separately.** Then "everything is identical" is a complete check.
- **Run every command that goes into the README.** Two were wrong.

## How to work together here

- Discuss the design before writing code if it isn't obvious, and say so if an idea is bad. Suggestions are welcome, and so is
  changing your mind.
- Small commits. Write a message for each, but don't commit or stage anything.
- Dependencies are welcome. The exceptions are C or C++ libraries that do heavy work on data, like `zstd` or `zlib`, because
  C and C++ aren't memory safe, and bugs in that kind of code are where it matters. Those can run as separate programs, through
  pipes. C libraries that mostly ask the operating system, like `hwloc`, are fine.
- Plain `if`, `match` and loops. No `then` or `then_some`, no `map` or `and_then` right before a `match` or `if let`, and no long
  chains where a loop is clearer.
- For SIMD that the compiler can't do by itself: `fearless_simd` first, then intrinsics by hand, and `wide` only as a last
  resort.
- Long lines of code are better than lines that are wrapped by hand. Only chains are split: each call that really changes the
  output, like `map()`, gets its own line, and `iter()` or `enumerate()` can stay on the line before.
- Specific names are better than short ones, and long names are fine. A name should cover everything that's in the thing.
- Ranges that are stored or passed are `std::range::Range`, which is `Copy`, so they're never cloned. Code like `a..b` still makes
  the old type, so a stored range is built with `Range { start, end }`, and the new type has no `len()`, only `iter().len()`.
  Loops like `for x in 0..n` stay as they are.
- Modules that the library only partly exports are `pub(crate)`, so that only what it really exports gets `clippy::pedantic`'s
  lints like `must_use`.
- Long measurements and investigations can go to an agent, so the conversation doesn't fill up. Its prompt needs the measuring
  rules from this file, the paths it can use, what's known so far, and what to find out. It works in the scratchpad only, and
  nothing else is measured while it runs. Its report, and what came of it, goes into a file in `mds/`, like
  `agent-20261220T194229-0600-profiling.md`.
- Several changes often go into one commit after a review: small commits are made, a starting point is tagged, like
  `review-base`, and `git reset --soft review-base` shows the whole series as one diff, which can then be committed as one.
  Commit messages are only needed when asked for, not while a review is going on. They describe what becomes possible, like
  "Make saving and continuing the simulation possible".
- Newtypes for things with a meaning, and errors with `thiserror`, never strings.
- `Arc` is `triomphe`'s, mutexes that can wait are `parking_lot`'s. Handles are called `...Ref`, and so are their variables.
- If a method doesn't use `self`, it's an associated function. Trait bounds also go on the struct.
- What users see follows the principle of least astonishment: what do other Unix programs do?
- The code is often edited by hand in between, so read it again before changing it.
- Temporary files go into their own folder, and are deleted by their full path, without variables in `rm -rf`.
