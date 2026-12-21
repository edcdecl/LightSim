# The simulation

How the simulation works, where it came from, and the words for the grid.

## The rule

Every pixel has a height and a velocity, for each color.
One step does this:

```
height   += velocity
light    += |height| * exposure
velocity += (average of the 4 neighbors - height) * mass
velocity *= 1 - absorption                                  only where something absorbs
```

The light source is a set of pixels whose height is overwritten with a sine wave before each step, for the first `light_steps` steps.
Colors never affect each other, and only differ in their mass (`color_shifts`) and absorption.

## Physics that was worked out

- **Stability:** waves grow without limit if a mass is above 2, including the color shift.
  That's why it's checked.
- **How waves travel:** with `w = 2π / light_period`, waves follow `4 sin²(w/2) = mass * (1 - (cos kx + cos ky) / 2)`.
  - Going straight along an axis, waves only exist if `mass >= 4 sin²(w/2)`.
    At the default period of 7.85 steps, that's about 0.61.
    Below that, light mostly bounces off. `--glass-mass 0.5` looks broken for that reason, and is fine with `--light-period 16`.
  - Below a period of about 4 steps, light barely leaves its source.
  - Waves are about 3.5 pixels long at the default period.
    Single points shine in a square pattern then, and slanted lines scatter.
    Both look good from a period of about 16 to 24.
- **Real glass** (refractive index 1.5) has a mass of about 1 / 1.5² = 0.44, and needs a long period.
- **Absorption of 1 is a perfect mirror**, not black, because the height can never change from 0.
  Black needs a small number like 0.1, so that waves get in and fade out.
- **Amplitude and exposure do the same thing**, because everything is linear until it's drawn.
  That's why there's only `--exposure`.
- **The edges of the grid are mirrors**, because everything outside is always 0, like a pixel with an absorption of 1.
  A test uses this: a grid has to look the same as a wider one with mirrors at its sides.
  With `--edge classic`, the left and right are connected instead, shifted by a row, like in the C++ version.
- At most one pixel per step is how far anything can travel.
  Tests use this to know that nothing has reached an edge yet.

## Where it came from

- The C++ version is on the `cxx` branch and tagged `v1.1`. `v1` and `v1.0.1` are older.
- It had red and blue swapped: `RGB()` and bitmaps use opposite byte orders.
  The Rust version keeps the colors that were *seen*, so `color_shifts` are in the opposite order of `COLOR_SHIFT`.
- The disc is one pixel right of the center, and the light is a sixth of the square plus one pixel long.
  Both are only there to match the C++ version.
- Compared with C++ over 60 frames at 800x800, 505 of 153.6 million bytes differ, each by 1.
  That was the normal result of every comparison, so more than that means a mistake.

## `tests/reference.png`

It's drawn by the **original** C++ code with DirectXMath, at 200x200 after 464 steps, so it's independent of the Rust code.
To make another one, the old `render.cpp` and `render.hpp` (from before DirectXMath was replaced) were compiled together with a small `main` that creates `Renderer(nullptr, 2)`, calls `Calculate()` 16 times and `Render()` once per frame, and ends with `ExitProcess(0)`.
It writes `out/s02/t00028.bmp`.

- Compiler: llvm-mingw.
  Mingw's own `directxmath.h` is only a stub, so the real one from `github.com/microsoft/DirectXMath` is needed.
- `omp_llvm.h`, `Windows.h` and `DirectXMath.h` need one-line files that include the real headers.
- It runs without a window under Wine. `libomp.dll` has to be next to the program.

## How it's built

- The grid is split into **bands** of rows, one per thread.
  Each band owns its memory, so there's no `unsafe`.
- Each band has **padding**: copies of the rows around it.
  It runs several steps (a **pass**) before it needs new copies.
  The outdated part of the padding grows by one row per step, so the padding has as many rows as a pass has steps.
- **`Schedule` holds every decision about who does what and when**: each band's `BandAssignment` with its rows and neighbors, the steps per pass, and through `Pass` the order within a pass.
  It's chosen once. `Simulation` carries it out, and `--dump-schedule` draws the same one, so the picture can't differ from a real run. `Simulation::with_schedule` takes one that was chosen in advance, for example with fewer steps per pass for measuring.
- `Pass::for_each_action` decides the order of rows in a pass: each step follows two rows behind the one before it.
  This is the tricky part, and it has its own test, which follows the order and checks that everything needed is ready.
  Change it only together with that test.
- Before each pass, a band copies its edge rows into one of **two sets** of `Edges` and waits at the barrier.
  Then it reads its neighbors' copies.
  With two sets, nobody writes one that's still being read, so one barrier per pass is enough.
- The padding can't have more rows than the smallest band, because only direct neighbors are copied.
- `rayon` only starts the threads: `broadcast` wakes them once per `advance()`.
  The barrier spins, so one `advance(16)` is faster than 16 times `advance(1)`, and more threads than cores are very slow.
- Shapes are turned into pixels once, at the start.
  Their number and complexity don't matter for speed.

## Words for the grid

These are for the redesign in section 3 of `docs/planning/ROADMAP.md`.
Not all of them exist in the code yet.

- **Picture**: what's drawn, `--size` pixels.
- **Grid**: what's simulated.
  Now it's the same as the picture.
  With `bye`, it may be bigger: the picture and an absorbing layer around it.
- **Cell**: one place in the grid, with a height, a velocity, a mass and maybe how much it absorbs, for each color.
- **Edge cells**: one row and column of cells all around the grid.
  They aren't simulated. `--edge` decides what's in them right before they're read, and that's the only place where it does anything.
- **Band**: the rows of the grid that one thread simulates.
- **Copies**: rows of a neighboring band that a band keeps next to its own, so that it can run several steps before the threads wait for each other.
  Only bands that are really neighbors have them.
  Now this is called padding, and the padding of the first and last band is also the top and bottom edge.
- **Stride**: how many cells apart two rows are in memory.
  It's more than the width, so that every row starts at a 64-byte boundary and has room for its edge cells, and it's never a multiple of 4 KB.
