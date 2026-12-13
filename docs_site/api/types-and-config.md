# Types, Config & Errors

This page documents all constants, configuration structs, identity types, port and routing policies, telemetry/event types, and the unified `Error` enum exported by `rust_conveyor::api`.

## Constants

```rust
pub const DEFAULT_UNITS_PER_METER: u64 = 3_840_000;
pub const MAX_UNITS: u64 = 1 << 52;
pub const MAX_FILTER_TAGS: usize = 8;
```

| Constant | Value | Description |
| --- | --- | --- |
| `DEFAULT_UNITS_PER_METER` | `3_840_000` | Default integer ticks per logical meter. Divisible by `60`, `120`, `100`, `4`, `3`, and `5`, giving exact integer representation for `1.0 m/s @ 60 Hz` (`64_000`) and `0.25 m` spacing (`960_000`). |
| `MAX_UNITS` | `1 << 52` | Upper bound for segment length, per-tick step, and minimum spacing in integer units, avoiding `i64` overflow and preserving exact integer round-trips through `f64`. |
| `MAX_FILTER_TAGS` | `8` | Maximum number of explicit tags stored in a single output slot's `SmallTagSet`. |

## Fixed-Point Configuration `Config`

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Config {
    pub units_per_meter: u64,
    pub step: u64,
    pub minimum: u64,
}
```

- `units_per_meter`: Integer ticks per logical meter; immutable for the lifetime of a `Network` or `Simulator`.
- `step`: Default per-tick travel step in integer units for newly created segments (`0` is allowed for paused belts).
- `minimum`: Global uniform minimum center-to-center spacing between items in integer units (must be `> 0` and satisfy `step <= minimum`).
- `Config::default()`: `units_per_meter = 3_840_000`, `step = 64_000` (`1/60 m`), `minimum = 960_000` (`0.25 m`).

### `Config::fixed`

```rust
pub const fn fixed(units_per_meter: u64, step: u64, minimum: u64) -> Self
```

Constructs a `Config` directly in caller-defined integer units without running validation (`Network::new` / `Simulator::new` validates it).

| Parameter | Type | Description |
| --- | --- | --- |
| `units_per_meter` | `u64` | Integer units per logical meter. |
| `step` | `u64` | Default per-tick travel step in integer units. |
| `minimum` | `u64` | Global minimum spacing in integer units. |

- **Returns**: `Config`.

### `Config::from_metric`

```rust
pub fn from_metric(speed: f64, dt: f64, minimum: f64) -> Result<Self, Error>
```

Quantizes metric parameters using `DEFAULT_UNITS_PER_METER` and `round()`.

| Parameter | Type | Description |
| --- | --- | --- |
| `speed` | `f64` | Belt speed in `m/s` (finite and `>= 0.0`). |
| `dt` | `f64` | Fixed tick duration in seconds (finite and `> 0.0`). |
| `minimum` | `f64` | Minimum item spacing in meters (finite, `> 0.0`, and `speed * dt <= minimum`). |

- **Returns**: `Ok(Config)`, or `Err(Error::InvalidConfig)` if inputs are invalid, underflow to `0` when `speed > 0.0`, exceed `MAX_UNITS`, or violate `step <= minimum`.

### `Config::from_metric_scaled`

```rust
pub fn from_metric_scaled(
    units_per_meter: u64,
    speed: f64,
    dt: f64,
    minimum: f64,
) -> Result<Self, Error>
```

Same as `from_metric`, using a custom `units_per_meter` scale.

| Parameter | Type | Description |
| --- | --- | --- |
| `units_per_meter` | `u64` | Custom scale in `1..=MAX_UNITS`. |
| `speed` | `f64` | Belt speed (`m/s`). |
| `dt` | `f64` | Fixed tick duration (`s`). |
| `minimum` | `f64` | Minimum spacing (`m`). |

- **Returns**: `Result<Config, Error>`; returns `Err(Error::InvalidConfig)` on constraint violations.

### `Config::validate`

```rust
pub fn validate(self) -> Result<(), Error>
```

Checks core invariants: `1 <= units_per_meter <= MAX_UNITS`, `1 <= minimum <= MAX_UNITS`, and `step <= minimum`.

- **Returns**: `Ok(())` or `Err(Error::InvalidConfig)`.

### `Config::step_meters` / `Config::minimum_meters`

```rust
pub fn step_meters(self) -> f64
pub fn minimum_meters(self) -> f64
```

Converts `step` or `minimum` to logical meters (`units as f64 / units_per_meter as f64`).

- **Returns**: `f64`.

### `Config::meters_to_units` / `Config::units_to_meters`

```rust
pub fn meters_to_units(self, meters: f64) -> Result<u64, Error>
pub fn units_to_meters(self, units: u64) -> f64
```

Converts between logical meters and integer units. `meters_to_units` rounds via `(meters * units_per_meter as f64).round()`.

| Parameter | Type | Description |
| --- | --- | --- |
| `meters` | `f64` | Non-negative finite length in meters. |
| `units` | `u64` | Integer unit count. |

- **Returns**: `meters_to_units` returns `Ok(u64)`, or `Err(Error::InvalidConfig)` if negative, non-finite, or `> MAX_UNITS`; `units_to_meters` returns `f64`.

### `Config::half_cell_units`

```rust
pub fn half_cell_units(self) -> Result<u64, Error>
```

Computes exact integer units for a 2D grid half-cell (`0.5 m`), equal to `units_per_meter / 2`.

- **Returns**: `Ok(u64)`, or `Err(Error::InvalidConfig)` if `units_per_meter < 2` or odd.

## Identities & Core Value Types

```rust
pub struct ItemId(pub u64);
pub struct ItemTag(pub u32);
pub struct SegmentKey(pub u64);
pub struct SegmentSpec {
    pub key: SegmentKey,
    pub length: f64,
    pub entry: EntryPolicy,
    pub exit: ExitPolicy,
}
```

- `ItemId(u64)`: Globally unique item identifier (`0` is invalid).
- `ItemTag(u32)`: Lightweight opaque item classification tag used by filter split routing; default constant `ItemTag::DEFAULT = ItemTag(0)`.
- `SegmentKey(u64)`: Stable host-assigned segment identity for `api::Network` (`0` is invalid); internal storage handles never escape the `api` boundary.

### `SegmentSpec::new`

```rust
pub fn new(key: SegmentKey, length: f64) -> Self
```

Creates a segment specification with `EntryPolicy::Single` and `ExitPolicy::Single`.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Unique non-zero segment key. |
| `length` | `f64` | Physical segment length in meters (ignored by `add_path*`, which sums piece lengths). |

- **Returns**: `SegmentSpec`.

### Seeds & Location Records

```rust
pub struct Seed {
    pub id: ItemId,
    pub position: f64,
}

