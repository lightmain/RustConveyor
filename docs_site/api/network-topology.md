# Network & Segment Topology

This page covers `rust_conveyor::api::Network` lifecycle methods, metadata inspection, identity limits, segment creation/removal, port connections, and segment splitting/joining. All topology edits occur at frame boundaries without advancing simulation time.

## Lifecycle & Metadata Queries

### `Network::new`

```rust
pub fn new(config: Config) -> Result<Self, Error>
```

Creates an empty transport network instance.

| Parameter | Type | Description |
| --- | --- | --- |
| `config` | `Config` | Fixed-point scale, default per-tick step, and minimum spacing. |

- **Returns**: `Ok(Network)`, or `Err(Error::InvalidConfig)` if `config` fails validation.

### `Network::capabilities`

```rust
pub fn capabilities() -> Capabilities
```

Returns kernel capabilities (currently: `inputs = 3`, `outputs = 3`, `uniform_speed = false`, `uniform_spacing = true`, `snapshot_version = 3`).

- **Returns**: `Capabilities`.

### `Network::config` / `stats` / `failure` / `last_identity`

```rust
pub fn config(&self) -> Config
pub fn stats(&self) -> Stats
pub fn failure(&self) -> Option<&Error>
pub fn last_identity(&self) -> u64
```

- `config`: Returns the immutable `Config`.
- `stats`: Returns current frame number, item count, segment count, AVL height, and cumulative transfer/exchange counters.
- `failure`: Returns `Some(&Error)` if the instance has entered `Stopped` due to an internal failure, otherwise `None`.
- `last_identity`: Returns the highest allocated or imported `ItemId` value.

### `Network::initialize_clock`

```rust
pub fn initialize_clock(&mut self, frame: u64, last_identity: u64) -> Result<(), Error>
```

Initializes the starting frame counter and high-water `ItemId` on an empty, unstepped network (useful for external save migration or clock sync).

| Parameter | Type | Description |
| --- | --- | --- |
| `frame` | `u64` | Initial frame number. |
| `last_identity` | `u64` | Initial highest `ItemId` value (must not exceed `identity_limit`). |

- **Returns**: `Ok(())`; returns `Err(Error::InvalidConfig)` if the network is non-empty, already stepped, or out of range, or `Err(Error::Stopped)` if halted.

### `Network::identity_limit` / `set_identity_limit`

```rust
pub fn identity_limit(&self) -> u64
pub fn set_identity_limit(&mut self, maximum: u64) -> Result<(), Error>
```

Gets or tightens the upper bound for valid identities (`ItemId` / `SegmentKey` / `PieceId`).

| Parameter | Type | Description |
| --- | --- | --- |
| `maximum` | `u64` | New maximum allowed numeric identity; must be `>=` all existing identities. |

- **Returns**: `set_identity_limit` returns `Ok(())`, or `Err(Error::InvalidConfig)` if below any active identity.

### `Network::segments` / `segment_specs` / `segment_spec` / `segment_length_units`

```rust
pub fn segments(&self) -> Vec<(SegmentKey, f64)>
pub fn segment_specs(&self) -> Vec<SegmentSpec>
pub fn segment_spec(&self, key: SegmentKey) -> Result<SegmentSpec, Error>
pub fn segment_length_units(&self, key: SegmentKey) -> Result<u64, Error>
```

Queries all active segments, their full specs (including `EntryPolicy` and `ExitPolicy`), or a segment's exact integer-unit length.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Target segment key. |

- **Returns**: List methods return `Vec` sorted by ascending `SegmentKey`; single-segment lookups return `Err(Error::InvalidSegment)` if missing.

### `Network::active_devices` / `links` / `validate`

```rust
pub fn active_devices(&self) -> Vec<DeviceCommand>
pub fn links(&self) -> Vec<(SegmentKey, usize, SegmentKey, usize)>
pub fn validate(&self) -> Result<(), Error>
```

- `active_devices`: Lists all configured producer and consumer devices.
- `links`: Lists all directed links `(source_key, output_slot, target_key, input_slot)`.
- `validate`: Runs a full structural invariant check (queue spacing, AVL summaries, index consistency, weighted path lengths, route table validity, and item conservation).

## Segment Creation & Removal

All creation methods preflight every parameter and spacing constraint before mutation; invalid inputs are rejected atomically. Initial items must be ordered **downstream to upstream**.

### `Network::add_segment`

```rust
pub fn add_segment(&mut self, spec: SegmentSpec, seeds: &[Seed]) -> Result<(), Error>
```

Creates a segment using metric lengths and optional initial items (default tag `ItemTag::DEFAULT`), quantizing meters via `config.meters_to_units`.

| Parameter | Type | Description |
| --- | --- | --- |
| `spec` | `SegmentSpec` | Segment key, metric length, entry/exit policies. |
| `seeds` | `&[Seed]` | Downstream-first initial items with distances from inlet (meters). |

- **Returns**: `Ok(())`; may fail with `DuplicateKey`, `InvalidConfig` (e.g. `length < minimum` or `step >= length`), `InvalidItem`, `InsufficientSpace`, `IdExhausted`, or `Stopped`.

### `Network::add_segment_units` / `add_segment_units_tagged`

```rust
pub fn add_segment_units(
    &mut self,
    key: SegmentKey,
    length_units: u64,
    entry: EntryPolicy,
    exit: ExitPolicy,
    seeds: &[(ItemId, u64)],
) -> Result<(), Error>

pub fn add_segment_units_tagged(
    &mut self,
    key: SegmentKey,
    length_units: u64,
    entry: EntryPolicy,
    exit: ExitPolicy,
    seeds: &[(ItemId, u64, ItemTag)],
) -> Result<(), Error>
```

