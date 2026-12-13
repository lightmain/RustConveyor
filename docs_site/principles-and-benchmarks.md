# Technical Principles & Benchmarks

This document explains the core data structures, fixed-point numerical contract, single-frame continuous-time planner, multi-speed junction routing semantics, and same-machine benchmark results of `conveyor-belt-engine`.

## 1. Small-Block AVL Compressed Queue (`ItemQueue`)

In large factory networks, a single belt can carry thousands of densely packed items moving together. Updating absolute coordinates per item every frame costs `O(N)` and does not scale to millions of items.

`conveyor-belt-engine` models each conveyor segment as a **small-block differential-distance AVL tree** (built on an internal generic `avl_rope`, where each leaf block holds a small fixed-capacity array):

- **Differential storage (distance from outlet)**: Items are ordered **downstream to upstream**. The leading item stores its remaining distance to the segment outlet `d_0`, and each subsequent item `i` stores only the gap `g_i >= minimum` to the item ahead of it. Any item's distance to the outlet is the prefix sum `d_0 + g_1 + ... + g_i`.
- **Subtree summaries**: Each internal AVL node tracks subtree item count `count`, total differential distance `distance_sum`, minimum internal slack, and tag metadata.
- **Asymptotic complexity**:
  - Whole-belt advancement and compaction: deducts distance at the front and absorbs only finite positive slack gaps (`excess > 0`), running in `O(1)` / `O(log B)` for rigid-body moving belts (`B` = block count, much smaller than item count `N`).
  - Front pop, back push, mid-belt insert/extract, interval count, and paged sampling: `O(log B)`.
  - Segment split and join: AVL `split` / `join` in `O(log B)` without copying unaffected item blocks.
- **Isolated geometry index**: Weighted path `PieceId`s and 2D grid `LineArm`s live in separate geometry AVL trees that the motion planner never traverses during ticks.

## 2. Configurable `i64` Fixed-Point Scale & Rounding Contract

All positions, segment lengths, travel steps, and minimum spacings are computed internally in signed `i64` integer units (wrapped in `Distance`), eliminating floating-point drift and boundary-comparison jitter over long runs:

- **Default scale**: `DEFAULT_UNITS_PER_METER = 3_840_000` (`2¹⁰ × 3 × 5⁴`), evenly divisible by common tick rates (`60`, `120`, `100`, `30`, `24` Hz) and common spacing fractions (`1/2`, `1/3`, `1/4`, `1/5`, `1/8`, `1/10` m):
  - `1.0 m/s @ 60 Hz` step = `64_000` units.
  - `0.25 m` minimum spacing = `960_000` units.
- **Dynamic range bound**: `MAX_UNITS = 1 << 52`, preventing `i64` overflow during accumulation while guaranteeing lossless 53-bit integer representation when converted to `f64` for rendering.
- **Boundary rounding contract**: Every metric `f64` entry point quantizes once via `Config::meters_to_units` (`(meters * units_per_meter as f64).round()`). Callers and snapshot pipelines requiring zero float quantization use the `*_units` integer APIs directly.
- **Single-tick step invariant**: Each segment has its own per-tick displacement `step`, strictly bounded by `0 <= step <= minimum` and `step < length_units`. At most one item can cross a segment's outlet per tick, preventing single-tick multi-segment tunneling and keeping cross-segment arbitration deterministic.

## 3. Single-Frame Continuous-Time Planning & Transactions

A single `tick()` / `step_centerline()` does not naively step segments in ID order (which introduces order-dependent bias and single-frame bubbles in loops). Instead, it executes four deterministic stages:

1. **Junction reservation (`prepare_center_holds`)**: Selects and locks (`node_hold`) the next input slot and item permitted to enter each merge junction, preventing multiple approaching inputs from simultaneously violating minimum spacing.
2. **Continuous-time boundary planning (`motion_plan` / `branch_plan`)**:
   - Decomposes the cross-segment dependency graph into connected components and solves DAGs and cycles consistently.
   - When an upstream leading item reaches the outlet at intra-frame time `t ∈ [0, 1]` and the downstream inlet has `>= minimum` space available at time `t`, the item crosses the seam smoothly in the same tick and continues moving at the **downstream segment's speed** for the remaining `1 - t` fraction of the frame.
   - When blocked downstream, backpressure waves resolve exact stopping instants inside the frame so backed-up queues pack cleanly to exact `minimum` spacing with zero oscillation.
3. **Queue motion & transfers (`apply_motion`)**: Applies planned displacements across `ItemQueue`s, executes cross-segment `pop` / `push`, settles automatic producer/consumer quotas, and collects `Event` records.
4. **Conservation check & commit**: Verifies `items == initial + produced - consumed - removed` and structural invariants. Any internal failure rolls back the transaction journal and marks the instance `Stopped`.

## 4. Junction Half-Arm Speed Sync & Routing Semantics

### 4.1 Route 1: Multi-Speed Junction Half-Arm Sync

In the 2D grid centerline model, junction centers have zero length. When slow feeder belts merge into a faster main belt (e.g., two `1×` belts merging into a `2×` belt), or a fast belt splits into mixed-speed branches (e.g., a `3×` belt splitting into `2×` and `1×`):

- If a merge cell's incoming half-arms stay at `1×` speed, the time required for a leading item to clear the junction center is throttled by the slower speed, causing phase contention that prevents the `2×` output from saturating.
- Similarly, slower outgoing half-arms on a fast splitter cause phase blocking under the single-tick step bound.

