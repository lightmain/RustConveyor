//! Diagnostic replay starts at the preset and re-executes every model operation.
//! Queue values below are for inspection/verification, never lossy state import.
use crate::model::{Model, SCENES, SIDES, Tile, TilePatch, World, coord};
use rust_conveyor::grid_adapter::{Cell, Config, LineArm, PortState};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, LinkedList};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use web_time::{SystemTime, UNIX_EPOCH};

const SCHEMA: u32 = 4;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TileData {
    Source,
    Belt {
        facing: usize,
        input: usize,
        branches: Vec<usize>,
    },
    Ports {
        ports: [u8; 4],
    },
}
impl TileData {
    fn from_tile(tile: &Tile) -> Self {
        let side = |d| SIDES.iter().position(|&s| s == d).unwrap();
        match tile {
            Tile::Source => Self::Source,
            Tile::Ports { ports } => Self::Ports {
                ports: ports.map(|p| match p {
                    PortState::Closed => 0,
                    PortState::Input => 1,
                    PortState::Output => 2,
                }),
            },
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
            Self::Ports { ports } => {
                use PortState as P;
                let mut states = [P::Closed; 4];
                for (i, &p) in ports.iter().enumerate() {
                    states[i] = match p {
                        0 => P::Closed,
                        1 => P::Input,
                        2 => P::Output,
                        _ => return Err("无效端口状态".into()),
                    };
                }
                Tile::Ports { ports: states }
            }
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
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EditIntent {
    Build { path: Vec<[i32; 2]>, facing: usize },
    Delete { region: Vec<[i32; 2]> },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemPlacement {
    cell: [i32; 2],
    side: usize,
    incoming: bool,
    progress: f64,
}
impl ItemPlacement {
    pub fn from_physical(arm: LineArm, progress: f64) -> Self {
        Self {
            cell: [arm.position.x, arm.position.y],
            side: arm.side as usize,
            incoming: arm.incoming,
            progress,
        }
    }
    fn physical(&self) -> Result<(LineArm, f64), String> {
        Ok((
            LineArm {
                position: coord(self.cell[0], self.cell[1]),
                side: *SIDES.get(self.side).ok_or("无效方向编号")?,
                incoming: self.incoming,
            },
            self.progress,
        ))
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
pub fn patch_data(patch: &TilePatch) -> Vec<Change> {
    patch
        .iter()
        .map(|(p, tile)| (p.x, p.y, tile.as_ref().map(TileData::from_tile)))
        .collect()
}
fn edited_patch(changes: &[Change]) -> Result<TilePatch, String> {
    let mut result = TilePatch::new();
    let mut seen = BTreeSet::new();
    for (x, y, tile) in changes {
        if x.abs_diff(0) > 100_000 || y.abs_diff(0) > 100_000 || !seen.insert((*x, *y)) {
            return Err("无效或重复的编辑坐标".into());
        }
        let p = coord(*x, *y);
        if let Some(tile) = tile {
            result.insert(p, Some(tile.tile()?));
        } else {
            result.insert(p, None);
        }
    }
    Ok(result)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum Operation {
    SeedGrid {
        items: Vec<(i32, i32, f64)>,
    },
    Gesture {
        intent: EditIntent,
        changes: Vec<Change>,
        error: Option<String>,
    },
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
    /// A legacy snapshot imports its final geometry as a new initial state.
    Import {
        world: WorldData,
        items: Vec<ItemPlacement>,
    },
    MidBeltInsert {
        placement: ItemPlacement,
        #[serde(default)]
        tag: u32,
        error: Option<String>,
    },
    MidBeltExtract {
        item: u64,
        error: Option<String>,
    },
    SplitRouting {
        cell: [i32; 2],
        mode: String,
        values: [i64; 3],
        strict: bool,
    },
    SourceTag {
        cell: [i32; 2],
        tag: u32,
    },
    SegmentStep {
        cell: [i32; 2],
        step: u64,
    },
}
impl Operation {
    fn error(&self) -> Option<String> {
        match self {
            Self::Gesture { error, .. }
            | Self::Edit { error, .. }
            | Self::MidBeltInsert { error, .. }
            | Self::MidBeltExtract { error, .. } => error.clone(),
            Self::FailedStep { error } => Some(error.clone()),
            Self::SeedGrid { .. }
            | Self::Import { .. }
            | Self::MergePriorities { .. }
            | Self::Steps { .. }
            | Self::SplitRouting { .. }
            | Self::SourceTag { .. }
            | Self::SegmentStep { .. } => None,
        }
    }
}
pub struct Recorder {
    pub scene: usize,
    pub operations: LinkedList<Operation>,
    pub failure: Option<Failure>,
}
#[derive(Clone, Debug)]
pub struct Failure {
    pub error: String,
    pub frame: u64,
    pub operation_count: usize,
    pub view: Option<ViewContext>,
}
impl Recorder {
    pub fn new(scene: usize) -> Self {
        Self {
            scene,
            operations: LinkedList::new(),
            failure: None,
        }
    }
    pub fn step(&mut self, result: &Result<(), String>) {
        if let Err(error) = result {
            self.operations.push_back(Operation::FailedStep {
                error: error.clone(),
            });
        } else if let Some(Operation::Steps { count }) = self.operations.back_mut() {
            *count += 1;
        } else {
            self.operations.push_back(Operation::Steps { count: 1 });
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
    /// Gesture, model prepare/core/publish, motion, drawing, complete update.
    #[serde(default)]
    pub timing_ns: [u64; 8],
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GestureData {
    pub start: [i32; 2],
    pub end: [i32; 2],
    pub erase: bool,
    pub vertical_first: bool,
}
fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct QueueItem {
    pub id: u64,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub tag: u32,
    pub distance: f64,
    pub position: f64,
    pub cell_id: u64,
    pub cell: [i32; 2],
    pub progress: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Segment {
    pub id: u32,
    pub path: Vec<[i32; 2]>,
    pub cell_ids: Vec<u64>,
    pub entrance_space: f64,
    pub input_priority: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merge_priorities: Vec<u32>,
    pub output_priority: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub split_routing: String,
    pub inputs: String,
    pub outputs: String,
    pub queue: Vec<QueueItem>,
    pub length: f64,
    #[serde(default)]
    pub step_units: u64,
    pub node_hold: String,
    #[serde(default)]
    pub arm_records: Vec<ArmData>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ArmData {
    pub id: u64,
    pub cell_id: u64,
    pub cell: [i32; 2],
    pub side: usize,
    pub incoming: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct JunctionData {
    pub cell_id: u64,
    pub cell: [i32; 2],
    pub input_cursor: usize,
    pub output_cursor: usize,
    pub levels: [u32; 4],
    pub hold: Option<(u64, usize)>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct State {
    pub frame: u64,
    pub time: f64,
    pub initial: u64,
    pub produced: u64,
    pub consumed: u64,
    pub removed: u64,
    pub transferred: u64,
    pub items: usize,
    pub world: WorldData,
    pub segments: Vec<Segment>,
    pub validation_error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub junctions: Vec<JunctionData>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub self_edge_guards: Vec<[u64; 2]>,
}
impl State {
    pub(crate) fn capture(model: &Model) -> Result<Self, String> {
        let sim = &model.sim;
        let stats = sim.stats();
        let mut segments = Vec::new();
        for id in sim.active_ids() {
            let mut path: Vec<_> = sim
                .line_path(id)
                .map_err(|e| e.to_string())?
                .iter()
                .map(|arm| arm.position)
                .collect();
            path.dedup();
            let o = sim.object(id).map_err(|e| e.to_string())?;
            let mut queue = Vec::new();
            for i in 0..o.queue.len() {
                let (item, distance) = o.queue.at(i).map_err(|e| e.to_string())?;
                let tag = sim.item_tag(item).unwrap_or_default().0;
                let (_, position) = sim.locate(item).map_err(|e| e.to_string())?;
                let loc = sim.grid_location(item).map_err(|e| e.to_string())?;
                queue.push(QueueItem {
                    id: item.0,
                    tag,
                    distance: sim.config().units_to_meters(distance as u64),
                    position,
                    cell_id: loc.cell.0,
                    cell: [loc.position.x, loc.position.y],
                    progress: loc.progress,
                });
            }
            let split_routing = match o.split_routing() {
                rust_conveyor::grid_adapter::SplitRouting::RoundRobin => String::new(),
                other => format!("{other:?}"),
            };
            segments.push(Segment {
                id: id.0,
                path: path.iter().map(|p| [p.x, p.y]).collect(),
                cell_ids: path.iter().map(|p| sim.cell_at(*p).unwrap().0.0).collect(),
                entrance_space: o.entrance_space(),
                input_priority: o.priority,
                merge_priorities: o.merge_priorities().to_vec(),
                output_priority: o.output_priority,
                split_routing,
                inputs: format!("{:?}", o.inputs),
                outputs: format!("{:?} / {:?}", o.output, o.extra_outputs),
                queue,
                length: o.metric_length(),
                step_units: o.step_units(),
                node_hold: format!("input {:?}", o.node_reservation()),
                arm_records: sim
                    .line_path(id)
                    .map_err(|e| e.to_string())?
                    .iter()
                    .map(|arm| ArmData {
                        id: arm.id.0,
                        cell_id: arm.cell.0,
                        cell: [arm.position.x, arm.position.y],
                        side: SIDES.iter().position(|&d| d == arm.side).unwrap(),
                        incoming: arm.incoming,
                    })
                    .collect(),
            });
        }
        let junctions = model
            .cells
            .keys()
            .filter_map(|&p| {
                let (id, _) = sim.cell_at(p)?;
                let state = sim.junction_state(id)?;
                let side = |d| SIDES.iter().position(|&s| s == d).unwrap();
                Some(JunctionData {
                    cell_id: id.0,
                    cell: [p.x, p.y],
                    input_cursor: side(state.input_cursor),
                    output_cursor: side(state.output_cursor),
                    levels: state.levels,
                    hold: state.hold.map(|(id, d)| (id.0, side(d))),
                })
            })
            .collect();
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
            junctions,
            self_edge_guards: sim
                .self_edge_guards()
                .map(|(tail, head)| [tail.0, head.0])
                .collect(),
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema: u32,
    pub viewer_version: String,
    pub platform: String,
    pub created_unix_ms: u128,
    pub scene: usize,
    pub scene_name: String,
    pub config: [f64; 3],
    pub directions: String,
    pub error: Option<String>,
    pub operations: Vec<Operation>,
    pub state: Option<State>,
    pub state_capture_error: Option<String>,
    pub view: Option<ViewContext>,
}
impl Snapshot {
    pub fn is_legacy(&self) -> bool {
        [2, 3].contains(&self.schema)
    }
    /// Deliberate layout-only import, useful when an old diagnostic lacks
    /// enough information to recover tight item queues.
    pub fn import_layout(&self) -> Result<Model, String> {
        let mut layout = self.clone();
        let state = layout.state.as_mut().ok_or("快照缺少最终布局")?;
        state.items = 0;
        for segment in &mut state.segments {
            segment.queue.clear();
        }
        layout.migrate_legacy()
    }
    pub fn capture(model: &Model, error: Option<String>) -> Self {
        let mut snapshot = Self::journal(model, error);
        let state = State::capture(model);
        snapshot.state_capture_error = state.as_ref().err().cloned();
        snapshot.state = state.ok();
        snapshot
    }
    fn journal(model: &Model, error: Option<String>) -> Self {
        let recorder = model
            .recorder
            .as_ref()
            .expect("model recording initialized");
        let config = Config::default();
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
            config: [1.0, config.step_meters(), config.minimum_meters()],
            directions: "0=north, 1=east, 2=south, 3=west".into(),
            error,
            operations: recorder.operations.iter().cloned().collect(),
            state_capture_error: None,
            state: None,
            view: None,
        }
    }
    /// Materialize the frozen failure only on explicit diagnostic export.
    pub fn failure(model: &Model) -> Result<Self, String> {
        let Some(failure) = model.recorder.as_ref().and_then(|r| r.failure.as_ref()) else {
            let last_error = model
                .recorder
                .as_ref()
                .and_then(|r| r.operations.back())
                .and_then(Operation::error);
            return Ok(Self::capture(model, last_error));
        };
        let mut snapshot = Self::journal(model, Some(failure.error.clone()));
        snapshot.operations.truncate(failure.operation_count);
        snapshot.view = failure.view.clone();
        let replay = snapshot.replay_operations()?;
        if replay.sim.stats().frame != failure.frame {
            return Err("错误日志的冻结帧不一致".into());
        }
        let state = State::capture(&replay);
        snapshot.state_capture_error = state.as_ref().err().cloned();
        snapshot.state = state.ok();
        Ok(snapshot)
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read(path: &Path) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| format!("读取快照失败：{e}"))?;
        Self::decode(&data)
    }
    pub fn from_bytes(data: &[u8]) -> Result<Self, String> {
        Self::decode(data)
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
    pub fn to_compact_json(&self) -> Result<String, String> {
        let value = serde_json::to_value(self).map_err(|e| e.to_string())?;
        Ok(format_compact_json(&value))
    }
    pub fn filename(&self) -> String {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        format!(
            "snapshot-{timestamp}-frame-{}.json",
            self.state.as_ref().map_or(0, |s| s.frame)
        )
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write(&self, directory: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(directory).map_err(|e| format!("创建诊断目录失败：{e}"))?;
        let data = self.to_compact_json()?;
        let path = directory.join(self.filename());
        std::fs::write(&path, data).map_err(|e| format!("写入快照失败：{e}"))?;
        Ok(path)
    }
    pub fn replay(&self) -> Result<Model, String> {
        if self.schema != SCHEMA {
            return Err(
                "旧快照不支持严格重放；--load-snapshot 显式迁移布局与物品，或使用原代码版本".into(),
            );
        }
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
        if self.schema != SCHEMA
            || self.config != [1.0, config.step_meters(), config.minimum_meters()]
        {
            return Err("快照版本或模拟配置不兼容".into());
        }
        let mut model = Model::new(self.scene)?;
        // Replay itself must not make another full copy of the input journal.
        model.recorder = None;
        let mut last_error = None;
        for (i, operation) in self.operations.iter().enumerate() {
            match operation {
                Operation::SeedGrid { items } => {
                    model.seed_items(
                        &items
                            .iter()
                            .map(|&(x, y, d)| (coord(x, y), d))
                            .collect::<Vec<_>>(),
                    )?;
                    last_error = None;
                }
                Operation::Gesture {
                    intent,
                    changes,
                    error,
                } => {
                    let prepared = model.intent_patch(intent);
                    let actual_changes = prepared.as_ref().map(patch_data).unwrap_or_default();
                    if actual_changes != *changes {
                        return Err(format!("操作 {i}：手势推导的四口变更不一致"));
                    }
                    let actual = model.apply_intent(intent.clone()).err();
                    if &actual != error {
                        return Err(format!("操作 {i}：预期错误 {error:?}，实际 {actual:?}"));
                    }
                    last_error = actual;
                }
                Operation::Import { world, items } => {
                    model = Model::new(9)?;
                    model.recorder = None;
                    let world = world
                        .iter()
                        .map(|(x, y, t)| Ok((coord(*x, *y), t.tile()?)))
                        .collect::<Result<World, String>>()?;
                    model.initialize(world)?;
                    model
                        .sim
                        .seed_arm_items(
                            &items
                                .iter()
                                .map(ItemPlacement::physical)
                                .collect::<Result<Vec<_>, _>>()?,
                        )
                        .map_err(|e| format!("迁移物品失败：{e}"))?;
                    last_error = None;
                }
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
                    let patch = edited_patch(changes)?;
                    let actual = model.apply_patch(patch).err();
                    if &actual != error {
                        return Err(format!("操作 {i}：预期错误 {error:?}，实际 {actual:?}"));
                    }
                    last_error = actual;
                }
                Operation::MidBeltInsert {
                    placement,
                    tag,
                    error,
                } => {
                    let (arm, progress) = placement.physical()?;
                    let actual = model
                        .insert_mid_belt_tagged(
                            arm,
                            progress,
                            rust_conveyor::grid_adapter::ItemTag(*tag),
                        )
                        .err();
                    if &actual != error {
                        return Err(format!("操作 {i}：预期错误 {error:?}，实际 {actual:?}"));
                    }
                    last_error = actual;
                }
                Operation::MidBeltExtract { item, error } => {
                    let actual = model
                        .extract_mid_belt_item(rust_conveyor::grid_adapter::ItemId(*item))
                        .err();
                    if &actual != error {
                        return Err(format!("操作 {i}：预期错误 {error:?}，实际 {actual:?}"));
                    }
                    last_error = actual;
                }
                Operation::SplitRouting {
                    cell,
                    mode,
                    values,
                    strict,
                } => {
                    use rust_conveyor::grid_adapter::{
                        ItemTag, RatioMode, SlotFilter, SplitRouting,
                    };
                    let routing = match mode.as_str() {
                        "round_robin" => SplitRouting::RoundRobin,
                        "priority" => SplitRouting::Priority {
                            levels: [values[0] as u32, values[1] as u32, values[2] as u32],
                        },
                        "filter" => SplitRouting::Filter {
                            filters: values.map(|v| {
                                if v < 0 {
                                    SlotFilter::Any
                                } else {
                                    SlotFilter::Only(ItemTag(v as u32))
                                }
                            }),
                            strict: *strict,
                        },
                        "ratio" => SplitRouting::Ratio {
                            weights: [values[0] as u32, values[1] as u32, values[2] as u32],
                            mode: if *strict {
                                RatioMode::Strict
                            } else {
                                RatioMode::WorkConserving
                            },
                        },
                        _ => return Err(format!("操作 {i}：未知分流路由模式 {mode}")),
                    };
                    model.set_split_routing(coord(cell[0], cell[1]), routing)?;
                    last_error = None;
                }
                Operation::SourceTag { cell, tag } => {
                    model.set_source_tag(
                        coord(cell[0], cell[1]),
                        rust_conveyor::grid_adapter::ItemTag(*tag),
                    )?;
                    last_error = None;
                }
                Operation::SegmentStep { cell, step } => {
                    model.set_segment_step(coord(cell[0], cell[1]), *step)?;
                    last_error = None;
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
        if [2, 3].contains(&self.schema) {
            return self.migrate_legacy();
        }
        let mut model = self.replay_operations()?;
        model.recorder = Some(Recorder {
            scene: self.scene,
            operations: self.operations.iter().cloned().collect(),
            failure: None,
        });
        if let Some(error) = &self.error {
            model.recorder.as_mut().unwrap().failure = Some(Failure {
                error: error.clone(),
                frame: model.sim.stats().frame,
                operation_count: self.operations.len(),
                view: self.view.clone(),
            });
        }
        Ok(model)
    }
    fn migrate_legacy(&self) -> Result<Model, String> {
        let config = Config::default();
        if self.config != [1.0, config.step_meters(), config.minimum_meters()] {
            return Err("旧快照模拟配置不兼容，拒绝迁移".into());
        }
        let state = self
            .state
            .as_ref()
            .ok_or("旧快照缺少最终布局，无法显式迁移；请使用原代码版本重放")?;
        if state.validation_error.is_some() {
            return Err("旧快照世界校验失败，不能迁移".into());
        }
        let world = state
            .world
            .iter()
            .map(|(x, y, t)| Ok((coord(*x, *y), t.tile()?)))
            .collect::<Result<World, String>>()?;
        let mut world = crate::model::migrate_legacy_world(world)?;
        let mut items = Vec::new();
        let mut physical_ports = std::collections::BTreeMap::new();
        for segment in &state.segments {
            for arm in &segment.arm_records {
                let ports = physical_ports
                    .entry(coord(arm.cell[0], arm.cell[1]))
                    .or_insert([PortState::Closed; 4]);
                let side = *SIDES.get(arm.side).ok_or("旧快照方向无效")?;
                ports[side as usize] = if arm.incoming {
                    PortState::Input
                } else {
                    PortState::Output
                };
            }
            for item in &segment.queue {
                if segment.arm_records.is_empty() {
                    return Err("旧快照缺少物品所属半格臂，无法无歧义迁移；请使用原代码版本".into());
                }
                let rank =
                    ((item.position * 2.0).floor() as usize).min(segment.arm_records.len() - 1);
                let arm = &segment.arm_records[rank];
                if arm.cell != item.cell {
                    return Err("旧快照物品臂归属不一致，拒绝迁移".into());
                }
                items.push(ItemPlacement {
                    cell: arm.cell,
                    side: arm.side,
                    incoming: arm.incoming,
                    progress: item.position - rank as f64 * 0.5,
                });
            }
        }
        for (p, ports) in physical_ports {
            let cell = Cell::from_ports(p, ports).map_err(|e| format!("旧快照端口无效：{e}"))?;
            world.insert(p, Tile::from_cell(cell));
        }
        if items.len() != state.items {
            return Err("旧快照物品数与队列不符".into());
        }
        let mut model = Model::new(9)?;
        model.recorder = None;
        model.initialize(world)?;
        model.sim.seed_arm_items(&items.iter().map(ItemPlacement::physical)
            .collect::<Result<Vec<_>,_>>()?).map_err(|e| format!(
                "旧快照物品位置无法满足当前间距，拒绝迁移：{e}；请使用原代码版本，或单独导入布局"))?;
        model.recorder = Some(Recorder::new(9));
        model
            .recorder
            .as_mut()
            .unwrap()
            .operations
            .push_back(Operation::Import {
                world: world_data(&model.world),
                items,
            });
        for junction in &state.junctions {
            let p = coord(junction.cell[0], junction.cell[1]);
            if let Some(cell) = model.cells.get(&p).filter(|c| c.is_merge()) {
                let levels: Vec<_> = cell
                    .inputs
                    .into_iter()
                    .flatten()
                    .map(|d| junction.levels[d as usize])
                    .collect();
                model.set_merge_priorities(p, &levels)?;
            }
        }
        Ok(model)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn default_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("diagnostics")
}

/// Formats JSON with readable top-level sections while keeping short leaf
/// records (coordinates, queue items, arm records, single operations) on one
/// line so diagnostic snapshots stay compact and scannable.
fn format_compact_json(value: &serde_json::Value) -> String {
    const INLINE_LIMIT: usize = 160;
    fn write_val(v: &serde_json::Value, indent: usize, out: &mut String) {
        let compact = serde_json::to_string(v).unwrap_or_default();
        if compact.len() <= INLINE_LIMIT && !compact.contains('\n') {
            out.push_str(&compact);
            return;
        }
        match v {
            serde_json::Value::Array(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push_str("[\n");
                let child_indent = indent + 2;
                for (i, item) in items.iter().enumerate() {
                    for _ in 0..child_indent {
                        out.push(' ');
                    }
                    write_val(item, child_indent, out);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                for _ in 0..indent {
                    out.push(' ');
                }
                out.push(']');
            }
            serde_json::Value::Object(map) => {
                if map.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push_str("{\n");
                let child_indent = indent + 2;
                let len = map.len();
                for (i, (k, val)) in map.iter().enumerate() {
                    for _ in 0..child_indent {
                        out.push(' ');
                    }
                    out.push_str(&serde_json::to_string(k).unwrap_or_default());
                    out.push_str(": ");
                    write_val(val, child_indent, out);
                    if i + 1 < len {
                        out.push(',');
                    }
                    out.push('\n');
                }
                for _ in 0..indent {
                    out.push(' ');
                }
                out.push('}');
            }
            _ => out.push_str(&compact),
        }
    }
    let mut out = String::new();
    write_val(value, 0, &mut out);
    out.push('\n');
    out
}