Creates a segment in exact integer units with zero float quantization. `seeds` specifies downstream-first (descending) offsets from the inlet.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Unique non-zero segment key. |
| `length_units` | `u64` | Exact length in units: `config.minimum <= length_units <= MAX_UNITS` and `config.step < length_units` (if both merge and split, must be `>= 2 * units_per_meter`). |
| `entry` / `exit` | `EntryPolicy` / `ExitPolicy` | Entry and exit policies. |
| `seeds` | `&[(ItemId, u64)]` or `&[(ItemId, u64, ItemTag)]` | Downstream-first initial item offsets and optional tags. |

- **Returns**: `Result<(), Error>`.

### `Network::add_segment_gaps` / `add_segment_gap_units` / `add_segment_gap_units_tagged`

```rust
pub fn add_segment_gaps(&mut self, spec: SegmentSpec, seeds: &[SeedGap]) -> Result<(), Error>

pub fn add_segment_gap_units(
    &mut self,
    key: SegmentKey,
    length_units: u64,
    entry: EntryPolicy,
    exit: ExitPolicy,
    seeds: &[(ItemId, u64)],
) -> Result<(), Error>

pub fn add_segment_gap_units_tagged(
    &mut self,
    key: SegmentKey,
    length_units: u64,
    entry: EntryPolicy,
    exit: ExitPolicy,
    seeds: &[(ItemId, u64, ItemTag)],
) -> Result<(), Error>
```

Imports items directly by **differential gaps**: the first gap is measured from the outlet, and each subsequent gap is measured from the preceding downstream item (must be `>= config.minimum`). Ideal for lossless import on very long paths.

| Parameter | Type | Description |
| --- | --- | --- |
| `seeds` | `&[SeedGap]` / `&[(ItemId, u64)]` / `&[(ItemId, u64, ItemTag)]` | Downstream-first gaps whose sum must not exceed segment length. |

- **Returns**: `Result<(), Error>`; returns `Err(Error::InsufficientSpace)` if any gap is too small or the sum overflows the segment.

### `Network::remove_segment`

```rust
pub fn remove_segment(&mut self, key: SegmentKey) -> Result<Vec<ItemId>, Error>
```

Deletes the segment, detaches all upstream/downstream links (clearing associated merge reservations and weighted path records), removes all items on the segment, and increments `stats.removed`.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Segment key to remove. |

- **Returns**: `Ok(Vec<ItemId>)` containing all removed item IDs, or `Err(Error::InvalidSegment)` if missing.

## Connect, Disconnect, Split & Join

### `Network::connect`

```rust
pub fn connect(
    &mut self,
    source: SegmentKey,
    output: usize,
    target: SegmentKey,
    input: usize,
) -> Result<(), Error>
```

Connects `source`'s `output` slot to `target`'s `input` slot.

| Parameter | Type | Description |
| --- | --- | --- |
| `source` / `output` | `SegmentKey` / `usize` | Upstream segment and output slot index (`0..exit.port_count()`). |
| `target` / `input` | `SegmentKey` / `usize` | Downstream segment and input slot index (`0..entry.port_count()`). |

- **Returns**: `Ok(())`; fails with `UnsupportedObject` (bad slot), `OccupiedEndpoint` (port already linked or has device), `Cycle`, or `InsufficientSpace`.

### `Network::disconnect`

```rust
pub fn disconnect(&mut self, source: SegmentKey, slot: usize) -> Result<(), Error>
```

Detaches `source`'s output slot (removing a downstream link or consumer device), frees the paired downstream input slot, and releases any `node_hold` pointing to that slot.

| Parameter | Type | Description |
| --- | --- | --- |
| `source` | `SegmentKey` | Upstream segment key. |
| `slot` | `usize` | Output slot index. |

- **Returns**: `Ok(())`; fails with `InvalidSegment` or `UnsupportedObject`.

### `Network::split` / `split_units`

```rust
pub fn split(
    &mut self,
    key: SegmentKey,
    at: f64,
    upstream: SegmentKey,
    downstream: SegmentKey,
) -> Result<(), Error>

pub fn split_units(
    &mut self,
    key: SegmentKey,
    at_units: u64,
    upstream: SegmentKey,
    downstream: SegmentKey,
) -> Result<(), Error>
```

Splits `key` at offset `at` (meters) or `at_units` (units) from the inlet into two **disconnected** segments `upstream` and `downstream`, retiring `key`. Items located exactly at the cut point belong to `downstream` (at offset `0`). On weighted path segments, the cut must align with a piece boundary.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Segment to split. |
| `at` / `at_units` | `f64` / `u64` | Cut distance from inlet. |
| `upstream` / `downstream` | `SegmentKey` | Distinct unused keys for the two resulting segments. |

- **Returns**: `Ok(())`; fails with `InvalidCut` (bad cut point or subsegment too short for minimum/step) or `DuplicateKey`.

### `Network::join`

```rust
pub fn join(
    &mut self,
    upstream: SegmentKey,
    downstream: SegmentKey,
    joined: SegmentKey,
) -> Result<(), Error>
```

Joins two **disconnected**, policy-compatible, equal-speed segments (either both plain or both weighted paths) end-to-end into `joined`, retiring both original keys. The seam spacing between upstream's outlet item and downstream's inlet item must satisfy `>= config.minimum`.

| Parameter | Type | Description |
| --- | --- | --- |
| `upstream` | `SegmentKey` | Upstream segment (`Single` free outlet). |
| `downstream` | `SegmentKey` | Downstream segment (`Single` free inlet). |
| `joined` | `SegmentKey` | New key for the joined segment. |

- **Returns**: `Ok(())`; fails with `OccupiedEndpoint`, `SpeedMismatch`, `UnsupportedObject` (mixed weighted/plain), or `InsufficientSpace`.
