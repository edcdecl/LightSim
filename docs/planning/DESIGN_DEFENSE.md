# In defense of the new core

This explains why `DESIGN.md` proposes what it proposes, the way a court explains a decision after it's made.
It says what the decision rests on, what was weighed against it, what was rejected and why, and where earlier reasoning went wrong. `DESIGN.md` says what to build.
This file says why, so that a later change can tell which reasons still hold.

The evidence is in `docs/planning/notes/measurements.md`, the three agent reports in `docs/planning/`, and the conversation that led to them.

## Summary of the decision

The simulation's core is rebuilt from scratch, next to the old one, and compared with it bit for bit until it replaces it.
Its central ideas:

1. The grid is not the picture.
   It's what's simulated, surrounded by edge cells, and it may be bigger than the picture.
2. Every array with a value for each cell has one layout, `RowLayout`, with aligned rows and room for edge cells.
3. `--edge` acts in exactly one place: the edge cells, filled right before they're read.
4. Bands copy rows only from real neighbors, once, straight into their own copies, and `Edges` goes away.
5. Threads draw their own bands, bands are sized by cost, and pinning comes later, only together with a barrier that sleeps.
6. `Simulation` gets a builder, and its size is stored once.

The reasons, in short: the old design worked, but it grew out of requirements that have since changed, and its central structure, the padding, does three jobs at once.
The measurements showed that the largest costs are not where the old design put its effort.

## How the old design came to be

The Rust version started as a port of a C++ program, which treated the grid as one long line of pixels.
Its first requirement was to draw the same pictures as the C++ version, which `tests/reference.png` still checks.
Everything after that was built on top, one improvement at a time, and each was a good decision on its own:

- **Bands with padding** let each thread own its memory, so there's no `unsafe`, and let it run several steps per pass before the threads meet, which more than doubled the speed at 1920x1080.
- **Copying edge rows through `Edges`**, with two sets used on alternating passes, needed only one barrier per pass.
- **The padding of the first and last band** was never written, so it stayed 0, and that made the top and bottom edges reflect without any code.
- **The sides** got their edge from rows lying next to each other in memory, which is what the C++ version did, later named `classic`.
  When `reflect` became the default, the first and last pixel of each row were computed again, because leaving them out of the loop was 3-11% slower.
- **The palette** stored masses as a byte per pixel with an AVX2 lookup, which took 20-27% less time at 1920x1080.
- **`Schedule`**, `BandAssignment` and `Pass::for_each_action` put the scheduling decisions in one place.

Each step was measured, and each was kept because it was faster or simpler.
None of them was wrong at the time.

## What changed

Several requirements changed during this work, and together they make the old structure a poor foundation.

**Pictures no longer have to be identical bit for bit.** This session had written into the roadmap that pictures must stay exactly the same, based on how the notes treated the checksums.
That was never the owner's rule: the program is for watching waves, and pictures only have to look about the same.
This doesn't change the new core, which still has to match the old one bit for bit while it replaces it, because that's the easiest complete check.
But it frees later decisions, like 16-bit floats on the GPU, from a constraint they never had.

**The edges have to do more.** `wrap` needs the first and last band to be neighbors, and `bye` needs an edge that absorbs.
In the old design, an edge is not a thing in the code.
It's the absence of writes to some padding, or the accident of how rows lie in memory.
Neither can be told to wrap or absorb.

**Simulations are saved and continued.** Saving needs the state of the whole grid, without bands or threads.
The old layout numbered rows three ways, `grid_rows()`, `assigned_rows()` and the light's own numbering in `expose_row()`, and saving had to translate between them.
Resuming at a different size, which is planned, would make it worse.

**Other requirements in the roadmap:** a GPU version with the same layout if possible, more wavelengths than three, lights with their own timing, a stop when the picture is bright enough, and running well on Windows.
None of them need the new core, but the old one would make each of them harder.

**The interface may change.** The owner said everything about the program may change, including `Simulation`'s public interface.
That removed the reason to keep four constructors that grow with every option.

## The question

Is it better to keep improving the old core one piece at a time, as so far, or to rebuild it around a structure that separates what the padding mixes?

## Holding

Rebuild it, incrementally and next to the old one, for the reasons below.

### 1. The padding mixes three jobs, and that's where the complexity comes from

When the owner asked why so much complexity was scattered around, the padding turned out to be the common cause.
It holds copies of the neighbors' rows, it's the top and bottom edge, and it decides how rows are numbered.
Each of those leaks into code that should only be about one thing:

- `with_margin()` and the order of a pass checked whether a band has a neighbor, although they're only about timing.
- `RowMass::accelerate_pixel()` exists only for the second pass at the sides, so the mass storage had to know about edges.
- The light had its own row numbers, because it's stored without padding.

