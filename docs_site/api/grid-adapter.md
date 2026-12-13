# 2D Grid Adapter (`grid_adapter`)

`rust_conveyor::grid_adapter` provides a four-connected 2D grid half-cell centerline model, player drag-build and region-delete resolvers, and the incremental `Simulator` centerline interface used by live 2D editors and viewers.

Two integration modes are supported:
1. **Bridge into `api::Network`**: Convert half-cell `LineArm` sequences into `Vec<PieceSpec>` via `arm_pieces` and pass them to `Network::add_path*`.
2. **Drive `Simulator` directly**: Resolve player gestures with `build` / `delete` into a `CenterlineDelta`, and apply local `O(log N)` edits and ticks via `apply_centerline_delta` / `step_centerline`.

## Constants & Helpers

```rust
pub const HALF_CELL_LENGTH: f64 = 0.5;

pub fn arm_pieces(arms: &[(PieceId, LineArm)]) -> Vec<PieceSpec>
```

- `HALF_CELL_LENGTH`: Physical length of one half-cell centerline arm (`0.5 m`).
- `arm_pieces`: Maps `(PieceId, LineArm)` pairs to uniform `0.5 m` `PieceSpec` records for `api::Network::add_path`.

## Grid & Centerline Types

### `CellId`, `Coord`, `Direction`, `PortState`

```rust
pub struct CellId(pub u64);

pub struct Coord {
    pub x: i32,
    pub y: i32,
}

pub enum Direction {
    North, // (0, -1)
    East,  // (1, 0)
    South, // (0, 1)
    West,  // (-1, 0)
}

pub enum PortState {
    Closed,
    Input,
    Output,
}
```

| Method / Constant | Signature | Description |
| --- | --- | --- |
| `Coord::neighbor` | `pub fn neighbor(self, side: Direction) -> Result<Self, Error>` | Returns the adjacent 4-connected coordinate; fails with `InvalidCell` on `i32` overflow. |
| `Direction::ALL` | `pub const ALL: [Direction; 4]` | Fixed order `[North, East, South, West]`. |
| `Direction::opposite` | `pub fn opposite(self) -> Self` | Returns the opposite cardinal direction. |
| `PortState::opposite` | `pub fn opposite(self) -> Self` | Swaps `Input <-> Output`, keeping `Closed`. |

### `Cell`

```rust
pub struct Cell {
    pub position: Coord,
    pub inputs: [Option<Direction>; 3],
    pub outputs: [Option<Direction>; 3],
}
```

Represents a valid belt tile at `position` (at least 1 input and 1 output, cannot be both merge and split, and all assigned directions must be distinct).

| Constructor / Method | Signature | Description |
| --- | --- | --- |
| `ordinary` | `pub fn ordinary(position: Coord, input: Direction, output: Direction) -> Self` | 1-in, 1-out straight or corner cell. |
| `merge` / `merge3` | `pub fn merge(position: Coord, inputs: [Direction; 2], output: Direction) -> Self`<br>`pub fn merge3(position: Coord, inputs: [Direction; 3], output: Direction) -> Self` | 2-way or 3-way merge cell. |
| `split` / `split3` | `pub fn split(position: Coord, input: Direction, outputs: [Direction; 2]) -> Self`<br>`pub fn split3(position: Coord, input: Direction, outputs: [Direction; 3]) -> Self` | 2-way or 3-way split cell. |
| `from_ports` | `pub fn from_ports(position: Coord, ports: [PortState; 4]) -> Result<Self, Error>` | Builds and validates a `Cell` from `[North, East, South, West]` port states; fails with `InvalidCell` if invalid. |
| `ports` | `pub fn ports(self) -> [PortState; 4]` | Exports the 4-side port array. |
| `same_ports` | `pub fn same_ports(self, other: Self) -> bool` | Checks equal position and identical 4-side port sets regardless of internal slot order. |
| `is_merge` / `is_split` | `pub fn is_merge(self) -> bool` / `pub fn is_split(self) -> bool` | Checks whether the cell has `>= 2` inputs or `>= 2` outputs. |

