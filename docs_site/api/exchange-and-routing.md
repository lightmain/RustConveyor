# Devices, Mid-Belt & Routing

This page documents endpoint producers/consumers, detached-port batch exchanges, mid-belt insertion and extraction, merge priorities, split routing rules, and per-segment belt speed APIs on `rust_conveyor::api::Network`.

## Producer & Consumer Devices

### `Network::set_producer` / `set_producer_with_tag` / `producer_tag`

```rust
pub fn set_producer(
    &mut self,
    key: SegmentKey,
    slot: usize,
    enabled: bool,
    quota: usize,
) -> Result<(), Error>

pub fn set_producer_with_tag(
    &mut self,
    key: SegmentKey,
    slot: usize,
    enabled: bool,
    quota: usize,
    tag: ItemTag,
) -> Result<(), Error>

pub fn producer_tag(&self, key: SegmentKey, slot: usize) -> Result<ItemTag, Error>
```

Configures or updates an automatic producer on a detached input slot. During each `tick()`, it spawns new monotonically numbered items up to `quota` as inlet space permits, emitting `Event::Produced`.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `slot` | `usize` | Input slot index (`0..entry.port_count()`). |
| `enabled` | `bool` | Enables or pauses spawning while preserving quota and tag. |
| `quota` | `usize` | Max items spawned per tick (`1..=64`). |
| `tag` | `ItemTag` | Tag assigned to spawned items (`set_producer` keeps the existing tag, default `ItemTag::DEFAULT`). |

- **Returns**: `Ok(())` or `Ok(ItemTag)`; fails with `UnsupportedObject` (bad slot), `OccupiedEndpoint` (slot linked to an upstream belt), or `InvalidConfig` (quota out of `1..=64`).

### `Network::set_consumer`

```rust
pub fn set_consumer(
    &mut self,
    key: SegmentKey,
    slot: usize,
    enabled: bool,
    quota: usize,
) -> Result<(), Error>
```

Configures an automatic consumer on a detached output slot. During `tick()`, it consumes items reaching the outlet up to `quota`, emitting `Event::Consumed`.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `slot` | `usize` | Output slot index (`0..exit.port_count()`). |
| `enabled` | `bool` | Enables or pauses consumption. |
| `quota` | `usize` | Max items consumed per tick (`1..=64`). |

- **Returns**: `Ok(())`; fails with `OccupiedEndpoint` (slot linked downstream) or `InvalidConfig`.

### `Network::configure_devices`

```rust
pub fn configure_devices(&mut self, commands: &[DeviceCommand]) -> Result<(), Error>
```

Atomically preflights and applies a batch of producer/consumer commands. Duplicate `(segment, producer, slot)` commands, invalid quotas, or ports occupied by transport links reject the entire batch without partial writes.

| Parameter | Type | Description |
| --- | --- | --- |
| `commands` | `&[DeviceCommand]` | Batch of device commands. |

- **Returns**: `Ok(())`; fails with `InvalidConfig`, `InvalidSegment`, `UnsupportedObject`, or `OccupiedEndpoint`.

## Detached-Port Batch Exchange

### `Network::insert_items` / `insert_items_tagged`

```rust
pub fn insert_items(
    &mut self,
    key: SegmentKey,
    slot: usize,
    ids: &[ItemId],
    limit: usize,
) -> Result<ExchangeResult, Error>

pub fn insert_items_tagged(
    &mut self,
    key: SegmentKey,
    slot: usize,
    items: &[(ItemId, ItemTag)],
    limit: usize,
) -> Result<ExchangeResult, Error>
```

Pushes caller-specified `ItemId`s in FIFO order at a detached `Single` inlet (`slot == 0`) with no active automatic producer. The entire input list is validated even beyond `limit`. Stops early if inlet space falls below `minimum`; accepted items increment `stats.produced` and record `entry_route`. Does not advance the frame clock.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment (`EntryPolicy::Single`). |
| `slot` | `usize` | Must be `0`. |
| `ids` / `items` | `&[ItemId]` / `&[(ItemId, ItemTag)]` | Items to insert (`len <= 64`, non-zero and globally unique). |
| `limit` | `usize` | Max items to settle in this call (`<= 64`). |