Fixing each leak on its own would keep the cause.
Separating the three jobs removes it: copies are only between real neighbors, edges are edge cells, and every array has one layout.

### 2. The edges belong in edge cells

An agent was given only the problem: a 2D grid stored row by row, and four edge settings.
It knew nothing about the code, and nothing about the design this session had in mind.
It proposed the same thing independently: one extra cell all around the grid, which the edge setting fills, and a loop that never knows the setting.
Its prompt and answer are in `agent-20261220T140209-0600-edge-design.md`.
Two independent answers to the same question are good evidence that it's the natural one.

It also described the old approach, the loop over the whole row followed by fixing the first and last pixel, as the alternative, with the same weakness the owner saw: the formula ends up written twice.

What it costs: one cell on each side of a row, filled right before the row is accelerated.
What it saves: the second pass, `accelerate_pixel()`, and every place that had to know how an edge works.

### 3. Aligned rows are simpler, and not slower

The roadmap already said the stride should waste memory for alignment, like `rowBytes` in image libraries, which the owner suggested.
It was measured before it was decided (`measurements.md`, "Aligned rows were measured"):

| | Aligned | Aligned, and the loop over whole registers without a second pass |
|---|---|---|
| 1 thread, pinned | 6-10% faster | 6-12% faster |
| 16 threads | -4 to +1% | -14 to 0% |

All variants drew the same pictures in 66 cases.
The simpler loop was never slower, so the simplification costs nothing.

The decision rests on the simplicity, not on the speed.
The profile showed that compute is not where most of the time goes at large sizes, so alignment alone was never going to be the big win.

### 4. Copying rows once is the largest single gain

Before the profile, copying rows between bands wasn't suspected at all.
It turned out to be 18-23% of the time with 16 threads (`agent-20261220T194229-0600-profiling.md`), because every row was copied twice: into `Edges`, and out again.
With all 16 threads copying at once, from rows that had left the cache, each thread only got about 1 GB/s.
Copying straight from the neighbors' rows took 9-15% less time, and 12-24% less when pinned.

The cost is a second barrier per pass. `Edges` existed so that one barrier was enough, and that was the right trade when the copy was cheap.
It isn't cheap, and the measured variant with two barriers was still faster.

### 5. Bands are slow because of threads and caches, not because of their work

The barrier traces suggested that uneven work cost about 40% at 1920x1080 (`agent-20261220T204233-0600-barrier-timing.md`).
The profiling agent had estimated that evening out the rows would only gain 1.5%.
Instead of choosing between two agents, a third one was asked to find the cause (`agent-20261220T205133-0600-uneven-bands.md`).
It found that every band runs the same number of instructions, within 0.1%, and that a scene without glass looks the same.
The waiting comes from threads being moved when they're not pinned, from drawing on whichever thread is free, which leaves other bands' rows in a thread's cache, and from the first and last band having less work.
The owner had guessed the cache and the moving threads before the result came in.

So the design does not weight bands by what's in them.
It draws each band on its own thread, which took 3-14% less time when pinned, and sizes bands by a simple cost, about `rows + pass_steps / 2` for each neighbor.

### 6. Pinning only together with a barrier that sleeps

Pinning took the waiting from 21% to 6% of a call.
But a process limited to exactly 16 CPUs was 2-4 times slower, and a pinned thread sharing its core with a busy loop made the worst waits 36 ms.
A spinning thread that loses its core holds up all the others, and spinning waiters keep cores busy that the late thread needs.

The traces answered the owner's question of whether waiting longer predicts waiting longer: past the normal range, it does.
Once a wait passed 500 µs, its median was 1.8 ms, which is a preempted thread, not a slow one.
Sleeping costs about 5 µs, so a fixed threshold of about 150 µs costs almost nothing in the normal case and frees the core when something went wrong.

Yielding was considered and rejected for long waits.
On Linux's EEVDF scheduler, a yield only helps threads on the same CPU, and it pushes the yielding thread's deadline back every time, so after a long wait full of yields that thread becomes the next late one.
A sleeping thread leaves its CPU idle, and an idle CPU pulls in the waiting thread.
That part was reasoned from how the kernel works, not measured.

Trading firms avoid the problem by reserving cores and spinning forever.
That needs root and boot options, so it's for benchmarks on one computer, not for a program that runs on ordinary desktops.

### 7. Locks instead of `unsafe`

Copying straight from the neighbors means a band reads another band's rows while that band writes its own copies.
Stencil codes usually do that with raw pointers and the barriers as the only guarantee.
The design splits each band into three regions, copies above, own rows and copies below, each behind its own lock.
In the copy phase, a band takes its copies exclusively and its neighbors' own rows shared, so no lock is ever wanted twice in conflicting ways.
The loops already get every row as its own slice, so the regions don't have to be next to each other in memory.

