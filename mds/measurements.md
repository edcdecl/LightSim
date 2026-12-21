# Measurements

What was measured, and what came out.
How to measure is in `checking.md`.

## What's fast and what isn't

On a Ryzen 9 5950X (16 cores, 512 KB L2 each, 2x 32 MB L3), for 16 steps:

| Size | One step at a time | Now |
|---|---|---|
| 800x800 | 1.5-1.9 ms | 1.4-1.6 ms |
| 1920x1080 | 40 ms | 15 ms |
| 3840x2160 | 393 ms | 46-50 ms |

- Large grids are limited by memory, not by calculating.
  That's why several steps per pass help so much.
  Intrinsics only make sense where they save memory or do something that the compiler can't, like looking up masses in a table.
- **Storing `mass` as runs** of equal pixels instead of an array was tried in a copy, with the same pictures.
  How much time `advance()` takes compared to the array, for different average lengths of the runs:

  | Pixels per run | 800x50, 1 thread | 1920x1080, 16 threads |
  |---|---|---|
  | 4 | +255 to +279% | +12 to +48% |
  | 16 | +58 to +83% | -4 to -11% |
  | 64 | -1 to +22% | -19 to -30% |
  | 256 | -4 to +7% | -19 to -29% |

  Short runs are slow, and where it starts to be worth it depends on the size of the grid.
  The array's speed doesn't depend on the scene.
- **Storing `mass` as a byte per pixel** was tried next: one that chooses between two masses, and a palette, where it's an index into up to 8 masses that AVX2 looks up with one instruction.
  Compared to the array, at 1920x1080 with 16 threads, in two rounds:

  | Scene | Runs | Two masses | Palette |
  |---|---|---|---|
  | One disc | -22 / -24% | -14 / -15% | -15 / -14% |
  | Circles, 4 pixels wide | +27 / +25% | -19 / -17% | -19 / -19% |
  | Rows with 5 masses | -17 / -17% | -1 / -1% | -21 / -20% |

  The palette is the only one that helps in all of them, so that's what `mass/` does.
  Rows with more than 8 masses still use the array.
  The finished version, compared to the array, for scenes with up to 8 masses in a row, in two rounds:

  | Size | `target-cpu=native` | Normal build |
  |---|---|---|
  | 800x50, 1 thread | -17 to +1% | -25 to -21% |
  | 800x800 | -11 to +2% | -19 to -15% |
  | 1920x1080 | -27 to -20% | -27 to -22% |
  | 3840x2160 | -15 to -5% | -16 to -3% |

  Normal builds gain more on small grids because the palette always uses AVX2, and the array only does with the right flags.
- **`Avx2Palette` proves that the CPU has AVX2**, because its `f32x8<Avx2>` can't be made without it.
  So nothing has to be checked while simulating, and a palette can't exist on a CPU that would crash. `RowMass` hides how the masses are stored.
- **Steps per pass depend on the pixels in each band**, not only on its rows.
  Longer passes use the cache better, but bands also overlap more, so more work is done twice.
  With 68 rows per band, 960x1080 was fastest with 2 steps, 1920x1080 with 8 and 3840x1080 with 16.
  The fastest choices, in ms for 16 steps with 16 threads unless it says otherwise:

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

  The scene with many circles needed the same as the disc. 6 and 12 steps were never the fastest, and 12 leaves a short pass of 4 for every 16 steps.
  Below 100,000 pixels, 2 and 4 are close, so it stays at 4.
  With 16 threads, 200,000 pixels are about 2.6 MB per color, close to the 4 MB of L3 that each core gets here, which might mean something on other CPUs too.

  Small sizes vary a lot between runs: 960x1080 with 8 steps took anywhere from 2.0 to 3.2 ms.
  Two programs that chose the same steps differed by up to 5% at 800x800 and 1920x1080, so smaller differences aren't real.
- **Measure threads in separate programs.** Several simulations in one program made 800x800 look over twice as slow, probably because threads that just finished keep spinning while the next simulation is measured.
- Using all 32 hardware threads was over twice as slow as 16, because the barrier waits for the slowest one.
  But the second hardware threads cost nothing when they're used instead: simulation threads on CPUs 16-31 were as fast as on 0-15.
- **`spin` needs its `use_ticket_mutex` feature.** Threads that wait at its barrier keep taking a lock, and the last one needs the same lock to arrive.
  Without a fair lock, it sometimes hardly got a turn: debug builds with 16 threads got stuck for many seconds in about a third of the runs.
  The fair lock also takes 41% less time at 100x100 and 16% less at 400x400.
  From 800x800 up, there's no clear difference.
  The downside is that more threads than CPUs are even slower: 40 threads on 32 CPUs took 8.5 seconds instead of 1.7.
