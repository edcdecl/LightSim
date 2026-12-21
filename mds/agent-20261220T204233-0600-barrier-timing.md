# Agent: how threads arrive at the barrier

- **Started:** 2026-12-20T20:42:33-06:00
- **Purpose:** measure how long threads wait for the last one at every pass, to decide whether the barrier should spin, or spin
  and then sleep, and after how long
- **Worked in:** the scratchpad only, not in the project

## Prompt

````
Measure how threads arrive at a barrier in a Rust 2D wave simulator, to decide how its barrier should wait. Work only inside /tmp/claude-1000/s/122774784332/scratchpad. Do NOT edit, stage or commit anything in /home/edcdecl/code/LightSim, and don't change system settings. Report back a concise, self-contained summary (under ~500 words) with numbers; that's all the person who asked will see.

## Background
The simulation splits the grid into bands, one per thread (16 threads on a Ryzen 9 5950X: 16 cores, 32 hardware threads, two CCDs with 32 MB L3 each). Every few steps (a "pass"), all threads wait at a spinning barrier (spin::Barrier with the use_ticket_mutex feature) and exchange edge rows. Question: should the barrier spin, or spin and then sleep, and if so after how long? Spinning is fastest when threads arrive close together. But if a thread gets preempted (loses its core for a scheduling slice, ~1 ms or more), spinning waiters keep cores busy and delay it further; earlier, restricting the process to exactly 16 CPUs with `taskset -c 0-15` made it 2-4x slower. If long waits are mostly preemption, waiting longer predicts waiting longer still, and sleeping after a threshold is right. We need the distribution to pick the threshold.

## What exists
- /tmp/claude-1000/s/122774784332/scratchpad/grid: library copies lib_a (the current code, variant `now`) and lib_d (variant `timed`: per-band rdtsc timers for share, barrier, update and advance; read with `gridbench phases <scene> <w> <h> <threads> <secs>`; env `LS_PASS_STEPS` overrides steps per pass, `LS_PIN=1` pins thread i to CPU i, `LS_PIN=2` alternates CCDs). Test program in grid/bench (src/main.rs), which depends on all lib copies; build with RUSTFLAGS="-C target-cpu=native" and a CARGO_TARGET_DIR inside the scratchpad. `gridbench equal` checks that all variants draw identical pictures; keep it passing.
- In each lib copy: src/simulation/mod.rs has advance_band (share, barrier.wait(), update_above/below, band.advance) and advance() (rayon broadcast to the threads, once per call).
- perf works: /usr/lib/linux-tools-6.8.0-146/perf (perf_event_paranoid is 1).

## Measurement rules (learned the hard way)
- One measurement at a time, with nothing else running (no builds in the background).
- One multithreaded simulation per process; several in one process make idle threads spin and ruin the numbers.
- Put `timeout 60` in front of commands; don't use `timeout -s INT`.

## What to measure
1. Extend the timed variant (or make a new copy) to record, for every pass, the time each thread arrives at the barrier and when it's released (rdtsc or Instant; convert to microseconds). From that: per pass, the spread from the first to the last arrival; per thread, how long it waited. Avoid disturbing the measurement (preallocate buffers, write results after the run).
2. Report the distributions: median, 90th, 99th, 99.9th percentile and maximum of the spread and of single waits; also a histogram with logarithmic bins (e.g. 1 µs to 10 ms), so it's visible whether there's a separate cluster of long waits around a scheduling slice. Say how often the last thread is the same band (imbalance) versus random (noise/preemption), and whether the first and last bands (one neighbor) arrive earlier.
3. Cases, each with the disc scene, 16 threads unless noted, and enough passes for the 99.9th percentile to mean something:
   - 800x800, 1920x1080, 3840x2160, unpinned
   - the same with LS_PIN=1
   - 1920x1080 while PNG encoders run alongside: simplest is running the real program instead, or start a second process that keeps 4-5 cores busy (e.g. 5 threads of a busy loop), to imitate the program's 4 encoder threads, 1 writer and main thread
   - 1920x1080 with 14 threads (it was 10% faster than 16 in a whole-program test)
   - optionally the `taskset -c 0-15` case, to see what preemption looks like in the data
4. Also measure, if you can, how long the time between passes is (the compute phase), so the spread can be compared with it, and how long a futex wake-up takes on this machine (e.g. a small Rust program where one thread wakes another through std::thread::park/unpark or a Condvar, measuring wake latency), since sleeping costs about that much.

