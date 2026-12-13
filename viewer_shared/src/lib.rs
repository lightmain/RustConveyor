pub mod canvas;
pub mod diagnostics;
pub mod inspect;
pub mod model;
#[cfg(test)]
mod model_tests;
#[cfg(not(target_arch = "wasm32"))]
mod profile;
#[cfg(not(target_arch = "wasm32"))]
mod ui_verify;
#[cfg(test)]
mod viewer_tests;

use canvas::{CanvasFrame, CanvasPainter};
use egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
use model::{Model, SCENES, Tile, TilePatch, coord, rectangle, route, vector};
#[cfg(not(target_arch = "wasm32"))]
use rust_conveyor::grid_adapter::Output;
use rust_conveyor::grid_adapter::{
    Cell, Coord, Direction, ItemTag, LineArm, RatioMode, SegmentId, SlotFilter, SplitRouting,
};
use std::collections::BTreeMap;
use std::time::Duration;
use web_time::Instant;

type SnapshotExporter = Box<dyn FnMut(&str, &str) -> Result<String, String>>;

const INK: Color32 = Color32::from_rgb(17, 23, 29);
const TEAL: Color32 = Color32::from_rgb(96, 220, 193);
const ORANGE: Color32 = Color32::from_rgb(255, 170, 67);
const GREEN: Color32 = Color32::from_rgb(110, 234, 142);
const MUTED: Color32 = Color32::from_rgb(142, 157, 166);
#[cfg(target_arch = "wasm32")]
const DOCS_URL: &str = "./docs/zh/";
#[cfg(not(target_arch = "wasm32"))]
const DOCS_URL: &str = "https://lightmain.github.io/conveyor-belt-engine/docs/zh/";
const TAG_PALETTE: [(u32, &str, Color32); 4] = [
    (0, "T0", Color32::from_rgb(88, 174, 255)),
    (1, "T1", Color32::from_rgb(255, 196, 61)),
    (2, "T2", Color32::from_rgb(80, 224, 146)),
    (3, "T3", Color32::from_rgb(245, 110, 178)),
];

fn tag_color(tag: ItemTag) -> Color32 {
    TAG_PALETTE[(tag.0 as usize) % TAG_PALETTE.len()].2
}

/// Host-independent control actions. Pointer edits use the same gesture
/// processor below, so neither host mutates the simulator through its ECS.
#[derive(Clone, Copy)]
pub enum ViewerCommand {
    ToggleRun,
    SingleStep,
    Reset,
    InspectTool,
    BeltTool,
    SourceTool,
    MidBeltTool,
    Rotate,
    Cancel,
    Fit,
    ExportSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Inspect,
    Belt,
    Source,
    MidBelt,
}
struct Gesture {
    start: Coord,
    end: Coord,
    erase: bool,
    vertical_first: bool,
}
pub struct Viewer {
    model: Model,
    scene: usize,
    running: bool,
    rate: f64,
    accumulator: f64,
    clock: Instant,
    tool: Tool,
    insert_tag: ItemTag,
    facing: Direction,
    selected: Option<Coord>,
    selected_arm: Option<LineArm>,
    flow_window_frames: usize,
    debug: bool,
    zoom: f32,
    pan: Vec2,
    center: Vec2,
    gesture: Option<Gesture>,
    panning: bool,
    fit: bool,
    message: String,
    error: bool,
    hits: BTreeMap<String, Rect>,
    canvas_rect: Rect,
    origin: Pos2,
    cell_size: f32,
    #[cfg(not(target_arch = "wasm32"))]
    verification: Option<ui_verify::Verification>,
    #[cfg(not(target_arch = "wasm32"))]
    snapshot_directory: std::path::PathBuf,
    #[cfg(not(target_arch = "wasm32"))]
    last_snapshot: Option<std::path::PathBuf>,
    snapshot_exporter: Option<SnapshotExporter>,
    timing_ns: [u64; 8],
    native_canvas: bool,
    canvas_texture: Option<egui::TextureId>,
    canvas_frame: Option<CanvasFrame>,
    startup_fit: bool,
    #[cfg(not(target_arch = "wasm32"))]
    profile: Option<profile::Profile>,
    display_items: Vec<(Pos2, f32, ItemTag)>,
    display_extract_ns: u64,
    #[cfg(not(target_arch = "wasm32"))]
    idle_probe: Option<profile::IdleProbe>,
}
impl Viewer {
    pub fn command(&mut self, command: ViewerCommand) {
        match command {
            ViewerCommand::ToggleRun => self.toggle(),
            ViewerCommand::SingleStep => {
                self.running = false;
                self.step();
            }
            ViewerCommand::Reset => self.reset(),
            ViewerCommand::InspectTool => {
                self.tool = Tool::Inspect;
                self.gesture = None;
                self.message = "选择/检查：左键点选任意段或半格臂并挂流量探针 · 右键清除".into();
                self.error = false;
            }
            ViewerCommand::BeltTool => self.tool = Tool::Belt,
            ViewerCommand::SourceTool => self.tool = Tool::Source,
            ViewerCommand::MidBeltTool => {
                self.tool = Tool::MidBelt;
                self.gesture = None;
                self.message = "中段插拔：左键点击带面放入物品 · 右键点击物品/带面摘除".into();
                self.error = false;
            }
            ViewerCommand::Rotate => {
                self.facing = match self.facing {
                    Direction::North => Direction::East,
                    Direction::East => Direction::South,
                    Direction::South => Direction::West,
                    Direction::West => Direction::North,
                }
            }
            ViewerCommand::Cancel => {
                self.gesture = None;
                self.panning = false;
            }
            ViewerCommand::Fit => self.fit = true,
            ViewerCommand::ExportSnapshot => self.export_snapshot(),
        }
    }

