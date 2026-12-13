# conveyor-belt-engine

`conveyor-belt-engine` is a single-threaded, deterministic conveyor belt simulation engine written in Rust, inspired by factory-building and automation games such as Factorio. It uses fixed-point integers to represent item positions continuously along conveyor belts.

Built for factory games and logistics network simulation, it exposes a game-engine-agnostic `api` module (item transport along conveyor centerlines plus topology creation and editing) alongside a 2D four-connected `grid_adapter` module ready for tile-based worlds.

Internally, small-block AVL compressed queues and `i64` fixed-point units maintain exact item spacing and continuous-time scheduling across millions of items, supporting per-segment belt speeds, mid-belt insertion and extraction, 2-way and 3-way merges and splits, local edits without global rebuilds, and binary scene snapshots.

## Installation

```toml
[dependencies]
rust_conveyor = { git = "https://github.com/lightmain/conveyor-belt-engine.git" }
```

> The Cargo crate name is currently `rust_conveyor`, so Rust import paths are `rust_conveyor::api` and `rust_conveyor::grid_adapter`.

## Documentation Index

| Section | Coverage |
| --- | --- |
| [Types, Config & Errors](/api/types-and-config) | `Config`, `Error`, constants, `ItemId`, `ItemTag`, port policies, `SplitRouting`, `Stats`, `Event`, `Tick` |
| [Network & Segment Topology](/api/network-topology) | `Network` lifecycle, metadata queries, segment creation/removal, port connect/disconnect, split and join |
| [Weighted Paths](/api/weighted-paths) | `PieceId`, `PieceSpec`, `add_path*`, piece lookup, piece-boundary split/join, piece-local insert/extract |
| [Devices, Mid-Belt & Routing](/api/exchange-and-routing) | Producers/consumers, port batch exchange, mid-belt insert/extract by position/ID/range, merge priorities, split routing, per-segment speed |
| [Stepping, Sampling & Snapshots](/api/simulation-and-snapshot) | Fixed-step `tick`, item lookup, entry route tracking, interval counting & paged sampling, `RCNV v3` snapshots |
| [2D Grid Adapter (grid_adapter)](/api/grid-adapter) | `Coord`, `Direction`, `Cell`, `LineArm`, `build` / `delete`, `CenterlineDelta`, and `Simulator` grid/centerline APIs |
| [Technical Principles & Benchmarks](/principles-and-benchmarks) | Small-block AVL queue, fixed-point units & rounding contract, continuous-time single-frame planning, junction speed sync & routing semantics, same-machine benchmarks |

## Module Boundaries

- **`rust_conveyor::api`**: Centerline simulation layer. Callers hold only stable external identities (`SegmentKey`, `PieceId`, `ItemId`). All edits happen at frame boundaries; invalid inputs are rejected atomically before commit, and internal invariant failures transition the instance into the `Stopped` state.
- **`rust_conveyor::grid_adapter`**: 2D grid adapter layer. Callers can either map half-cell `LineArm` sequences to `api::Network` weighted paths via `arm_pieces`, or drive incremental local topology edits directly through `Simulator` and `CenterlineDelta`.