### `LineArm`, `GridLocation`, `JunctionState`

```rust
pub struct LineArm {
    pub position: Coord,
    pub side: Direction,
    pub incoming: bool,
}

pub struct GridLocation {
    pub cell: CellId,
    pub position: Coord,
    pub progress: f64,
}

pub struct JunctionState {
    pub input_cursor: Direction,
    pub output_cursor: Direction,
    pub levels: [u32; 4],
    pub hold: Option<(ItemId, Direction)>,
}
```

- `LineArm`: Directed half-cell centerline arm. An ordinary cell has 1 incoming arm (`incoming = true`, edge midpoint to cell center) and 1 outgoing arm (`incoming = false`, cell center to edge midpoint). Junction centers have zero length.
  - `LineArm::point(self, progress: f64) -> [f64; 2]`: Maps local arm progress `progress ∈ [0.0, 0.5]` to 2D grid coordinates `[x, y]` (cell center at `(coord.x + 0.5, coord.y + 0.5)`).
- `GridLocation`: Cell-level location record (`progress ∈ [0.0, 1.0]`).
- `JunctionState`: Physical-direction junction arbitration state (cursors, priorities, active hold), invariant under path compression or splits.

### Incremental Delta Types

```rust
pub struct CellChange {
    pub position: Coord,
    pub before: Option<Cell>,
    pub after: Option<Cell>,
}

pub struct SourceChange {
    pub position: Coord,
    pub before: bool,
    pub after: bool,
}

pub struct CenterlineDelta {
    pub cells: Vec<CellChange>,
    pub sources: Vec<SourceChange>,
}

pub struct CenterlineChangeSet {
    pub changed_cells: Vec<CellId>,
    pub created_arms: Vec<ArmId>,
    pub removed_arms: Vec<ArmId>,
    pub retired_segments: Vec<SegmentId>,
    pub created_segments: Vec<SegmentId>,
    pub removed_items: usize,
}

pub struct EditWork {
    pub commands: usize,
    pub arms: usize,
    pub splits: usize,
    pub joins: usize,
    pub boundaries: usize,
    pub port_writes: usize,
    pub self_edge_checks: usize,
    pub guards_created: usize,
    pub guards_removed: usize,
    pub map_writes: usize,
    pub map_restored: usize,
    pub map_released: usize,
}
```

- `CellChange` / `SourceChange`: `before` acts as an optimistic precondition checked atomically before applying.
- `CenterlineDelta`: Input diff describing tile and source (infinite box) mutations.
- `CenterlineChangeSet` / `EditWork`: Structural delta and local work metrics returned inside `Frame`.

## Build & Delete Gesture Resolvers

Pure functions evaluated against a read-only world snapshot; no cells outside the trigger set are modified.

### `build`

```rust
pub fn build(
    path: &[Coord],
    facing: Direction,
    cell_at: impl Fn(Coord) -> Option<Cell>,
    source_at: impl Fn(Coord) -> bool,
) -> Result<CenterlineDelta, Error>
```

Resolves a 4-connected player drag polyline `path` (including closed loops where first == last) into a `CenterlineDelta`, inferring inputs/outputs and automatically upgrading traversed existing cells into valid 2/3-way merges or splits based on neighbor ports and sources (never producing illegal 2-in/2-out cells).

| Parameter | Type | Description |
| --- | --- | --- |
| `path` | `&[Coord]` | Contiguous 4-connected coordinates (single-cell click on an existing belt returns an empty delta). |
| `facing` | `Direction` | Default output direction when `path` has a single new cell. |
| `cell_at` | `impl Fn(Coord) -> Option<Cell>` | Read-only belt cell lookup. |
| `source_at` | `impl Fn(Coord) -> bool` | Read-only source/infinite-box lookup. |

- **Returns**: `Ok(CenterlineDelta)`; fails with `OccupiedCell` if overlapping a source, or `InvalidCell` on non-adjacent steps or conflicting directions.

### `delete`

