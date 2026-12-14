use rust_conveyor::grid_adapter::{
    self, Cell, CellChange, CenterlineDelta, Config, Coord, Direction, Error, Frame, ItemId,
    ItemTag, LineArm, PortState, RatioMode, SegmentId, Simulator, SlotFilter, SourceChange,
    SplitRouting,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use web_time::Instant;

pub const DEFAULT_SCENE: usize = 10;
pub const SCENES: [&str; 11] = [
    "长传送带",
    "简单环",
    "带输入的环",
    "8 字环",
    "塞满的环",
    "仅一件空隙的环",
    "2 → 2 分流合并",
    "三入一出",
    "一入三出",
    "空白世界",
    "分合综合",
];
pub const SCENES_EN: [&str; 11] = [
    "Long Belt",
    "Simple Loop",
    "Fed Loop",
    "Figure-8 Loop",
    "Full Loop",
    "Single-Gap Loop",
    "2 → 2 Split & Merge",
    "3-to-1 Merge",
    "1-to-3 Split",
    "Empty World",
    "Junction Showcase",
];
pub const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tile {
    /// Legacy import only. Published worlds always use explicit ports.
    Belt {
        facing: Direction,
        input: Direction,
        branches: Vec<Direction>,
    },
    Ports {
        ports: [PortState; 4],
    },
    Source,
}
impl Tile {
    pub fn from_cell(cell: Cell) -> Self {
        Self::Ports {
            ports: cell.ports(),
        }
    }
    pub fn cell(&self, p: Coord) -> Result<Option<Cell>, String> {
        match self {
            Self::Source => Ok(None),
            Self::Ports { ports } => Cell::from_ports(p, *ports)
                .map(Some)
                .map_err(|e| e.to_string()),
            Self::Belt {
                facing,
                input,
                branches,
            } => {
                if branches.len() > 2 {
                    return Err("同一格最多三个出口".into());
                }
                let mut cell = Cell::ordinary(p, *input, *facing);
                for (i, &d) in branches.iter().enumerate() {
                    cell.outputs[i + 1] = Some(d);
                }
                let canonical = Cell::from_ports(p, cell.ports()).map_err(|e| e.to_string())?;
                if canonical.inputs.into_iter().flatten().count() != 1
                    || canonical.outputs.into_iter().flatten().count() != branches.len() + 1
                {
                    return Err("无效的传送带端口".into());
                }
                Ok(Some(canonical))
            }
        }
    }
}
pub type World = BTreeMap<Coord, Tile>;
pub type TilePatch = BTreeMap<Coord, Option<Tile>>;
#[derive(Clone, Copy, Debug, Default)]
pub struct EditTiming {
    pub prepare_ns: u64,
    pub core_ns: u64,
    pub publish_ns: u64,
    pub total_ns: u64,
}

/// Headless measurement of the production patch, publication and recorder.
/// Initial construction and CSV formatting are outside the samples.
pub fn benchmark_centerline_edits() {
    println!(
        "kind,B,prepare_ns,core_ns,publish_ns,total_ns,changed_coords,arms,removed_items,splits,joins,map_writes"
    );
    for power in 10..=16 {
        let n = 1 << power;
        let mut model = Model::new(9).unwrap();
        let path: Vec<_> = (0..n).map(|x| coord(x, 0)).collect();
        model
            .apply_patch(draw_patch(&model.world, &path, Direction::East))
            .unwrap();
        let p = coord(n / 2, 0);
        let tile = model.world[&p].clone();
        model
            .seed_items(&[(p, 0.25), (p, 0.75), (coord(0, 0), 0.5)])
            .unwrap();
        for _ in 0..5 {
            for remove in [true, false] {
                model
                    .apply_patch([(p, (!remove).then(|| tile.clone()))].into())
                    .unwrap();
                let t = model.edit_timing;
                let f = model.sim.last_attempt().unwrap();
                println!(
                    "{},{n},{},{},{},{},{},{},{},{},{},{}",
                    if remove { "delete" } else { "create" },
                    t.prepare_ns,
                    t.core_ns,
                    t.publish_ns,
                    t.total_ns,
                    model.last_patch_work,
                    f.edit_work.arms,
                    f.centerline_edit.as_ref().unwrap().removed_items,
                    f.edit_work.splits,
                    f.edit_work.joins,
                    f.edit_work.map_writes
                );
            }
        }
        for split in [true, false] {
            let cell = if split {
                Cell::split(p, Direction::West, [Direction::East, Direction::North])
            } else {
                Cell::ordinary(p, Direction::West, Direction::East)
            };
            model
                .apply_patch([(p, Some(Tile::from_cell(cell)))].into())
                .unwrap();
            let t = model.edit_timing;
            let f = model.sim.last_attempt().unwrap();
            println!(
                "{},{n},{},{},{},{},{},{},{},{},{},{}",
                if split { "split" } else { "ordinary" },
                t.prepare_ns,
                t.core_ns,
                t.publish_ns,
                t.total_ns,
                model.last_patch_work,
                f.edit_work.arms,
                f.centerline_edit.as_ref().unwrap().removed_items,
                f.edit_work.splits,
                f.edit_work.joins,
                f.edit_work.map_writes
            );
        }
        model.validate_layout().unwrap();
    }
}
fn nanos(start: Instant) -> u64 {
    start.elapsed().as_nanos().min(u64::MAX as u128) as u64
}

pub fn coord(x: i32, y: i32) -> Coord {
    Coord { x, y }
}
pub fn neighbor(p: Coord, d: Direction) -> Coord {
    p.neighbor(d).expect("bounded editor coordinates")
}
pub fn direction(a: Coord, b: Coord) -> Direction {
    match (b.x - a.x, b.y - a.y) {
        (1, 0) => Direction::East,
        (-1, 0) => Direction::West,
        (0, 1) => Direction::South,
        (0, -1) => Direction::North,
        _ => panic!("route must be four-connected"),
    }
}
pub fn vector(d: Direction) -> [f32; 2] {
    match d {
        Direction::North => [0.0, -1.0],
        Direction::East => [1.0, 0.0],
        Direction::South => [0.0, 1.0],
        Direction::West => [-1.0, 0.0],
    }
}
pub fn route(start: Coord, end: Coord, vertical_first: bool) -> Vec<Coord> {
    let mut result = vec![start];
    let mut p = start;
    for vertical in [vertical_first, !vertical_first] {
        while if vertical { p.y != end.y } else { p.x != end.x } {
            if result.len() >= 4096 {
                return result;
            }
            if vertical {
                p.y += (end.y - p.y).signum();
            } else {
                p.x += (end.x - p.x).signum();
            }
            result.push(p);
        }
    }
    result
}

/// Legacy preset/fixture construction, converted once at explicit import.
pub(crate) fn draw_belts(world: &mut World, path: &[Coord], facing: Direction) {
    let patch = legacy_draw_patch(world, path, facing);
    for (p, tile) in patch {
        world.insert(p, tile.unwrap());
    }
}
fn legacy_draw_patch(world: &World, path: &[Coord], facing: Direction) -> TilePatch {
    let mut patch = TilePatch::new();
    for (i, &p) in path.iter().enumerate() {
        let next = path.get(i + 1).map(|&n| direction(p, n));
        let input = if i > 0 {
            direction(p, path[i - 1])
        } else {
            next.unwrap_or(facing).opposite()
        };
        let mut tile = patch
            .get(&p)
            .cloned()
            .unwrap_or_else(|| world.get(&p).cloned());
        match &mut tile {
            Some(Tile::Source) => {}
            Some(Tile::Belt {
                facing, branches, ..
            }) => {
                if let Some(d) = next
                    && d != *facing
                    && !branches.contains(&d)
                {
                    branches.push(d);
                }
            }
            Some(Tile::Ports { ports }) => {
                if let Some(d) = next {
                    ports[d as usize] = PortState::Output;
                }
                ports[input as usize] = PortState::Input;
            }
            None => {
                let end_facing = if i > 0 {
                    direction(path[i - 1], p)
                } else {
                    facing
                };
                tile = Some(Tile::Belt {
                    facing: next.unwrap_or(end_facing),
                    input,
                    branches: vec![],
                });
            }
        }
        if tile.as_ref() != world.get(&p) {
            patch.insert(p, tile);
        }
    }
    patch
}
pub fn build_patch(world: &World, path: &[Coord], facing: Direction) -> Result<TilePatch, String> {
    let delta = grid_adapter::build(
        path,
        facing,
        |p| world.get(&p).and_then(|t| t.cell(p).ok().flatten()),
        |p| matches!(world.get(&p), Some(Tile::Source)),
    )
    .map_err(|e| format!("建造未应用：{e}"))?;
    Ok(delta_patch(delta))
}
// Convenience for fixtures whose paths are known to be valid.
pub fn draw_patch(world: &World, path: &[Coord], facing: Direction) -> TilePatch {
    build_patch(world, path, facing).expect("valid fixture route")
}
fn delta_patch(delta: CenterlineDelta) -> TilePatch {
    delta
        .cells
        .into_iter()
        .map(|c| (c.position, c.after.map(Tile::from_cell)))
        .chain(
            delta
                .sources
                .into_iter()
                .map(|s| (s.position, s.after.then_some(Tile::Source))),
        )
        .collect()
}
pub fn rectangle(a: Coord, b: Coord) -> Result<Vec<Coord>, String> {
    let width = a.x.abs_diff(b.x) as u64 + 1;
    let height = a.y.abs_diff(b.y) as u64 + 1;
    if width * height > 65536 {
        return Err("删除区域最多 65536 格".into());
    }
    Ok((a.y.min(b.y)..=a.y.max(b.y))
        .flat_map(|y| (a.x.min(b.x)..=a.x.max(b.x)).map(move |x| coord(x, y)))
        .collect())
}
fn overlaid<'a>(world: &'a World, patch: &'a TilePatch, p: &Coord) -> Option<&'a Tile> {
    patch.get(p).map_or_else(|| world.get(p), Option::as_ref)
}
/// Explicit legacy-layout import. It is never invoked by player operations.
pub(crate) fn migrate_legacy_world(mut world: World) -> Result<World, String> {
    let occupied: BTreeSet<_> = world.keys().copied().collect();
    for (&p, tile) in &mut world {
        if let Tile::Belt { branches, .. } = tile {
            branches.retain(|&d| occupied.contains(&neighbor(p, d)));
        }
    }
    let mut result = World::new();
    for (&p, tile) in &world {
        result.insert(
            p,
            match tile {
                Tile::Source => Tile::Source,
                _ => Tile::from_cell(derive_cell(&world, &TilePatch::new(), p)?.ok_or("缺失格子")?),
            },
        );
    }
    Ok(result)
}
fn derive_cell(world: &World, patch: &TilePatch, p: Coord) -> Result<Option<Cell>, String> {
    if let Some(tile @ Tile::Ports { .. }) = overlaid(world, patch, &p) {
        return tile.cell(p);
    }
    let Some(Tile::Belt {
        facing,
        input,
        branches,
    }) = overlaid(world, patch, &p)
    else {
        return Ok(None);
    };
    let mut outputs = vec![*facing];
    outputs.extend(branches);
    if outputs.len() > 3 {
        return Err("同一格最多三个出口".into());
    }
    let mut inputs = Vec::new();
    for d in SIDES {
        if outputs.contains(&d) {
            continue;
        }
        match overlaid(world, patch, &neighbor(p, d)) {
            Some(Tile::Source) => inputs.push(d),
            Some(Tile::Belt {
                facing, branches, ..
            }) if *facing == d.opposite() || branches.contains(&d.opposite()) => inputs.push(d),
            Some(Tile::Ports { ports }) if ports[d.opposite() as usize] == PortState::Output => {
                inputs.push(d)
            }
            _ => {}
        }
    }
    if inputs.is_empty() {
        inputs.push(if !outputs.contains(input) {
            *input
        } else {
            *SIDES
                .iter()
                .find(|d| !outputs.contains(d))
                .ok_or("同一格最多三个出口")?
        });
    } else if let Some(i) = inputs.iter().position(|d| d == input) {
        inputs.swap(0, i);
    }
    if inputs.len() > 1 && outputs.len() > 1 {
        return Err(format!(
            "({}, {}) 同时多入多出；请把汇入和分流放在相邻两格",
            p.x, p.y
        ));
    }
    let mut cell = Cell::ordinary(p, inputs[0], outputs[0]);
    for (i, &d) in inputs.iter().enumerate() {
        cell.inputs[i] = Some(d);
    }
    for (i, &d) in outputs.iter().enumerate() {
        cell.outputs[i] = Some(d);
    }
    Ok(Some(cell))
}

pub const FLOW_HISTORY_MAX_FRAMES: usize = 300;

#[derive(Clone, Copy, Debug)]
pub struct FlowProbe {
    pub arm: LineArm,
    pub local_progress: f64,
    pub world_point: [f64; 2],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FlowMetrics {
    pub entered: u64,
    pub exited: u64,
    pub window_frames: usize,
    pub entered_per_sec: f64,
    pub exited_per_sec: f64,
    pub capacity_per_sec: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProbeFlowMetrics {
    pub crossings: u64,
    pub window_frames: usize,
    pub items_per_sec: f64,
    pub capacity_per_sec: f64,
}

#[derive(Default)]
struct FrameFlowRecord {
    /// `(segment, entered_delta, exited_delta)` for segments touched in this tick.
    segment_events: Vec<(SegmentId, u32, u32)>,
    /// Number of items crossing the active `FlowProbe` during this tick.
    probe_crossings: u32,
}

#[derive(Default)]
struct FlowTracker {
    frames: VecDeque<FrameFlowRecord>,
    probe: Option<FlowProbe>,
    probe_window_frames: usize,
}

impl FlowTracker {
    fn clear(&mut self) {
        self.frames.clear();
        self.probe_window_frames = 0;
    }
    fn set_probe(&mut self, probe: Option<FlowProbe>) {
        self.probe = probe;
        self.probe_window_frames = 0;
        for f in &mut self.frames {
            f.probe_crossings = 0;
        }
    }
    fn record_frame(&mut self, frame: &Frame, probe_crossings: u32) {
        let mut counts: BTreeMap<SegmentId, (u32, u32)> = BTreeMap::new();
        for t in &frame.transfers {
            counts.entry(t.source).or_default().1 += 1;
            counts.entry(t.target).or_default().0 += 1;
        }
        for e in &frame.exchanges {
            let entry = counts.entry(e.segment).or_default();
            if e.produced {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
        }
        let segment_events = counts
            .into_iter()
            .map(|(seg, (en, ex))| (seg, en, ex))
            .collect();
        if self.frames.len() >= FLOW_HISTORY_MAX_FRAMES {
            self.frames.pop_front();
        }
        self.frames.push_back(FrameFlowRecord {
            segment_events,
            probe_crossings,
        });
        if self.probe.is_some() {
            self.probe_window_frames = (self.probe_window_frames + 1).min(FLOW_HISTORY_MAX_FRAMES);
        }
    }
}

pub struct Model {
    pub sim: Simulator,
    pub world: World,
    pub cells: BTreeMap<Coord, Cell>,
    pub recorder: Option<crate::diagnostics::Recorder>,
    pub last_patch_work: usize,
    pub edit_timing: EditTiming,
    flow: FlowTracker,
}
impl Model {
    pub fn new(scene: usize) -> Result<Self, String> {
        let mut world = World::new();
        let mut add = |points: &[(i32, i32)]| {
            let mut path = Vec::new();
            for pair in points.windows(2) {
                let part = route(
                    coord(pair[0].0, pair[0].1),
                    coord(pair[1].0, pair[1].1),
                    false,
                );
                if !path.is_empty() {
                    path.pop();
                }
                path.extend(part);
            }
            let last_facing = direction(path[path.len() - 2], *path.last().unwrap());
            draw_belts(&mut world, &path, last_facing);
        };
        match scene {
            0 => {
                add(&[(0, 0), (21, 0)]);
                world.insert(coord(-1, 0), Tile::Source);
                world.insert(coord(22, 0), Tile::Source);
            }
            1 | 2 | 4 | 5 => {
                add(&[(0, 0), (9, 0), (9, 5), (0, 5), (0, 0)]);
                if scene == 2 {
                    add(&[(-5, 2), (0, 2)]);
                    world.insert(coord(-6, 2), Tile::Source);
                }
            }
            3 => {
                add(&[(0, 1), (-6, 1), (-6, -4), (-1, -4), (-1, 0), (0, 0), (0, 1)]);
                add(&[(0, 1), (6, 1), (6, -4), (1, -4), (1, 0), (0, 0)]);
            }
            6 => {
                add(&[(-6, 0), (7, 0)]);
                add(&[(0, -4), (0, 0)]);
                add(&[(1, 0), (1, 4)]);
                for p in [(-7, 0), (0, -5), (8, 0), (1, 5)] {
                    world.insert(coord(p.0, p.1), Tile::Source);
                }
            }
            7 => {
                add(&[(-5, 0), (5, 0)]);
                add(&[(0, -4), (0, 0)]);
                add(&[(0, 4), (0, 0)]);
                for p in [(-6, 0), (0, -5), (0, 5), (6, 0)] {
                    world.insert(coord(p.0, p.1), Tile::Source);
                }
            }
            8 => {
                add(&[(-5, 0), (5, 0)]);
                add(&[(0, 0), (0, -4)]);
                add(&[(0, 0), (0, 4)]);
                for p in [(-6, 0), (0, -5), (0, 5), (6, 0)] {
                    world.insert(coord(p.0, p.1), Tile::Source);
                }
            }
            9 => {}
            10 => {
                // Row 1 (y ∈ [-12..-6]): 跨速合并与分流满载区
                // A: 1x + 1x -> 2x 合并 + 合并优先级 (T0 西 + T1 北 -> 2x 东)
                add(&[(-14, -9), (-8, -9)]);
                add(&[(-11, -11), (-11, -9)]);

                // B: 3x -> 2x + 1x 异速轮询满载分流 (T2)
                add(&[(-3, -9), (3, -9)]);
                add(&[(0, -9), (0, -7)]);

                // C: 1x + 1x + 1x -> 3x 三入一出满载合并 (T0/T1/T2)
                add(&[(8, -9), (14, -9)]);
                add(&[(11, -11), (11, -9)]);
                add(&[(11, -7), (11, -9)]);

                // Row 2 (y ∈ [-3..3]): 分流器路由策略与多物品分拣区
                // D: 三入混料(T1/T2/T3) -> 3x 主干 -> 严格标签过滤分拣 (东T1 / 北T2 / 南T3)
                add(&[(-15, 0), (-8, 0)]);
                add(&[(-14, -2), (-14, 0)]);
                add(&[(-14, 2), (-14, 0)]);
                add(&[(-10, 0), (-10, -2)]);
                add(&[(-10, 0), (-10, 2)]);

                // E1: 2x -> 比例分流 3:1 (WorkConserving, T0)
                add(&[(-3, -3), (3, -3)]);
                add(&[(0, -3), (0, -1), (2, -1)]);

                // E2: 2x -> 优先级分流溢出 (高优先东口 0.5x 满后溢出至低优先南口 2x, T3)
                add(&[(-3, 1), (3, 1)]);
                add(&[(0, 1), (0, 3), (2, 3)]);

                // F: 2->2 优先合并 + 严格配比 2:1 (Strict)
                add(&[(8, 0), (14, 0)]);
                add(&[(10, -2), (10, 0)]);
                add(&[(11, 0), (11, 2)]);

                // Row 3 (y ∈ [6..12]): 复杂环路与混合带速闭环区
                // G: 异速 8 字环 (右环 0.5x 高优先，左环 3x 溢出回流，中心 2x)
                add(&[
                    (-11, 10),
                    (-15, 10),
                    (-15, 7),
                    (-12, 7),
                    (-12, 9),
                    (-11, 9),
                    (-11, 10),
                ]);
                add(&[(-11, 10), (-7, 10), (-7, 7), (-10, 7), (-10, 9), (-11, 9)]);

                // H: 2x 循环环 + 优先自循环补料 (T1) + 定向过滤排出 T1 (T0/T2/T3 永久循环)
                add(&[(-2, 7), (2, 7), (2, 11), (-2, 11), (-2, 7)]);
                add(&[(-4, 9), (-2, 9)]);
                add(&[(2, 9), (4, 9)]);

                // I: 嵌套回流缓冲环 (2x) + 暂停态高优先旁路 (0x -> 可手动切速恢复)
                add(&[(8, 9), (14, 9)]);
                add(&[(12, 9), (12, 6), (9, 6), (9, 9)]);
                add(&[(11, 9), (11, 11), (14, 11)]);

                // 所有区域的无限源（供料源 & 吸收源）
                for &(x, y) in &[
                    // A
                    (-15, -9),
                    (-11, -12),
                    (-7, -9),
                    // B
                    (-4, -9),
                    (4, -9),
                    (0, -6),
                    // C
                    (7, -9),
                    (11, -12),
                    (11, -6),
                    (15, -9),
                    // D
                    (-16, 0),
                    (-14, -3),
                    (-14, 3),
                    (-10, -3),
                    (-10, 3),
                    (-7, 0),
                    // E1
                    (-4, -3),
                    (4, -3),
                    (3, -1),
                    // E2
                    (-4, 1),
                    (4, 1),
                    (3, 3),
                    // F
                    (7, 0),
                    (10, -3),
                    (15, 0),
                    (11, 3),
                    // H
                    (-5, 9),
                    (5, 9),
                    // I
                    (7, 9),
                    (15, 9),
                    (15, 11),
                ] {
                    world.insert(coord(x, y), Tile::Source);
                }
            }
            _ => return Err("未知预设".into()),
        }
        let mut model = Self {
            sim: Simulator::new(Config::default()).map_err(|e| e.to_string())?,
            world: World::new(),
            cells: BTreeMap::new(),
            recorder: None,
            last_patch_work: 0,
            edit_timing: EditTiming::default(),
            flow: FlowTracker::default(),
        };
        model.initialize(world)?;
        if scene == 10 {
            model.configure_showcase_scene()?;
        } else {
            let mut seeds = Vec::new();
            for (i, &p) in model.cells.keys().enumerate() {
                if scene == 4 || scene == 5 {
                    for progress in [0.125, 0.375, 0.625, 0.875] {
                        if scene == 5 && i == 0 && progress == 0.125 {
                            continue;
                        }
                        seeds.push((p, progress));
                    }
                } else if i % 3 == 0 {
                    seeds.push((p, 0.5));
                }
            }
            model
                .sim
                .seed_grid_items(&seeds)
                .map_err(|e| e.to_string())?;
        }
        model.recorder = Some(crate::diagnostics::Recorder::new(scene));
        Ok(model)
    }

    fn configure_showcase_scene(&mut self) -> Result<(), String> {
        use Direction as D;
        const HALF_X: u64 = 32_000;
        const ONE_X: u64 = 64_000;
        const TWO_X: u64 = 128_000;
        const THREE_X: u64 = 192_000;

        let merge_levels = |model: &Model, p: Coord, by_dir: &[(D, u32)]| -> Vec<u32> {
            let cell = model.cells[&p];
            cell.inputs
                .into_iter()
                .flatten()
                .map(|dir| {
                    by_dir
                        .iter()
                        .find_map(|&(d, lvl)| (d == dir).then_some(lvl))
                        .unwrap_or(0)
                })
                .collect()
        };
        let split_values = |model: &Model, p: Coord, by_dir: &[(D, u32)]| -> [u32; 3] {
            let cell = model.cells[&p];
            let mut out = [0u32; 3];
            for (slot, dir) in cell.outputs.into_iter().flatten().enumerate() {
                out[slot] = by_dir
                    .iter()
                    .find_map(|&(d, v)| (d == dir).then_some(v))
                    .unwrap_or(0);
            }
            out
        };
        let split_filters =
            |model: &Model, p: Coord, by_dir: &[(D, SlotFilter)]| -> [SlotFilter; 3] {
                let cell = model.cells[&p];
                let mut out = [SlotFilter::Any; 3];
                for (slot, dir) in cell.outputs.into_iter().flatten().enumerate() {
                    out[slot] = by_dir
                        .iter()
                        .find_map(|&(d, f)| (d == dir).then_some(f))
                        .unwrap_or(SlotFilter::Any);
                }
                out
            };

        // A: 1x + 1x -> 2x, 北优先于西, T0/T1
        self.set_source_tag(coord(-15, -9), ItemTag(0))?;
        self.set_source_tag(coord(-11, -12), ItemTag(1))?;
        self.set_segment_step(coord(-11, -9), TWO_X)?;
        let levels = merge_levels(self, coord(-11, -9), &[(D::North, 2), (D::West, 1)]);
        self.set_merge_priorities(coord(-11, -9), &levels)?;

        // B: 3x -> 2x + 1x (RoundRobin, T2)
        self.set_source_tag(coord(-4, -9), ItemTag(2))?;
        self.set_segment_step(coord(-2, -9), THREE_X)?;
        self.set_segment_step(coord(2, -9), TWO_X)?;
        self.set_segment_step(coord(0, -7), ONE_X)?;

        // C: 1x + 1x + 1x -> 3x (T0/T1/T2)
        self.set_source_tag(coord(7, -9), ItemTag(0))?;
        self.set_source_tag(coord(11, -12), ItemTag(1))?;
        self.set_source_tag(coord(11, -6), ItemTag(2))?;
        self.set_segment_step(coord(11, -9), THREE_X)?;

        // D: T1/T2/T3 三入汇流 3x -> 严格标签过滤分拣 (东T1 / 北T2 / 南T3)
        self.set_source_tag(coord(-16, 0), ItemTag(1))?;
        self.set_source_tag(coord(-14, -3), ItemTag(2))?;
        self.set_source_tag(coord(-14, 3), ItemTag(3))?;
        self.set_segment_step(coord(-14, 0), THREE_X)?;
        let filters = split_filters(
            self,
            coord(-10, 0),
            &[
                (D::East, SlotFilter::Only(ItemTag(1))),
                (D::North, SlotFilter::Only(ItemTag(2))),
                (D::South, SlotFilter::Only(ItemTag(3))),
            ],
        );
        self.set_split_routing(
            coord(-10, 0),
            SplitRouting::Filter {
                filters,
                strict: true,
            },
        )?;

        // E1: 2x -> 比例分流 3:1 (东=3, 南=1, WorkConserving)
        self.set_source_tag(coord(-4, -3), ItemTag(0))?;
        self.set_segment_step(coord(-2, -3), TWO_X)?;
        self.set_segment_step(coord(2, -3), TWO_X)?;
        self.set_segment_step(coord(0, -1), ONE_X)?;
        let weights = split_values(self, coord(0, -3), &[(D::East, 3), (D::South, 1)]);
        self.set_split_routing(
            coord(0, -3),
            SplitRouting::Ratio {
                weights,
                mode: RatioMode::WorkConserving,
            },
        )?;

        // E2: 2x -> 优先级分流溢出 (东高优先 0.5x, 南低优先 2x)
        self.set_source_tag(coord(-4, 1), ItemTag(3))?;
        self.set_segment_step(coord(-2, 1), TWO_X)?;
        self.set_segment_step(coord(2, 1), HALF_X)?;
        self.set_segment_step(coord(0, 3), TWO_X)?;
        let prio = split_values(self, coord(0, 1), &[(D::East, 2), (D::South, 1)]);
        self.set_split_routing(coord(0, 1), SplitRouting::Priority { levels: prio })?;

        // F: 2->2 优先合并 (北 2x T1 > 西 1x T0) + 严格配比 2:1 (Strict)
        self.set_source_tag(coord(7, 0), ItemTag(0))?;
        self.set_source_tag(coord(10, -3), ItemTag(1))?;
        self.set_segment_step(coord(10, -2), TWO_X)?;
        self.set_segment_step(coord(10, 0), TWO_X)?;
        let levels = merge_levels(self, coord(10, 0), &[(D::North, 2), (D::West, 1)]);
        self.set_merge_priorities(coord(10, 0), &levels)?;
        let weights = split_values(self, coord(11, 0), &[(D::East, 2), (D::South, 1)]);
        self.set_split_routing(
            coord(11, 0),
            SplitRouting::Ratio {
                weights,
                mode: RatioMode::Strict,
            },
        )?;

        // G: 异速 8 字环 (中心 2x, 左环 3x, 右环 0.5x; 优先右环, 溢出左环)
        self.set_segment_step(coord(-11, 9), TWO_X)?;
        self.set_segment_step(coord(-14, 7), THREE_X)?;
        self.set_segment_step(coord(-8, 7), HALF_X)?;
        let prio = split_values(self, coord(-11, 10), &[(D::East, 2), (D::West, 1)]);
        self.set_split_routing(coord(-11, 10), SplitRouting::Priority { levels: prio })?;
        for (i, &(x, y, side, incoming)) in [
            (-15, 10, D::North, false),
            (-15, 8, D::North, false),
            (-13, 7, D::East, false),
            (-12, 8, D::South, false),
            (-9, 10, D::East, false),
            (-7, 9, D::North, false),
            (-8, 7, D::West, false),
            (-10, 8, D::South, false),
        ]
        .iter()
        .enumerate()
        {
            let arm = LineArm {
                position: coord(x, y),
                side,
                incoming,
            };
            self.insert_mid_belt_tagged(arm, 0.25, ItemTag((i % 4) as u32))?;
        }

        // H: 2x 循环环 + 自循环优先合并 + 过滤排出 T1 (T0/T2/T3 永久循环)
        self.set_source_tag(coord(-5, 9), ItemTag(1))?;
        self.set_segment_step(coord(0, 7), TWO_X)?;
        self.set_segment_step(coord(0, 11), TWO_X)?;
        let levels = merge_levels(self, coord(-2, 9), &[(D::South, 2), (D::West, 1)]);
        self.set_merge_priorities(coord(-2, 9), &levels)?;
        let filters = split_filters(
            self,
            coord(2, 9),
            &[
                (D::East, SlotFilter::Only(ItemTag(1))),
                (D::South, SlotFilter::Any),
            ],
        );
        self.set_split_routing(
            coord(2, 9),
            SplitRouting::Filter {
                filters,
                strict: true,
            },
        )?;
        for &(x, y, side, tag) in &[
            (-1, 7, D::East, 0u32),
            (1, 7, D::East, 2),
            (2, 8, D::South, 3),
            (1, 11, D::West, 0),
            (-1, 11, D::West, 2),
            (-2, 10, D::North, 3),
        ] {
            let arm = LineArm {
                position: coord(x, y),
                side,
                incoming: false,
            };
            self.insert_mid_belt_tagged(arm, 0.25, ItemTag(tag))?;
        }

        // I: 嵌套双速回流缓冲环 (2x) + 暂停态高优先旁路 (0x)
        self.set_source_tag(coord(7, 9), ItemTag(0))?;
        self.set_segment_step(coord(9, 9), TWO_X)?;
        self.set_segment_step(coord(11, 9), TWO_X)?;
        self.set_segment_step(coord(12, 9), TWO_X)?;
        self.set_segment_step(coord(13, 9), TWO_X)?;
        self.set_segment_step(coord(10, 6), TWO_X)?;
        self.set_segment_step(coord(12, 11), 0)?; // 暂停态：可手动切到 1x/2x 恢复分流
        let levels = merge_levels(self, coord(9, 9), &[(D::North, 2), (D::West, 1)]);
        self.set_merge_priorities(coord(9, 9), &levels)?;
        let prio = split_values(self, coord(11, 9), &[(D::South, 2), (D::East, 1)]);
        self.set_split_routing(coord(11, 9), SplitRouting::Priority { levels: prio })?;

        Ok(())
    }

    /// Explicit full input for small-world reference tests only.
    #[cfg(test)]
    pub fn apply_world(&mut self, world: World) -> Result<(), String> {
        let world = migrate_legacy_world(world)?;
        let keys: BTreeSet<_> = self.world.keys().chain(world.keys()).copied().collect();
        let patch = keys
            .into_iter()
            .filter(|p| self.world.get(p) != world.get(p))
            .map(|p| (p, world.get(&p).cloned()))
            .collect();
        self.apply_patch(patch)
    }
    pub fn plan_build(&self, path: &[Coord], facing: Direction) -> Result<TilePatch, String> {
        let delta = grid_adapter::build(
            path,
            facing,
            |p| self.sim.cell_at(p).map(|(_, c)| *c),
            |p| matches!(self.world.get(&p), Some(Tile::Source)),
        )
        .map_err(|e| format!("建造未应用：{e}"))?;
        Ok(delta_patch(delta))
    }
    pub fn plan_delete(&self, region: &[Coord]) -> Result<TilePatch, String> {
        let delta = grid_adapter::delete(
            region,
            |p| self.sim.cell_at(p).map(|(_, c)| *c),
            |p| matches!(self.world.get(&p), Some(Tile::Source)),
        )
        .map_err(|e| format!("删除未应用：{e}"))?;
        Ok(delta_patch(delta))
    }
    pub fn build(&mut self, path: &[Coord], facing: Direction) -> Result<(), String> {
        self.apply_intent(crate::diagnostics::EditIntent::Build {
            path: path.iter().map(|p| [p.x, p.y]).collect(),
            facing: facing as usize,
        })
    }
    pub fn erase(&mut self, region: &[Coord]) -> Result<(), String> {
        self.apply_intent(crate::diagnostics::EditIntent::Delete {
            region: region.iter().map(|p| [p.x, p.y]).collect(),
        })
    }
    pub fn intent_patch(
        &self,
        intent: &crate::diagnostics::EditIntent,
    ) -> Result<TilePatch, String> {
        use crate::diagnostics::EditIntent;
        match intent {
            EditIntent::Build { path, facing } => self.plan_build(
                &path.iter().map(|p| coord(p[0], p[1])).collect::<Vec<_>>(),
                *SIDES.get(*facing).ok_or("无效方向编号")?,
            ),
            EditIntent::Delete { region } => {
                self.plan_delete(&region.iter().map(|p| coord(p[0], p[1])).collect::<Vec<_>>())
            }
        }
    }
    pub fn apply_intent(&mut self, intent: crate::diagnostics::EditIntent) -> Result<(), String> {
        let total = Instant::now();
        self.edit_timing = EditTiming::default();
        let prepared = self.intent_patch(&intent);
        let changes = prepared
            .as_ref()
            .map(crate::diagnostics::patch_data)
            .unwrap_or_default();
        let result = prepared.and_then(|patch| self.apply_patch_inner(patch));
        if let Some(recorder) = &mut self.recorder {
            recorder
                .operations
                .push_back(crate::diagnostics::Operation::Gesture {
                    intent,
                    changes,
                    error: result.as_ref().err().cloned(),
                });
            self.capture_failure(&result);
        }
        self.edit_timing.total_ns = nanos(total);
        result
    }
    pub fn apply_patch(&mut self, patch: TilePatch) -> Result<(), String> {
        let total = Instant::now();
        self.edit_timing = EditTiming::default();
        let changes = self
            .recorder
            .as_ref()
            .map(|_| crate::diagnostics::patch_data(&patch));
        let result = self.apply_patch_inner(patch);
        if let Some(changes) = changes {
            self.recorder.as_mut().unwrap().operations.push_back(
                crate::diagnostics::Operation::Edit {
                    changes,
                    error: result.as_ref().err().cloned(),
                },
            );
            self.capture_failure(&result);
        }
        self.edit_timing.total_ns = nanos(total);
        result
    }
    pub fn clear_retained_failure(&mut self) {
        if let Some(recorder) = &mut self.recorder {
            recorder.failure = None;
        }
    }
    fn capture_failure(&mut self, result: &Result<(), String>) {
        if let Err(error) = result
            && self.recorder.is_some()
        {
            let recorder = self.recorder.as_mut().unwrap();
            recorder.failure = Some(crate::diagnostics::Failure {
                error: error.clone(),
                frame: self.sim.stats().frame,
                operation_count: recorder.operations.len(),
                view: None,
            });
        }
    }
    fn apply_patch_inner(&mut self, mut patch: TilePatch) -> Result<(), String> {
        let prepare = Instant::now();
        patch.retain(|p, tile| tile.as_ref() != self.world.get(p));
        self.last_patch_work = patch.len();
        let mut delta = CenterlineDelta::default();
        for (&p, tile) in &mut patch {
            let before = self.sim.cell_at(p).map(|(_, c)| *c);
            let after = tile.as_ref().map(|t| t.cell(p)).transpose()?.flatten();
            if let Some(c) = after {
                *tile = Some(Tile::from_cell(c));
            }
            if before != after && !before.zip(after).is_some_and(|(a, b)| a.same_ports(b)) {
                delta.cells.push(CellChange {
                    position: p,
                    before,
                    after,
                });
            }
        }
        for (&p, tile) in &patch {
            let before = matches!(self.world.get(&p), Some(Tile::Source));
            let after = matches!(tile, Some(Tile::Source));
            if before != after {
                delta.sources.push(SourceChange {
                    position: p,
                    before,
                    after,
                });
            }
        }
        // Prepare the display publication before entering the core transaction.
        let cell_patch: Vec<_> = delta.cells.iter().map(|c| (c.position, c.after)).collect();
        self.edit_timing.prepare_ns = nanos(prepare);
        let core = Instant::now();
        let outcome = self.sim.apply_centerline_delta(delta, None);
        self.edit_timing.core_ns = nanos(core);
        outcome.map_err(|e| format!("编辑未应用：{e}"))?;
        let publish = Instant::now();
        for (p, cell) in cell_patch {
            if let Some(cell) = cell {
                self.cells.insert(p, cell);
            } else {
                self.cells.remove(&p);
            }
        }
        for (p, tile) in patch {
            if let Some(tile) = tile {
                self.world.insert(p, tile);
            } else {
                self.world.remove(&p);
            }
        }
        self.edit_timing.publish_ns = nanos(publish);
        Ok(())
    }
    pub(crate) fn initialize(&mut self, world: World) -> Result<(), String> {
        let world = migrate_legacy_world(world)?;
        let mut cells = BTreeMap::new();
        for &p in world.keys() {
            if let Some(cell) = world[&p].cell(p)? {
                cells.insert(p, cell);
            }
        }
        let sources: Vec<_> = world
            .iter()
            .filter_map(|(&p, t)| matches!(t, Tile::Source).then_some(p))
            .collect();
        self.sim
            .rebuild_centerlines(&cells.values().copied().collect::<Vec<_>>(), &sources)
            .map_err(|e| format!("编辑未应用：{e}"))?;
        self.cells = cells;
        self.world = world;
        self.flow.clear();
        Ok(())
    }
    fn probe_segment_and_pos(&self, probe: FlowProbe) -> Option<(SegmentId, u64)> {
        let arm_id = self.sim.arm_id(probe.arm)?;
        let at = self.sim.locate_arm(arm_id).ok()?;
        let half = self.sim.config().half_cell_units().ok()?;
        let local_u = self
            .sim
            .config()
            .meters_to_units(probe.local_progress.clamp(0.0, 0.5))
            .ok()?
            .min(half);
        let pos_u = at.rank as u64 * half + local_u;
        Some((at.segment, pos_u))
    }
    pub fn set_flow_probe(&mut self, probe: Option<(LineArm, f64)>) {
        let resolved = probe.map(|(arm, local_progress)| {
            let clamped = local_progress.clamp(0.0, 0.5);
            FlowProbe {
                arm,
                local_progress: clamped,
                world_point: arm.point(clamped),
            }
        });
        self.flow.set_probe(resolved);
    }
    pub fn flow_probe(&self) -> Option<FlowProbe> {
        self.flow.probe
    }
    pub fn clear_flow_history(&mut self) {
        self.flow.clear();
    }
    pub fn step(&mut self) -> Result<(), String> {
        let probe_before = self.flow.probe.and_then(|probe| {
            let (seg, pos_u) = self.probe_segment_and_pos(probe)?;
            let count = self.sim.count_at_or_after_units(seg, pos_u).ok()?;
            Some((seg, pos_u, count))
        });
        let raw = self.sim.step_centerline(None, None);
        let result = match &raw {
            Ok(frame) => {
                let crossings = if let Some((seg, pos_u, before_count)) = probe_before {
                    if let Ok(after_count) = self.sim.count_at_or_after_units(seg, pos_u) {
                        let exited = frame.transfers.iter().filter(|t| t.source == seg).count()
                            + frame
                                .exchanges
                                .iter()
                                .filter(|e| !e.produced && e.segment == seg)
                                .count();
                        let delta = after_count as isize - before_count as isize + exited as isize;
                        delta.max(0) as u32
                    } else {
                        0
                    }
                } else {
                    0
                };
                self.flow.record_frame(frame, crossings);
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        };
        if let Some(recorder) = &mut self.recorder {
            recorder.step(&result);
            self.capture_failure(&result);
        }
        result
    }
    pub fn segment_of_arm(&self, arm: LineArm) -> Option<SegmentId> {
        let arm_id = self.sim.arm_id(arm)?;
        self.sim.locate_arm(arm_id).ok().map(|at| at.segment)
    }
    pub fn segment_flow(&self, seg: SegmentId, window_frames: usize) -> FlowMetrics {
        let w = window_frames
            .clamp(1, FLOW_HISTORY_MAX_FRAMES)
            .min(self.flow.frames.len());
        let cfg = self.sim.config();
        let step_u = self.sim.segment_step_units(seg).unwrap_or(0);
        let capacity_per_sec = if cfg.minimum == 0 {
            0.0
        } else {
            (step_u as f64 / cfg.minimum as f64) * 60.0
        };
        if w == 0 {
            return FlowMetrics {
                capacity_per_sec,
                ..FlowMetrics::default()
            };
        }
        let mut entered = 0u64;
        let mut exited = 0u64;
        for record in self.flow.frames.iter().rev().take(w) {
            for &(s, en, ex) in &record.segment_events {
                if s == seg {
                    entered += u64::from(en);
                    exited += u64::from(ex);
                }
            }
        }
        let secs = w as f64 / 60.0;
        FlowMetrics {
            entered,
            exited,
            window_frames: w,
            entered_per_sec: entered as f64 / secs,
            exited_per_sec: exited as f64 / secs,
            capacity_per_sec,
        }
    }
    pub fn probe_flow(&self, window_frames: usize) -> Option<ProbeFlowMetrics> {
        let probe = self.flow.probe?;
        let (seg, _) = self.probe_segment_and_pos(probe)?;
        let cfg = self.sim.config();
        let step_u = self.sim.segment_step_units(seg).unwrap_or(0);
        let capacity_per_sec = if cfg.minimum == 0 {
            0.0
        } else {
            (step_u as f64 / cfg.minimum as f64) * 60.0
        };
        let w = window_frames
            .clamp(1, FLOW_HISTORY_MAX_FRAMES)
            .min(self.flow.probe_window_frames)
            .min(self.flow.frames.len());
        if w == 0 {
            return Some(ProbeFlowMetrics {
                capacity_per_sec,
                ..ProbeFlowMetrics::default()
            });
        }
        let crossings: u64 = self
            .flow
            .frames
            .iter()
            .rev()
            .take(w)
            .map(|r| u64::from(r.probe_crossings))
            .sum();
        let secs = w as f64 / 60.0;
        Some(ProbeFlowMetrics {
            crossings,
            window_frames: w,
            items_per_sec: crossings as f64 / secs,
            capacity_per_sec,
        })
    }
    pub fn source_flow(&self, source_pos: Coord, window_frames: usize) -> FlowMetrics {
        let w = window_frames
            .clamp(1, FLOW_HISTORY_MAX_FRAMES)
            .min(self.flow.frames.len());
        if w == 0 {
            return FlowMetrics::default();
        }
        let mut prod_segs = Vec::new();
        let mut cons_segs = Vec::new();
        for side in SIDES {
            let Ok(neighbor) = source_pos.neighbor(side) else {
                continue;
            };
            let in_arm = LineArm {
                position: neighbor,
                side: side.opposite(),
                incoming: true,
            };
            if let Some(arm_id) = self.sim.arm_id(in_arm)
                && let Ok(at) = self.sim.locate_arm(arm_id)
                && at.rank == 0
                && self.sim.object(at.segment).is_ok_and(|o| {
                    matches!(
                        o.inputs[0],
                        rust_conveyor::grid_adapter::Input::Producer { .. }
                    )
                })
            {
                prod_segs.push(at.segment);
            }
            let out_arm = LineArm {
                position: neighbor,
                side: side.opposite(),
                incoming: false,
            };
            if let Some(arm_id) = self.sim.arm_id(out_arm)
                && let Ok(at) = self.sim.locate_arm(arm_id)
                && self
                    .sim
                    .line_path(at.segment)
                    .ok()
                    .and_then(|path| path.last())
                    .is_some_and(|r| r.arm == out_arm)
                && self.sim.object(at.segment).is_ok_and(|o| {
                    matches!(
                        o.output,
                        rust_conveyor::grid_adapter::Output::Consumer { .. }
                    )
                })
            {
                cons_segs.push(at.segment);
            }
        }
        let mut produced = 0u64;
        let mut consumed = 0u64;
        for record in self.flow.frames.iter().rev().take(w) {
            for &(s, en, ex) in &record.segment_events {
                if prod_segs.contains(&s) {
                    produced += u64::from(en);
                }
                if cons_segs.contains(&s) {
                    consumed += u64::from(ex);
                }
            }
        }
        let secs = w as f64 / 60.0;
        FlowMetrics {
            entered: produced,
            exited: consumed,
            window_frames: w,
            entered_per_sec: produced as f64 / secs,
            exited_per_sec: consumed as f64 / secs,
            capacity_per_sec: 0.0,
        }
    }
    pub fn seed_items(&mut self, items: &[(Coord, f64)]) -> Result<(), String> {
        self.sim.seed_grid_items(items).map_err(|e| e.to_string())?;
        if let Some(recorder) = &mut self.recorder {
            recorder
                .operations
                .push_back(crate::diagnostics::Operation::SeedGrid {
                    items: items.iter().map(|(p, d)| (p.x, p.y, *d)).collect(),
                });
        }
        Ok(())
    }
    pub fn set_merge_priorities(&mut self, p: Coord, levels: &[u32]) -> Result<(), String> {
        let id = self.segment_at(p).ok_or("未找到合并格")?;
        if !self.cells.get(&p).is_some_and(|cell| cell.is_merge()) {
            return Err("选中格不是合并格".into());
        }
        self.sim
            .set_merge_priorities(id, levels)
            .map_err(|e| e.to_string())?;
        if let Some(recorder) = &mut self.recorder {
            recorder
                .operations
                .push_back(crate::diagnostics::Operation::MergePriorities {
                    cell: [p.x, p.y],
                    levels: levels.to_vec(),
                });
        }
        Ok(())
    }
    pub fn segment_at(&self, p: Coord) -> Option<SegmentId> {
        let (id, _) = self.sim.cell_at(p)?;
        self.sim.locate_cell(id).ok().map(|(s, _)| s)
    }
    /// Project a continuous world point `[wx, wy]` onto the nearest half-cell
    /// centerline arm inside its containing cell.
    pub fn project_arm(&self, world_point: [f64; 2]) -> Option<(LineArm, f64, [f64; 2])> {
        let p = coord(world_point[0].floor() as i32, world_point[1].floor() as i32);
        let cell = self.cells.get(&p)?;
        let mut best: Option<(f64, LineArm, f64, [f64; 2])> = None;
        for (incoming, sides) in [(true, cell.inputs), (false, cell.outputs)] {
            for side in sides.into_iter().flatten() {
                let arm = LineArm {
                    position: p,
                    side,
                    incoming,
                };
                let a = arm.point(0.0);
                let b = arm.point(0.5);
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                let len_sq = dx * dx + dy * dy;
                if len_sq <= 0.0 {
                    continue;
                }
                let t = (((world_point[0] - a[0]) * dx + (world_point[1] - a[1]) * dy) / len_sq)
                    .clamp(0.0, 1.0);
                let px = a[0] + dx * t;
                let py = a[1] + dy * t;
                let dist_sq = (world_point[0] - px).powi(2) + (world_point[1] - py).powi(2);
                if best.is_none_or(|b| dist_sq < b.0) {
                    best = Some((dist_sq, arm, t * 0.5, [px, py]));
                }
            }
        }
        best.map(|(_, arm, progress, pt)| (arm, progress, pt))
    }
    /// Find the closest live item within `max_radius` grid cells of `world_point`.
    pub fn nearest_item(
        &self,
        world_point: [f64; 2],
        max_radius: f64,
    ) -> Option<(ItemId, [f64; 2])> {
        let max_sq = max_radius * max_radius;
        let mut best: Option<(f64, ItemId, [f64; 2])> = None;
        for (item, _, _) in self.sim.export().ok()? {
            let Ok(pt) = self.sim.grid_point(item) else {
                continue;
            };
            let dist_sq = (world_point[0] - pt[0]).powi(2) + (world_point[1] - pt[1]).powi(2);
            if dist_sq <= max_sq && best.is_none_or(|b| dist_sq < b.0) {
                best = Some((dist_sq, item, pt));
            }
        }
        best.map(|(_, item, pt)| (item, pt))
    }
    pub fn can_insert_mid_belt(&self, arm: LineArm, local_progress: f64) -> bool {
        self.sim.can_insert_arm_item_at(arm, local_progress)
    }
    pub fn insert_mid_belt(&mut self, arm: LineArm, local_progress: f64) -> Result<ItemId, String> {
        self.insert_mid_belt_tagged(arm, local_progress, ItemTag::DEFAULT)
    }
    pub fn insert_mid_belt_tagged(
        &mut self,
        arm: LineArm,
        local_progress: f64,
        tag: ItemTag,
    ) -> Result<ItemId, String> {
        let result = self
            .sim
            .insert_arm_item_at_with_tag(arm, local_progress, tag)
            .map_err(|e| match e {
                Error::InsufficientSpace => "间距不足，拒绝中段放入（状态未变）".into(),
                Error::InvalidCell => "目标格不是有效传送带臂".into(),
                other => other.to_string(),
            });
        if let Some(recorder) = &mut self.recorder {
            recorder
                .operations
                .push_back(crate::diagnostics::Operation::MidBeltInsert {
                    placement: crate::diagnostics::ItemPlacement::from_physical(
                        arm,
                        local_progress,
                    ),
                    tag: tag.0,
                    error: result.as_ref().err().cloned(),
                });
            let unit_res = result.as_ref().map(|_| ()).map_err(Clone::clone);
            self.capture_failure(&unit_res);
        }
        result
    }
    pub fn set_split_routing(&mut self, p: Coord, routing: SplitRouting) -> Result<(), String> {
        let id = self.segment_at(p).ok_or("未找到分离格")?;
        if !self.cells.get(&p).is_some_and(|cell| cell.is_split()) {
            return Err("选中格不是分离格".into());
        }
        self.sim
            .set_split_routing(id, routing)
            .map_err(|e| e.to_string())?;
        if let Some(recorder) = &mut self.recorder {
            let (mode, values, strict) = match routing {
                SplitRouting::RoundRobin => ("round_robin", [0; 3], false),
                SplitRouting::Priority { levels } => (
                    "priority",
                    [levels[0] as i64, levels[1] as i64, levels[2] as i64],
                    false,
                ),
                SplitRouting::Filter { filters, strict } => (
                    "filter",
                    filters.map(|f| match f {
                        SlotFilter::Any => -1,
                        SlotFilter::Only(t) => i64::from(t.0),
                        SlotFilter::Set(s) => s.as_slice().first().map_or(-1, |t| i64::from(t.0)),
                    }),
                    strict,
                ),
                SplitRouting::Ratio { weights, mode } => (
                    "ratio",
                    [weights[0] as i64, weights[1] as i64, weights[2] as i64],
                    mode == RatioMode::Strict,
                ),
            };
            recorder
                .operations
                .push_back(crate::diagnostics::Operation::SplitRouting {
                    cell: [p.x, p.y],
                    mode: mode.into(),
                    values,
                    strict,
                });
        }
        Ok(())
    }
    /// Set the emitted [`ItemTag`] for all adjacent belt inputs fed by this source cell.
    pub fn set_source_tag(&mut self, source_pos: Coord, tag: ItemTag) -> Result<(), String> {
        if !matches!(self.world.get(&source_pos), Some(Tile::Source)) {
            return Err("选中格不是无限物品源".into());
        }
        for side in SIDES {
            let Ok(neighbor) = source_pos.neighbor(side) else {
                continue;
            };
            let arm = LineArm {
                position: neighbor,
                side: side.opposite(),
                incoming: true,
            };
            if let Some(arm_id) = self.sim.arm_id(arm)
                && let Ok(at) = self.sim.locate_arm(arm_id)
                && at.rank == 0
                && self.sim.object(at.segment).is_ok_and(|o| {
                    matches!(
                        o.inputs[0],
                        rust_conveyor::grid_adapter::Input::Producer { .. }
                    )
                })
            {
                self.sim
                    .set_producer_tag(at.segment, 0, tag)
                    .map_err(|e| e.to_string())?;
            }
        }
        if let Some(recorder) = &mut self.recorder {
            recorder
                .operations
                .push_back(crate::diagnostics::Operation::SourceTag {
                    cell: [source_pos.x, source_pos.y],
                    tag: tag.0,
                });
        }
        Ok(())
    }
    pub fn source_tag(&self, source_pos: Coord) -> ItemTag {
        for side in SIDES {
            let Ok(neighbor) = source_pos.neighbor(side) else {
                continue;
            };
            let arm = LineArm {
                position: neighbor,
                side: side.opposite(),
                incoming: true,
            };
            if let Some(arm_id) = self.sim.arm_id(arm)
                && let Ok(at) = self.sim.locate_arm(arm_id)
                && at.rank == 0
                && let Ok(o) = self.sim.object(at.segment)
                && matches!(
                    o.inputs[0],
                    rust_conveyor::grid_adapter::Input::Producer { .. }
                )
            {
                return o.producer_tag(0);
            }
        }
        ItemTag::DEFAULT
    }
    /// Set the per-tick fixed-point travel step of the belt segment owning `p`.
    pub fn set_segment_step(&mut self, p: Coord, step: u64) -> Result<(), String> {
        let id = self.segment_at(p).ok_or("未找到传送带段")?;
        self.sim
            .set_segment_step_units(id, step)
            .map_err(|e| e.to_string())?;
        if let Some(recorder) = &mut self.recorder {
            recorder
                .operations
                .push_back(crate::diagnostics::Operation::SegmentStep {
                    cell: [p.x, p.y],
                    step,
                });
        }
        Ok(())
    }
    pub fn segment_step(&self, p: Coord) -> Option<u64> {
        let id = self.segment_at(p)?;
        self.sim.segment_step_units(id).ok()
    }
    pub fn extract_mid_belt_item(&mut self, id: ItemId) -> Result<(SegmentId, f64), String> {
        let result = self
            .sim
            .extract_item_units(id)
            .map(|(seg, pos_units, _)| (seg, self.sim.config().units_to_meters(pos_units)));
        let result = result.map_err(|e| match e {
            Error::InvalidItem => format!("未找到物品 #{}", id.0),
            other => other.to_string(),
        });
        if let Some(recorder) = &mut self.recorder {
            recorder
                .operations
                .push_back(crate::diagnostics::Operation::MidBeltExtract {
                    item: id.0,
                    error: result.as_ref().err().cloned(),
                });
            let unit_res = result.as_ref().map(|_| ()).map_err(Clone::clone);
            self.capture_failure(&unit_res);
        }
        result
    }
    /// Extract the most-downstream item currently inside the given half-cell arm.
    pub fn extract_mid_belt_on_arm(
        &mut self,
        arm: LineArm,
    ) -> Result<Option<(ItemId, SegmentId, f64)>, String> {
        let Some(arm_id) = self.sim.arm_id(arm) else {
            return Ok(None);
        };
        let at = self.sim.locate_arm(arm_id).map_err(|e| e.to_string())?;
        let half = self
            .sim
            .config()
            .half_cell_units()
            .map_err(|e| e.to_string())?;
        let start_u = at.rank as u64 * half;
        let end_u = start_u + half;
        // Peek via segment queue or extract directly; to keep Operation recording uniform,
        // extract via extract_mid_belt_item when a matching item exists.
        let o = self.sim.object(at.segment).map_err(|e| e.to_string())?;
        let len_u = o.length_units();
        let target = (0..o.queue.len()).find_map(|i| {
            let (id, _) = o.queue.at(i).ok()?;
            let (_, pos_u) = self.sim.locate_units(id).ok()?;
            let inside = pos_u >= start_u
                && if end_u == len_u {
                    pos_u <= end_u
                } else {
                    pos_u < end_u
                };
            inside.then_some(id)
        });
        let Some(item_id) = target else {
            return Ok(None);
        };
        let (seg, pos) = self.extract_mid_belt_item(item_id)?;
        Ok(Some((item_id, seg, pos)))
    }
    pub fn validate_layout(&self) -> Result<(), String> {
        self.sim.validate().map_err(|e| e.to_string())?;
        for s in self.sim.active_ids() {
            let lines = self.sim.line_path(s).map_err(|e| e.to_string())?;
            if lines.is_empty()
                || lines.len() as f64 * 0.5 != self.sim.object(s).unwrap().metric_length()
            {
                return Err("线臂与段长不一致".into());
            }
            for a in lines {
                let p = a.position;
                self.sim.cell_at(p).ok_or("缺失格子")?;
            }
        }
        Ok(())
    }
}
