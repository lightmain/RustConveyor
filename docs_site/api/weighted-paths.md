# Weighted Paths

In `src/api/path.rs`, a **weighted path** is a segment composed of ordered geometric pieces where each piece carries its own physical length (its "weight", as opposed to uniform unit-length grid cells).

It is an optional bridge inside `rust_conveyor::api` connecting 1D logical conveyor segments to a host's 2D or 3D geometry:

- **Plain segment (`add_segment`)**: The engine only knows "this belt is `10.0 m` long and item X is at `6.35 m`", with no knowledge of underlying tiles or spline curves.
- **Weighted path (`add_path`)**: The host breaks that same `10.0 m` belt into an ordered sequence of pieces (`PieceSpec { id: PieceId, length }`), for example:
  - A 3D spline conveyor: a `1.2 m` straight piece + a `1.57 m` curve + a `2.0 m` ramp (different lengths per piece);
  - A 2D grid adapter ([`arm_pieces`](/api/grid-adapter#constants-helpers)): each piece is a `0.5 m` half-cell `LineArm`.

Internally, the engine maintains a length-indexed AVL tree of `PieceId`s separate from the item queue, providing three capabilities:

1. **Render lookup**: `locate_on_path(item_id)` returns `(PieceId, local_offset)` in `O(log P)` without scanning pieces linearly.
2. **Identity-preserving split & join**: `split_before(piece_id, ...)` and `join_paths(...)` split or join both the item queue and the piece tree together while keeping every untouched `PieceId` intact.
3. **Piece-local insertion & extraction**: `insert_item_on_piece` and `extract_items_on_piece` operate in piece-local coordinates instead of large global segment coordinates, avoiding float precision loss on long belts.

## Data Structures

```rust
pub struct PieceId(pub u64);

pub struct PieceSpec {
    pub id: PieceId,
    pub length: f64,
}

pub struct PieceLocation {
    pub segment: SegmentKey,
    pub rank: usize,
    pub start: f64,
    pub length: f64,
}

pub struct PathChange {
    pub retired: Vec<SegmentKey>,
    pub created: Vec<SegmentKey>,
    pub visited_nodes: u64,
}
```

- `PieceId(u64)`: Globally unique non-zero piece identifier; preserved across `split_before` and `join_paths`.
- `PieceSpec`: Metric piece definition (must quantize to `>= 1` unit).
- `PieceLocation`: Current owning segment, zero-based `rank`, segment-relative `start` offset, and `length` (meters).
- `PathChange`: Structural summary returned by path splits/joins, including `visited_nodes` touched in the geometry AVL tree.

## Path Creation

### `Network::add_path`

```rust
pub fn add_path(
    &mut self,
    spec: SegmentSpec,
    pieces: &[PieceSpec],
    seeds: &[Seed],
) -> Result<(), Error>
```

Imports a weighted path segment built from `pieces` and optional initial items. Total segment length equals the sum of quantized piece lengths (`spec.length` is ignored).

| Parameter | Type | Description |
| --- | --- | --- |
| `spec` | `SegmentSpec` | Segment key and entry/exit policies. |
| `pieces` | `&[PieceSpec]` | Non-empty slice of unique non-zero `PieceSpec`s. |
| `seeds` | `&[Seed]` | Downstream-first initial items with offsets from path inlet (meters). |

- **Returns**: `Ok(())`; fails with `InvalidConfig`, `DuplicateKey`, `InvalidItem`, or `InsufficientSpace`.

### `Network::add_path_gaps`

```rust
pub fn add_path_gaps(
    &mut self,
    spec: SegmentSpec,
    pieces: &[PieceSpec],
    seeds: &[SeedGap],
) -> Result<(), Error>
```

Same as `add_path`, importing initial items via downstream-first differential `SeedGap`s for lossless long-path imports.

| Parameter | Type | Description |
| --- | --- | --- |
| `spec` | `SegmentSpec` | Segment key and entry/exit policies. |
| `pieces` | `&[PieceSpec]` | Piece sequence. |
| `seeds` | `&[SeedGap]` | Downstream-first differential gaps. |

- **Returns**: `Result<(), Error>`.

### `Network::add_path_units`

```rust
pub fn add_path_units(
    &mut self,
    key: SegmentKey,
    entry: EntryPolicy,
    exit: ExitPolicy,
    pieces: &[(PieceId, u64)],
    seeds: &[(ItemId, u64)],
) -> Result<(), Error>
```

Exact integer-unit weighted path import with zero float quantization.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Segment key. |
| `entry` / `exit` | `EntryPolicy` / `ExitPolicy` | Entry and exit policies. |
| `pieces` | `&[(PieceId, u64)]` | `(PieceId, length_units)` pairs (each length must be `>= 1`). |
| `seeds` | `&[(ItemId, u64)]` | Downstream-first `(ItemId, position_units)` pairs. |

- **Returns**: `Result<(), Error>`.

## Piece & Item Lookup

### `Network::piece_location` / `piece_location_units`

```rust
pub fn piece_location(&self, id: PieceId) -> Result<PieceLocation, Error>

pub fn piece_location_units(
    &self,
    id: PieceId,
) -> Result<(SegmentKey, usize, u64, u64), Error>
```

Queries a piece's current segment, rank, start offset, and length in `O(log P)`.

| Parameter | Type | Description |
| --- | --- | --- |
| `id` | `PieceId` | Target piece identifier. |

- **Returns**: `Ok(PieceLocation)` or `Ok((segment, rank, start_units, length_units))`; fails with `Err(Error::InvalidItem)` if missing.

### `Network::piece_at`

```rust
pub fn piece_at(&self, key: SegmentKey, position: f64) -> Result<PieceSpec, Error>
```

Looks up which piece owns segment offset `position` (meters). Boundary equality belongs to the downstream piece, except at the terminal outlet which belongs to the last piece.

| Parameter | Type | Description |
| --- | --- | --- |
| `key` | `SegmentKey` | Weighted path segment key. |
| `position` | `f64` | Distance from segment inlet in `[0.0, length]`. |

- **Returns**: `Ok(PieceSpec)`; fails with `InvalidSegment` (not a weighted path) or `InvalidConfig` (out of bounds).

### `Network::locate_on_path` / `locate_on_path_units`

```rust
pub fn locate_on_path(&self, id: ItemId) -> Result<(PieceId, f64), Error>
pub fn locate_on_path_units(&self, id: ItemId) -> Result<(PieceId, u64), Error>
```

Returns the owning `PieceId` and piece-local offset (meters or exact integer units) for an active item.

| Parameter | Type | Description |
| --- | --- | --- |
| `id` | `ItemId` | Active item identifier. |

- **Returns**: `Ok((PieceId, local_offset))`; fails with `InvalidItem` (unknown item) or `InvalidSegment` (owning segment is not a weighted path).

## Path Split & Join

### `Network::split_before`

```rust
pub fn split_before(
    &mut self,
    piece: PieceId,
    up: SegmentKey,
    down: SegmentKey,
) -> Result<PathChange, Error>
```

Splits the segment owning `piece` right before `piece` into two disconnected segments: `up` holds all preceding pieces, and `down` starts with `piece`. All `PieceId`s remain unchanged.

| Parameter | Type | Description |
| --- | --- | --- |
| `piece` | `PieceId` | First piece of `down` (must not be rank `0`). |
| `up` / `down` | `SegmentKey` | Unused keys for the new upstream and downstream segments. |

- **Returns**: `Ok(PathChange)`; fails with `InvalidItem`, `InvalidCut`, or `DuplicateKey`.

### `Network::join_paths`

```rust
pub fn join_paths(
    &mut self,
    up: SegmentKey,
    down: SegmentKey,
    joined: SegmentKey,
) -> Result<PathChange, Error>
```

Joins two disconnected, compatible, equal-speed weighted path segments end-to-end into `joined`, preserving all `PieceId`s and item spacings.

| Parameter | Type | Description |
| --- | --- | --- |
| `up` / `down` | `SegmentKey` | Upstream and downstream weighted path keys. |
| `joined` | `SegmentKey` | New key for the joined segment. |

- **Returns**: `Ok(PathChange)`; fails with `InvalidSegment`, `OccupiedEndpoint`, `SpeedMismatch`, or `InsufficientSpace`.

## Piece-Local Mid-Belt Insert & Extract

Piece-local mid-belt operations add the piece's fixed-point prefix offset directly in integer units, avoiding large-coordinate float drift.

### `Network::insert_item_on_piece*`

```rust
pub fn insert_item_on_piece(
    &mut self,
    piece: PieceId,
    local_position: f64,
    id: ItemId,
) -> Result<(), Error>

pub fn insert_item_on_piece_with_tag(
    &mut self,
    piece: PieceId,
    local_position: f64,
    id: ItemId,
    tag: ItemTag,
) -> Result<(), Error>

pub fn insert_item_on_piece_units(
    &mut self,
    piece: PieceId,
    local_position_units: u64,
    id: ItemId,
) -> Result<(), Error>

pub fn insert_item_on_piece_units_with_tag(
    &mut self,
    piece: PieceId,
    local_position_units: u64,
    id: ItemId,
    tag: ItemTag,
) -> Result<(), Error>
```

Inserts a single item at piece-local offset `[0, piece_length]` at a frame boundary without advancing time or recording an `entry_route`.

| Parameter | Type | Description |
| --- | --- | --- |
| `piece` | `PieceId` | Target piece. |
| `local_position` / `local_position_units` | `f64` / `u64` | Piece-local offset within piece length. |
| `id` | `ItemId` | Unique non-zero item identifier. |
| `tag` | `ItemTag` | Optional item tag (defaults to `ItemTag::DEFAULT`). |

- **Returns**: `Ok(())`; fails with `InvalidItem`, `InvalidConfig`, or `InsufficientSpace`.

### `Network::extract_items_on_piece` / `extract_items_on_piece_units`

```rust
pub fn extract_items_on_piece(
    &mut self,
    piece: PieceId,
    start: f64,
    end: f64,
    limit: usize,
) -> Result<ExtractResult, Error>

pub fn extract_items_on_piece_units(
    &mut self,
    piece: PieceId,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<Vec<(ItemId, u64)>, Error>
```

Extracts up to `limit` (`<= 64`) items in **downstream-to-upstream** order within piece-local half-open interval `[start, end)` (inclusive of the terminal outlet when `piece` is the last piece and `end == piece.length`). Returned positions are **piece-local offsets**.

| Parameter | Type | Description |
| --- | --- | --- |
| `piece` | `PieceId` | Target piece. |
| `start` / `end` (or `_units`) | `f64` / `u64` | Piece-local range with `0 <= start <= end <= piece_length`. |
| `limit` | `usize` | Maximum items to extract (`<= 64`). |

- **Returns**: `Ok(ExtractResult)` or `Ok(Vec<(ItemId, u64)>)`; fails with `InvalidConfig` if range or `limit` is invalid.