```rust
pub fn delete(
    region: &[Coord],
    cell_at: impl Fn(Coord) -> Option<Cell>,
    source_at: impl Fn(Coord) -> bool,
) -> Result<CenterlineDelta, Error>
```

Deletes all belt cells and sources inside `region` and trims dangling ports on directly adjacent surviving neighbors (downgrading unbalanced merges/splits back to `ordinary` cells preserving their primary direction).

| Parameter | Type | Description |
| --- | --- | --- |
| `region` | `&[Coord]` | Coordinates to erase (duplicates and empty tiles allowed). |
| `cell_at` | `impl Fn(Coord) -> Option<Cell>` | Read-only belt cell lookup. |
| `source_at` | `impl Fn(Coord) -> bool` | Read-only source lookup. |

- **Returns**: `Ok(CenterlineDelta)`; fails with `InvalidCell` on coordinate overflow.

## `Simulator` Centerline & Grid Interface

Re-exported by `grid_adapter` alongside `SegmentId`, `Frame`, `Fault`, `Input`, and `Output` for live 2D editors.

### Construction, Full Rebuild & Inspection

```rust
pub fn new(config: Config) -> Result<Self, Error>
pub fn config(&self) -> Config
pub fn failure(&self) -> Option<&Error>
pub fn stats(&self) -> Stats
pub fn time(&self) -> f64
pub fn active_ids(&self) -> impl Iterator<Item = SegmentId> + '_
pub fn validate(&self) -> Result<(), Error>
pub fn rebuild_centerlines(&mut self, cells: &[Cell], sources: &[Coord]) -> Result<(), Error>
```

| Method | Description |
| --- | --- |
| `new(config)` | Creates an empty simulator; fails with `InvalidConfig` if invalid. |
| `rebuild_centerlines(cells, sources)` | Rebuilds the full centerline network from complete cell and source sets (for initial scene load/import), compressing transparent seams into long segments and binding adjacent source producer/consumer ports. |
| `config` / `stats` / `time` / `failure` / `active_ids` | Reads config, stats, elapsed logical time, halt error, and active `SegmentId` iterator. |
| `validate` | Runs full validation of arm indexes, seam compression, junction spacing, and queue invariants. |

### Incremental Edits & Stepping

```rust
pub fn apply_centerline_delta(
    &mut self,
    delta: CenterlineDelta,
    fault: Option<Fault>,
) -> Result<Frame, Error>

pub fn step_centerline(
    &mut self,
    delta: Option<CenterlineDelta>,
    fault: Option<Fault>,
) -> Result<Frame, Error>
```

| Method | Parameters | Description & Return |
| --- | --- | --- |
| `apply_centerline_delta` | `delta: CenterlineDelta`, `fault: Option<Fault>` | Atomically applies a local centerline diff at the current frame boundary **without advancing time**. Handles local arm split/join, self-edge guards, Route 1 junction half-arm speed sync, and transparent seam re-compression. Pass `None` for `fault` in production. Returns `Ok(Frame)` with `centerline_edit` and `edit_work`. |
| `step_centerline` | `delta: Option<CenterlineDelta>`, `fault: Option<Fault>` | Optionally applies `delta` and advances one simulation tick in a single transaction. Returns `Ok(Frame)`. |

### Seeding, Mid-Belt Insert/Extract & Location

```rust
pub fn seed_grid_items(&mut self, items: &[(Coord, f64)]) -> Result<(), Error>
pub fn seed_arm_items(&mut self, items: &[(LineArm, f64)]) -> Result<(), Error>

pub fn insert_grid_item_at(&mut self, coord: Coord, progress: f64) -> Result<ItemId, Error>
pub fn can_insert_arm_item_at(&self, arm: LineArm, local_progress: f64) -> bool
pub fn insert_arm_item_at(&mut self, arm: LineArm, local_progress: f64) -> Result<ItemId, Error>
pub fn insert_arm_item_at_with_tag(
    &mut self,
    arm: LineArm,
    local_progress: f64,
    tag: ItemTag,
) -> Result<ItemId, Error>

pub fn extract_item_units(&mut self, item: ItemId) -> Result<(SegmentId, u64, ItemTag), Error>
pub fn extract_range_units(
    &mut self,
    seg_id: SegmentId,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<(Vec<(ItemId, u64)>, Work), Error>
pub fn extract_range_units_tagged(
    &mut self,
    seg_id: SegmentId,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<(Vec<(ItemId, u64, ItemTag)>, Work), Error>
```

