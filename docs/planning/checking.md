# Checking and measuring

How to check that a change didn't break anything, and how to measure speed without fooling yourself.

## Checking changes

```sh
cargo clippy --all-targets
cargo test
cargo test --test reference       # not part of cargo test, because it has test = false
```

**The quickest check that nothing changed** is a checksum.
It takes a second and covers the simulation, drawing and encoding:

```sh
light-sim --frames 60 -o png:- | sha256sum                      # starts with 5259ffbae93ea84a
light-sim --frames 60 --edge classic -o png:- | sha256sum       # starts with 4d18d43fec3ab710
```

A change that rounds differently gives new checksums, and that's fine.
Then compare the pictures: look at them, and check that colors are only off by a little. `tests/reference.rs` allows 1, which can be raised if there's a reason to.

Write down the new ones whenever the pictures change.
The second one is from before `--edge` existed.

**For changes to `advance()` that shouldn't change the result**, build a small program that depends on the old and the new library, and compare every pixel.
Two crates can't have the same name *and* version, so give the old copy another name.
These cases have found mistakes, or would have:

- all heights from 1 to 40 and a few larger ones, with widths of 1, 2, 7, 33 and 64
- 1, 2, 3, 5, 8 and 13 threads, so also more threads than rows
- uneven batches, like 1, 2, 0, 3, 7, 8, 9, 16, 15, 17, 40, that go past the step where the light turns off

**To find out if a test is any good**, break a copy of the code on purpose and see if the test fails.
That was done for the reference test (glass mass 0.751 instead of 0.75) and for the order of a pass.

**Keep the old binary before a change.** Copy `light-sim` from the release build first, and compare the output of both on a few command lines: several lights, objects of different shapes and materials, uneven batches like `--batch 5` and `--batch 33` with the light turning off in the middle of a pass.
That covers much more than the two checksums, and takes seconds.

**Compare against the last commit exactly** with `git archive HEAD | tar -x -C <folder>`, which gives a clean copy to build and measure, whatever is uncommitted.

**For changes to scheduling**, compare the pictures from `--dump-schedule` byte for byte, before and after, at a few sizes, numbers of threads and batches, also 1x1 and something like `--size 7x40 --threads 5 --batch 33`.
If they're identical, every decision about bands, passes and the order is the same.

**When replacing code that's hard to get right**, keep the old one next to it under `#[cfg(test)]` for a while, with a test that compares both over every case, and delete it only after that passes.
That's how the old `PassScheduler` was replaced by the loops in `Pass::for_each_action`: over 2,000 configurations, with identical actions.

**Test what the command line can't reach in a copy of the project.** To check that saving in the middle of a run and continuing changes nothing, a copy got environment variables that made it save after a number of frames, continue from the saved state, and write every frame.
Its frames and its last saved state were then compared byte for byte with a run that resumed from the file.

**Check the code for other CPUs** with `cargo check --lib --target aarch64-apple-darwin`, which compiles the library without the x86 parts.
Code behind `#[cfg(target_arch = "x86_64")]` hides mistakes and warnings that only show up there.
The target is installed on this computer.

**For tests with threads**, run the test program itself 40 to 60 times in a loop.
Use `recv_timeout` and threads that aren't scoped, so that a deadlock fails the test instead of hanging it.

**For pipes and signals**, a short Python script works best: start the program, read `--status=0` lines from stderr until a certain frame, then send the signal or close the pipe.
That needs no guessing with `sleep`.
Cases worth trying: nobody reads, the reader leaves early, `/dev/full`, a missing folder, Ctrl-C once and twice, and stderr itself being closed.

Don't use `timeout -s INT` for Ctrl-C.
Without `--foreground`, it sends the signal to the program and then again to its process group, which counts as a second Ctrl-C, so the program quits without saving.
Send it with `kill -INT` instead.

**Saved simulations hardly compress:** `zstd` made a file at 800x800 only 9% smaller, from 23.0 to 20.9 MB.
The waves are full of small differences that look like noise to a compressor.

**To look at the schedule**, `--dump-schedule schedule.png` draws what each thread does in one frame and quits, with the same `--size`, `--threads` and `--batch` as a real run.
Each step is a diagonal line of dots, two rows behind the one before it.
Small sizes are easier to read, like `--size 120x60 --threads 3`, enlarged.

**To look at pictures**, draw one frame with many steps (`--frames 1 --batch 2000`), and put several next to each other with `ffmpeg`'s `tile` or `hstack` filter.
Looking at them has shown problems that no test would have.

**The pictures in the README** are frames with many steps: 2096 for `light.jpg`, 2000 for `objects.jpg`, and 1300 and 1800 for `lights.jpg`.
They're scaled and put together by `ffmpeg`, with `-q:v 2`.

## Measuring speed

This went wrong more often than anything else.
Every one of these led to a wrong conclusion at some point:

- **Only one thing at a time.** Building or testing in the background ruins a measurement.
- **Alternate** between old and new, and take the median of several rounds.
  Never measure all of one and then all of the other.
- **Pin to a core** for small differences: `taskset -c 4`.
  Cores boost differently, and the same program varied by 12% from one start to the next.
  Pinned, it's about 1%.
- **Compare inside one program** if possible.
  Two separately compiled programs can differ by 10% because code is arranged differently, without any real change. `cargo bench` once said 8% slower for a change that made no difference.
- With 16 threads at 800x800, results vary by up to 10%.
  Use one thread and 50 rows (`--size 800x50 --threads 1`), which is what one thread gets there.
- **Don't use `timeout=` in Python's `subprocess.run`** while measuring.
  It only checks every 50 ms.
  Put `timeout 60` in front of the command.
- **Build with the real flags:** `RUSTFLAGS="-C target-cpu=native"`.
  Without them, there's no AVX2.
- If an explanation sounds good, test it.
  "RGB is faster because red and green are packed together", "two loops cost 8%" and "it's the cache" were all wrong.

The only differences worth acting on are above about 5%, or ones that show up in a pinned, alternating comparison.
