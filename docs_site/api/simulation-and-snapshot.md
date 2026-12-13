# Stepping, Sampling & Snapshots

This page covers fixed-step simulation (`tick`), item lookup, entry route tracking, interval counting/sampling, and `RCNV v3` binary snapshot serialization on `rust_conveyor::api::Network`.

## Simulation Stepping

### `Network::tick`

```rust
pub fn tick(&mut self) -> Result<Tick, Error>
```

Advances the simulation by **one** deterministic fixed tick. Internally executes a transaction: merge reservation → continuous-time boundary planning → compressed queue motion → cross-segment transfers and producer/consumer settlement → conservation check. On success, increments `stats.frame` and updates `entry_route`; on internal invariant failure, rolls back and transitions the instance to `Stopped`.

- **Parameters**: none.
- **Returns**: `Ok(Tick)`, containing:
  - `stats: Stats`: Post-tick counters and tree stats.
  - `events: Vec<Event>`: All committed `Transferred`, `Produced`, and `Consumed` events from this tick.
  - `total_ns` / `plan_ns` / `motion_ns` / `commit_ns`: Phase timings in nanoseconds (`0` on `wasm32`).
  - `visited_nodes: u64`: AVL nodes visited during this tick.
- **Errors**: `Stopped`, `IdExhausted`, `Numerical`, or `Invariant`.

## Item Lookup & Entry Routes

### `Network::locate` / `locate_units`

```rust
pub fn locate(&self, item: ItemId) -> Result<Location, Error>
pub fn locate_units(&self, item: ItemId) -> Result<(SegmentKey, u64), Error>
```

Looks up an active item's owning `SegmentKey` and offset from inlet (meters or exact integer units) in `O(log B)`.

| Parameter | Type | Description |
| --- | --- | --- |
| `item` | `ItemId` | Active item identifier. |

- **Returns**: `Ok(Location)` or `Ok((SegmentKey, position_units))`; fails with `Err(Error::InvalidItem)` if missing.

### `Network::entry_route`

```rust
pub fn entry_route(&self, item: ItemId) -> Result<Option<EntryRoute>, Error>
```

Returns the input slot through which `item` last entered its **current** segment via transfer, producer, or port `insert_items*` — useful for merge-inlet visual interpolation.

| Parameter | Type | Description |
| --- | --- | --- |
| `item` | `ItemId` | Active item identifier. |

- **Returns**: `Ok(Some(EntryRoute { segment, input }))`, or `Ok(None)` if the item was initially seeded, inserted mid-belt via `insert_item_at*`, or its entry boundary was retired by a split/join (never guesses an incoming direction). Fails with `InvalidItem` if missing.

## Interval Counting & Paged Sampling

All range queries use half-open **`[start, end)`** semantics; the terminal outlet point is included only when `end == segment_length`. Adjacent ranges share exact integer-unit boundary ordinals so items are never duplicated or dropped due to float rounding. Results are ordered **downstream to upstream**, visiting only intersecting AVL subtrees.

### `Network::count`

```rust
pub fn count(&self, key: SegmentKey, start: f64, end: f64) -> Result<usize, Error>
```

Counts items within `[start, end)` in `O(log B)` without iterating over items.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `start` / `end` | `f64` | Range bounds in meters (`0.0 <= start <= end <= length`). |

- **Returns**: `Ok(usize)`; fails with `InvalidSegment` or `InvalidConfig`.

### `Network::sample`

```rust
pub fn sample(
    &self,
    key: SegmentKey,
    start: f64,
    end: f64,
    limit: usize,
) -> Result<SamplePage, Error>
```

Samples up to `limit` items inside `[start, end)` (returning `id`, metric `position`, and `tag`) while reporting the full match count in `SamplePage.required`.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `start` / `end` | `f64` | Range bounds in meters. |
| `limit` | `usize` | Maximum items to return. |

- **Returns**: `Ok(SamplePage)`; fails with `InvalidSegment` or `InvalidConfig`.

### `Network::sample_units` / `sample_units_tagged`

```rust
pub fn sample_units(
    &self,
    key: SegmentKey,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<(Vec<(ItemId, u64)>, usize), Error>

pub fn sample_units_tagged(
    &self,
    key: SegmentKey,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<(Vec<(ItemId, u64, ItemTag)>, usize), Error>
```

Exact integer-unit paged range sampling, returning `(items, required)`.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `start_units` / `end_units` | `u64` | Range bounds in integer units (`0 <= start_units <= end_units <= length_units`). |
| `limit` | `usize` | Maximum items to return. |

- **Returns**: `Ok((Vec<...>, required))`.

### `Network::sample_adjacent_ranges`

```rust
pub fn sample_adjacent_ranges(
    &self,
    key: SegmentKey,
    boundaries: &[f64],
    limit: usize,
) -> Result<Vec<SamplePage>, Error>
```

Samples `k` consecutive ranges `[b_0, b_1), [b_1, b_2), ..., [b_{k-1}, b_k)` defined by strictly increasing `boundaries` in one call. Ranges share exact internal ordinal splits; when every range fits within `limit`, the underlying AVL subtree is scanned only once.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `boundaries` | `&[f64]` | At least 2 strictly increasing bounds (remaining strictly increasing after unit quantization) within `[0.0, length]`. |
| `limit` | `usize` | Per-range item limit. |

- **Returns**: `Ok(Vec<SamplePage>)` of length `boundaries.len() - 1`; fails with `InvalidConfig` if fewer than 2 bounds, non-increasing, or out of range.

## Versioned Binary Snapshots (RCNV v3)

`RCNV v3` encodes the full network state in exact integer units: `Config`, frame clock, identity limit, all segment specs and per-segment steps, merge priorities and active `node_hold`s, `SplitRouting` rules and SWRR states, weighted paths, exact differential item gaps and `ItemTag`s, `entry_route`s, and stats. Restored instances behave bit-identically to the originals on all future ticks.

### `Network::snapshot`

```rust
pub fn snapshot(&self) -> Result<Vec<u8>, Error>
```

Serializes the entire network state into a self-contained `RCNV v3` byte buffer.

- **Parameters**: none.
- **Returns**: `Ok(Vec<u8>)`, or `Err(Error::Stopped)` if the instance is halted.

### `Network::restore`

```rust
pub fn restore(bytes: &[u8]) -> Result<Self, Error>
```

Reconstructs a `Network` from an `RCNV v3` byte slice and runs full structural validation before returning.

| Parameter | Type | Description |
| --- | --- | --- |
| `bytes` | `&[u8]` | Byte slice produced by `Network::snapshot`. |

- **Returns**: `Ok(Network)`; returns `Err(Error::InvalidConfig)` (or the relevant topology/invariant error) on bad magic, unsupported version (`!= 3`), truncated or trailing bytes, or invalid state.
