//! Diagnostic replay starts at the preset and re-executes every model operation.
//! Queue values below are for inspection/verification, never lossy state import.
use crate::model::{Model, SCENES, SIDES, Tile, World, coord};
use rust_conveyor::simulation::Config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TileData {
    Source,
    Belt {
        facing: usize,
        input: usize,
        branches: Vec<usize>,
    },
}
impl TileData {
    fn from_tile(tile: &Tile) -> Self {
        let side = |d| SIDES.iter().position(|&s| s == d).unwrap();
        match tile {
            Tile::Source => Self::Source,
            Tile::Belt {
                facing,
                input,
                branches,
            } => Self::Belt {
                facing: side(*facing),
                input: side(*input),
                branches: branches.iter().map(|&d| side(d)).collect(),
            },
        }
    }
    fn tile(&self) -> Result<Tile, String> {
        let side = |i: usize| SIDES.get(i).copied().ok_or("无效方向编号".to_string());
        Ok(match self {
            Self::Source => Tile::Source,
            Self::Belt {
                facing,
                input,
                branches,
            } => Tile::Belt {
                facing: side(*facing)?,
                input: side(*input)?,
                branches: branches
                    .iter()
                    .map(|&d| side(d))
                    .collect::<Result<_, _>>()?,
            },
        })
    }
}
type Change = (i32, i32, Option<TileData>);
type WorldData = Vec<(i32, i32, TileData)>;