pub struct SeedGap {
    pub id: ItemId,
    pub distance: f64,
    pub correction: f64,
}

pub struct Location {
    pub segment: SegmentKey,
    pub position: f64,
}

pub struct EntryRoute {
    pub segment: SegmentKey,
    pub input: usize,
}
```

- `Seed`: Initial item ordered **downstream to upstream**, with `position` measured from the segment inlet in meters.
- `SeedGap`: Downstream-first differential gap import; the first gap is measured from the outlet, subsequent gaps from the preceding item, retaining low-order `correction`.
- `Location`: Owning segment and distance from inlet in meters.
- `EntryRoute`: Input slot through which the item last entered its current segment (present only when entered via production, transfer, or port insertion).

## Port Policies & Split Routing

### `EntryPolicy` / `ExitPolicy`

```rust
pub enum EntryPolicy {
    Single,
    Merge,
    Merge3,
}

pub enum ExitPolicy {
    Single,
    Split,
    Split3,
}
```

| Method | Signature | Description |
| --- | --- | --- |
| `EntryPolicy::port_count` | `pub fn port_count(self) -> usize` | Returns slot count: `Single => 1`, `Merge => 2`, `Merge3 => 3`. |
| `EntryPolicy::is_merge` | `pub fn is_merge(self) -> bool` | `true` for `Merge` or `Merge3`. |
| `ExitPolicy::port_count` | `pub fn port_count(self) -> usize` | Returns slot count: `Single => 1`, `Split => 2`, `Split3 => 3`. |
| `ExitPolicy::is_split` | `pub fn is_split(self) -> bool` | `true` for `Split` or `Split3`. |

### `SmallTagSet`

```rust
pub struct SmallTagSet { /* inline sorted set, capacity MAX_FILTER_TAGS = 8 */ }
```

| Method | Signature | Description |
| --- | --- | --- |
| `from_slice` | `pub fn from_slice(input: &[ItemTag]) -> Result<Self, Error>` | Deduplicates and sorts tags; returns `Err(Error::InvalidConfig)` if empty or `> MAX_FILTER_TAGS` (8) unique tags. |
| `as_slice` | `pub fn as_slice(&self) -> &[ItemTag]` | Returns ascending unique tags. |
| `contains` | `pub fn contains(&self, tag: ItemTag) -> bool` | Tests membership of `tag`. |
| `len` / `is_empty` | `pub fn len(&self) -> usize` / `pub fn is_empty(&self) -> bool` | Returns tag count or emptiness. |

### `SlotFilter`

```rust
pub enum SlotFilter {
    Any,
    Only(ItemTag),
    Set(SmallTagSet),
}
```

| Variant / Method | Description |
| --- | --- |
| `Any` | Wildcard/fallback outlet receiving unmatched items or overflow. |
| `Only(ItemTag)` | Explicitly matches a single tag. |
| `Set(SmallTagSet)` | Explicitly matches any tag in the set. |
| `matches_explicit(self, tag: ItemTag) -> bool` | Returns `true` only for explicit `Only` / `Set` matches; always `false` for `Any`. |
| `is_any(self) -> bool` | Returns `true` if `SlotFilter::Any`. |

### `RatioMode` & `SplitRouting`

```rust
pub enum RatioMode {
    WorkConserving,
    Strict,
}