To solve this, `grid_adapter` implements **Route 1 (`sync_junction_cell_speeds`)**:

- Whenever a merge output is faster than its incoming arms, or a split input is faster than its outgoing arms, the incremental editor automatically splits those `0.5 m` (`>= minimum`) junction half-arms away from the slower adjacent segments and syncs their speed to the faster side.
- When speeds match again, transparent seams automatically re-compress into single segments.
- On the raw `api::Network` layer, hosts achieve full saturation by placing an approach segment of length `>= minimum` matching the junction's faster speed before the merge/split boundary.

### 4.2 Work-Conserving Priority Merge Threshold

Strict priority merging cannot know whether a currently empty high-priority belt will deliver an item on the next frame. `conveyor-belt-engine` uses a deterministic **single-frame ready threshold**:

- If a higher-priority input's leading item satisfies `d <= minimum + step_in`, it is considered ready this frame and immediately claims priority.
- Otherwise, the gap exceeds one tick of travel, so the merger immediately admits a ready lower-priority input (work-conserving), avoiding unnecessary stalls.
- Equal-priority inputs rotate fairly via a persistent cursor.

### 4.3 Declarative Split Routing

Split outlets support four runtime-configurable policies (see [`SplitRouting`](/api/types-and-config#ratiomode-splitrouting)):

- `RoundRobin`: Work-conserving round-robin.
- `Priority`: Fills higher-priority outlets first, overflowing to lower-priority ones when backed up.
- `Filter`: Tag-based sorting (`ItemTag`), supporting both non-strict overflow to `Any` and strict isolation where explicitly matched tags never overflow to `Any`.
- `Ratio`: Nginx-style Smooth Weighted Round-Robin (SWRR) using integer weights, supporting both `WorkConserving` (skip blocked slots) and `Strict` (wait for scheduled slot to preserve exact ratios).

## 5. Benchmark Results

### 5.1 Environment & Baseline

- **Machine**: AMD Zen 4 (Windows), `rustc 1.100.1`, `--release`.
- **Comparison**: Earlier floating-point kernel baseline (`c54f0c3`) vs. current fixed-point multi-speed & routing kernel on the same machine and parameters.

### 5.2 Throughput & Frame Latency (`conveyor_bench`)

| Scenario | Scale | Baseline `c54f0c3` (mean / P99) | Current Kernel (mean / P99) | Mean Delta |
| --- | --- | --- | --- | --- |
| `segments_stable` | 1,000,000 items / 4,096 segs | `19.66 ms` / `26.36 ms` | **`8.93 ms` / `12.73 ms`** | **-54.6%** (`motion` `13.58 -> 3.33 ms`) |
| `centerline_long_chain` | 8,192 cells / 32,768 items (1 seg) | `6.6 µs` / `13.6 µs` | **`2.1 µs` / `5.1 µs`** | **-68.5%** |
| `centerline_long_ring` | 8,192 cells / 32,768 items (2 segs) | `6.6 µs` / `19.8 µs` | **`3.0 µs` / `8.5 µs`** | **-54.8%** |
| `centerline_empty_ring` | 8,192 empty cells (2 segs) | `2.8 µs` / `6.7 µs` | **`2.0 µs` / `6.3 µs`** | **-28.4%** |
| `long_ring` | 8,192 segs / 32,768 items | `18.48 ms` / `37.52 ms` | **`15.64 ms` / `26.61 ms`** | **-15.4%** (P99 `-29.1%`) |
| `cohort` | 8,192-seg split-remerge | `21.85 ms` / `47.13 ms` | **`21.72 ms` / `37.97 ms`** | **-0.6%** (P99 `-19.4%`) |
| `segments_empty` | 1,000,000 blocks / 4,096 empty segs | `2.13 ms` / `5.15 ms` | `3.13 ms` / `6.42 ms` | +47.3% (larger `Object` footprint from per-segment speed & routing fields) |

> At 1,000,000 active items (`segments_stable`), average frame time is `8.93 ms` (~`112 FPS`). On compressed 8,192-cell single-segment chains/rings with 32,768 items, advancing a full frame takes `2–3 µs`.

### 5.3 Local AVL Centerline Edit Latency

Mid-belt delete, create, and split latency grows logarithmically (`O(log N)`) with total belt length:

| Benchmark | Belt Length | Mean Latency |
| --- | --- | --- |
| `centerline_avl_bench` mid-belt delete | 16,384 cells | `27.4 µs` |
| `centerline_avl_bench` mid-belt delete | 65,536 cells | `29.8 µs` |
| `centerline_avl_bench` mid-belt delete | 1,048,576 cells | `71.3 µs` |
| `centerline_avl_bench` 1M-cell idle tick | 1,048,576 cells | `11.6 µs` |
| `viewer --bench-centerline-edits` (delete / create / split) | 16,384 cells | `28.8 µs` / `44.6 µs` / `39.6 µs` |
| `viewer --bench-centerline-edits` (delete / create / split) | 65,536 cells | `63.3 µs` / `81.1 µs` / `81.3 µs` |

### 5.4 Reproducing Benchmarks

```bash
# Core throughput and multi-scenario suite
cargo run --release -p conveyor_bench --bin conveyor_bench

# 16K / 64K / 1M-cell local AVL centerline edit benchmark
cargo run --release -p conveyor_bench --bin centerline_avl_bench

# Viewer centerline delete/create/split micro-benchmark
cargo run --release -p conveyor_viewer -- --bench-centerline-edits
```