- **Returns**: `Ok(ExchangeResult)` with accepted `ids` and `count`; fails with `UnsupportedObject`, `OccupiedEndpoint`, `InvalidItem`, or `InvalidConfig`.

### `Network::extract_items`

```rust
pub fn extract_items(
    &mut self,
    key: SegmentKey,
    slot: usize,
    limit: usize,
) -> Result<ExchangeResult, Error>
```

Extracts up to `limit` (`<= 64`) items **already sitting at the outlet (remaining distance `0`)** from a detached `Single` outlet (`slot == 0`) without advancing time. Extracted items increment `stats.consumed`.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment (`ExitPolicy::Single`). |
| `slot` | `usize` | Must be `0`. |
| `limit` | `usize` | Max items to extract (`<= 64`). |

- **Returns**: `Ok(ExchangeResult)`.

## Mid-Belt Insertion & Extraction

Mid-belt operations allow inserters, sorters, manual pickups, or custom buildings to insert or remove items anywhere along a belt at frame boundaries without splitting topology, in `O(log B)` time.

### `Network::insert_item_at*`

```rust
pub fn insert_item_at(
    &mut self,
    key: SegmentKey,
    position: f64,
    id: ItemId,
) -> Result<(), Error>

pub fn insert_item_at_with_tag(
    &mut self,
    key: SegmentKey,
    position: f64,
    id: ItemId,
    tag: ItemTag,
) -> Result<(), Error>

pub fn insert_item_at_units(
    &mut self,
    key: SegmentKey,
    position_units: u64,
    id: ItemId,
) -> Result<(), Error>

pub fn insert_item_at_units_with_tag(
    &mut self,
    key: SegmentKey,
    position_units: u64,
    id: ItemId,
    tag: ItemTag,
) -> Result<(), Error>
```

Inserts a single item at offset `[0, length]` on `key`. Atomically enforces `>= config.minimum` spacing against neighboring items and across upstream/downstream transparent seams. Does not advance time or record `entry_route` (`entry_route(id)` will be `None`).

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `position` / `position_units` | `f64` / `u64` | Distance from inlet (meters or exact integer units). |
| `id` | `ItemId` | Unique non-zero item ID. |
| `tag` | `ItemTag` | Optional classification tag (default `ItemTag::DEFAULT`). |

- **Returns**: `Ok(())`; fails with `InvalidConfig` (out of bounds), `InvalidItem` (bad or duplicate ID), or `InsufficientSpace` (spacing violation).

### `Network::extract_item` / `extract_item_units`

```rust
pub fn extract_item(&mut self, id: ItemId) -> Result<Location, Error>
pub fn extract_item_units(&mut self, id: ItemId) -> Result<(SegmentKey, u64), Error>
```

Removes a single item anywhere in the network by its stable `ItemId`, returns its pre-extraction location, clears any remembered `entry_route`, and releases any merge reservation (`node_hold`) referencing it.

| Parameter | Type | Description |
| --- | --- | --- |
| `id` | `ItemId` | Item ID to extract. |

- **Returns**: `Ok(Location)` or `Ok((SegmentKey, position_units))`; fails with `Err(Error::InvalidItem)` if missing.

### `Network::extract_items_in_range` / `extract_items_in_range_units`

```rust
pub fn extract_items_in_range(
    &mut self,
    key: SegmentKey,
    start: f64,
    end: f64,
    limit: usize,
) -> Result<ExtractResult, Error>

pub fn extract_items_in_range_units(
    &mut self,
    key: SegmentKey,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<Vec<(ItemId, u64)>, Error>
```

Extracts up to `limit` (`<= 64`) items in **downstream-to-upstream** order within `[start, end)` (inclusive of the terminal outlet when `end == length`).

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `start` / `end` (or `_units`) | `f64` / `u64` | Range bounds with `0 <= start <= end <= length`. |
| `limit` | `usize` | Max items to extract (`<= 64`). |

- **Returns**: `Ok(ExtractResult)` or `Ok(Vec<(ItemId, u64)>)`; fails with `InvalidConfig` if range or `limit` is invalid.

