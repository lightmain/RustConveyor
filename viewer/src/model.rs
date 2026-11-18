use rust_conveyor::SegmentId;
use rust_conveyor::grid::{Cell, Coord, Direction};
use rust_conveyor::simulation::{Config, Simulator};
use std::collections::{BTreeMap, BTreeSet};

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
    for (i, &p) in path.iter().enumerate() {
        let next = path.get(i + 1).map(|&n| direction(p, n));
        let input = if i > 0 {
            direction(p, path[i - 1])
        } else {
            next.unwrap_or(facing).opposite()
        };
        match world.get_mut(&p) {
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
                world.insert(
                    p,
                    Tile::Belt {
                        facing: next.unwrap_or(end_facing),
                        input,
                        branches: vec![],
                    },
                );
            }
        }
    }
}

pub struct Model {
    pub sim: Simulator,
    pub world: World,
    pub cells: BTreeMap<Coord, Cell>,
    pub paths: BTreeMap<SegmentId, Vec<Coord>>,
    pub recorder: Option<crate::diagnostics::Recorder>,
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
            paths: BTreeMap::new(),
            recorder: None,
        };
        model.apply_world(world)?;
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

    pub fn apply_world(&mut self, world: World) -> Result<(), String> {
        let changes = self
            .recorder
            .as_ref()
            .map(|_| crate::diagnostics::changes(&self.world, &world));
        let result = self.apply_world_inner(world);
        if let Some(changes) = changes {
            self.recorder
                .as_mut()
                .unwrap()
                .operations
                .push(crate::diagnostics::Operation::Edit {
                    changes,
                    error: result.as_ref().err().cloned(),
                });
            self.capture_failure(&result);
        }
        result
    }
    fn capture_failure(&mut self, result: &Result<(), String>) {
        if let Err(error) = result
            && self.recorder.is_some()
        {
            let snapshot = crate::diagnostics::Snapshot::capture(self, Some(error.clone()));
            self.recorder.as_mut().unwrap().failure = Some(Box::new(snapshot));
        }
    }
    fn apply_world_inner(&mut self, mut world: World) -> Result<(), String> {
        // Remove dangling automatic branches, including when their belt/source
        // is erased. A user's main facing survives even at an open endpoint.
        let occupied: BTreeSet<_> = world.keys().copied().collect();
        for (&p, tile) in &mut world {
            if let Tile::Belt { branches, .. } = tile {
                branches.retain(|&d| occupied.contains(&neighbor(p, d)));
            }
        }
        let mut cells = BTreeMap::new();
        for (&p, tile) in &world {
            let Tile::Belt {
                facing,
                input,
                branches,
            } = tile
            else {
                continue;
            };
            let mut outputs = vec![*facing];
            outputs.extend(branches);
            let mut inputs = Vec::new();
            for d in SIDES {
                if outputs.contains(&d) {
                    continue;
                }
                match world.get(&neighbor(p, d)) {
                    Some(Tile::Source) => inputs.push(d),
                    Some(Tile::Belt {
                        facing, branches, ..
                    }) if *facing == d.opposite() || branches.contains(&d.opposite()) => {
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
            if outputs.len() > 3 {
                return Err("同一格最多三个出口".into());
            }
            // A neighboring belt pointing into our output cannot connect
            // bidirectionally through the same edge.
            let mut cell = Cell::ordinary(p, inputs[0], outputs[0]);
            for (i, &d) in inputs.iter().enumerate() {
                cell.inputs[i] = Some(d);
            }
            for (i, &d) in outputs.iter().enumerate() {
                cell.outputs[i] = Some(d);
            }
            cells.insert(p, cell);
        }
        let mut successor = BTreeMap::new();
        let mut predecessor = BTreeMap::new();
        for (&p, cell) in &cells {
            if cell.is_split() {
                continue;
            }
            let d = cell.outputs[0].unwrap();
            let next = neighbor(p, d);
            if let Some(target) = cells.get(&next)
                && !target.is_merge()
                && target.inputs[0] == Some(d.opposite())
            {
                successor.insert(p, next);
                predecessor.insert(next, p);
            }
        }
        let mut visited = BTreeSet::new();
        let mut paths = Vec::new();
        for &start in cells.keys().filter(|p| !predecessor.contains_key(p)) {
            let mut path = Vec::new();
            let mut p = start;
            while visited.insert(p) {
                path.push(cells[&p]);
                let Some(&next) = successor.get(&p) else {
                    break;
                };
                p = next;
            }
            paths.push(path);
        }
        // A pure ordinary cycle has no natural boundary. Two seams avoid the
        // core's forbidden self-link while keeping the rest fully compressed.
        for &start in cells.keys() {
            if visited.contains(&start) {
                continue;
            }
            let mut path = Vec::new();
            let mut p = start;
            while visited.insert(p) {
                path.push(cells[&p]);
                p = *successor.get(&p).ok_or("环路拓扑不完整")?;
            }
            let half = path.len() / 2;
            if half == 0 {
                return Err("环路至少需要两格".into());
            }
            paths.push(path[..half].to_vec());
            paths.push(path[half..].to_vec());
        }
        // A cycle containing just one merge may also compress to a self-link.
        // Keep a second seam in that case, including externally fed rings.
        let mut non_self_paths = Vec::new();
        for path in paths {
            let head = path[0].position;
            let tail = *path.last().unwrap();
            if tail
                .outputs
                .into_iter()
                .flatten()
                .any(|d| neighbor(tail.position, d) == head)
            {
                let half = path.len() / 2;
                if half == 0 {
                    return Err("不能连接同一传送带格的首尾".into());
                }
                non_self_paths.push(path[..half].to_vec());
                non_self_paths.push(path[half..].to_vec());
            } else {
                non_self_paths.push(path);
            }
        }
        let paths = non_self_paths;
        let sources: Vec<_> = world
            .iter()
            .filter_map(|(&p, t)| matches!(t, Tile::Source).then_some(p))
            .collect();
        self.sim
            .rebuild_grid(&paths, &sources)
            .map_err(|e| format!("编辑未应用：{e}"))?;
        self.paths.clear();
        for path in paths {
            let (cell, _) = self.sim.cell_at(path[0].position).unwrap();
            let (id, _) = self.sim.locate_cell(cell).unwrap();
            self.paths
                .insert(id, path.into_iter().map(|c| c.position).collect());
        }
        self.cells = cells;
        self.world = world;
        Ok(())
    }
    pub fn step(&mut self) -> Result<(), String> {
        let result = self
            .sim
            .step(None, None)
            .map(|_| ())
            .map_err(|e| e.to_string());
        if let Some(recorder) = &mut self.recorder {
            recorder.step(&result);
            self.capture_failure(&result);
        }
        result
    }
    pub fn segment_at(&self, p: Coord) -> Option<SegmentId> {
        let (id, _) = self.sim.cell_at(p)?;
        self.sim.locate_cell(id).ok().map(|(s, _)| s)
    }
    pub fn validate_layout(&self) -> Result<(), String> {
        self.sim.validate().map_err(|e| e.to_string())?;
        for (&s, path) in &self.paths {
            if path.len() != self.sim.object(s).unwrap().length as usize {
                return Err("段长与方格不一致".into());
            }
            for (rank, &p) in path.iter().enumerate() {
                let (cell, _) = self.sim.cell_at(p).ok_or("缺失格子")?;
                if self.sim.locate_cell(cell).unwrap() != (s, rank) {
                    return Err("段路径索引不一致".into());
                }
            }
        }
        Ok(())
    }
}