pub enum SplitRouting {
    RoundRobin,
    Priority { levels: [u32; 3] },
    Filter { filters: [SlotFilter; 3], strict: bool },
    Ratio { weights: [u32; 3], mode: RatioMode },
}
```

- `RoundRobin`: Default work-conserving round-robin; skips blocked outlets to the next ready outlet.
- `Priority { levels }`: Larger values have higher priority; ties rotate round-robin, and blocked higher-priority outlets overflow to lower-priority ones. Only the first `exit.port_count()` entries apply.
- `Filter { filters, strict }`: Matches explicit `Only`/`Set` slots first (rotating among multiple matching slots). When `strict = false`, full explicit slots overflow to `Any`; when `strict = true`, explicitly matched tags never overflow to `Any` (only unmatched tags use `Any`).
- `Ratio { weights, mode }`: Smooth Weighted Round-Robin (SWRR) using integer weights (inactive slots must be `0`, at least one active slot must be `> 0`). `WorkConserving` falls back to other positive-weight ready slots when the chosen slot is blocked; `Strict` waits for the scheduled slot to preserve exact ratios.

#### `SplitRouting::validate`

```rust
pub fn validate(self, exit: ExitPolicy) -> Result<(), Error>
```

Validates compatibility with `exit` (e.g. `Single` allows only `RoundRobin`, active `Ratio` weights must be non-zero and overflow-free).

- **Returns**: `Ok(())` or `Err(Error::InvalidConfig)`.

## Stats, Tick Results, Events & Capabilities

```rust
pub struct Stats {
    pub frame: u64,
    pub blocks: u64,
    pub items: usize,
    pub segments: usize,
    pub junctions: usize,
    pub objects: usize,
    pub storage_blocks: usize,
    pub height: usize,
    pub initial: u64,
    pub produced: u64,
    pub consumed: u64,
    pub transferred: u64,
    pub removed: u64,
}
```

Conservation invariant: `items as u64 == initial + produced - consumed - removed`.

```rust
pub enum Event {
    Produced { segment: SegmentKey, slot: usize, item: ItemId },
    Consumed { segment: SegmentKey, slot: usize, item: ItemId },
    Transferred { source: SegmentKey, output: usize, target: SegmentKey, input: usize, item: ItemId },
}