## What to conclude
From the data, recommend one of: pure spinning; spin then sleep with a fixed threshold (say what threshold, e.g. a multiple of the typical spread); or an adaptive threshold based on recent waits. Estimate what each would cost or gain in the normal case (pinned, nothing else running) and with competition (encoders, other programs). Mention anything that went wrong or couldn't be determined.
````

## Response

````
## Barrier measurements: Ryzen 9 5950X, disc scene, 16 steps per advance plus a render between calls (the real loop)

**Summary:** In the normal case, most of the waiting comes from the bands doing unequal amounts of work, not from preemption. The barrier itself is a second problem: `spin::Barrier` with the ticket mutex takes 8–13 µs to release threads, which is slower than a futex wake (3–6 µs). It is also what collapses under `taskset -c 0-15`.

**How I measured:** I extended lib_d (`timed`) to record, per band and per pass, the pass start, barrier arrival, release and pass end (rdtsc into preallocated per-band Vecs). It's read with `gridbench trace <scene> <w> <h> <threads> <secs> <file>` and analysed with `/tmp/claude-1000/s/122774784332/scratchpad/grid/trace_an.py`. `gridbench equal` still passes. Raw traces and the log are in `/tmp/claude-1000/s/122774784332/scratchpad/grid/traces/`. Each case was 2–3 runs of 45 s, giving 2.5k (4K) to 250k (800×800) passes. **At 4K the 99.9th percentiles are based on only about 2.5 passes each, so don't trust them.** Times are in µs.

"Later" means passes after the first one in a call. The first pass's spread is mostly rayon waking its threads (11 µs pinned at 800×800, 180–260 µs at 1080p). At 4K there is only one pass per call.

| case | ms/call | compute/pass med | later spread med / p99 / p99.9 / max | time from last arrival to release, med / p99.9 |
|---|---|---|---|---|
| 800 pinned | 1.44 | 196 | 22 / 185 / 201 / 603 | 8.4 / 17 |
| 800 unpinned | 2.03 | 223 | 192 / 351 / 555 / 6207 | 8.4 / 39 |
| 1080 pinned | 11.07 | 3373 | 1423 / 2155 / 14417 / 45024 | 8.8 / 41 |
| 1080 unpinned | 14.5 | 3883 | 2758 / 5021 / 5486 / 8541 | 13 / 185 |
| 4K pinned | 48.6 | 28633 | 470 / 948 / 11747 / 18086 | 19 / 111 |
| 4K unpinned | 53.1 | 27600 | 727 / 2488 / 3582 / 5259 | 15 / 106 |
| 1080, 14 threads, pinned | 10.7 | 3297 | 2139 / 2800 / 23510 | 7 / 31 |
| 1080, 14 threads, unpinned | 12.4 | 3567 | 1936 / 4922 / 5888 | 8.6 / 6499 |
| 1080 pinned + 5 busy loops | 11.6 | 3604 | 1537 / 2162 / **36281** / 53379 | 8.9 / 81 |
| 1080 unpinned + 5 busy loops | 14.0 | 3907 | 2861 / 4288 / 8383 | 9.2 / 7052 |
| 1080 `taskset -c 0-15` | 29.2 | 3425 | 7344 / 21129 / 27271 | **5597 / 31114** |

**Histograms (log bins):**
- **800×800 pinned:** two groups: 10–50 µs (about 70%) and 100–200 µs (about 25%, the disc-centre bands 7 and 8 finishing last). Only 0.05% of passes are in the 1–5 ms range.
- **800×800 unpinned:** there is a gap at 500–1000 µs, then a separate group at 1–5 ms (0.35% of passes). That group looks like preemption. Once a spread passes 500 µs, its median is 1.8 ms and 69% exceed 1 ms, so a long wait does predict a longer one.
- **1080p:** every later pass falls in 1–2 ms (pinned) or 1–5 ms (unpinned).

**Which band arrives last:**
- **Pinned:** the same bands nearly every time. At 4K it is band 5 in 80% of passes; at 1080p it is bands 7, 5 and 0 in 72%.
- **Band 15 (the last band, one neighbour):** it arrives first 37–61% of the time, 380–530 µs early at 1080p. It is probably a smaller band.
- **Band 0:** not consistently early.
- **Pinned, by CCD:** bands on CCD0 (0–7) arrive about 170 µs later than bands on CCD1 (8–15) at 4K.
- **Unpinned:** the last arriver is close to random (about 11% at most, against 6.2% for uniform), which points to noise.

