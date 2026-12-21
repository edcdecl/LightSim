# Proposal: a new core for the simulation

This is a proposal for section 3 of `docs/planning/ROADMAP.md`, to be agreed on before any code is written.
It prepares version 3: the tag `v2` marks the code before this redesign, and `v3` will be tagged when the new core has replaced the old one, at step 7 of the order below.
It's based on the measurements in `docs/planning/notes/measurements.md`: aligned rows, the profile, the barrier traces, and why some bands take longer.
Once it's built, what turned out to be right moves into the notes, and this file goes away.

## What the measurements say matters

In order of how much each would save at 1920x1080 with 16 threads:

| What | Now | What it would save |
|---|---|---|
| Copying rows between bands twice | 18-23% of the time | 9-24% |
| Threads that aren't pinned, and drawing on other threads | waiting 21% of a call | down to about 6% |
| A band's work not fitting into its share of the cache | 0.4 instructions per cycle | unknown, but 16 threads were almost as fast per band as one, when a band fit |
| The scalar ends of the loops, and the second pass for the first and last pixel | | a few percent, and simpler code |

So the layout of rows matters for simplicity, and sharing rows, threads and the cache matter for speed.
The design has to allow all of them from the start, even where the first version doesn't do them yet.

## The parts

### `RowLayout`: where a row's cells are

Replaces `GridWidth`, `indices_of_rows()` and the arithmetic in `grid_rows()`, `assigned_rows()` and `picture_row`.

```rust
/// How a grid's rows are stored in every array that has a value for each cell. Rows are `stride` cells apart, and each row
/// starts at a 64-byte boundary, with one edge cell on each side of the grid's cells.
#[derive(Clone, Copy)]
pub struct RowLayout {
    /// Cells in a row of the grid, without edge cells.
    width: usize,

    /// Cells from the start of one row to the start of the next. A multiple of 16, at least `width` + 2, and never a multiple
    /// of 1024, so that rows aren't a multiple of 4 KB apart.
    stride: usize,
}

impl RowLayout {
    /// Where row `row`'s cells are, without its edge cells.
    pub fn cells(self, row: usize) -> Range<usize>

    /// The edge cells left and right of row `row`.
    pub fn edge_cells(self, row: usize) -> (usize, usize)

    /// Like `cells`, but rounded up to whole AVX2 registers, which a loop may run over. The extra cells are edge cells and
    /// unused ones.
    pub fn cells_in_registers(self, row: usize) -> Range<usize>
}
```

Where a row's cells start: index 16 of each row, so the grid's first cell is aligned, the left edge cell is at index 15, and the right edge cell right after the last cell.
Rows are `stride` cells apart, and the arrays themselves start at a 64-byte boundary.

### `Cells<T>`: an array with a value for each cell

```rust
/// A value for each cell of some rows, stored as `RowLayout` says. Heights, velocities, accumulated light, how much absorbs.
pub struct Cells<T> {
    layout: RowLayout,
    rows: usize,
    values: AlignedBox<[T]>,
}
```

Every per-cell array uses it, also the accumulated light, so there's only one way rows are numbered. `AlignedBox` is a box that starts at 64 bytes, for example a `Box<[Chunk]>` of `#[repr(align(64))]` chunks seen as a slice through `bytemuck`, so there's no `unsafe` of our own.

Masses stay per row in `RowMass`, because the palette is already as small as it gets, and it's per row anyway.

### A band's rows: three regions

```
  copies above    rows of the band above, or one edge row if there's no band above
  own rows        the band's own rows
  copies below    rows of the band below, or one edge row
```

Each region is its own `Cells`, behind its own lock.
The loops get every row as its own slice already (`RowHeights` has `upper`, `center` and `lower`), so the regions don't have to be next to each other in memory.

- **Copying rows between bands, once.** Before a pass, each band takes its copies exclusively, and its neighbors' own rows shared, and copies straight from them.
  Nobody writes their own rows then, so taking them shared from two neighbors at once is fine.
  Then a second barrier, and everyone computes.
  That's what the measured `pull` variant did, and `Edges` goes away.
  It's two barriers per pass instead of one, which was still 9-24% faster.
- **No `unsafe`:** the locks say who may write what in each phase.
  Taking a lock costs nothing next to a pass.
- **Bands without a neighbor** have one edge row instead of copies on that side, and compute only their own rows there, like now.
  The order of a pass then knows about neighbors only through how many copies there are.
- **With `wrap`,** the first and last band are neighbors.
  With a single band, it's its own neighbor, which works because its own rows and its copies have separate locks.

### Edge cells