pub struct Tick {
    pub stats: Stats,
    pub events: Vec<Event>,
    pub total_ns: u64,
    pub plan_ns: u64,
    pub motion_ns: u64,
    pub commit_ns: u64,
    pub visited_nodes: u64,
}
pub type Frame = Tick;
```

```rust
pub struct Sample {
    pub id: ItemId,
    pub position: f64,
    pub tag: ItemTag,
}

pub struct SamplePage {
    pub items: Vec<Sample>,
    pub required: usize,
}

pub struct ExchangeResult {
    pub ids: Vec<ItemId>,
    pub count: usize,
}

pub struct ExtractedItem {
    pub id: ItemId,
    pub position: f64,
    pub position_units: u64,
    pub tag: ItemTag,
}

pub struct ExtractResult {
    pub items: Vec<ExtractedItem>,
    pub count: usize,
}

pub struct DeviceCommand {
    pub segment: SegmentKey,
    pub slot: usize,
    pub enabled: bool,
    pub quota: usize,
    pub producer: bool,
}

pub struct Capabilities {
    pub inputs: usize,
    pub outputs: usize,
    pub uniform_speed: bool,
    pub uniform_spacing: bool,
    pub snapshot_version: u32,
}
```

## Error Enum `Error`

```rust
pub enum Error {
    InvalidConfig,
    InvalidSegment,
    InvalidItem,
    DuplicateKey,
    InvalidCut,
    OccupiedEndpoint,
    SpeedMismatch,
    UnsupportedObject,
    Cycle,
    InsufficientSpace,
    IdExhausted,
    Numerical,
    Invariant,
    Injected,
    Stopped,
    InvalidCell,
    OccupiedCell,
}
```

| Variant | Meaning |
| --- | --- |
| `InvalidConfig` | Out-of-range parameters, non-finite floats, invalid unit scale, quota outside `1..=64`, step exceeding `minimum` or segment length, or malformed/incompatible snapshot bytes. |
| `InvalidSegment` | Unknown `SegmentKey` / `SegmentId`, or path operation invoked on a non-weighted segment. |
| `InvalidItem` | `ItemId(0)`, duplicate/existing/unknown item ID, ID exceeding `identity_limit`, or unknown `PieceId`. |
| `DuplicateKey` | Duplicate `SegmentKey` or `PieceId` during creation, split, or join. |
| `InvalidCut` | Cut point outside `(0, length)`, not aligned to a weighted piece boundary, or resulting subsegment violates minimum length/step bounds. |
| `OccupiedEndpoint` | Target input or output slot is already bound to a link or active device (links are never silently overwritten). |
| `SpeedMismatch` | Connecting or joining segments that violate speed-equality constraints. |
| `UnsupportedObject` | Slot index out of bounds, or operation unsupported by the segment's policy/geometry (e.g. batch exchange on non-`Single` endpoint, merge priorities on non-`Merge` segment). |
| `Cycle` | Connection creates a disallowed direct self-loop or zero-length cycle constraint violation. |
| `InsufficientSpace` | Item import or mid-belt insertion violates intra-segment or cross-seam `minimum` spacing, or exceeds segment bounds. |
| `IdExhausted` | `ItemId`, `SegmentId`, frame counter, or `CellId` reached its limit (`identity_limit` or `u64::MAX`). |
| `Numerical` | Distance accumulation or time advancement overflowed or became non-finite. |
| `Invariant` | Internal structural invariant check failed (typically accompanied by `Stopped`). |
| `Injected` | Test fault injection error (`Fault`). |
| `Stopped` | A previous internal mutation failed and halted the world; recreate or restore from a snapshot. |
| `InvalidCell` | 2D grid coordinate overflow, invalid cell port combination, missing cell/arm, or discontinuous build path. |
| `OccupiedCell` | Build path overlaps a source/infinite-box cell, or source overlaps a belt cell. |