**Futex wake (park/unpark), measured with `/tmp/claude-1000/s/122774784332/scratchpad/wake/wake.rs`:**

| setup | median | p99.9 |
|---|---|---|
| same CCD | 3.3–4.8 µs | about 10 µs |
| across CCDs | 4–6 µs | 10–130 µs |
| unpinned | 2 µs | about 1 ms |

All three setups had rare outliers up to about 3 ms.

## Recommendation
1. **Replace the ticket-mutex barrier first.** Its waiters repeatedly re-take a fair lock, so the thread that arrives last queues behind them. If any waiter holding a place in that queue is preempted, everyone stalls. That is why under `taskset` it takes a median of 5.6 ms to release threads after the last one arrives, and why it can take 7 ms with competing load. Use an atomic arrival counter plus a generation word that waiters only read while spinning; release should then take under 1 µs.
2. **Then spin, and sleep (futex) after a fixed threshold of about 100–200 µs.** That is roughly 2× the normal pinned spread at 800×800, and above the 99th percentile of the spread there. An adaptive threshold isn't worth it, because a sleep only costs about 5 µs:
   - **Normal case (pinned, nothing else running):** at 1080p and 4K, waits of 0.3–2 ms are routine, so the waiting threads would sleep. That adds at most about 5–10 µs per pass, about 0.2% at 1080p. At 800×800, roughly 99% of passes never reach the threshold, so the cost is close to nothing.
   - **With competition:** sleeping frees cores for the encoders and lets a preempted band run again. With pinning plus busy loops, the 99.9th percentile is 36 ms, because a pinned thread shares its only CPU with a busy loop. Sleeping waiters give the busy loops somewhere else to run.
3. **Bigger opportunity:** load imbalance costs about 40% of each pass at 1080p (spread 1.4 ms on 3.4 ms of compute), and it is mostly systematic. Balancing the band sizes would gain far more than any change to how the barrier waits.

## Caveats
- The busy loops are a stand-in for the PNG encoders, which do bursty work; I didn't run the real program.
- 14 threads came out 3% faster than 16 pinned and 14% faster unpinned in this test.
- I didn't work out why the 1080p spread varies from pass to pass beyond the systematic part.
````

## What I made of it

- **The barrier itself was slower than it should be:** `spin::Barrier` with the fair lock took 8-13 µs to let threads go after
  the last one arrived, more than waking a sleeping thread, and it stalled for up to 5.6 ms under `taskset`. That's because its
  waiters keep taking the lock that the last thread needs.
- **Long waits do predict longer waits,** past the normal range: once a wait passed 500 µs, its median was 1.8 ms. So your
  intuition about dynamic waiting was right in this sense: a long wait means something went wrong, which is when sleeping helps.
- **A fixed threshold of about 150 µs is enough,** because sleeping only costs about 5 µs, so an adaptive one isn't worth it.
- **Pinning alone makes competition worse:** with busy loops alongside, a pinned thread has nowhere else to go, and the rare
  worst waits reached 36 ms.
- **The agent concluded that uneven work causes about 40% waiting at 1920x1080.** That contradicted the profiling agent, which
  had estimated only 1.5% from evening out the rows. I pointed out that both could be right if some rows or cores cost more, and
  suggested finding out what makes those bands slower before designing anything around it. The next agent showed that the
  bands' work is even after all, and the waiting has other causes.
- **It didn't test a counter barrier,** like `hurdles`. Its claim that one would let threads go in under 1 µs is an estimate.
  You asked about that, and it went into the roadmap as something to trace before choosing a barrier.

## What followed

1. Before this agent finished, you asked about voluntary yielding, which led to a discussion of what Linux's EEVDF scheduler does
   with `sched_yield()`, whether yielding earns a thread extra time (it doesn't), how trading firms avoid the problem (cores
   reserved for one spinning thread each), kernel bypass, and Windows' scheduler. The conclusion went into `NOTES.md`: sleep
   rather than yield for long waits.
2. The measurements went into `NOTES.md`, and section 3 of `ROADMAP.md` got the steps that followed: a barrier where waiters
   only read a counter and that sleeps after about 150 µs, traced first; pinning only together with it; and not waking the
   threads again for every call of `advance()`.
3. You asked me to find out why some bands are slower, which was the next agent.