- Other barriers that were tried: `std`'s and `hurdles` also work. `usync`'s got stuck and gave wrong pictures.
- `rayon`'s parallel iterators were slower than a single thread here: two loops per step that take less than 0.1 ms each are too short for handing out work. `orx-parallel` was better, but the barrier was twice as fast as that.
- **Aligned rows were measured** for the redesign, in a copy where every row of heights and velocities starts at a 64-byte boundary and ends with at least one cell that's always 0, which is the edge for `reflect`.
  "Simpler" also lets the acceleration loop run over whole AVX2 registers, through those cells, so its scalar end and the second pass for the first and last pixel go away.
  All three drew the same pictures in 66 cases.
  Time compared to now:

  | | Aligned | Aligned and simpler |
  |---|---|---|
  | 800x50 to 3840x135, 1 thread, pinned, one program | -6 to -10% | -6 to -12% |
  | 800x800, 16 threads | +1% | -14% |
  | 1920x1080, 16 threads | -1 to +1% | -2 to 0% |
  | 3840x2160, 16 threads | -4% | -3% |

  So aligned rows are at least as fast, and with one thread clearly faster.
  The simpler loop is never slower.
- **A profile with `perf`** showed where the time goes, with the disc scene.
  "Copying" is `memmove` in `Waves::copy_rows`:

  | | 1920x1080, 16 threads | 3840x2160, 16 threads | 1920x68, 1 thread |
  |---|---|---|---|
  | Acceleration loop | 23% | 36% | 54% |
  | `move_row` | 19% | 21% | 19% |
  | `expose_row` | 15% | 15% | 20% |
  | Copying rows between bands | 23% | 18% | almost none |
  | Waiting at the barrier | 13% | 2% | none |
  | Instructions per cycle | 0.40 | 0.82 | 1.9 |

  - **Copying is done twice:** each band copies its edge rows into `Edges` before every pass, and its neighbors copy them out again.
    With 16 threads at once, from rows that have left the cache, each thread only gets about 1 GB/s, against 40 GB/s alone.
    A copy where each band copies straight from its neighbors' rows, between two barriers, took 9-15% less time, and 12-24% less with threads pinned to cores. `Edges` is also 24 MB at 1920x1080, which competes for the cache.
  - **Most of the waiting comes from threads being moved between cores**, not from uneven bands.
    Pinned, it drops from about 10% to 1-5%, and 1920x1080 took 14% less time.
    Spreading leftover rows evenly would only gain about 1.5%.
    But a process restricted to exactly 16 CPUs with `taskset` got 2-4 times slower, because a spinning thread that gets preempted holds up all the others.
    Pinning needs a barrier that sleeps after spinning briefly.
  - **The cache is too small at 1920x1080:** a band with its copies is about 6 MB, and each core gets about 4 MB of L3, so every pass reads it from memory again.
    That's why there are only 0.4 instructions per cycle.
    When a band fits into 4 MB, 16 threads are almost as fast per band as one thread alone.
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

  - **Most of the waiting is uneven work, not preemption.** At 1920x1080, threads wait about 1.4 ms for the last one, on 3.4 ms of computing.
    Pinned, it's the same bands almost every time: the bands through the glass disc at 800x800, band 5 in 80% of passes at 4K.
    Bands on the first CCD arrived about 170 µs later than on the second, and the last band, which is shorter, usually first.
    Not pinned, the last one is almost random.
    The rows are nearly even, so some rows or cores cost more.
  - **Long waits predict long waits.** Not pinned at 800x800, there's a separate group of waits of 1-5 ms, which is preemption.
    Once a wait was longer than 500 µs, half of them were longer than 1.8 ms.
  - **`spin::Barrier` lets threads go slowly:** 8-13 µs after the last one arrives, because waiters keep taking the fair lock and the last one queues behind them.
    When a waiter that holds a place in that queue is preempted, everyone stalls, which is the 5.6 ms with `taskset`.
    Waking a sleeping thread takes 3-6 µs on the same computer.
  - **Pinning alone makes competition worse:** with busy loops alongside, a pinned thread has nowhere else to run, so the rare worst waits reached 36 ms.
  - **Waking rayon's threads** at the start of every `advance()` call takes 180-260 µs at 1920x1080.
  - 14 threads were again faster than 16: 3% pinned, 14% not pinned.

  Counter barriers, where waiters only read, like `hurdles`, weren't traced.
  The earlier comparison only measured whole steps: they never got stuck and were the fastest, but nobody measured how quickly they let threads go, or how they behave with competition.