## Merge Priorities, Split Routing & Tags

### `Network::set_merge_priorities`

```rust
pub fn set_merge_priorities(&mut self, key: SegmentKey, levels: &[u32]) -> Result<(), Error>
```

Configures input priority levels on a `Merge` or `Merge3` segment. Larger values take precedence; equal-level inputs rotate fairly. Uses work-conserving ready-threshold semantics (a higher-priority input claims the merge when its leading item is within `minimum + step` of the outlet; otherwise ready lower-priority inputs pass through without stalling).

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Merge segment key (`Merge` or `Merge3`). |
| `levels` | `&[u32]` | Priority slice matching `entry.port_count()`, or empty `&[]` to reset to equal priority. |

- **Returns**: `Ok(())`; fails with `UnsupportedObject` (non-merge) or `InvalidConfig` (length mismatch).

### `Network::set_split_routing` / `split_routing`

```rust
pub fn set_split_routing(
    &mut self,
    key: SegmentKey,
    routing: SplitRouting,
) -> Result<(), Error>

pub fn split_routing(&self, key: SegmentKey) -> Result<SplitRouting, Error>
```

Sets or reads the declarative split routing rule (`RoundRobin`, `Priority`, `Filter`, or `Ratio`). Switching to `Ratio` resets the smooth weighted round-robin current-weight accumulators.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `routing` | `SplitRouting` | Routing rule; must pass `SplitRouting::validate(exit)`. |

- **Returns**: `Ok(())` or `Ok(SplitRouting)`; fails with `InvalidConfig` if incompatible with the segment's `ExitPolicy`.

### `Network::item_tag`

```rust
pub fn item_tag(&self, item: ItemId) -> Result<ItemTag, Error>
```

Reads the `ItemTag` of any active item in `O(log B)`.

| Parameter | Type | Description |
| --- | --- | --- |
| `item` | `ItemId` | Active item identifier. |

- **Returns**: `Ok(ItemTag)`, or `Err(Error::InvalidItem)` if missing.

## Per-Segment Belt Speed

Each segment maintains its own per-tick travel distance `step` (`0` pauses the belt), always constrained by `step <= config.minimum` and `step < segment_length_units`.

### `Network::set_segment_step_units` / `segment_step_units`

```rust
pub fn set_segment_step_units(&mut self, key: SegmentKey, step_units: u64) -> Result<(), Error>
pub fn segment_step_units(&self, key: SegmentKey) -> Result<u64, Error>
```

Sets or reads a segment's per-tick step in exact integer units.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `step_units` | `u64` | Step in units (`0 <= step_units <= config.minimum` and `< segment_length_units`). |

- **Returns**: `Ok(())` or `Ok(u64)`; fails with `InvalidConfig` if bounds are violated.

### `Network::set_segment_step_meters` / `segment_step_meters`

```rust
pub fn set_segment_step_meters(&mut self, key: SegmentKey, step_meters: f64) -> Result<(), Error>
pub fn segment_step_meters(&self, key: SegmentKey) -> Result<f64, Error>
```

Sets (via `config.meters_to_units`) or reads a segment's per-tick step in logical meters. Rejects `step_meters > 0.0` that quantizes down to `0` with `Err(Error::InvalidConfig)` to prevent silent belt pauses.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `step_meters` | `f64` | Non-negative finite per-tick distance in meters. |

- **Returns**: `Result<(), Error>` / `Result<f64, Error>`.

### `Network::set_segment_speed`

```rust
pub fn set_segment_speed(&mut self, key: SegmentKey, speed: f64, dt: f64) -> Result<(), Error>
```

Convenience wrapper that computes `speed * dt`, quantizes it to integer units, and updates the segment step.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |
| `speed` | `f64` | Speed in `m/s` (finite and `>= 0.0`). |
| `dt` | `f64` | Fixed tick duration in seconds (finite and `> 0.0`). |

- **Returns**: `Ok(())`; fails with `Err(Error::InvalidConfig)` if invalid, underflowing, or exceeding `minimum` / segment length.
