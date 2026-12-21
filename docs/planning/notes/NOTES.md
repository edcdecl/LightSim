# Notes

What was learned while working on this, so that nobody has to find it out twice.
Plans are in `docs/planning/ROADMAP.md`, the proposal for the new core is in `docs/planning/v3/DESIGN.md`, and how to use the program is in `README.md`.

Read this file first: what matters, and how to work together.
The rest is in:

- `simulation.md`: how the simulation works, the physics, where it came from, and the words for the grid
- `program.md`: how the program around it is built, and what users can rely on
- `checking.md`: how to check changes, and how to measure speed
- `measurements.md`: what was measured, and what came out
- `rust.md`: Cargo, Rust, and techniques that worked
- `docs/planning/v3/findings/agent-*.md`: what agents were asked, what they found, and what came of it

## What matters

This is for watching waves move, because it looks cool.
It isn't for science.
**Pictures only have to look about the same after a change, not be the same bit for bit**, so rounding differently is fine if it makes something faster or simpler.
What isn't fine is anything that can be seen by looking: noise, stripes, seams between bands, waves that grow, or light that moves differently.

Checksums and exact comparisons are tools for changes that aren't *supposed* to change anything.
They aren't a goal, and a different checksum is no reason to reject an idea.
The number of threads still shouldn't change the picture, because that's the easiest way to find mistakes between bands.

## How to work together

- Discuss the design before writing code if it isn't obvious, and say so if an idea is bad.
  Suggestions are welcome, and so is changing your mind.
- Small commits.
  Write a message for each, but don't commit or stage anything.
- Dependencies are welcome.
  The exceptions are C or C++ libraries that do heavy work on data, like `zstd` or `zlib`, because C and C++ aren't memory safe, and bugs in that kind of code are where it matters.
  Those can run as separate programs, through pipes.
  C libraries that mostly ask the operating system, like `hwloc`, are fine.
- Plain `if`, `match` and loops.
  No `then` or `then_some`, no `map` or `and_then` right before a `match` or `if let`, and no long chains where a loop is clearer.
- For SIMD that the compiler can't do by itself: `fearless_simd` first, then intrinsics by hand, and `wide` only as a last resort.
- Markdown files have one sentence per line, and lines aren't wrapped otherwise.
  Diffs then only show the sentences that changed, and nothing has to be rewrapped after an edit.
  Tables, headings and code blocks stay as they are.
  The exception is `docs/planning/v3/DESIGN_DEFENSE.md`, which is written as an opinion in paragraphs, to be read rather than diffed.
- Long lines of code are better than lines that are wrapped by hand.
  Only chains are split: each call that really changes the output, like `map()`, gets its own line, and `iter()` or `enumerate()` can stay on the line before.
- Specific names are better than short ones, and long names are fine.
  A name should cover everything that's in the thing.
- Ranges that are stored or passed are `std::range::Range`, which is `Copy`, so they're never cloned.
  Code like `a..b` still makes the old type, so a stored range is built with `Range { start, end }`, and the new type has no `len()`, only `iter().len()`.
  Loops like `for x in 0..n` stay as they are.
- Modules that the library only partly exports are `pub(crate)`, so that only what it really exports gets `clippy::pedantic`'s lints like `must_use`.
- Long measurements and investigations can go to an agent, so the conversation doesn't fill up.
  Its prompt needs the measuring rules from `checking.md`, the paths it can use, what's known so far, and what to find out.
  It works in the scratchpad only, and nothing else is measured while it runs.
  Its report, and what came of it, goes into the `findings` folder of the version being planned, like `docs/planning/v3/findings/agent-20261220T194229-0600-profiling.md`.
- Several changes often go into one commit after a review: small commits are made, a starting point is tagged, like `review-base`, and `git reset --soft review-base` shows the whole series as one diff, which can then be committed as one.
  Commit messages are only needed when asked for, not while a review is going on.
  They describe what becomes possible, like "Make saving and continuing the simulation possible".
- Newtypes for things with a meaning, and errors with `thiserror`, never strings.
- `Arc` is `triomphe`'s, mutexes that can wait are `parking_lot`'s.
  Handles are called `...Ref`, and so are their variables.
- If a method doesn't use `self`, it's an associated function.
  Trait bounds also go on the struct.
- What users see follows the principle of least astonishment: what do other Unix programs do?
- The code is often edited by hand in between, so read it again before changing it.
- Temporary files go into their own folder, and are deleted by their full path, without variables in `rm -rf`.