    pub fn new(scene: usize) -> Self {
        Self {
            model: Model::new(scene).expect("valid grid preset"),
            scene,
            running: false,
            rate: 1.0,
            accumulator: 0.0,
            clock: Instant::now(),
            tool: Tool::Belt,
            insert_tag: ItemTag::DEFAULT,
            facing: Direction::East,
            selected: None,
            selected_arm: None,
            flow_window_frames: 180,
            debug: true,
            zoom: 1.0,
            pan: Vec2::ZERO,
            center: Vec2::ZERO,
            gesture: None,
            panning: false,
            fit: true,
            message: "拖出路线，松开鼠标即可建造".into(),
            error: false,
            hits: BTreeMap::new(),
            canvas_rect: Rect::NOTHING,
            origin: Pos2::ZERO,
            cell_size: 44.0,
            #[cfg(not(target_arch = "wasm32"))]
            verification: None,
            #[cfg(not(target_arch = "wasm32"))]
            snapshot_directory: diagnostics::default_directory(),
            #[cfg(not(target_arch = "wasm32"))]
            last_snapshot: None,
            snapshot_exporter: None,
            timing_ns: [0; 8],
            native_canvas: false,
            canvas_texture: None,
            canvas_frame: None,
            startup_fit: true,
            #[cfg(not(target_arch = "wasm32"))]
            profile: None,
            display_items: Vec::new(),
            display_extract_ns: 0,
            #[cfg(not(target_arch = "wasm32"))]
            idle_probe: None,
        }
    }
    /// Register a custom snapshot exporter (e.g. browser file download on WebAssembly).
    pub fn set_snapshot_exporter(
        &mut self,
        exporter: impl FnMut(&str, &str) -> Result<String, String> + 'static,
    ) {
        self.snapshot_exporter = Some(Box::new(exporter));
    }
    /// Load a diagnostic snapshot JSON from raw bytes (used by drag-and-drop import).
    pub fn load_snapshot_bytes(&mut self, data: &[u8]) -> Result<(), String> {
        let snapshot = diagnostics::Snapshot::from_bytes(data)?;
        let legacy = snapshot.is_legacy();
        let model = snapshot.resume()?;
        self.scene = model
            .recorder
            .as_ref()
            .map(|r| r.scene)
            .unwrap_or(self.scene)
            .min(SCENES.len() - 1);
        self.model = model;
        self.running = false;
        self.accumulator = 0.0;
        self.gesture = None;
        self.selected_arm = None;
        self.selected = self
            .model
            .cells
            .iter()
            .find(|(_, cell)| cell.is_merge())
            .map(|(&p, _)| p);
        self.fit = true;
        self.error = false;
        self.message = if legacy {
            "已迁移旧快照布局与物品；帧、计数、身份和游标重新初始化".into()
        } else {
            "已重放快照操作；点击运行继续观察".into()
        };
        Ok(())
    }
    fn button(&mut self, ui: &mut egui::Ui, label: &str) -> egui::Response {
        let response = ui.button(label);
        self.hits.insert(label.into(), response.rect);
        response
    }
    fn selected_segment(&self) -> Option<SegmentId> {
        self.selected_arm
            .and_then(|arm| self.model.segment_of_arm(arm))
            .or_else(|| self.selected.and_then(|p| self.model.segment_at(p)))
    }
    fn reset(&mut self) {
        self.model = Model::new(self.scene).expect("valid preset");
        self.running = false;
        self.accumulator = 0.0;
        self.selected = None;
        self.selected_arm = None;
        self.gesture = None;
        self.fit = true;
        self.error = false;
        self.message = "已切换预设 · 模拟暂停".into();
    }
    fn step(&mut self) {
        let start = Instant::now();
        if let Err(e) = self.model.step() {
            self.message = e;
            self.error = true;
            self.running = false;
            self.freeze_failure_view(None);
        }
        self.timing_ns[5] += elapsed_ns(start);
    }
    fn view_context(&self, gesture: Option<&Gesture>) -> diagnostics::ViewContext {
        diagnostics::ViewContext {
            selected_cell: self.selected.map(|p| [p.x, p.y]),
            tool: match self.tool {
                Tool::Inspect => "inspect",
                Tool::Belt => "belt",
                Tool::Source => "source",
                Tool::MidBelt => "mid_belt",
            }
            .into(),
            facing: format!("{:?}", self.facing),
            debug: self.debug,
            zoom: self.zoom,
            pan: [self.pan.x, self.pan.y],
            center: [self.center.x, self.center.y],
            message: self.message.clone(),
            gesture: gesture.map(|g| diagnostics::GestureData {
                start: [g.start.x, g.start.y],
                end: [g.end.x, g.end.y],
                erase: g.erase,
                vertical_first: g.vertical_first,
            }),
            timing_ns: self.timing_ns,
        }
    }
    fn freeze_failure_view(&mut self, gesture: Option<&Gesture>) {
        let view = self.view_context(gesture);
        if let Some(recorder) = &mut self.model.recorder
            && let Some(snapshot) = &mut recorder.failure
        {
            snapshot.view = Some(view);
        }
    }
    fn export_snapshot(&mut self) {
        let exporting_retained_failure = self
            .model
            .recorder
            .as_ref()
            .is_some_and(|r| r.failure.is_some());
        let mut snapshot = match diagnostics::Snapshot::failure(&self.model) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.message = error;
                self.error = true;
                return;
            }
        };
        if snapshot.view.is_none() {
            snapshot.view = Some(self.view_context(self.gesture.as_ref()));
        }
        let kind = if exporting_retained_failure {
            "最近错误"
        } else {
            "当前"
        };
        if let Some(exporter) = &mut self.snapshot_exporter {
            let filename = snapshot.filename();
            let json = match snapshot.to_compact_json() {
                Ok(json) => json,
                Err(error) => {
                    self.message = error;
                    self.error = true;
                    return;
                }
            };
            match exporter(&filename, &json) {
                Ok(detail) => {
                    self.message = format!("已导出{kind}快照：{detail}");
                    self.error = false;
                }
                Err(error) => {
                    self.message = error;
                    self.error = true;
                }
            }
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        match snapshot.write(&self.snapshot_directory) {
            Ok(path) => {
                println!("SNAPSHOT {}", path.display());
                self.message = format!("已导出{kind}快照：{}", path.display());
                self.last_snapshot = Some(path);
                self.error = false;
            }
            Err(error) => {
                self.message = error;
                self.error = true;
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.message = "未配置网页快照导出器".into();
            self.error = true;
        }
    }
    fn toggle(&mut self) {
        self.running = !self.running;
        self.accumulator = 0.0;
        self.clock = Instant::now();
    }
    fn controls(&mut self, ui: &mut egui::Ui) {
        self.hits.clear();
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new("conveyor-belt-engine")
                .size(18.0)
                .strong()
                .color(TEAL),
        );
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("二维方格 · 队列技术验证")
                    .size(12.0)
                    .color(MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui
                    .small_button(egui::RichText::new("文档 ↗").color(TEAL).size(12.0))
                    .on_hover_text("打开在线文档（API 与技术原理）");
                self.hits.insert("文档".into(), r.rect);
                if r.clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(DOCS_URL));
                }
            });
        });
        ui.add_space(20.0);
        ui.label(egui::RichText::new("预设世界").color(MUTED));
        let previous = self.scene;
        let preset = egui::ComboBox::from_id_salt("preset")
            .width(224.0)
            .height(320.0)
            .selected_text(SCENES[self.scene])
            .show_ui(ui, |ui| {
                for (i, name) in SCENES.iter().enumerate() {
                    let r = ui.selectable_value(&mut self.scene, i, *name);
                    self.hits.insert(format!("preset-{i}"), r.rect);
                }
            });
        self.hits.insert("预设".into(), preset.response.rect);
        if previous != self.scene {
            self.reset();
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if self
                .button(ui, if self.running { "暂停" } else { "运行" })
                .clicked()
            {
                self.command(ViewerCommand::ToggleRun);
            }
            if self.button(ui, "单步").clicked() {
                self.command(ViewerCommand::SingleStep);
            }
            if self.button(ui, "重置").clicked() {
                self.command(ViewerCommand::Reset);
            }
        });
        ui.add(
            egui::Slider::new(&mut self.rate, 0.1..=8.0)
                .logarithmic(true)
                .text("倍速"),
        );
        ui.label(
            egui::RichText::new("按选中路线保持间距")
                .color(MUTED)
                .size(11.0),
        );
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);
        ui.label(egui::RichText::new("工具").color(MUTED));
        ui.horizontal(|ui| {
            let r = ui.selectable_label(self.tool == Tool::Inspect, "0  选择");
            self.hits.insert("选择".into(), r.rect);
            if r.clicked() {
                self.command(ViewerCommand::InspectTool);
            }
            let r = ui.selectable_label(self.tool == Tool::Belt, "1  传送带");
            self.hits.insert("传送带".into(), r.rect);
            if r.clicked() {
                self.command(ViewerCommand::BeltTool);
            }
        });
        ui.horizontal(|ui| {
            let r = ui.selectable_label(self.tool == Tool::Source, "2  无限源");
            self.hits.insert("无限源".into(), r.rect);
            if r.clicked() {
                self.command(ViewerCommand::SourceTool);
            }
            let r = ui.selectable_label(self.tool == Tool::MidBelt, "3  中段插拔");
            self.hits.insert("中段插拔".into(), r.rect);
            if r.clicked() {
                self.command(ViewerCommand::MidBeltTool);
            }
        });
        let arrow = match self.facing {
            Direction::North => "↑",
            Direction::East => "→",
            Direction::South => "↓",
            Direction::West => "←",
        };
        if self.tool == Tool::Inspect {
            ui.label(
                egui::RichText::new("只读检查：左键点选段/半格臂并测截面流量 · 右键清除")
                    .color(TEAL)
                    .size(12.0),
            );
        } else if self.tool == Tool::MidBelt {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("标签").color(MUTED).size(12.0));
                for (id, label, color) in TAG_PALETTE {
                    let selected = self.insert_tag == ItemTag(id);
                    let text = egui::RichText::new(label).color(color);
                    if ui.selectable_label(selected, text).clicked() {
                        self.insert_tag = ItemTag(id);
                    }
                }
            });
            ui.label(
                egui::RichText::new("左键带面放入 · 右键摘除物品（不删带）")
                    .color(TEAL)
                    .size(12.0),
            );
        } else {
            ui.label(
                egui::RichText::new(format!("方向 {arrow}   R 旋转"))
                    .color(MUTED)
                    .size(12.0),
            );
            ui.label(
                egui::RichText::new("无限源：供料，也无限吸收输入")
                    .color(MUTED)
                    .size(12.0),
            );
        }
        ui.add_space(10.0);
        let r = ui.checkbox(&mut self.debug, "显示段边界");
        self.hits.insert("显示段边界".into(), r.rect);
        if self.debug {
            ui.horizontal(|ui| {
                ui.colored_label(ORANGE, "● 段头");
                ui.colored_label(Color32::WHITE, "┄ 路径");
                ui.colored_label(GREEN, "● 段尾");
            });
        }
        ui.add_space(10.0);
        if self.button(ui, "导出诊断快照 · F8").clicked() {
            self.command(ViewerCommand::ExportSnapshot);
        }
        if let Some(frame) = self
            .model
            .recorder
            .as_ref()
            .and_then(|r| r.failure.as_ref())
            .map(|s| s.frame)
        {
            let mut clear_failure = false;
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("保留最近错误：帧 {frame}"))
                        .color(Color32::LIGHT_RED)
                        .size(11.0),
                );
                let r = ui
                    .small_button("×")
                    .on_hover_text("清除保留的错误帧，之后导出当前帧快照");
                self.hits.insert("清除保留错误".into(), r.rect);
                if r.clicked() {
                    clear_failure = true;
                }
            });
            if clear_failure {
                self.model.clear_retained_failure();
                self.error = false;
                self.message = "已清除保留错误 · 导出快照将捕获当前帧".into();
            }
        }
        ui.separator();
        ui.add_space(8.0);
        self.selection(ui);
        ui.add_space(12.0);
        ui.separator();
        let stats = self.model.sim.stats();
        ui.label(
            egui::RichText::new(format!(
                "{} 格  /  {} 段  /  {} 件",
                self.model.cells.len(),
                stats.objects,
                stats.items
            ))
            .color(MUTED),
        );
        ui.label(
            egui::RichText::new(format!(
                "帧 {}   ·   {:.2} s",
                stats.frame,
                self.model.sim.time()
            ))
            .color(MUTED)
            .size(12.0),
        );
        ui.label(
            egui::RichText::new(format!(
                "生成 {}   吸收 {}   删除 {}",
                stats.produced, stats.consumed, stats.removed
            ))
            .color(MUTED)
            .size(12.0),
        );
        if let Some(f) = self.model.sim.last_attempt() {
            ui.label(
                egui::RichText::new(format!(
                    "模拟帧 {:.1} μs · dt 1/60 s",
                    f.frame_total_ns as f64 / 1000.0
                ))
                .color(MUTED)
                .size(11.0),
            );
        }
        if self.debug {
            ui.label(
                egui::RichText::new(format!(
                    "编辑 {:.1} · 运动 {:.1} · 绘制 {:.1} · 更新 {:.1} μs",
                    self.timing_ns[0] as f64 / 1000.0,
                    self.timing_ns[5] as f64 / 1000.0,
                    self.timing_ns[6] as f64 / 1000.0,
                    self.timing_ns[7] as f64 / 1000.0,
                ))
                .color(MUTED)
                .size(10.0),
            );
        }
        ui.add_space(12.0);
        ui.colored_label(
            if self.error {
                Color32::LIGHT_RED
            } else {
                MUTED
            },
            &self.message,
        );
    }
    fn flow_window_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("流量窗口").color(MUTED).size(12.0));
            for (frames, label) in [(60usize, "1s"), (180, "3s"), (300, "5s")] {
                if ui
                    .selectable_label(self.flow_window_frames == frames, label)
                    .clicked()
                {
                    self.flow_window_frames = frames;
                }
            }
            if ui.small_button("清零").clicked() {
                self.model.clear_flow_history();
            }
        });
    }
    fn probe_flow_panel(&mut self, ui: &mut egui::Ui) {
        let Some(probe) = self.model.flow_probe() else {
            return;
        };
        let Some(pf) = self.model.probe_flow(self.flow_window_frames) else {
            return;
        };
        let arm = probe.arm;
        let side = match arm.side {
            Direction::North => "北",
            Direction::East => "东",
            Direction::South => "南",
            Direction::West => "西",
        };
        let kind = if arm.incoming { "入臂" } else { "出臂" };
        let mut clear_probe = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "截面 ({},{}) {side}{kind} {:.2}m",
                    arm.position.x, arm.position.y, probe.local_progress
                ))
                .color(TEAL)
                .size(12.0),
            );
            if ui.small_button("×").clicked() {
                clear_probe = true;
            }
        });
        if pf.capacity_per_sec > 0.0 {
            let load = (pf.items_per_sec / pf.capacity_per_sec) * 100.0;
            ui.label(
                egui::RichText::new(format!(
                    "  {:.2} 件/s · 负载 {:.1}%（{} 件 / {} 帧）",
                    pf.items_per_sec, load, pf.crossings, pf.window_frames
                ))
                .color(Color32::from_rgb(218, 232, 232))
                .size(12.0),
            );
        } else {
            ui.label(
                egui::RichText::new(format!(
                    "  {:.2} 件/s（{} 件 / {} 帧）",
                    pf.items_per_sec, pf.crossings, pf.window_frames
                ))
                .color(MUTED)
                .size(12.0),
            );
        }
        if clear_probe {
            self.model.set_flow_probe(None);
        }
    }
    fn selection(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.selected else {
            ui.strong("点击传送带查看队列与流量");
            ui.label(
                egui::RichText::new("按 0 切换纯选择工具，可点选任意半格臂并挂截面流量探针")
                    .color(MUTED)
                    .size(12.0),
            );
            if self.model.flow_probe().is_some() {
                ui.add_space(6.0);
                self.flow_window_controls(ui);
                self.probe_flow_panel(ui);
            }
            return;
        };
        if matches!(self.model.world.get(&p), Some(Tile::Source)) {
            ui.strong("∞ 无限物品源");
            ui.label(format!("格子 ({}, {})", p.x, p.y));
            ui.label("相邻带指向这里：吸收\n其余相邻带：从对应侧面供料");
            ui.add_space(6.0);
            let current = self.model.source_tag(p);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("供料标签").color(MUTED).size(12.0));
                for (id, label, color) in TAG_PALETTE {
                    let selected = current == ItemTag(id);
                    if ui
                        .selectable_label(selected, egui::RichText::new(label).color(color))
                        .clicked()
                    {
                        match self.model.set_source_tag(p, ItemTag(id)) {
                            Ok(()) => {
                                self.error = false;
                                self.message = format!("已设置无限源供料标签为 T{id}");
                            }
                            Err(err) => {
                                self.error = true;
                                self.message = err;
                            }
                        }
                    }
                }
            });
            ui.add_space(6.0);
            self.flow_window_controls(ui);
            let sf = self.model.source_flow(p, self.flow_window_frames);
            ui.label(
                egui::RichText::new(format!(
                    "供料 {:.2} · 吸收 {:.2} 件/s（{} 帧）",
                    sf.entered_per_sec, sf.exited_per_sec, sf.window_frames
                ))
                .color(TEAL)
                .size(12.0),
            );
            self.probe_flow_panel(ui);
            return;
        }
        let Some(id) = self.selected_segment() else {
            return;
        };
        let is_junction_stub = self.model.segment_at(p) != Some(id);
        if !is_junction_stub && self.model.cells[&p].is_merge() {
            let o = self.model.sim.object(id).unwrap();
            let mut levels: Vec<_> = (0..o.input_count())
                .map(|slot| o.merge_priorities().get(slot).copied().unwrap_or(0))
                .collect();
            ui.strong("合并入口优先等级");
            ui.label(
                egui::RichText::new("数值越大越优先；同级轮流，空入口跳过")
                    .size(11.0)
                    .color(MUTED),
            );
            let mut changed = false;
            for (slot, level) in levels.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let side = self.model.cells[&p].inputs[slot].unwrap();
                    let label = match side {
                        Direction::West => "西侧",
                        Direction::East => "东侧",
                        Direction::North => "北侧",
                        Direction::South => "南侧",
                    };
                    ui.label(label);
                    let response = ui.add(egui::DragValue::new(level).range(0..=u32::MAX).speed(1));
                    self.hits
                        .insert(format!("merge-priority-{slot}"), response.rect);
                    changed |= response.changed();
                });
            }
            if changed {
                if let Err(error) = self.model.set_merge_priorities(p, &levels) {
                    self.message = error;
                    self.error = true;
                } else {
                    self.message = "已调整合并入口优先等级".into();
                }
            }
            ui.add_space(6.0);
        }
        if !is_junction_stub && self.model.cells[&p].is_split() {
            let o = self.model.sim.object(id).unwrap();
            let count = o.output_count();
            let current = o.split_routing();
            let mut next_routing = current;
            let mut changed = false;
            ui.strong("分流出口路由");
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(matches!(current, SplitRouting::RoundRobin), "轮询")
                    .clicked()
                {
                    next_routing = SplitRouting::RoundRobin;
                    changed = true;
                }
                if ui
                    .selectable_label(matches!(current, SplitRouting::Priority { .. }), "优先")
                    .clicked()
                {
                    let mut levels = [0u32; 3];
                    levels[0] = 1;
                    next_routing = SplitRouting::Priority { levels };
                    changed = true;
                }
                if ui
                    .selectable_label(matches!(current, SplitRouting::Filter { .. }), "过滤")
                    .clicked()
                {
                    next_routing = SplitRouting::Filter {
                        filters: [SlotFilter::Any; 3],
                        strict: true,
                    };
                    changed = true;
                }
                if ui
                    .selectable_label(matches!(current, SplitRouting::Ratio { .. }), "比例")
                    .clicked()
                {
                    let mut weights = [0u32; 3];
                    for w in weights.iter_mut().take(count) {
                        *w = 1;
                    }
                    next_routing = SplitRouting::Ratio {
                        weights,
                        mode: RatioMode::WorkConserving,
                    };
                    changed = true;
                }
            });
            let side_label = |side: Direction| match side {
                Direction::West => "西侧",
                Direction::East => "东侧",
                Direction::North => "北侧",
                Direction::South => "南侧",
            };
            match &mut next_routing {
                SplitRouting::RoundRobin => {}
                SplitRouting::Priority { levels } => {
                    ui.label(
                        egui::RichText::new("数值越大越优先；堵塞时自动溢出至低优先级")
                            .size(11.0)
                            .color(MUTED),
                    );
                    for (slot, level) in levels.iter_mut().enumerate().take(count) {
                        ui.horizontal(|ui| {
                            ui.label(side_label(self.model.cells[&p].outputs[slot].unwrap()));
                            changed |= ui
                                .add(egui::DragValue::new(level).range(0..=u32::MAX).speed(1))
                                .changed();
                        });
                    }
                }
                SplitRouting::Filter { filters, strict } => {
                    changed |= ui
                        .checkbox(strict, "严格等待（匹配件不溢出到通配口）")
                        .changed();
                    for (slot, filter) in filters.iter_mut().enumerate().take(count) {
                        ui.horizontal(|ui| {
                            ui.label(side_label(self.model.cells[&p].outputs[slot].unwrap()));
                            if ui
                                .selectable_label(*filter == SlotFilter::Any, "通配")
                                .clicked()
                            {
                                *filter = SlotFilter::Any;
                                changed = true;
                            }
                            for (tid, label, color) in TAG_PALETTE {
                                let target = SlotFilter::Only(ItemTag(tid));
                                if ui
                                    .selectable_label(
                                        *filter == target,
                                        egui::RichText::new(label).color(color),
                                    )
                                    .clicked()
                                {
                                    *filter = target;
                                    changed = true;
                                }
                            }
                        });
                    }
                }
                SplitRouting::Ratio { weights, mode } => {
                    let mut is_strict = *mode == RatioMode::Strict;
                    if ui
                        .checkbox(&mut is_strict, "严格配比（单口堵则反压等待）")
                        .changed()
                    {
                        *mode = if is_strict {
                            RatioMode::Strict
                        } else {
                            RatioMode::WorkConserving
                        };
                        changed = true;
                    }
                    for (slot, w) in weights.iter_mut().enumerate().take(count) {
                        ui.horizontal(|ui| {
                            ui.label(side_label(self.model.cells[&p].outputs[slot].unwrap()));
                            changed |= ui.add(egui::DragValue::new(w).range(0..=100)).changed();
                        });
                    }
                }
            }
            if changed {
                match self.model.set_split_routing(p, next_routing) {
                    Ok(()) => {
                        self.error = false;
                        self.message = "已更新分流出口路由".into();
                    }
                    Err(error) => {
                        self.error = true;
                        self.message = error;
                    }
                }
            }
            ui.add_space(6.0);
        }
        let o = self.model.sim.object(id).unwrap();
        let cfg = self.model.sim.config();
        let current_step = o.step_units();
        ui.strong(format!("段 S{}  ·  L = {}", id.0, o.metric_length()));
        if is_junction_stub {
            ui.label(
                egui::RichText::new("交汇格过渡半臂（带速随格心同步）")
                    .color(ORANGE)
                    .size(12.0),
            );
        } else {
            if self.model.cells[&p].is_merge() {
                ui.label("合并中心 → 公共输出段");
            }
            if self.model.cells[&p].is_split() {
                ui.label("公共输入段 → 分离中心");
            }
        }
        const SPEED_TIERS: [(u64, &str, Color32); 5] = [
            (0, "停", Color32::from_rgb(220, 118, 118)),
            (32_000, "0.5x", Color32::from_rgb(122, 165, 224)),
            (64_000, "1x", Color32::from_rgb(176, 198, 199)),
            (128_000, "2x", Color32::from_rgb(245, 180, 72)),
            (192_000, "3x", Color32::from_rgb(80, 224, 216)),
        ];
        let mut next_step = None;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("带速").color(MUTED).size(12.0));
            for (step_u, label, color) in SPEED_TIERS {
                if ui
                    .selectable_label(
                        current_step == step_u,
                        egui::RichText::new(label).color(color),
                    )
                    .clicked()
                {
                    next_step = Some((step_u, label));
                }
            }
        });
        if let Some((step_u, label)) = next_step {
            match self.model.set_segment_step(p, step_u) {
                Ok(()) => {
                    let current_id = self.selected_segment().unwrap_or(id);
                    self.error = false;
                    self.message = format!("已将段 S{} 带速设为 {label}", current_id.0);
                }
                Err(error) => {
                    self.error = true;
                    self.message = error;
                }
            }
        }
        let Some(id) = self.selected_segment() else {
            return;
        };
        let o = self.model.sim.object(id).unwrap();
        ui.label(
            egui::RichText::new(format!(
                "{} 入 / {} 出   ·   {} 件   ·   {:.2}x ({} 单位/帧)",
                o.input_count(),
                o.output_count(),
                o.queue.len(),
                o.step_units() as f64 / cfg.step.max(1) as f64,
                o.step_units()
            ))
            .color(MUTED),
        );
        ui.label(
            egui::RichText::new(format!("入口空余 {:.6}", o.entrance_space()))
                .color(MUTED)
                .size(12.0),
        );
        ui.add_space(6.0);
        self.flow_window_controls(ui);
        let seg_flow = self.model.segment_flow(id, self.flow_window_frames);
        ui.label(
            egui::RichText::new(format!(
                "段流量：入 {:.2} · 出 {:.2} 件/s",
                seg_flow.entered_per_sec, seg_flow.exited_per_sec
            ))
            .color(Color32::from_rgb(218, 232, 232))
            .size(12.0),
        );
        if seg_flow.capacity_per_sec > 0.0 {
            let load = (seg_flow.exited_per_sec / seg_flow.capacity_per_sec) * 100.0;
            ui.label(
                egui::RichText::new(format!(
                    "理论满载 {:.2} 件/s · 出口负载 {:.1}%（{} 帧）",
                    seg_flow.capacity_per_sec, load, seg_flow.window_frames
                ))
                .color(MUTED)
                .size(11.0),
            );
        } else {
            ui.label(
                egui::RichText::new(format!(
                    "理论满载 0.00 件/s（{} 帧）",
                    seg_flow.window_frames
                ))
                .color(MUTED)
                .size(11.0),
            );
        }
        self.probe_flow_panel(ui);
        let o = self.model.sim.object(id).unwrap();
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new("d_0 到出口；其余 d_i 为前件间距")
                .size(11.0)
                .color(MUTED),
        );
        if o.queue.is_empty() {
            ui.label("队列为空");
            return;
        }
        let cfg = self.model.sim.config();
        let rows: Vec<_> = (0..o.queue.len())
            .map(|i| {
                let (item, d) = o.queue.at(i).unwrap();
                let tag = self.model.sim.item_tag(item).unwrap_or_default();
                (item, d, tag)
            })
            .collect();
        let mut extract_requested = None;
        egui::ScrollArea::vertical()
            .id_salt("queue")
            .max_height(235.0)
            .show(ui, |ui| {
                egui::Grid::new("queue_values")
                    .num_columns(4)
                    .striped(true)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("序");
                        ui.label("物品");
                        ui.label("d_i (m)");
                        ui.label("操作");
                        ui.end_row();
                        for (i, (item, d, tag)) in rows.iter().enumerate() {
                            ui.monospace(i.to_string());
                            let label = if tag.0 == 0 {
                                format!("#{}", item.0)
                            } else {
                                format!("#{} T{}", item.0, tag.0)
                            };
                            ui.label(
                                egui::RichText::new(label)
                                    .monospace()
                                    .color(tag_color(*tag)),
                            );
                            let meters = cfg.units_to_meters((*d).max(0) as u64);
                            ui.monospace(format!("{meters:.4}")).on_hover_text(format!(
                                "{d} 单位（1 格 = {} 单位）",
                                cfg.units_per_meter
                            ));
                            if ui.small_button("摘").clicked() {
                                extract_requested = Some(*item);
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(item) = extract_requested {
            match self.model.extract_mid_belt_item(item) {
                Ok((seg, pos)) => {
                    self.error = false;
                    self.message =
                        format!("已摘除 #{}（段 S{} · 位置 {:.4} m）", item.0, seg.0, pos);
                }
                Err(error) => {
                    self.error = true;
                    self.message = error;
                }
            }
        }
    }
    fn world_point(&self, p: Pos2) -> [f64; 2] {
        let v = (p - self.origin) / self.cell_size;
        [v.x as f64, v.y as f64]
    }
    fn screen_cell(&self, p: Coord) -> Pos2 {
        self.origin + Vec2::new(p.x as f32 + 0.5, p.y as f32 + 0.5) * self.cell_size
    }
    fn screen_point(&self, p: [f64; 2]) -> Pos2 {
        self.origin + Vec2::new(p[0] as f32, p[1] as f32) * self.cell_size
    }
    fn world_cell(&self, p: Pos2) -> Coord {
        let v = (p - self.origin) / self.cell_size;
        coord(
            (v.x.floor() as i32).clamp(-100_000, 100_000),
            (v.y.floor() as i32).clamp(-100_000, 100_000),
        )
    }
    fn tile_rect(&self, p: Coord) -> Rect {
        Rect::from_center_size(self.screen_cell(p), Vec2::splat(self.cell_size - 3.0))
    }
    fn fit_world(&mut self, rect: Rect) {
        let min_x = self.model.world.keys().map(|p| p.x).min().unwrap_or(-5);
        let max_x = self.model.world.keys().map(|p| p.x).max().unwrap_or(5);
        let min_y = self.model.world.keys().map(|p| p.y).min().unwrap_or(-3);
        let max_y = self.model.world.keys().map(|p| p.y).max().unwrap_or(3);
        self.center = Vec2::new(
            (min_x + max_x + 1) as f32 / 2.0,
            (min_y + max_y + 1) as f32 / 2.0,
        );
        self.zoom = ((rect.width() - 110.0) / (max_x - min_x + 3) as f32)
            .min((rect.height() - 160.0) / (max_y - min_y + 3) as f32)
            .clamp(14.0, 56.0)
            / 44.0;
        self.pan = Vec2::ZERO;
        self.fit = false;
    }
    fn commit_gesture(&mut self, gesture: Gesture) {
        let start = Instant::now();
        if gesture.start == gesture.end
            && !gesture.erase
            && self.model.world.contains_key(&gesture.start)
            && (self.tool == Tool::Belt || matches!(self.model.world[&gesture.start], Tile::Source))
        {
            self.selected = Some(gesture.start);
            self.selected_arm = None;
            return;
        }
        let path = if gesture.erase {
            rectangle(gesture.start, gesture.end)
        } else {
            Ok(route(gesture.start, gesture.end, gesture.vertical_first))
        };
        let count = path.as_ref().map_or(0, Vec::len);
        let result = path.and_then(|path| {
            if gesture.erase {
                self.model.erase(&path)
            } else {
                match self.tool {
                    Tool::Source => {
                        let mut patch = TilePatch::new();
                        for &p in &path {
                            patch.insert(p, Some(Tile::Source));
                        }
                        self.model.apply_patch(patch)
                    }
                    Tool::Belt => self.model.build(&path, self.facing),
                    Tool::Inspect | Tool::MidBelt => Ok(()),
                }
            }
        });
        let timing = self.model.edit_timing;
        self.timing_ns[0] = elapsed_ns(start);
        self.timing_ns[1] = timing.prepare_ns;
        self.timing_ns[2] = timing.core_ns;
        self.timing_ns[3] = timing.publish_ns;
        self.timing_ns[4] = timing.total_ns;
        match result {
            Ok(()) => {
                self.error = false;
                self.selected = (!gesture.erase).then_some(gesture.start);
                self.selected_arm = None;
                self.message = format!(
                    "已{} {} 格 · 自动更新段边界",
                    if gesture.erase { "删除" } else { "建造" },
                    count
                );
            }
            Err(e) => {
                if self.model.sim.failure().is_some() {
                    self.running = false;
                }
                self.message = e;
                self.error = true;
                self.freeze_failure_view(Some(&gesture));
            }
        }
    }
    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        // A host may supply a provisional viewport on its first egui pass.
        // Refit until the first actual input, when the window size settles.
        if self.startup_fit && rect != self.canvas_rect {
            self.fit = true;
        }
        self.canvas_rect = rect;
        if self.fit {
            self.fit_world(rect);
        }
        self.cell_size = 44.0 * self.zoom;
        self.origin = rect.center() + self.pan - self.center * self.cell_size;
        let input = ui.input(|i| {
            (
                i.pointer.hover_pos(),
                i.pointer.primary_pressed(),
                i.pointer.secondary_pressed(),
                i.pointer.primary_released(),
                i.pointer.secondary_released(),
                i.pointer.button_pressed(egui::PointerButton::Middle),
                i.pointer.button_down(egui::PointerButton::Middle),
                i.pointer.primary_down(),
                i.key_down(egui::Key::Space),
                i.modifiers.shift,
                i.pointer.delta(),
                i.smooth_scroll_delta.y,
            )
        });
        let (
            hover,
            primary,
            secondary,
            release,
            erase_release,
            middle,
            middle_down,
            primary_down,
            space,
            shift,
            delta,
            scroll,
        ) = input;
        let hovered = hover.is_some_and(|p| rect.contains(p)) && response.contains_pointer();
        if !self.capture_pending() {
            if primary || secondary || middle || scroll != 0.0 {
                self.startup_fit = false;
            }
            if hovered {
                if middle || (space && primary) {
                    self.panning = true;
                }
                if !self.panning && (primary || secondary) {
                    let hover_pos = hover.unwrap();
                    let p = self.world_cell(hover_pos);
                    if self.tool == Tool::Inspect {
                        let world_pt = self.world_point(hover_pos);
                        if primary {
                            if matches!(self.model.world.get(&p), Some(Tile::Source)) {
                                self.selected = Some(p);
                                self.selected_arm = None;
                                self.model.set_flow_probe(None);
                                self.error = false;
                                self.message = format!("已选中无限物品源 ({}, {})", p.x, p.y);
                            } else if let Some((arm, local, _)) = self.model.project_arm(world_pt) {
                                self.selected = Some(arm.position);
                                self.selected_arm = Some(arm);
                                self.model.set_flow_probe(Some((arm, local)));
                                self.error = false;
                                let kind = if arm.incoming { "入臂" } else { "出臂" };
                                if let Some(seg) = self.model.segment_of_arm(arm) {
                                    self.message = format!(
                                        "已选中段 S{} @ ({}, {}) {kind} {:.2}m · 已挂截面流量探针",
                                        seg.0, arm.position.x, arm.position.y, local
                                    );
                                }
                            } else {
                                self.selected = None;
                                self.selected_arm = None;
                                self.model.set_flow_probe(None);
                                self.error = false;
                                self.message = "已清除选择与流量探针".into();
                            }
                        } else if secondary {
                            self.selected = None;
                            self.selected_arm = None;
                            self.model.set_flow_probe(None);
                            self.error = false;
                            self.message = "已清除选择与流量探针".into();
                        }
                    } else if self.tool == Tool::MidBelt {
                        let world_pt = self.world_point(hover_pos);
                        self.selected = self.model.world.contains_key(&p).then_some(p);
                        self.selected_arm = None;
                        if primary {
                            if let Some((arm, local, _)) = self.model.project_arm(world_pt) {
                                let tag = self.insert_tag;
                                match self.model.insert_mid_belt_tagged(arm, local, tag) {
                                    Ok(item) => {
                                        self.error = false;
                                        let kind = if arm.incoming { "入臂" } else { "出臂" };
                                        self.message = format!(
                                            "中段放入 #{} [T{}] @ ({}, {}) {kind} {:.3} m",
                                            item.0, tag.0, p.x, p.y, local
                                        );
                                    }
                                    Err(err) => {
                                        self.error = true;
                                        self.message = err;
                                    }
                                }
                            } else {
                                self.error = true;
                                self.message = "请点击传送带格进行中段放入".into();
                            }
                        } else if secondary {
                            if let Some((item, _)) = self.model.nearest_item(world_pt, 0.38) {
                                match self.model.extract_mid_belt_item(item) {
                                    Ok((seg, pos)) => {
                                        self.error = false;
                                        self.message = format!(
                                            "中段摘除 #{}（段 S{} · 位置 {:.4} m）",
                                            item.0, seg.0, pos
                                        );
                                    }
                                    Err(err) => {
                                        self.error = true;
                                        self.message = err;
                                    }
                                }
                            } else if let Some((arm, _, _)) = self.model.project_arm(world_pt) {
                                match self.model.extract_mid_belt_on_arm(arm) {
                                    Ok(Some((item, seg, pos))) => {
                                        self.error = false;
                                        self.message = format!(
                                            "中段摘除 #{}（段 S{} · 位置 {:.4} m）",
                                            item.0, seg.0, pos
                                        );
                                    }
                                    Ok(None) => {
                                        self.error = false;
                                        self.message = "该传送带臂上没有物品可摘除".into();
                                    }
                                    Err(err) => {
                                        self.error = true;
                                        self.message = err;
                                    }
                                }
                            } else {
                                self.error = false;
                                self.message = "附近无物品可摘除".into();
                            }
                        }
                    } else {
                        self.gesture = Some(Gesture {
                            start: p,
                            end: p,
                            erase: secondary,
                            vertical_first: false,
                        });
                        self.selected = self.model.world.contains_key(&p).then_some(p);
                        self.selected_arm = None;
                    }
                }
                if scroll != 0.0 && self.gesture.is_none() {
                    let p = hover.unwrap();
                    let before = (p - self.origin) / self.cell_size;
                    self.zoom = (self.zoom * (scroll * 0.002).exp()).clamp(0.25, 3.0);
                    self.cell_size = 44.0 * self.zoom;
                    self.pan = p - rect.center() + (self.center - before) * self.cell_size;
                }
            }
            if self.panning {
                self.pan += delta;
                if !middle_down && !primary_down {
                    self.panning = false;
                }
            }
            self.origin = rect.center() + self.pan - self.center * self.cell_size;
            if let Some(p) = hover {
                let end = self.world_cell(p);
                if let Some(g) = &mut self.gesture {
                    g.end = end;
                    g.vertical_first =
                        ((g.end.y - g.start.y).abs() > (g.end.x - g.start.x).abs()) ^ shift;
                }
            }
            if (release || erase_release)
                && let Some(g) = self.gesture.take()
            {
                self.commit_gesture(g);
            }
        }
        let drawing = Instant::now();
        if let Some(texture) = self.canvas_texture {
            ui.painter_at(rect).image(
                texture,
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let painter = CanvasPainter::new(ui.painter_at(rect), self.native_canvas);
        painter.rect_filled(rect, 0.0, INK);
        let from = self.world_cell(rect.min);
        let to = self.world_cell(rect.max);
        for x in from.x..=to.x + 1 {
            let px = self.origin.x + x as f32 * self.cell_size;
            let color = if x.rem_euclid(4) == 0 {
                Color32::from_rgb(36, 45, 53)
            } else {
                Color32::from_rgb(26, 34, 42)
            };
            painter.line_segment(
                [Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())],
                Stroke::new(1.0_f32, color),
            );
        }
        for y in from.y..=to.y + 1 {
            let py = self.origin.y + y as f32 * self.cell_size;
            let color = if y.rem_euclid(4) == 0 {
                Color32::from_rgb(36, 45, 53)
            } else {
                Color32::from_rgb(26, 34, 42)
            };
            painter.line_segment(
                [Pos2::new(rect.left(), py), Pos2::new(rect.right(), py)],
                Stroke::new(1.0_f32, color),
            );
        }
        let selected = self.selected_segment();
        for (&p, tile) in &self.model.world {
            let tile_rect = self.tile_rect(p);
            if !tile_rect.intersects(rect) {
                continue;
            }
            match tile {
                Tile::Source => self.paint_source(&painter, p),
                Tile::Belt { .. } | Tile::Ports { .. } => {
                    self.paint_belt(&painter, self.model.cells[&p])
                }
            }
            if selected.is_some_and(|id| self.model.segment_at(p) == Some(id))
                || (self.selected == Some(p) && matches!(tile, Tile::Source))
            {
                painter.rect_stroke(
                    tile_rect,
                    3.0,
                    Stroke::new(1.5_f32, TEAL),
                    egui::StrokeKind::Inside,
                );
            }
        }
        if let Some(id) = selected
            && let Ok(arms) = self.model.sim.line_path(id)
        {
            let stroke_width = (self.cell_size * 0.12).max(2.5);
            for arm in arms {
                let a = self.screen_point(arm.point(0.0));
                let b = self.screen_point(arm.point(0.5));
                painter.line_segment([a, b], Stroke::new(stroke_width, TEAL.gamma_multiply(0.55)));
            }
        }
        if let Some(arm) = self.selected_arm
            && self.model.segment_of_arm(arm).is_some()
        {
            let a = self.screen_point(arm.point(0.0));
            let b = self.screen_point(arm.point(0.5));
            painter.line_segment([a, b], Stroke::new((self.cell_size * 0.08).max(2.5), TEAL));
        }
        if self.debug {
            for id in self.model.sim.active_ids() {
                let color = if selected.is_none() || selected == Some(id) {
                    Color32::from_white_alpha(210)
                } else {
                    Color32::from_white_alpha(65)
                };
                for arm in self.model.sim.line_path(id).unwrap() {
                    dashed(
                        &painter,
                        self.screen_point(arm.point(0.0)),
                        self.screen_point(arm.point(0.5)),
                        color,
                    );
                }
            }
        }
        let extraction = Instant::now();
        self.display_items.clear();
        for (item, _, _) in self.model.sim.export().unwrap_or_default() {
            let pos = self.screen_point(self.model.sim.grid_point(item).unwrap());
            let size = (self.cell_size * 0.15).max(3.0);
            let tag = self.model.sim.item_tag(item).unwrap_or_default();
            self.display_items.push((pos, size, tag));
        }
        self.display_extract_ns = elapsed_ns(extraction);
        for &(pos, size, tag) in &self.display_items {
            let fill = tag_color(tag);
            let border = Color32::from_rgb(fill.r() / 3, fill.g() / 3, fill.b() / 3);
            painter.rect_filled(
                Rect::from_center_size(pos, Vec2::splat(size + 3.0)),
                2.0,
                border,
            );
            painter.rect_filled(Rect::from_center_size(pos, Vec2::splat(size)), 1.5, fill);
        }
        // End markers sit above the items so a completely filled belt still
        // exposes every real segment boundary.
        if self.debug {
            let mut markers = BTreeMap::new();
            for id in self.model.sim.active_ids() {
                let path = self.model.sim.line_path(id).unwrap();
                for (point, entrance) in [
                    (path.first().unwrap().point(0.0), true),
                    (path.last().unwrap().point(0.5), false),
                ] {
                    let marker = markers
                        .entry([point[0].to_bits(), point[1].to_bits()])
                        .or_insert((self.screen_point(point), false, false));
                    if entrance {
                        marker.1 = true;
                    } else {
                        marker.2 = true;
                    }
                }
            }
            let radius = (self.cell_size * 0.09).max(3.0);
            for (_, (pos, entrance, exit)) in markers {
                painter.circle_filled(pos, radius + 1.5, INK);
                if entrance && exit {
                    painter.circle_stroke(pos, radius, Stroke::new(1.5_f32, GREEN));
                    painter.circle_filled(pos, radius * 0.55, ORANGE);
                } else {
                    painter.circle_filled(pos, radius, if entrance { ORANGE } else { GREEN });
                }
            }
        }
        if let Some(probe) = self.model.flow_probe()
            && self.model.segment_of_arm(probe.arm).is_some()
        {
            let a = self.screen_point(probe.arm.point(0.0));
            let b = self.screen_point(probe.arm.point(0.5));
            let center = self.screen_point(probe.world_point);
            let dir = b - a;
            let len = dir.length();
            if len > 0.1 {
                let n = Vec2::new(-dir.y / len, dir.x / len);
                let half_bar = (self.cell_size * 0.24).max(7.0);
                painter.line_segment(
                    [center - n * half_bar, center + n * half_bar],
                    Stroke::new(4.5_f32, INK),
                );
                painter.line_segment(
                    [center - n * half_bar, center + n * half_bar],
                    Stroke::new(2.2_f32, TEAL),
                );
            }
            painter.circle_filled(center, (self.cell_size * 0.08).max(3.0), TEAL);
        }
        if hovered && let Some(p) = hover {
            let cell = self.world_cell(p);
            painter.rect_stroke(
                self.tile_rect(cell),
                3.0,
                Stroke::new(1.0_f32, Color32::from_white_alpha(100)),
                egui::StrokeKind::Inside,
            );
            if self.tool == Tool::Inspect {
                let world_pt = self.world_point(p);
                if let Some((arm, _, pt)) = self.model.project_arm(world_pt) {
                    let a = self.screen_point(arm.point(0.0));
                    let b = self.screen_point(arm.point(0.5));
                    painter.line_segment(
                        [a, b],
                        Stroke::new((self.cell_size * 0.07).max(2.0), TEAL.gamma_multiply(0.75)),
                    );
                    painter.circle_stroke(
                        self.screen_point(pt),
                        (self.cell_size * 0.12).max(4.0),
                        Stroke::new(1.5_f32, TEAL),
                    );
                }
            } else if self.tool == Tool::MidBelt {
                let world_pt = self.world_point(p);
                if let Some((arm, local, pt)) = self.model.project_arm(world_pt) {
                    let ok = self.model.can_insert_mid_belt(arm, local);
                    let pos = self.screen_point(pt);
                    let radius = (self.cell_size * 0.14).max(4.5);
                    let color = if ok { GREEN } else { Color32::LIGHT_RED };
                    painter.circle_stroke(pos, radius, Stroke::new(2.0_f32, color));
                }
                if let Some((_, item_pt)) = self.model.nearest_item(world_pt, 0.38) {
                    let pos = self.screen_point(item_pt);
                    let radius = (self.cell_size * 0.20).max(6.0);
                    painter.circle_stroke(pos, radius, Stroke::new(2.0_f32, ORANGE));
                }
            }
        }
        if let Some(g) = &self.gesture {
            let region = if g.erase {
                rectangle(g.start, g.end)
            } else {
                Ok(route(g.start, g.end, g.vertical_first))
            };
            let preview = region.as_ref().map_err(Clone::clone).and_then(|path| {
                if g.erase {
                    self.model.plan_delete(path)
                } else if self.tool == Tool::Belt {
                    self.model.plan_build(path, self.facing)
                } else {
                    Ok(TilePatch::new())
                }
            });
            for p in region.unwrap_or_default() {
                let color = if g.erase || preview.is_err() {
                    Color32::from_rgba_unmultiplied(250, 97, 97, 90)
                } else {
                    Color32::from_rgba_unmultiplied(96, 220, 193, 70)
                };
                painter.rect_filled(self.tile_rect(p), 2.0, color);
                painter.rect_stroke(
                    self.tile_rect(p),
                    2.0,
                    Stroke::new(1.5_f32, if g.erase { Color32::LIGHT_RED } else { TEAL }),
                    egui::StrokeKind::Inside,
                );
            }
            if let Ok(patch) = preview {
                for (p, tile) in patch {
                    if let Some(tile) = tile
                        && let Ok(Some(cell)) = tile.cell(p)
                    {
                        self.paint_belt(&painter, cell);
                    }
                }
            }
        }
        let state = if self.running {
            "运行中"
        } else {
            "已暂停"
        };
        painter.text(
            rect.left_top() + Vec2::new(24.0, 22.0),
            egui::Align2::LEFT_TOP,
            format!("{}   /   {state}", SCENES[self.scene]),
            egui::FontId::proportional(17.0),
            Color32::from_rgb(223, 232, 232),
        );
        painter.text(
            rect.left_top() + Vec2::new(24.0, 50.0),
            egui::Align2::LEFT_TOP,
            "交汇点位于格中心 · 点击汇入选公共输出，点击分流选公共输入",
            egui::FontId::proportional(12.0),
            MUTED,
        );
        let help = match self.tool {
            Tool::Inspect => {
                "选择/检查模式：左键点击任意段或 0.5m 半格臂查看队列并挂截面流量探针   ·   右键清除选择与探针"
            }
            Tool::MidBelt => {
                "中段插拔模式：左键点击传送带精确放入（绿圈可放/红圈碰撞）   ·   右键点击物品或带面摘除（橙圈选中）"
            }
            Tool::Belt | Tool::Source => {
                "拖拽建造 / 拉出分支   ·   Shift 切换拐弯   ·   右键拖拽方框删除"
            }
        };
        painter.text(
            rect.left_bottom() + Vec2::new(24.0, -43.0),
            egui::Align2::LEFT_BOTTOM,
            help,
            egui::FontId::proportional(12.0),
            MUTED,
        );
        painter.text(
            rect.left_bottom() + Vec2::new(24.0, -20.0),
            egui::Align2::LEFT_BOTTOM,
            "滚轮缩放   ·   中键 / 空格拖拽平移   ·   F 居中   ·   P 运行   ·   . 单步",
            egui::FontId::proportional(12.0),
            MUTED,
        );
        self.timing_ns[6] = elapsed_ns(drawing);
        self.canvas_frame = Some(painter.finish(rect));
        if hovered && let Some(p) = hover {
            let c = self.world_cell(p);
            response.on_hover_text(format!("({}, {})", c.x, c.y));
        }
    }
    fn paint_belt(&self, painter: &CanvasPainter, cell: Cell) {
        let p = cell.position;
        let center = self.screen_cell(p);
        let default_step = self.model.sim.config().step;
        let step = self.model.segment_step(p).unwrap_or(default_step);
        let (outer_color, inner_color, arrow_color) = if step == 0 {
            (
                Color32::from_rgb(76, 52, 54),
                Color32::from_rgb(56, 39, 41),
                Color32::from_rgb(220, 118, 118),
            )
        } else if step < default_step {
            (
                Color32::from_rgb(52, 66, 86),
                Color32::from_rgb(40, 52, 68),
                Color32::from_rgb(122, 165, 224),
            )
        } else if step >= default_step.saturating_mul(3) {
            (
                Color32::from_rgb(42, 78, 82),
                Color32::from_rgb(33, 62, 66),
                Color32::from_rgb(80, 224, 216),
            )
        } else if step > default_step {
            (
                Color32::from_rgb(82, 68, 44),
                Color32::from_rgb(64, 53, 35),
                Color32::from_rgb(245, 180, 72),
            )
        } else {
            (
                Color32::from_rgb(57, 68, 73),
                Color32::from_rgb(44, 55, 60),
                Color32::from_rgb(138, 161, 162),
            )
        };
        painter.rect_filled(self.tile_rect(p), 3.0, Color32::from_rgb(38, 48, 55));
        for (sides, output) in [(cell.inputs, false), (cell.outputs, true)] {
            for d in sides.into_iter().flatten() {
                let v = Vec2::from(vector(d));
                let edge = center + v * self.cell_size * 0.49;
                painter.line_segment(
                    [center, edge],
                    Stroke::new(self.cell_size * 0.43, outer_color),
                );
                painter.line_segment(
                    [center, edge],
                    Stroke::new(self.cell_size * 0.31, inner_color),
                );
                if output {
                    let at = center + v * self.cell_size * 0.26;
                    let n = Vec2::new(-v.y, v.x);
                    let length = self.cell_size * 0.085;
                    painter.add(egui::Shape::line(
                        vec![
                            at - v * length + n * length,
                            at,
                            at - v * length - n * length,
                        ],
                        Stroke::new(1.7_f32, arrow_color),
                    ));
                }
            }
        }
        if cell.is_merge() || cell.is_split() {
            painter.circle_stroke(
                center,
                self.cell_size * 0.13,
                Stroke::new(1.0_f32, TEAL.gamma_multiply(0.6)),
            );
        }
    }
    fn paint_source(&self, painter: &CanvasPainter, p: Coord) {
        let rect = self.tile_rect(p);
        let purple = Color32::from_rgb(184, 157, 247);
        painter.rect_filled(rect, 6.0, Color32::from_rgb(57, 46, 79));
        painter.rect_stroke(
            rect.shrink(3.0),
            4.0,
            Stroke::new(1.3_f32, purple.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "∞",
            egui::FontId::proportional(self.cell_size * 0.62),
            purple,
        );
    }
}
fn dashed(painter: &CanvasPainter, a: Pos2, b: Pos2, color: Color32) {
    let length = a.distance(b);
    if length < 0.1 {
        return;
    }
    let v = (b - a) / length;
    let mut t = 0.0;
    while t < length {
        painter.line_segment(
            [a + v * t, a + v * (t + 4.0).min(length)],
            Stroke::new(1.4_f32, color),
        );
        t += 8.0;
    }
}
impl Viewer {
    pub fn enable_native_canvas(&mut self, texture: egui::TextureId) {
        self.native_canvas = true;
        self.canvas_texture = Some(texture);
    }

    pub fn take_canvas_frame(&mut self) -> Option<CanvasFrame> {
        self.canvas_frame.take()
    }

    pub fn simulation_frame(&self) -> u64 {
        self.model.sim.stats().frame
    }

    /// Explicit diagnostics only; neither rendering nor stepping exports state.
    pub fn diagnostic_snapshot(&self) -> diagnostics::Snapshot {
        diagnostics::Snapshot::capture(&self.model, self.error.then(|| self.message.clone()))
    }

    pub fn timing_ns(&self) -> [u64; 8] {
        self.timing_ns
    }

    /// Host CPU spans differ by framework; see the paired measurement report.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn record_host_timing(
        &mut self,
        ctx: &egui::Context,
        cpu_ns: u64,
        tessellation_ns: u64,
        mesh_prepare_ns: u64,
        vertices: usize,
    ) {
        if let Some(mut profile) = self.profile.take() {
            profile.record(
                self,
                ctx,
                cpu_ns,
                tessellation_ns,
                mesh_prepare_ns,
                vertices,
            );
            self.profile = Some(profile);
        }
    }

    pub fn capture_pending(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.verification.as_ref().is_some_and(|v| v.is_capturing())
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn raw_input(&mut self, raw: &mut egui::RawInput) {
        if let Some(v) = &mut self.verification {
            v.input(raw);
        }
    }
    pub fn update(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        #[cfg(not(target_arch = "wasm32"))]
        let fixed_step = self.verification.is_some() || self.profile.is_some();
        #[cfg(target_arch = "wasm32")]
        let fixed_step = false;
        let seconds = if fixed_step {
            1.0 / 60.0
        } else {
            (now - self.clock).as_secs_f64()
        };
        self.update_with_time(ctx, seconds);
        self.clock = now;
    }

    /// Both hosts use the same time input and step/keyboard/panel/edit ordering.
    pub fn update_with_time(&mut self, ctx: &egui::Context, seconds: f64) {
        let update = Instant::now();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(mut profile) = self.profile.take() {
            profile.prepare(self);
            self.profile = Some(profile);
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(file) = dropped.first() {
            let loaded = file
                .bytes
                .as_ref()
                .map(|bytes| self.load_snapshot_bytes(bytes));
            #[cfg(not(target_arch = "wasm32"))]
            let loaded = loaded.or_else(|| {
                file.path.as_ref().map(|path| {
                    std::fs::read(path)
                        .map_err(|e| format!("读取文件失败：{e}"))
                        .and_then(|bytes| self.load_snapshot_bytes(&bytes))
                })
            });
            if let Some(Err(err)) = loaded {
                self.error = true;
                self.message = err;
            }
        }
        let clock_before_keys = self.clock;
        let frozen = self.capture_pending();
        self.timing_ns[5] = 0;
        if !frozen && !ctx.wants_keyboard_input() {
            ctx.input(|i| {
                if i.key_pressed(egui::Key::Num0) {
                    self.command(ViewerCommand::InspectTool);
                }
                if i.key_pressed(egui::Key::Num1) {
                    self.command(ViewerCommand::BeltTool);
                }
                if i.key_pressed(egui::Key::Num2) {
                    self.command(ViewerCommand::SourceTool);
                }
                if i.key_pressed(egui::Key::Num3) {
                    self.command(ViewerCommand::MidBeltTool);
                }
                if i.key_pressed(egui::Key::R) {
                    self.command(ViewerCommand::Rotate);
                }
                if i.key_pressed(egui::Key::Escape) {
                    self.command(ViewerCommand::Cancel);
                }
                if i.key_pressed(egui::Key::F) {
                    self.command(ViewerCommand::Fit);
                }
                if i.key_pressed(egui::Key::F8) {
                    self.command(ViewerCommand::ExportSnapshot);
                }
                if i.key_pressed(egui::Key::P) {
                    self.command(ViewerCommand::ToggleRun);
                }
                if i.key_pressed(egui::Key::Period) {
                    self.command(ViewerCommand::SingleStep);
                }
            });
        }
        if self.running && !frozen {
            let seconds = if self.clock != clock_before_keys {
                0.0
            } else {
                seconds
            };
            self.accumulator += seconds.clamp(0.0, 0.25) * 60.0 * self.rate;
            let steps = (self.accumulator as usize).min(240);
            self.accumulator -= steps as f64;
            for _ in 0..steps {
                self.step();
                if !self.running {
                    break;
                }
            }
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        egui::SidePanel::left("controls")
            .exact_width(270.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(23, 30, 37))
                    .inner_margin(18.0),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.controls(ui));
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| self.canvas(ui));
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(mut v) = self.verification.take() {
            v.after_draw(self, ctx);
            self.verification = Some(v);
        }
        self.timing_ns[7] = elapsed_ns(update);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(idle) = &mut self.idle_probe {
            idle.update(ctx);
        }
    }
}
fn elapsed_ns(start: Instant) -> u64 {
    start.elapsed().as_nanos().min(u64::MAX as u128) as u64
}
/// Handle shared headless modes, then construct the identical interactive state.
#[cfg(not(target_arch = "wasm32"))]
pub fn from_args(args: &[String]) -> Option<Viewer> {
    if let Some(path) = args.windows(2).find(|a| a[0] == "--replay").map(|a| &a[1]) {
        match diagnostics::Snapshot::read(std::path::Path::new(path)).and_then(|s| {
            if s.error.is_some() {
                println!("EXPECTED ERROR {:?}", s.error);
            }
            s.replay()
        }) {
            Ok(model) => {
                println!(
                    "PASS replay: frame {}, {} items; operations, errors and state match",
                    model.sim.stats().frame,
                    model.sim.stats().items
                );
                return None;
            }
            Err(error) => {
                eprintln!("REPLAY MISMATCH: {error}");
                std::process::exit(1);
            }
        }
    }
    let loaded = args
        .windows(2)
        .find(|a| a[0] == "--load-snapshot" || a[0] == "--load-layout")
        .map(|a| {
            diagnostics::Snapshot::read(std::path::Path::new(&a[1])).and_then(|s| {
                let legacy = s.is_legacy() || a[0] == "--load-layout";
                (if a[0] == "--load-layout" {
                    s.import_layout()
                } else {
                    s.resume()
                })
                .map(|m| (m, legacy))
            })
        });
    let loaded = loaded.map(|result| {
        result.unwrap_or_else(|error| {
            eprintln!("LOAD SNAPSHOT FAILED: {error}");
            std::process::exit(1);
        })
    });
    if let Some(path) = args
        .windows(2)
        .find(|a| a[0] == "--replay-updated")
        .map(|a| &a[1])
    {
        let mut model = diagnostics::Snapshot::read(std::path::Path::new(path))
            .and_then(|s| s.replay_operations())
            .unwrap_or_else(|error| {
                eprintln!("UPDATED REPLAY FAILED: {error}");
                std::process::exit(1);
            });
        model.sim.capture_diagnostics(true);
        let merges: BTreeMap<_, _> = model
            .cells
            .iter()
            .filter(|(_, cell)| cell.is_merge())
            .map(|(&p, _)| (model.segment_at(p).unwrap(), p))
            .collect();
        let mut counts: BTreeMap<Coord, BTreeMap<usize, u64>> = BTreeMap::new();
        let mut slots: BTreeMap<Coord, Vec<usize>> = BTreeMap::new();
        let consumed = model.sim.stats().consumed;
        for _ in 0..1200 {
            let frame = model.sim.step(None, None).expect("snapshot continuation");
            for r in frame.reservations {
                if let Output::Downstream { segment, input } = r.target
                    && let Some(&p) = merges.get(&segment)
                {
                    *counts.entry(p).or_default().entry(input).or_insert(0) += 1;
                    slots.entry(p).or_default().push(input);
                }
            }
            model.validate_layout().expect("continued layout");
        }
        println!(
            "PASS updated replay and 1200 continuation frames: entrance counts {counts:?}, consumed {}; sequence {slots:?}",
            model.sim.stats().consumed - consumed
        );
        return None;
    }
    if args.iter().any(|a| a == "--bench-centerline-edits") {
        model::benchmark_centerline_edits();
        return None;
    }
    if args.iter().any(|a| a == "--smoke") {
        for (scene, name) in SCENES.iter().enumerate() {
            let mut model = Model::new(scene).unwrap();
            for _ in 0..600 {
                model.step().unwrap();
            }
            model.validate_layout().unwrap();
            println!(
                "PASS {name}: {} cells, {} segments, {} items, frame {}",
                model.cells.len(),
                model.sim.stats().objects,
                model.sim.stats().items,
                model.sim.stats().frame
            );
        }
        return None;
    }
    let scene = loaded
        .as_ref()
        .and_then(|(m, _)| m.recorder.as_ref().map(|r| r.scene))
        .unwrap_or_else(|| {
            args.windows(2)
                .find(|a| a[0] == "--scene")
                .and_then(|a| a[1].parse().ok())
                .unwrap_or(model::DEFAULT_SCENE)
                .min(SCENES.len() - 1)
        });
    let verify = args
        .windows(2)
        .find(|a| {
            matches!(
                a[0].as_str(),
                "--verify-ui" | "--verify-loaded" | "--verify-resize"
            )
        })
        .map(|a| a[1].clone());
    let snapshot_directory = args
        .windows(2)
        .find(|a| a[0] == "--snapshot-dir")
        .map(|a| std::path::PathBuf::from(&a[1]))
        .or_else(|| verify.as_ref().map(std::path::PathBuf::from))
        .unwrap_or_else(diagnostics::default_directory);
    let mut viewer = Viewer::new(scene);
    if let Some((model, legacy)) = loaded {
        viewer.model = model;
        viewer.selected = viewer
            .model
            .cells
            .iter()
            .find(|(_, cell)| cell.is_merge())
            .map(|(&p, _)| p);
        viewer.message = if legacy {
            "已迁移旧快照布局与物品；帧、计数、身份和游标重新初始化".into()
        } else {
            "已重放快照操作；点击运行继续观察".into()
        };
    }
    viewer.snapshot_directory = snapshot_directory;
    if let Some(path) = verify {
        viewer.verification = Some(if args.iter().any(|a| a == "--verify-resize") {
            ui_verify::Verification::resized(path)
        } else if args.iter().any(|a| a == "--verify-loaded") {
            ui_verify::Verification::loaded(path)
        } else {
            ui_verify::Verification::new(path)
        });
    }
    if let Some(path) = args.windows(2).find(|a| a[0] == "--profile-ui") {
        viewer.profile = Some(profile::Profile::new(std::path::PathBuf::from(&path[1])));
    }
    if let Some(path) = args.windows(2).find(|a| a[0] == "--profile-idle") {
        viewer.idle_probe = Some(profile::IdleProbe::new(std::path::PathBuf::from(&path[1])));
    }
    Some(viewer)
}

#[cfg(not(target_arch = "wasm32"))]
fn cjk_font_candidates() -> Vec<std::path::PathBuf> {
    let mut paths = vec![
        std::path::PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc"),
        std::path::PathBuf::from("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
        std::path::PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
    ];
    let windir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    let win_fonts = windir.join("Fonts");
    for name in ["msyh.ttc", "Deng.ttf", "simhei.ttf", "simsun.ttc"] {
        paths.push(win_fonts.join(name));
    }
    paths
}

pub fn configure_context_with_cjk_font(ctx: &egui::Context, cjk_font: Option<Vec<u8>>) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(1).unwrap());
    let mut fonts = egui::FontDefinitions::default();
    if let Some(data) = cjk_font {
        fonts
            .font_data
            .insert("cjk".into(), egui::FontData::from_owned(data).into());
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            if let Some(list) = fonts.families.get_mut(&family) {
                list.push("cjk".into());
            }
        }
    }
    ctx.set_fonts(fonts);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 7.0);
    style.visuals.selection.bg_fill = Color32::from_rgb(40, 76, 73);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, TEAL);
    ctx.set_style(style);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn configure_context(ctx: &egui::Context) {
    let cjk = cjk_font_candidates()
        .into_iter()
        .find_map(|path| std::fs::read(&path).ok());
    configure_context_with_cjk_font(ctx, cjk);
}

/// Logical content size shared by native hosts.
#[cfg(not(target_arch = "wasm32"))]
pub fn window_size(args: &[String]) -> [u32; 2] {
    args.windows(2)
        .find(|a| a[0] == "--size")
        .and_then(|a| a[1].split_once('x'))
        .and_then(|(w, h)| Some([w.parse::<u32>().ok()?, h.parse::<u32>().ok()?]))
        .map(|[w, h]| [w.max(850), h.max(600)])
        .unwrap_or([1280, 820])
}