This keeps the old design's guarantee that there's no `unsafe` in the simulation, at the cost of a few lock operations per pass.

### 8. The interface

A builder replaces `new`, `with_threads`, `with_schedule` and `from_state`, which would otherwise grow with pinning, topology and every later option. `build()` returns errors instead of panicking for an edge that doesn't work yet or a state of another size. `size()` replaces `width()` and `height()`, and the size is stored only in the `Schedule`, which settles a tidying item the roadmap already had.

## Alternatives that were rejected

| Alternative | Why not |
|---|---|
| Keep improving the old core piece by piece | Each piece would keep the padding's three jobs, and `wrap` and `bye` would make them worse |
| Runs of equal masses instead of a palette | 2-3 times slower with small objects, measured |
| A palette for exactly two masses | Gained nothing in rows with three or more masses, measured |
| Generics instead of an enum for how masses are stored | The choice depends on the row, so it's only known when running |
| 16-bit floats on the CPU | Moved to the GPU version, where small differences in the pictures are allowed anyway |
| Moving and adding up the light in one loop | The same or 2% slower, measured |
| Weighting bands by glass or light | Bands do the same work, measured |
| Moving band boundaries while running | About half of what's left after pinning is random, so it could only recover a small part |
| Pure spinning | Fine with free cores, fragile otherwise, measured under competition |
| Yielding while waiting long | Doesn't help the late thread, and on EEVDF makes the yielder late next time |
| Reading the hardware topology by hand | `hwlocality` does it, pins threads on every operating system, and is allowed: the dependency rule is about C libraries that do heavy work on data, like `zstd`, not about `hwloc` |
| A barrier of our own | The owner didn't want custom synchronization code in the repository. `hurdles` counts with atomics, and has to be traced before it's chosen |

## The strongest arguments against

A decision should state what speaks against it.

**A rewrite is risky.** The old core works, and has many small fixes in its tests and its measurements.
The answer is the order of the rewrite: next to the old core, compared with it bit for bit on every step, across scenes, sizes from 1x1, thread counts, batches, both edges and saved states.
Nothing is deleted until everything matches.

**Two barriers per pass instead of one.** Each barrier costs a few microseconds and lets jitter accumulate twice.
The measured variant with two barriers was faster anyway, because the copy it saved was far more expensive.
If a later barrier is slower, this is the first thing to measure again.

**Three regions with locks are more structure than one array.** They are.
But they replace the padding, `Edges`, their two alternating sets, and the special cases for bands without neighbors.

**Wasting 15 cells per row for alignment.** At 1920 pixels, that's under 1%, plus rounding the stride up.
Starting rows at index 1 would waste less, but then the cells aren't aligned, which is what was measured.

**The cache problem isn't solved.** A band at 1920x1080 is still about 6 MB, against 4 MB of L3 for each core, which is why there are only 0.4 instructions per cycle.
The design doesn't fix that in the first version.
It only makes sure the layout allows tiles of columns or fewer bytes per cell later, because doing it now would mean deciding without measurements.

## Where earlier reasoning went wrong

These are recorded so that the same mistakes aren't made again.

- **A rule that wasn't the owner's** made "identical pictures" a requirement for a while.
  It came from reading the checksums in the notes as a goal instead of a tool.
  Rules should say who decided them, or be checked with the owner when they seem to block something.
- **The dependency rule was too broad.** It said "no large C or C++ libraries", which ruled out `hwloc` for no reason.
  It's about memory safety in code that does heavy work on data, and the notes now say so.
- **Estimates were reported too confidently.** "36% faster at 960x1080" turned out to be 4%, within the noise, once the old and new versions were compared directly.
  Small sizes vary a lot between runs, and two separately compiled programs can differ by 5% for no reason.
- **Measuring several simulations in one process** made 800x800 look over twice as slow, because idle threads kept spinning.
  Multithreaded measurements need one simulation per process.
- **A test that sent Ctrl-C with `timeout -s INT`** sent it twice, which looked like saving was broken.
  It wasn't.
- **Two agents contradicted each other** about uneven bands.
  The right response was a third measurement aimed at the cause, not picking the more convincing report.
- **Changes in documents went wrong in small ways:** a heading was lost when a section was inserted, and a replacement deleted the section after it.
  Checks that compare what's there before and after caught them.

## What this decision does not decide

- How `bye` works: a layer that absorbs, or a formula at the edge.
  The edge cells allow both.
- Whether rayon stays, if waking the threads for every call turns out to need threads of our own.
- How bands fit into the cache: tiles of columns, fewer bytes per cell, or both.
- What counts as a cell and what as a pixel in the code's names.
  The notes currently say cell for the grid and pixel for the picture.

These are open questions in `DESIGN.md`, and each will be decided with its own measurements.