The edge cells of a row are filled right before the row is accelerated.
Its own cells and the rows above and below have moved in this step by then, which the order of a pass already guarantees.

| `--edge` | Left and right edge cells | Edge rows at the top and bottom |
|---|---|---|
| `reflect` | 0, never written | 0, never written |
| `classic` | the last cell of the row above, and the first cell of the row below | 0 |
| `wrap` | the last and first cell of the same row | not needed: the first and last band are neighbors |
| `bye` | still to be designed, maybe a layer that absorbs | the same |

Then the acceleration loop runs over whole registers, through the edge cells, without a second pass, and `RowMass::accelerate_pixel()` goes away.
The measured "aligned and simpler" variant did this for `reflect`, and drew the same pictures. `classic` should too, since its edge cells get exactly the values that the loop reads from memory now.

### Threads

- **Keep rayon,** but draw with `broadcast` instead of `par_chunks_mut`, so each band is drawn by the thread that simulates it, the same one every time.
  That was 3-14% faster when pinned.
- **Pinning** goes in through `ThreadPoolBuilder::start_handler`, later, together with the topology from `hwlocality` and a barrier that sleeps.
- **Bands are sized by cost:** about `rows + pass_steps / 2` for each neighbor, and leftover rows are spread out.
- **Waking threads** for every call costs 180-260 µs.
  Whether rayon can do better, or whether it needs threads of our own, is a later step, measured on its own.

### Fitting the cache

Not in the first version, but the layout has to allow it.
Each color is a pass of its own now, so one color of a band is about 2 MB at 1920x1080, but all three, which are touched between two passes of the same color, are about 6 MB, against 4 MB of L3 for each core.
The ways out, to be measured later:

- **Tiles:** splitting a band into pieces of columns, each with copies of the columns next to it, so a piece fits. `RowLayout` would then be per tile, which `Cells` already allows.
- **Fewer bytes for each cell:** the accumulated light could be added up less often, or `remaining_speed` only stored for rows that absorb.
- 16-bit floats are for the GPU version, as decided.

### `Simulation`'s interface

```rust
let simulation = Simulation::builder(&scene, settings)
    .threads(14)                 // or .schedule(schedule)
    .resume(&state)              // optional
    .build()?;                   // an edge that doesn't work yet, or a state of another size, is an error, not a panic

simulation.advance(16);
simulation.render(&mut pixels);
simulation.size();               // instead of width() and height()
simulation.steps();
let state = simulation.into_state();
```

- **One builder instead of four constructors** (`new`, `with_threads`, `with_schedule`, `from_state`), which would otherwise grow with every option, like pinning.
- **`size()` instead of `width()` and `height()`**, and the size is only stored once, in the `Schedule`.
- **Three colors stay** for now, but as one constant, so more wavelengths later only change that and drawing.
- `advance()`, `render()`, `into_state()` and `SimulationState` keep what they do, so the program on top barely changes.

## The order of the rewrite

The new core is built next to the old one, in `src/simulation/` under new names, and the old one stays until the new one draws the same pictures.
A test program with both, like the ones used for measuring, compares them on every step: three scenes, sizes from 1x1 up, 1 to 16 threads, uneven batches, `reflect` and `classic`.
Everything must be identical bit for bit, also saved states.
Then the program switches, and the old core is deleted.

1. `RowLayout` and `Cells`, with tests of where rows and edge cells are, and that arrays start at 64 bytes
2. A band with three regions, copying rows once, and edge cells for `reflect` and `classic`
3. The acceleration loop over whole registers, without the second pass
4. Light sources, adding up the light, absorbing, and drawing on the band's own thread
5. Saving and loading
6. Bands sized by cost
7. The builder, switching the program over, deleting the old core, and updating the notes
8. Measuring all of it against the old core, at the sizes in the notes

After that, each as its own step, measured: the barrier that sleeps, pinning with `hwlocality`, not waking threads for every call, and fitting the cache.

## Open questions

- **Locks or `unsafe` for copying rows:** this proposes locks on three regions, so there's no `unsafe`.
  The alternative is `UnsafeCell` with the barriers as the guarantee, which is what other stencil codes do.
  Locks seem enough here.
- **Where a row's cells start:** this proposes index 16, so cells are aligned.
  Starting at 1, with the left edge cell at 0, would waste less, but then the cells aren't aligned, which the "aligned" measurement needed.
- **The name `Cells`** for an array with a value for each cell, and whether "cell" or "pixel" is the right word inside the simulation. `docs/planning/notes/simulation.md` now says cell for the grid and pixel for the picture.
- **Whether to keep rayon** at all, if waking threads turns out to need threads of our own.