fn world_data(world: &World) -> WorldData {
    world
        .iter()
        .map(|(p, t)| (p.x, p.y, TileData::from_tile(t)))
        .collect()
}
pub fn changes(before: &World, after: &World) -> Vec<Change> {
    let keys: BTreeSet<_> = before.keys().chain(after.keys()).copied().collect();
    keys.into_iter()
        .filter(|p| before.get(p) != after.get(p))
        .map(|p| (p.x, p.y, after.get(&p).map(TileData::from_tile)))
        .collect()
}
fn edited_world(before: &World, changes: &[Change]) -> Result<World, String> {
    let mut result = before.clone();
    let mut seen = BTreeSet::new();
    for (x, y, tile) in changes {
        if x.abs_diff(0) > 100_000 || y.abs_diff(0) > 100_000 || !seen.insert((*x, *y)) {
            return Err("无效或重复的编辑坐标".into());
        }
        let p = coord(*x, *y);
        if let Some(tile) = tile {
            result.insert(p, tile.tile()?);
        } else {
            result.remove(&p);
        }
    }
    Ok(result)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum Operation {
    MergePriorities {
        cell: [i32; 2],
        levels: Vec<u32>,
    },
    Steps {
        count: u64,
    },
    FailedStep {
        error: String,
    },
    Edit {
        changes: Vec<Change>,
        error: Option<String>,
    },
}
pub struct Recorder {
    pub scene: usize,
    pub operations: Vec<Operation>,
    pub failure: Option<Box<Snapshot>>,
}
impl Recorder {
    pub fn new(scene: usize) -> Self {
        Self {
            scene,
            operations: vec![],
            failure: None,
        }
    }
    pub fn step(&mut self, result: &Result<(), String>) {
        if let Err(error) = result {
            self.operations.push(Operation::FailedStep {
                error: error.clone(),
            });
        } else if let Some(Operation::Steps { count }) = self.operations.last_mut() {
            *count += 1;
        } else {
            self.operations.push(Operation::Steps { count: 1 });
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ViewContext {
    pub selected_cell: Option<[i32; 2]>,
    pub tool: String,
    pub facing: String,
    pub debug: bool,
    pub zoom: f32,
    pub pan: [f32; 2],
    pub center: [f32; 2],
    pub message: String,
    pub gesture: Option<GestureData>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GestureData {
    pub start: [i32; 2],
    pub end: [i32; 2],
    pub erase: bool,
    pub vertical_first: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct QueueItem {
    id: u64,
    distance: f64,
    position: f64,
    cell_id: u64,
    cell: [i32; 2],
    progress: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Segment {
    id: u32,
    path: Vec<[i32; 2]>,
    cell_ids: Vec<u64>,
    entrance_space: f64,
    input_priority: usize,
    #[serde(default)]
    merge_priorities: Vec<u32>,
    output_priority: usize,
    inputs: String,
    outputs: String,
    queue: Vec<QueueItem>,
    length: f64,
    arms: String,
    node_hold: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct State {
    pub frame: u64,
    time: f64,
    initial: u64,
    produced: u64,
    consumed: u64,
    removed: u64,
    transferred: u64,
    items: usize,
    world: WorldData,
    segments: Vec<Segment>,
    validation_error: Option<String>,
}
impl State {
    fn capture(model: &Model) -> Result<Self, String> {
        let sim = &model.sim;
        let stats = sim.stats();
        let mut segments = Vec::new();
        for (&id, path) in &model.paths {
            let o = sim.object(id).map_err(|e| e.to_string())?;
            let mut queue = Vec::new();
            for i in 0..o.queue.len() {
                let (item, distance) = o.queue.at(i).map_err(|e| e.to_string())?;
                let (_, position) = sim.locate(item).map_err(|e| e.to_string())?;
                let loc = sim.grid_location(item).map_err(|e| e.to_string())?;
                queue.push(QueueItem {
                    id: item.0,
                    distance,
                    position,
                    cell_id: loc.cell.0,
                    cell: [loc.position.x, loc.position.y],
                    progress: loc.progress,
                });
            }
            segments.push(Segment {
                id: id.0,
                path: path.iter().map(|p| [p.x, p.y]).collect(),
                cell_ids: path.iter().map(|p| sim.cell_at(*p).unwrap().0.0).collect(),
                entrance_space: o.entrance_space(),
                input_priority: o.priority,
                merge_priorities: o.merge_priorities().to_vec(),
                output_priority: o.output_priority,
                inputs: format!("{:?}", o.inputs),
                outputs: format!("{:?} / {:?}", o.output, o.extra_outputs),
                queue,
                length: o.metric_length(),
                arms: format!("{:?}", sim.line_path(id).map_err(|e| e.to_string())?),
                node_hold: format!("input {:?}", o.node_reservation()),
            });
        }
        Ok(Self {
            frame: stats.frame,
            time: sim.time(),
            initial: stats.initial,
            produced: stats.produced,
            consumed: stats.consumed,
            removed: stats.removed,
            transferred: stats.transferred,
            items: stats.items,
            world: world_data(&model.world),
            segments,
            validation_error: model.validate_layout().err(),
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    schema: u32,
    viewer_version: String,
    platform: String,
    created_unix_ms: u128,
    scene: usize,
    scene_name: String,
    config: [f64; 3],
    directions: String,
    pub error: Option<String>,
    pub operations: Vec<Operation>,
    pub state: Option<State>,
    state_capture_error: Option<String>,
    pub view: Option<ViewContext>,
}
impl Snapshot {
    pub fn capture(model: &Model, error: Option<String>) -> Self {
        let recorder = model
            .recorder
            .as_ref()
            .expect("model recording initialized");
        let config = Config::default();
        let state = State::capture(model);
        Self {
            schema: SCHEMA,
            viewer_version: env!("CARGO_PKG_VERSION").into(),
            platform: format!("{} / {}", std::env::consts::OS, std::env::consts::ARCH),
            created_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            scene: recorder.scene,
            scene_name: SCENES[recorder.scene].into(),
            config: [config.speed, config.dt, config.minimum],
            directions: "0=north, 1=east, 2=south, 3=west".into(),
            error,
            operations: recorder.operations.clone(),
            state_capture_error: state.as_ref().err().cloned(),
            state: state.ok(),
            view: None,
        }
    }
    pub fn read(path: &Path) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| format!("读取快照失败：{e}"))?;
        Self::decode(&data)
    }
    /// Accept old route-spacing journals without restoring the removed mode.
    /// Reject journals that ever used it instead of silently changing physics.
    pub(crate) fn decode(data: &[u8]) -> Result<Self, String> {
        let mut value: serde_json::Value =
            serde_json::from_slice(data).map_err(|e| format!("快照格式错误：{e}"))?;
        let removed_mode = || "快照包含已删除的预约模式，请使用生成快照的代码版本".to_string();
        if let Some(state) = value
            .get_mut("state")
            .and_then(serde_json::Value::as_object_mut)
        {
            if let Some(mode) = state.remove("conservative")
                && mode != false
            {
                return Err(removed_mode());
            }
            if let Some(segments) = state
                .get_mut("segments")
                .and_then(serde_json::Value::as_array_mut)
            {
                for segment in segments {
                    if let Some(hold) = segment.get_mut("node_hold")
                        && let Some(text) = hold.as_str()
                        && let Some((input, _)) = text.split_once(" / output ")
                    {
                        *hold = input.to_string().into();
                    }
                }
            }
        }
        if let Some(operations) = value
            .get_mut("operations")
            .and_then(serde_json::Value::as_array_mut)
        {
            for operation in operations.iter() {
                if operation
                    .get("operation")
                    .and_then(serde_json::Value::as_str)
                    == Some("mode")
                    && operation.get("conservative") != Some(&serde_json::Value::Bool(false))
                {
                    return Err(removed_mode());
                }
            }
            operations.retain(|operation| {
                operation
                    .get("operation")
                    .and_then(serde_json::Value::as_str)
                    != Some("mode")
            });
        }
        serde_json::from_value(value).map_err(|e| format!("快照格式错误：{e}"))
    }
    pub fn write(&self, directory: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(directory).map_err(|e| format!("创建诊断目录失败：{e}"))?;
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = directory.join(format!(
            "snapshot-{timestamp}-frame-{}.json",
            self.state.as_ref().map_or(0, |s| s.frame)
        ));
        std::fs::write(&path, data).map_err(|e| format!("写入快照失败：{e}"))?;
        Ok(path)
    }
    pub fn replay(&self) -> Result<Model, String> {
        let model = self.replay_operations()?;
        if let Some(expected) = &self.state {
            let actual = State::capture(&model)?;
            if &actual != expected {
                return Err(format!(
                    "重放完成但状态不一致（帧 {}）；请使用产生快照的代码版本",
                    actual.frame
                ));
            }
        }
        Ok(model)
    }
    /// Re-run the editing journal using current behavior. Operation errors
    /// remain strict; obsolete final item positions are deliberately ignored.
    pub fn replay_operations(&self) -> Result<Model, String> {
        let config = Config::default();
        if self.schema != SCHEMA || self.config != [config.speed, config.dt, config.minimum] {
            return Err("快照版本或模拟配置不兼容".into());
        }
        let mut model = Model::new(self.scene)?;
        // Replay itself must not make another full copy of the input journal.
        model.recorder = None;
        let mut last_error = None;
        for (i, operation) in self.operations.iter().enumerate() {
            match operation {
                Operation::MergePriorities { cell, levels } => {
                    model.set_merge_priorities(coord(cell[0], cell[1]), levels)?;
                    last_error = None;
                }
                Operation::Steps { count } => {
                    for step in 0..*count {
                        model.step().map_err(|e| {
                            format!("操作 {i}，连续步进第 {} 步出现新错误：{e}", step + 1)
                        })?;
                    }
                    last_error = None;
                }
                Operation::FailedStep { error } => {
                    let actual = model.step().err();
                    if actual.as_ref() != Some(error) {
                        return Err(format!("操作 {i}：预期错误 {error:?}，实际 {actual:?}"));
                    }
                    last_error = actual;
                }
                Operation::Edit { changes, error } => {
                    let world = edited_world(&model.world, changes)?;
                    let actual = model.apply_world(world).err();
                    if &actual != error {
                        return Err(format!("操作 {i}：预期错误 {error:?}，实际 {actual:?}"));
                    }
                    last_error = actual;
                }
            }
        }
        if last_error != self.error {
            return Err(format!(
                "最终错误不匹配：预期 {:?}，实际 {last_error:?}",
                self.error
            ));
        }
        Ok(model)
    }
    pub fn resume(&self) -> Result<Model, String> {
        let mut model = self.replay_operations()?;
        model.recorder = Some(Recorder {
            scene: self.scene,
            operations: self.operations.clone(),
            failure: None,
        });
        if self.error.is_some() {
            let failure = Snapshot::capture(&model, self.error.clone());
            model.recorder.as_mut().unwrap().failure = Some(Box::new(failure));
        }
        Ok(model)
    }
}

pub fn default_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("diagnostics")
}