| Method | Description |
| --- | --- |
| `seed_grid_items` / `seed_arm_items` | Initial bulk seeding on an empty frame-0 world; `seed_grid_items` takes cell progress `[0.0, 1.0]`, while `seed_arm_items` takes explicit half-cell progress `[0.0, 0.5]` (disambiguating junction arms). |
| `insert_grid_item_at` | Inserts a newly allocated `ItemId` at `(coord, progress ∈ [0.0, 1.0])` at a frame boundary. |
| `can_insert_arm_item_at` | Read-only preview check for intra-segment and cross-seam `minimum` spacing at `(arm, local_progress)`. |
| `insert_arm_item_at` / `insert_arm_item_at_with_tag` | Inserts a newly allocated `ItemId` (with optional `ItemTag`) on a specific half-cell arm at `local_progress ∈ [0.0, 0.5]`. |
| `extract_item_units` / `extract_range_units*` | Extracts items by ID or exact unit range `[start_units, end_units)` and releases associated holds. |

### Routing, Speeds & Geometry Queries

```rust
pub fn set_merge_priorities(&mut self, id: SegmentId, levels: &[u32]) -> Result<(), Error>
pub fn set_split_routing(&mut self, id: SegmentId, routing: SplitRouting) -> Result<(), Error>
pub fn split_routing(&self, id: SegmentId) -> Result<SplitRouting, Error>
pub fn set_producer_tag(&mut self, id: SegmentId, slot: usize, tag: ItemTag) -> Result<(), Error>
pub fn producer_tag(&self, id: SegmentId, slot: usize) -> Result<ItemTag, Error>
pub fn set_segment_step_units(&mut self, id: SegmentId, step_units: u64) -> Result<(), Error>
pub fn segment_step_units(&self, id: SegmentId) -> Result<u64, Error>

pub fn line_path(&self, segment: SegmentId) -> Result<&LinePath, Error>
pub fn export_line_path(&self, segment: SegmentId) -> Result<Vec<ArmRecord>, Error>
pub fn arm_id(&self, arm: LineArm) -> Option<ArmId>
pub fn locate_arm(&self, arm: ArmId) -> Result<ArmLocation, Error>
pub fn cell_at(&self, position: Coord) -> Option<(CellId, &Cell)>
pub fn junction_state(&self, cell: CellId) -> Option<JunctionState>
pub fn grid_point(&self, item: ItemId) -> Result<[f64; 2], Error>
pub fn locate(&self, item: ItemId) -> Result<(SegmentId, f64), Error>
pub fn locate_units(&self, item: ItemId) -> Result<(SegmentId, u64), Error>
pub fn item_tag(&self, item: ItemId) -> Result<ItemTag, Error>
```

| Method Group | Description |
| --- | --- |
| `set_segment_step_units` | Updates segment speed and automatically runs **Route 1 junction half-arm speed sync** (splitting and syncing adjacent merge incoming arms or split outgoing arms to match the faster side), followed by transparent seam re-compression. |
| `set_merge_priorities` / `set_split_routing` / `set_producer_tag` | Same semantics as `api::Network`, operating directly on `SegmentId`. |
| `line_path` / `export_line_path` / `arm_id` / `locate_arm` | Inspects half-cell arm sequences or locates a `LineArm` in `O(log A)`. |
| `grid_point` / `locate` / `locate_units` / `item_tag` | Maps active items directly to 2D grid coordinates `[x, y]`, segment offsets, or tags. |
| `cell_at` / `junction_state` | Queries grid cells by coordinate or compression-independent junction state by `CellId`. |