- **Why some bands take longer:** not their work.
  Every band in the middle ran the same number of instructions, within 0.1%, and a scene without objects had the same pattern, so it's not the glass.
  Threads waiting for the slowest one, at 1920x1080:

  | Setup | Waiting |
  |---|---|
  | Not pinned | 21% of a call |
  | Pinned | 10-11% |
  | Pinned, and each band drawn by its own thread | about 6% |

  - **Not pinned, threads are moved and preempted,** randomly from pass to pass.
    That's most of it.
  - **Drawing makes threads lose their cache.** `render()` lets rayon draw each band on whichever thread is free, so afterwards threads have another band's rows in their cache.
    Drawing each band on its own thread took 3% less time at 1920x1080 and 14% less at 800x800, when pinned.
    Not pinned, it made no difference.
  - **The first and last band finish early,** because they have only one neighbor, so fewer copied rows to compute again in every pass: 5-8% for the first, and 17-20% for the last one at 1920x1080, which also has fewer rows.
    That fits a cost of about `rows + pass_steps / 2` for each neighbor.
  - **CPU 5 on this computer is interrupted** about 190 times per second, against 2-10 for the others, even when nothing else runs.
    Whatever thread runs there gets slower, and the effect moves with the CPU.
    Finding out why needs root.
  - About half of what's left when pinned is random from pass to pass, so moving band boundaries while running could only recover a small part.
  - Memory touched first by each band's own thread made no difference.
    The light was off in all of these measurements, so rows with a light source weren't tested.
  - "Band 5 is last 80% of the time" was mostly an artifact: when bands are this close, a difference of 1% decides who's last.
- **For waiting long, sleep, don't yield.** `sched_yield()` only lets other threads on the same CPU run, and on Linux's EEVDF it pushes the yielding thread's deadline back every time.
  After a long wait full of yields, that thread is the one that loses its CPU to other work after the barrier, so it becomes the next late one.
  A sleeping thread leaves its CPU idle, and an idle CPU pulls in threads that wait elsewhere, like the late one.
  Yield is fine in short spins.
  This was reasoned from how the kernel works, not measured.
  On Windows, time slices are about 30 ms instead of a few, so a preempted thread costs even more, and threads woken from waiting get a short priority boost.
  Windows has a barrier that spins and then sleeps, `EnterSynchronizationBarrier`.
- **Not settled yet:**
  - With 16 steps per pass at 1920x1080, one profile spent 25% of its time outside `advance_band`.
    That looks like a measuring artifact, but wasn't checked.
  - With 8 threads on a single CCD, one CCD took 10-14% longer than the other.
    The cause wasn't found.
  - The first pass of every call to `advance()` includes rayon waking the threads, 180-260 µs at 1920x1080, which makes the waiting at the first barrier look longer than it is.
    Traces of waiting should leave out first passes.

  How it was done: `perf` from `/usr/lib/linux-tools-*/perf`, because the `perf` command is for another kernel, with `perf_event_paranoid` at 1. `perf report` puts samples in the innermost inlined function, which is mostly the standard library, so each sample's chain of inlined calls was resolved with `nm` and `addr2line -i` to find which of our functions it was in.
  Call graphs with `--call-graph dwarf` showed who calls `memmove`.
- **The number of threads interacts with the cache.** Frames per second of the whole program:

  | Size, output | 16 threads | 15 | 14 | 12 | 8 |
  |---|---|---|---|---|---|
  | 800x800, PNG | **346** | 336 | 337 | 333 | 270 |
  | 800x800, raw | 401 | 421 | **440** | 411 | 361 |
  | 1920x1080, PNG | 63 | 67 | **69** | 50 | 63 |
  | 1920x1080, raw | 66 | 69 | **75** | 61 | 68 |

  Fewer threads help just as much without encoder threads (`raw`), so it's not mainly the encoders. 12 threads at 1920x1080 is slower than both 14 and 8: with 90 rows per band, `pass_steps()` switches to 16 steps, and the band's work no longer fits into its share of the cache. `pass_steps()` was only measured with 16 threads.
- Drawing is about 3% of a frame.
  Encoding PNGs with `fast` takes about as long as simulating. `balanced` takes up to 30 times as long and makes busy frames only 5-10% smaller.

## Vectorization

- `color_bytes()` is fragile.
  Array `.map()` instead of plain loops made it 3 times slower, and so did `round() as u8`: the range checks of `as` are done one by one.
  It adds 2^23 instead, and reads the number from the lowest bits.
  That's the same for every float from 0 to 255, which was checked for all of them.
- Once, naming the threads made `render()` almost 3 times slower, without touching it: the crate was split into compile units differently. `codegen-units = 1` prevents that.
  Keep it.
- `accelerate_row()` first accelerates the whole row, and then does the first and last pixel again if the edge isn't `Classic`.
  Leaving them out of the loop was 3-11% slower at widths from 800 to 3840, and up to 25% at 33.
- Cut slices to the same length before a loop, so that the bounds checks disappear.
- To look at the assembly: `cargo rustc --release --lib -- --emit asm`.
  Instructions that end in `ps` with `ymm` registers are good, and `ss` means one number at a time. `llvm-mca -mcpu=znver3` estimates cycles.
