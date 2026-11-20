use rust_conveyor::SegmentId;
use rust_conveyor::centerline_delta::{CellChange, CenterlineDelta, SourceChange};
use rust_conveyor::grid::{Cell, Coord, Direction};
use rust_conveyor::simulation::{Config, Simulator};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub const SCENES: [&str; 10] = [
    "长传送带",
    "简单环",
    "带输入的环",
    "8 字环",
    "塞满的环",
    "仅一件空隙的环",
    "2 → 2 分流汇入",
    "三入一出",
    "一入三出",
    "空白世界",
];
pub const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tile {
    Belt {
        facing: Direction,
        input: Direction,
        branches: Vec<Direction>,
    },
    Source,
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
    println!("kind,B,prepare_ns,core_ns,publish_ns,total_ns,derived_coords");
    for power in 10..=16 {
        let n = 1 << power;
        let mut model = Model::new(9).unwrap();
        let path: Vec<_> = (0..n).map(|x| coord(x, 0)).collect();
        model
            .apply_patch(draw_patch(&model.world, &path, Direction::East))
            .unwrap();
        let p = coord(n / 2, 0);
        let tile = model.world[&p].clone();
        for _ in 0..5 {
            for remove in [true, false] {
                model
                    .apply_patch([(p, (!remove).then(|| tile.clone()))].into())
                    .unwrap();
                let t = model.edit_timing;
                println!(
                    "{},{n},{},{},{},{},{}",
                    if remove { "delete" } else { "create" },
                    t.prepare_ns,
                    t.core_ns,
                    t.publish_ns,
                    t.total_ns,
                    model.last_patch_work
                );
            }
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

/// An existing belt keeps its forward route. Dragging out another side adds
/// an output; the derived cell becomes a splitter only while that branch exists.
pub fn draw_belts(world: &mut World, path: &[Coord], facing: Direction) {
    let patch = draw_patch(world, path, facing);
    for (p, tile) in patch {
        world.insert(p, tile.unwrap());
    }
}
pub fn draw_patch(world: &World, path: &[Coord], facing: Direction) -> TilePatch {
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
fn overlaid<'a>(world: &'a World, patch: &'a TilePatch, p: &Coord) -> Option<&'a Tile> {
    patch.get(p).map_or_else(|| world.get(p), Option::as_ref)
}
fn neighborhood(positions: impl Iterator<Item = Coord>) -> BTreeSet<Coord> {
    positions
        .flat_map(|p| std::iter::once(p).chain(SIDES.map(|d| neighbor(p, d))))
        .collect()
}
fn derive_cell(world: &World, patch: &TilePatch, p: Coord) -> Result<Option<Cell>, String> {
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

pub struct Model {
    pub sim: Simulator,
    pub world: World,
    pub cells: BTreeMap<Coord, Cell>,
    pub recorder: Option<crate::diagnostics::Recorder>,
    pub last_patch_work: usize,
    pub edit_timing: EditTiming,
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
            _ => return Err("未知预设".into()),
        }
        let mut model = Self {
            sim: Simulator::new(Config::default()).map_err(|e| e.to_string())?,
            world: World::new(),
            cells: BTreeMap::new(),
            recorder: None,
            last_patch_work: 0,
            edit_timing: EditTiming::default(),
        };
        model.initialize(world)?;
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
        model.recorder = Some(crate::diagnostics::Recorder::new(scene));
        Ok(model)
    }

    /// Explicit full input for small-world reference tests only.
    #[cfg(test)]
    pub fn apply_world(&mut self, world: World) -> Result<(), String> {
        let keys: BTreeSet<_> = self.world.keys().chain(world.keys()).copied().collect();
        let patch = keys
            .into_iter()
            .filter(|p| self.world.get(p) != world.get(p))
            .map(|p| (p, world.get(&p).cloned()))
            .collect();
        self.apply_patch(patch)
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
        let cleanup = neighborhood(patch.keys().copied());
        self.last_patch_work = cleanup.len();
        // Cleanup can change a neighboring belt's outputs. Re-derive the
        // inputs in that belt's own neighborhood only after cleanup is done.
        for p in cleanup {
            if let Some(Tile::Belt {
                facing,
                input,
                branches,
            }) = overlaid(&self.world, &patch, &p)
            {
                let kept: Vec<_> = branches
                    .iter()
                    .copied()
                    .filter(|&d| overlaid(&self.world, &patch, &neighbor(p, d)).is_some())
                    .collect();
                if &kept != branches {
                    patch.insert(
                        p,
                        Some(Tile::Belt {
                            facing: *facing,
                            input: *input,
                            branches: kept,
                        }),
                    );
                }
            }
        }
        let derived = neighborhood(patch.keys().copied());
        self.last_patch_work += derived.len();
        let mut delta = CenterlineDelta::default();
        for p in derived {
            let before = self.cells.get(&p).copied();
            let after = derive_cell(&self.world, &patch, p)?;
            if before != after {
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
    fn initialize(&mut self, mut world: World) -> Result<(), String> {
        // Remove dangling automatic branches, including when their belt/source
        // is erased. A user's main facing survives even at an open endpoint.
        let occupied: BTreeSet<_> = world.keys().copied().collect();
        for (&p, tile) in &mut world {
            if let Tile::Belt { branches, .. } = tile {
                branches.retain(|&d| occupied.contains(&neighbor(p, d)));
            }
        }
        let mut cells = BTreeMap::new();
        for &p in world.keys() {
            if let Some(cell) = derive_cell(&world, &TilePatch::new(), p)? {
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
        Ok(())
    }
    pub fn step(&mut self) -> Result<(), String> {
        let result = self
            .sim
            .step_centerline(None, None)
            .map(|_| ())
            .map_err(|e| e.to_string());
        if let Some(recorder) = &mut self.recorder {
            recorder.step(&result);
            self.capture_failure(&result);
        }
        result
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
