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
use model::{Model, SCENES, SCENES_EN, Tile, TilePatch, coord, rectangle, route, vector};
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
const PANEL_BG: Color32 = Color32::from_rgb(21, 28, 35);
const PANEL_BORDER: Color32 = Color32::from_rgb(36, 48, 60);
const CARD_BG: Color32 = Color32::from_rgb(27, 36, 45);
const CARD_BORDER: Color32 = Color32::from_rgb(42, 56, 70);
const TEAL: Color32 = Color32::from_rgb(96, 220, 193);
const ORANGE: Color32 = Color32::from_rgb(255, 170, 67);
const GREEN: Color32 = Color32::from_rgb(110, 234, 142);
const MUTED: Color32 = Color32::from_rgb(142, 157, 166);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    Zh,
    En,
}

impl Lang {
    pub fn toggle(self) -> Self {
        match self {
            Self::Zh => Self::En,
            Self::En => Self::Zh,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let lower = value.trim().to_ascii_lowercase();
        if lower.starts_with("en") {
            Some(Self::En)
        } else if lower.starts_with("zh") {
            Some(Self::Zh)
        } else {
            None
        }
    }

    pub fn docs_url(self) -> &'static str {
        #[cfg(target_arch = "wasm32")]
        {
            match self {
                Self::En => "./docs/",
                Self::Zh => "./docs/zh/",
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            match self {
                Self::En => "https://lightmain.github.io/conveyor-belt-engine/docs/",
                Self::Zh => "https://lightmain.github.io/conveyor-belt-engine/docs/zh/",
            }
        }
    }

    pub fn scene_name(self, index: usize) -> &'static str {
        match self {
            Self::Zh => SCENES[index],
            Self::En => SCENES_EN[index],
        }
    }
}

fn tr<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

fn side_short(lang: Lang, side: Direction) -> &'static str {
    match (lang, side) {
        (Lang::Zh, Direction::North) => "北",
        (Lang::Zh, Direction::East) => "东",
        (Lang::Zh, Direction::South) => "南",
        (Lang::Zh, Direction::West) => "西",
        (Lang::En, Direction::North) => "N",
        (Lang::En, Direction::East) => "E",
        (Lang::En, Direction::South) => "S",
        (Lang::En, Direction::West) => "W",
    }
}

fn side_long(lang: Lang, side: Direction) -> &'static str {
    match (lang, side) {
        (Lang::Zh, Direction::North) => "北侧",
        (Lang::Zh, Direction::East) => "东侧",
        (Lang::Zh, Direction::South) => "南侧",
        (Lang::Zh, Direction::West) => "西侧",
        (Lang::En, Direction::North) => "North",
        (Lang::En, Direction::East) => "East",
        (Lang::En, Direction::South) => "South",
        (Lang::En, Direction::West) => "West",
    }
}

fn arm_kind(lang: Lang, incoming: bool) -> &'static str {
    match (lang, incoming) {
        (Lang::Zh, true) => "入臂",
        (Lang::Zh, false) => "出臂",
        (Lang::En, true) => "in-arm",
        (Lang::En, false) => "out-arm",
    }
}

const DEFAULT_IDLE_ZH: &str = "按 P 或点击「运行」开始模拟";
const DEFAULT_IDLE_EN: &str = "Press P or click Run to start";
const TAG_PALETTE: [(u32, &str, Color32); 4] = [
    (0, "T0", Color32::from_rgb(88, 174, 255)),
    (1, "T1", Color32::from_rgb(255, 196, 61)),
    (2, "T2", Color32::from_rgb(80, 224, 146)),
    (3, "T3", Color32::from_rgb(245, 110, 178)),
];

fn tag_color(tag: ItemTag) -> Color32 {
    TAG_PALETTE[(tag.0 as usize) % TAG_PALETTE.len()].2
}

fn card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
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
    lang: Lang,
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
                self.error = false;
            }
            ViewerCommand::BeltTool => self.tool = Tool::Belt,
            ViewerCommand::SourceTool => self.tool = Tool::Source,
            ViewerCommand::MidBeltTool => {
                self.tool = Tool::MidBelt;
                self.gesture = None;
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
            lang: Lang::Zh,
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
            message: DEFAULT_IDLE_ZH.into(),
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
    pub fn lang(&self) -> Lang {
        self.lang
    }
    pub fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
        if self.message == DEFAULT_IDLE_ZH || self.message == DEFAULT_IDLE_EN {
            self.message = tr(lang, DEFAULT_IDLE_ZH, DEFAULT_IDLE_EN).into();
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
            tr(
                self.lang,
                "已迁移旧快照布局与物品；帧、计数、身份和游标重新初始化",
                "Migrated legacy snapshot layout & items; frame, counters, IDs and cursors reset",
            )
            .into()
        } else {
            tr(
                self.lang,
                "已重放快照操作；点击运行继续观察",
                "Snapshot operations replayed; press Run to continue",
            )
            .into()
        };
        Ok(())
    }
    fn button_key(&mut self, ui: &mut egui::Ui, key: &str, label: &str) -> egui::Response {
        let response = ui.button(label);
        self.hits.insert(key.into(), response.rect);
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
        self.message = tr(
            self.lang,
            "已切换预设 · 模拟暂停",
            "Preset loaded · simulation paused",
        )
        .into();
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
            tr(self.lang, "最近错误", "retained-error ")
        } else {
            tr(self.lang, "当前", "current ")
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
                    self.message = match self.lang {
                        Lang::Zh => format!("已导出{kind}快照：{detail}"),
                        Lang::En => format!("Exported {kind}snapshot: {detail}"),
                    };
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
                self.message = match self.lang {
                    Lang::Zh => format!("已导出{kind}快照：{}", path.display()),
                    Lang::En => format!("Exported {kind}snapshot: {}", path.display()),
                };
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
            self.message = tr(
                self.lang,
                "未配置网页快照导出器",
                "Web snapshot exporter is not configured",
            )
            .into();
            self.error = true;
        }
    }
    fn toggle(&mut self) {
        self.running = !self.running;
        self.accumulator = 0.0;
        self.clock = Instant::now();
    }
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(
                egui::RichText::new("conveyor-belt-engine")
                    .size(14.5)
                    .strong()
                    .color(TEAL),
            );
            ui.separator();
            let previous = self.scene;
            let preset = egui::ComboBox::from_id_salt("preset")
                .width(146.0)
                .height(320.0)
                .selected_text(lang.scene_name(self.scene))
                .show_ui(ui, |ui| {
                    for i in 0..SCENES.len() {
                        let r = ui.selectable_value(&mut self.scene, i, lang.scene_name(i));
                        self.hits.insert(format!("preset-{i}"), r.rect);
                    }
                });
            self.hits.insert("预设".into(), preset.response.rect);
            if previous != self.scene {
                self.reset();
            }
            ui.separator();
            let (run_key, run_label) = if self.running {
                ("暂停", tr(lang, "暂停", "Pause"))
            } else {
                ("运行", tr(lang, "运行", "Run"))
            };
            let run_btn = if self.running {
                egui::Button::new(egui::RichText::new(run_label).color(INK).strong()).fill(TEAL)
            } else {
                egui::Button::new(run_label)
            };
            let run_resp = ui.add(run_btn);
            self.hits.insert(run_key.into(), run_resp.rect);
            if run_resp.clicked() {
                self.command(ViewerCommand::ToggleRun);
            }
            if self
                .button_key(ui, "单步", tr(lang, "单步", "Step"))
                .clicked()
            {
                self.command(ViewerCommand::SingleStep);
            }
            if self
                .button_key(ui, "重置", tr(lang, "重置", "Reset"))
                .clicked()
            {
                self.command(ViewerCommand::Reset);
            }
            ui.spacing_mut().slider_width = 72.0;
            ui.add(
                egui::Slider::new(&mut self.rate, 0.1..=8.0)
                    .logarithmic(true)
                    .suffix("x")
                    .max_decimals(2),
            )
            .on_hover_text(tr(lang, "模拟倍速", "Simulation speed multiplier"));
            ui.separator();
            let r = ui.checkbox(&mut self.debug, tr(lang, "段边界", "Bounds"));
            self.hits.insert("显示段边界".into(), r.rect);
            if self
                .button_key(
                    ui,
                    "导出诊断快照 · F8",
                    tr(lang, "快照 · F8", "Snapshot · F8"),
                )
                .on_hover_text(tr(
                    lang,
                    "导出诊断快照 JSON (F8)",
                    "Export diagnostic snapshot JSON (F8)",
                ))
                .clicked()
            {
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
                ui.label(
                    egui::RichText::new(match lang {
                        Lang::Zh => format!("错误: 帧 {frame}"),
                        Lang::En => format!("Err: F{frame}"),
                    })
                    .color(Color32::LIGHT_RED)
                    .size(11.5),
                );
                let r = ui.small_button("×").on_hover_text(tr(
                    lang,
                    "清除保留的错误帧，之后导出当前帧快照",
                    "Clear retained error frame; future exports capture current frame",
                ));
                self.hits.insert("清除保留错误".into(), r.rect);
                if r.clicked() {
                    clear_failure = true;
                }
                if clear_failure {
                    self.model.clear_retained_failure();
                    self.error = false;
                    self.message = tr(
                        lang,
                        "已清除保留错误 · 导出快照将捕获当前帧",
                        "Cleared retained error · export will capture current frame",
                    )
                    .into();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui
                    .small_button(
                        egui::RichText::new(tr(lang, "文档 ↗", "Docs ↗"))
                            .color(TEAL)
                            .size(12.0),
                    )
                    .on_hover_text(tr(
                        lang,
                        "打开在线文档（API 与技术原理）",
                        "Open online documentation (API & architecture)",
                    ));
                self.hits.insert("文档".into(), r.rect);
                if r.clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(lang.docs_url()));
                }
                let lang_btn = ui
                    .small_button(
                        egui::RichText::new(tr(lang, "EN", "中"))
                            .color(MUTED)
                            .size(11.5),
                    )
                    .on_hover_text(tr(lang, "Switch to English", "切换为中文"));
                self.hits.insert("语言".into(), lang_btn.rect);
                if lang_btn.clicked() {
                    self.set_lang(lang.toggle());
                }
            });
        });
    }
    fn left_toolbox(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.label(
            egui::RichText::new(tr(lang, "工具", "TOOLS"))
                .size(11.0)
                .color(MUTED),
        );
        ui.add_space(4.0);
        let width = ui.available_width();
        let tools = [
            (
                Tool::Inspect,
                "选择",
                tr(lang, "0  选择", "0  Inspect"),
                ViewerCommand::InspectTool,
            ),
            (
                Tool::Belt,
                "传送带",
                tr(lang, "1  传送带", "1  Belt"),
                ViewerCommand::BeltTool,
            ),
            (
                Tool::Source,
                "无限源",
                tr(lang, "2  无限源", "2  Source"),
                ViewerCommand::SourceTool,
            ),
            (
                Tool::MidBelt,
                "中段插拔",
                tr(lang, "3  中段插拔", "3  Mid-Belt"),
                ViewerCommand::MidBeltTool,
            ),
        ];
        for (tool, hit_key, label, cmd) in tools {
            let selected = self.tool == tool;
            let btn = egui::Button::selectable(selected, label).min_size(Vec2::new(width, 28.0));
            let r = ui.add(btn);
            self.hits.insert(hit_key.into(), r.rect);
            if r.clicked() {
                self.command(cmd);
            }
        }
        let arrow = match self.facing {
            Direction::North => "↑",
            Direction::East => "→",
            Direction::South => "↓",
            Direction::West => "←",
        };
        match self.tool {
            Tool::Inspect => {}
            Tool::Belt => {
                ui.add_space(8.0);
                card(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr(lang, "方向", "Facing"))
                            .size(11.0)
                            .color(MUTED),
                    );
                    ui.add_space(4.0);
                    let rot = ui.add_sized(
                        [ui.available_width(), 24.0],
                        egui::Button::new(match lang {
                            Lang::Zh => format!("{arrow}  旋转 (R)"),
                            Lang::En => format!("{arrow}  Rotate (R)"),
                        }),
                    );
                    if rot.clicked() {
                        self.command(ViewerCommand::Rotate);
                    }
                });
            }
            Tool::Source => {
                ui.add_space(8.0);
                card(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr(
                            lang,
                            "出口指向 → 吸收\n入口接这里 → 供料",
                            "Outlet in → sink\nInlet out → feed",
                        ))
                        .size(11.0)
                        .color(MUTED),
                    );
                });
            }
            Tool::MidBelt => {
                ui.add_space(8.0);
                card(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr(lang, "放入标签", "Insert Tag"))
                            .size(11.0)
                            .color(MUTED),
                    );
                    ui.add_space(4.0);
                    egui::Grid::new("insert_tag_grid")
                        .num_columns(2)
                        .spacing([4.0, 4.0])
                        .show(ui, |ui| {
                            for (idx, (id, label, color)) in TAG_PALETTE.iter().enumerate() {
                                let selected = self.insert_tag == ItemTag(*id);
                                let text = egui::RichText::new(*label).color(*color);
                                if ui.selectable_label(selected, text).clicked() {
                                    self.insert_tag = ItemTag(*id);
                                }
                                if idx % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });
                });
            }
        }
        if self.debug {
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(
                    egui::RichText::new(tr(lang, "段边界", "Bounds"))
                        .size(11.0)
                        .color(MUTED),
                );
                ui.colored_label(ORANGE, tr(lang, "● 段头", "● Head"));
                ui.colored_label(Color32::WHITE, tr(lang, "┄ 路径", "┄ Path"));
                ui.colored_label(GREEN, tr(lang, "● 段尾", "● Tail"));
            });
        }
    }
    fn right_inspector(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let mut close_inspector = false;
        ui.horizontal(|ui| {
            ui.strong(
                egui::RichText::new(tr(lang, "检查", "Inspector"))
                    .color(TEAL)
                    .size(13.5),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("×")
                    .on_hover_text(tr(lang, "清除选择", "Clear selection"))
                    .clicked()
                {
                    close_inspector = true;
                }
            });
        });
        ui.separator();
        if close_inspector {
            self.startup_fit = false;
            self.selected = None;
            self.selected_arm = None;
            self.model.set_flow_probe(None);
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("inspector_scroll")
            .show(ui, |ui| {
                self.selection(ui);
            });
    }
    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let stats = self.model.sim.stats();
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                egui::RichText::new(match lang {
                    Lang::Zh => format!(
                        "{:>4} 格 · {:>3} 段 · {:>4} 件",
                        self.model.cells.len(),
                        stats.objects,
                        stats.items
                    ),
                    Lang::En => format!(
                        "{:>4}c · {:>3}s · {:>4}i",
                        self.model.cells.len(),
                        stats.objects,
                        stats.items
                    ),
                })
                .monospace()
                .color(MUTED)
                .size(11.5),
            );
            ui.separator();
            ui.label(
                egui::RichText::new(match lang {
                    Lang::Zh => format!("帧 {:>6} ({:>6.2}s)", stats.frame, self.model.sim.time()),
                    Lang::En => format!("F {:>6} ({:>6.2}s)", stats.frame, self.model.sim.time()),
                })
                .monospace()
                .color(MUTED)
                .size(11.5),
            );
            ui.separator();
            ui.label(
                egui::RichText::new(match lang {
                    Lang::Zh => format!(
                        "生成 {:>5} · 吸收 {:>5} · 删除 {:>4}",
                        stats.produced, stats.consumed, stats.removed
                    ),
                    Lang::En => format!(
                        "Prod {:>5} · Cons {:>5} · Rem {:>4}",
                        stats.produced, stats.consumed, stats.removed
                    ),
                })
                .monospace()
                .color(MUTED)
                .size(11.5),
            );
            if let Some(f) = self.model.sim.last_attempt() {
                ui.separator();
                let timing_text = match lang {
                    Lang::Zh => format!("模拟 {:>6.1} μs", f.frame_total_ns as f64 / 1000.0),
                    Lang::En => format!("Sim {:>6.1} μs", f.frame_total_ns as f64 / 1000.0),
                };
                let timing_hover = match lang {
                    Lang::Zh => format!(
                        "dt = 1/60 s\n编辑 {:>5.1} μs · 运动 {:>5.1} μs\n绘制 {:>5.1} μs · 更新 {:>5.1} μs",
                        self.timing_ns[0] as f64 / 1000.0,
                        self.timing_ns[5] as f64 / 1000.0,
                        self.timing_ns[6] as f64 / 1000.0,
                        self.timing_ns[7] as f64 / 1000.0,
                    ),
                    Lang::En => format!(
                        "dt = 1/60 s\nEdit {:>5.1} μs · Sim  {:>5.1} μs\nDraw {:>5.1} μs · Full {:>5.1} μs",
                        self.timing_ns[0] as f64 / 1000.0,
                        self.timing_ns[5] as f64 / 1000.0,
                        self.timing_ns[6] as f64 / 1000.0,
                        self.timing_ns[7] as f64 / 1000.0,
                    ),
                };
                ui.label(
                    egui::RichText::new(timing_text)
                        .monospace()
                        .color(MUTED)
                        .size(11.5),
                )
                .on_hover_text(timing_hover);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(&self.message)
                        .color(if self.error {
                            Color32::LIGHT_RED
                        } else {
                            MUTED
                        })
                        .size(11.5),
                );
            });
        });
    }
    fn flow_window_controls(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(tr(lang, "流量窗口", "Flow Window"))
                    .color(MUTED)
                    .size(12.0),
            );
            for (frames, label) in [(60usize, "1s"), (180, "3s"), (300, "5s")] {
                if ui
                    .selectable_label(self.flow_window_frames == frames, label)
                    .clicked()
                {
                    self.flow_window_frames = frames;
                }
            }
            if ui.small_button(tr(lang, "清零", "Clear")).clicked() {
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
        let lang = self.lang;
        let arm = probe.arm;
        let side = side_short(lang, arm.side);
        let kind = arm_kind(lang, arm.incoming);
        let mut clear_probe = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(match lang {
                    Lang::Zh => format!(
                        "截面 ({},{}) {side}{kind} {:.2}m",
                        arm.position.x, arm.position.y, probe.local_progress
                    ),
                    Lang::En => format!(
                        "Probe ({},{}) {side} {kind} {:.2}m",
                        arm.position.x, arm.position.y, probe.local_progress
                    ),
                })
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
                egui::RichText::new(match lang {
                    Lang::Zh => format!(
                        "  {:.2} 件/s · 负载 {:.1}%（{} 件 / {} 帧）",
                        pf.items_per_sec, load, pf.crossings, pf.window_frames
                    ),
                    Lang::En => format!(
                        "  {:.2}/s · {:.1}% load ({} / {}f)",
                        pf.items_per_sec, load, pf.crossings, pf.window_frames
                    ),
                })
                .color(Color32::from_rgb(218, 232, 232))
                .size(12.0),
            );
        } else {
            ui.label(
                egui::RichText::new(match lang {
                    Lang::Zh => format!(
                        "  {:.2} 件/s（{} 件 / {} 帧）",
                        pf.items_per_sec, pf.crossings, pf.window_frames
                    ),
                    Lang::En => format!(
                        "  {:.2}/s ({} / {}f)",
                        pf.items_per_sec, pf.crossings, pf.window_frames
                    ),
                })
                .color(MUTED)
                .size(12.0),
            );
        }
        if clear_probe {
            self.model.set_flow_probe(None);
        }
    }
    fn selection(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let Some(p) = self.selected else {
            if self.model.flow_probe().is_some() {
                card(ui, |ui| {
                    self.flow_window_controls(ui);
                    ui.add_space(4.0);
                    self.probe_flow_panel(ui);
                });
            }
            return;
        };
        if matches!(self.model.world.get(&p), Some(Tile::Source)) {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(tr(lang, "∞ 无限物品源", "∞ Infinite Source"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.monospace(
                            egui::RichText::new(format!("({}, {})", p.x, p.y))
                                .color(MUTED)
                                .size(11.5),
                        );
                    });
                });
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr(
                        lang,
                        "出口指向这里：吸收\n入口接这里：供料",
                        "Outlet pointing in: sink\nInlet attached here: feed",
                    ))
                    .color(MUTED)
                    .size(11.5),
                );
                ui.add_space(6.0);
                let current = self.model.source_tag(p);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tr(lang, "供料标签", "Feed Tag"))
                            .color(MUTED)
                            .size(12.0),
                    );
                    for (id, label, color) in TAG_PALETTE {
                        let selected = current == ItemTag(id);
                        if ui
                            .selectable_label(selected, egui::RichText::new(label).color(color))
                            .clicked()
                        {
                            match self.model.set_source_tag(p, ItemTag(id)) {
                                Ok(()) => {
                                    self.error = false;
                                    self.message = match lang {
                                        Lang::Zh => format!("已设置无限源供料标签为 T{id}"),
                                        Lang::En => format!("Source feed tag set to T{id}"),
                                    };
                                }
                                Err(err) => {
                                    self.error = true;
                                    self.message = err;
                                }
                            }
                        }
                    }
                });
            });
            ui.add_space(8.0);
            card(ui, |ui| {
                ui.strong(
                    egui::RichText::new(tr(lang, "实时流量", "Live Flow"))
                        .size(12.5)
                        .color(Color32::from_rgb(218, 232, 232)),
                );
                ui.add_space(4.0);
                self.flow_window_controls(ui);
                ui.add_space(4.0);
                let sf = self.model.source_flow(p, self.flow_window_frames);
                ui.label(
                    egui::RichText::new(match lang {
                        Lang::Zh => format!(
                            "供料 {:>5.2} · 吸收 {:>5.2} 件/s ({}f)",
                            sf.entered_per_sec, sf.exited_per_sec, sf.window_frames
                        ),
                        Lang::En => format!(
                            "Fed {:>5.2} · Sink {:>5.2}/s ({}f)",
                            sf.entered_per_sec, sf.exited_per_sec, sf.window_frames
                        ),
                    })
                    .monospace()
                    .color(TEAL)
                    .size(12.0),
                );
                self.probe_flow_panel(ui);
            });
            return;
        }
        let Some(id) = self.selected_segment() else {
            return;
        };
        let is_junction_stub = self.model.segment_at(p) != Some(id);
        let is_merge = !is_junction_stub && self.model.cells[&p].is_merge();
        let is_split = !is_junction_stub && self.model.cells[&p].is_split();

        // Card 1: Segment info & belt speed
        card(ui, |ui| {
            let o = self.model.sim.object(id).unwrap();
            let current_step = o.step_units();
            ui.horizontal(|ui| {
                ui.strong(match lang {
                    Lang::Zh => format!("段 S{}", id.0),
                    Lang::En => format!("Seg S{}", id.0),
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.monospace(
                        egui::RichText::new(format!("L = {:.1} m", o.metric_length()))
                            .color(MUTED)
                            .size(11.5),
                    );
                });
            });
            if is_junction_stub {
                ui.label(
                    egui::RichText::new(tr(
                        lang,
                        "交汇格过渡半臂（带速随格心同步，调速请点格心）",
                        "Junction half-arm stub (synced to center; click center to change speed)",
                    ))
                    .color(ORANGE)
                    .size(11.5),
                );
            } else {
                if is_merge {
                    ui.label(
                        egui::RichText::new(tr(
                            lang,
                            "合并中心 → 公共输出段",
                            "Merge center → shared output segment",
                        ))
                        .color(MUTED)
                        .size(11.5),
                    );
                }
                if is_split {
                    ui.label(
                        egui::RichText::new(tr(
                            lang,
                            "公共输入段 → 分流中心",
                            "Shared input segment → split center",
                        ))
                        .color(MUTED)
                        .size(11.5),
                    );
                }
                ui.add_space(4.0);
                const SPEED_TIERS: [(u64, &str, &str, Color32); 5] = [
                    (0, "停", "0x", Color32::from_rgb(220, 118, 118)),
                    (32_000, "0.5x", "0.5x", Color32::from_rgb(122, 165, 224)),
                    (64_000, "1x", "1x", Color32::from_rgb(176, 198, 199)),
                    (128_000, "2x", "2x", Color32::from_rgb(245, 180, 72)),
                    (192_000, "3x", "3x", Color32::from_rgb(80, 224, 216)),
                ];
                let mut next_step = None;
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tr(lang, "带速", "Belt"))
                            .color(MUTED)
                            .size(12.0),
                    );
                    for (step_u, label_zh, label_en, color) in SPEED_TIERS {
                        let label = tr(lang, label_zh, label_en);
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
                            self.message = match lang {
                                Lang::Zh => format!("已将段 S{} 带速设为 {label}", current_id.0),
                                Lang::En => {
                                    format!("Set segment S{} speed to {label}", current_id.0)
                                }
                            };
                        }
                        Err(error) => {
                            self.error = true;
                            self.message = error;
                        }
                    }
                }
            }
            if let Some(cur_id) = self.selected_segment() {
                let o = self.model.sim.object(cur_id).unwrap();
                let cfg = self.model.sim.config();
                ui.add_space(4.0);
                egui::Grid::new("seg_meta_grid")
                    .num_columns(2)
                    .spacing([12.0, 2.0])
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(tr(lang, "端口", "Ports"))
                                .color(MUTED)
                                .size(11.5),
                        );
                        ui.monospace(match lang {
                            Lang::Zh => {
                                format!(
                                    "{} 入 / {} 出  ·  {} 件",
                                    o.input_count(),
                                    o.output_count(),
                                    o.queue.len()
                                )
                            }
                            Lang::En => {
                                format!(
                                    "{} in / {} out · {} items",
                                    o.input_count(),
                                    o.output_count(),
                                    o.queue.len()
                                )
                            }
                        });
                        ui.end_row();
                        ui.label(
                            egui::RichText::new(tr(lang, "步进", "Step"))
                                .color(MUTED)
                                .size(11.5),
                        );
                        ui.monospace(format!(
                            "{:.2}x ({} u/f)",
                            o.step_units() as f64 / cfg.step.max(1) as f64,
                            o.step_units()
                        ));
                        ui.end_row();
                        ui.label(
                            egui::RichText::new(tr(lang, "入口空余", "Inlet Space"))
                                .color(MUTED)
                                .size(11.5),
                        );
                        ui.monospace(format!("{:.4} m", o.entrance_space()));
                        ui.end_row();
                    });
            }
        });

        let Some(id) = self.selected_segment() else {
            return;
        };

        // Card 2: Merge priority or Split routing (only when applicable)
        if is_merge {
            ui.add_space(8.0);
            card(ui, |ui| {
                let o = self.model.sim.object(id).unwrap();
                let mut levels: Vec<_> = (0..o.input_count())
                    .map(|slot| o.merge_priorities().get(slot).copied().unwrap_or(0))
                    .collect();
                ui.strong(tr(lang, "合并入口优先等级", "Merge Input Priorities"));
                ui.label(
                    egui::RichText::new(tr(
                        lang,
                        "数值越大越优先；同级轮流，空入口跳过",
                        "Higher value = higher priority; ties rotate, idle skipped",
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
                ui.add_space(2.0);
                let mut changed = false;
                for (slot, level) in levels.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let side = self.model.cells[&p].inputs[slot].unwrap();
                        ui.label(side_long(lang, side));
                        let response =
                            ui.add(egui::DragValue::new(level).range(0..=u32::MAX).speed(1));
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
                        self.message = tr(
                            lang,
                            "已调整合并入口优先等级",
                            "Updated merge input priorities",
                        )
                        .into();
                    }
                }
            });
        }
        if is_split {
            ui.add_space(8.0);
            card(ui, |ui| {
                let o = self.model.sim.object(id).unwrap();
                let count = o.output_count();
                let current = o.split_routing();
                let mut next_routing = current;
                let mut changed = false;
                ui.strong(tr(lang, "分流出口路由", "Split Output Routing"));
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            matches!(current, SplitRouting::RoundRobin),
                            tr(lang, "轮询", "RR"),
                        )
                        .clicked()
                    {
                        next_routing = SplitRouting::RoundRobin;
                        changed = true;
                    }
                    if ui
                        .selectable_label(
                            matches!(current, SplitRouting::Priority { .. }),
                            tr(lang, "优先", "Prio"),
                        )
                        .clicked()
                    {
                        let mut levels = [0u32; 3];
                        levels[0] = 1;
                        next_routing = SplitRouting::Priority { levels };
                        changed = true;
                    }
                    if ui
                        .selectable_label(
                            matches!(current, SplitRouting::Filter { .. }),
                            tr(lang, "过滤", "Filter"),
                        )
                        .clicked()
                    {
                        next_routing = SplitRouting::Filter {
                            filters: [SlotFilter::Any; 3],
                            strict: true,
                        };
                        changed = true;
                    }
                    if ui
                        .selectable_label(
                            matches!(current, SplitRouting::Ratio { .. }),
                            tr(lang, "比例", "Ratio"),
                        )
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
                match &mut next_routing {
                    SplitRouting::RoundRobin => {}
                    SplitRouting::Priority { levels } => {
                        ui.label(
                            egui::RichText::new(tr(
                                lang,
                                "数值越大越优先；堵塞时自动溢出至低优先级",
                                "Higher value = higher priority; overflows when backed up",
                            ))
                            .size(11.0)
                            .color(MUTED),
                        );
                        for (slot, level) in levels.iter_mut().enumerate().take(count) {
                            ui.horizontal(|ui| {
                                ui.label(side_long(
                                    lang,
                                    self.model.cells[&p].outputs[slot].unwrap(),
                                ));
                                changed |= ui
                                    .add(egui::DragValue::new(level).range(0..=u32::MAX).speed(1))
                                    .changed();
                            });
                        }
                    }
                    SplitRouting::Filter { filters, strict } => {
                        changed |= ui
                            .checkbox(
                                strict,
                                tr(
                                    lang,
                                    "严格等待（匹配件不溢出到通配口）",
                                    "Strict (matched tags never overflow to Any)",
                                ),
                            )
                            .changed();
                        for (slot, filter) in filters.iter_mut().enumerate().take(count) {
                            ui.horizontal(|ui| {
                                ui.label(side_long(
                                    lang,
                                    self.model.cells[&p].outputs[slot].unwrap(),
                                ));
                                if ui
                                    .selectable_label(
                                        *filter == SlotFilter::Any,
                                        tr(lang, "通配", "Any"),
                                    )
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
                            .checkbox(
                                &mut is_strict,
                                tr(
                                    lang,
                                    "严格配比（单口堵则反压等待）",
                                    "Strict ratio (backpressure on blocked outlet)",
                                ),
                            )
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
                                ui.label(side_long(
                                    lang,
                                    self.model.cells[&p].outputs[slot].unwrap(),
                                ));
                                changed |= ui.add(egui::DragValue::new(w).range(0..=100)).changed();
                            });
                        }
                    }
                }
                if changed {
                    match self.model.set_split_routing(p, next_routing) {
                        Ok(()) => {
                            self.error = false;
                            self.message =
                                tr(lang, "已更新分流出口路由", "Updated split output routing")
                                    .into();
                        }
                        Err(error) => {
                            self.error = true;
                            self.message = error;
                        }
                    }
                }
            });
        }

        // Card 3: Real-time Flow & Cross-section Probe
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.strong(
                egui::RichText::new(tr(lang, "实时流量", "Live Flow"))
                    .size(12.5)
                    .color(Color32::from_rgb(218, 232, 232)),
            );
            ui.add_space(4.0);
            self.flow_window_controls(ui);
            ui.add_space(4.0);
            let seg_flow = self.model.segment_flow(id, self.flow_window_frames);
            ui.label(
                egui::RichText::new(match lang {
                    Lang::Zh => format!(
                        "入 {:>5.2} · 出 {:>5.2} 件/s",
                        seg_flow.entered_per_sec, seg_flow.exited_per_sec
                    ),
                    Lang::En => format!(
                        "In {:>5.2} · Out {:>5.2}/s",
                        seg_flow.entered_per_sec, seg_flow.exited_per_sec
                    ),
                })
                .monospace()
                .color(Color32::from_rgb(218, 232, 232))
                .size(12.0),
            );
            if seg_flow.capacity_per_sec > 0.0 {
                let load = (seg_flow.exited_per_sec / seg_flow.capacity_per_sec) * 100.0;
                ui.add(
                    egui::ProgressBar::new((load / 100.0).clamp(0.0, 1.0) as f32)
                        .desired_height(4.0)
                        .fill(TEAL),
                );
                ui.label(
                    egui::RichText::new(match lang {
                        Lang::Zh => format!(
                            "满载 {:>5.2} 件/s · 负载 {:>5.1}% ({}f)",
                            seg_flow.capacity_per_sec, load, seg_flow.window_frames
                        ),
                        Lang::En => format!(
                            "Cap {:>5.2}/s · {:>5.1}% load ({}f)",
                            seg_flow.capacity_per_sec, load, seg_flow.window_frames
                        ),
                    })
                    .monospace()
                    .color(MUTED)
                    .size(11.0),
                );
            } else {
                ui.label(
                    egui::RichText::new(match lang {
                        Lang::Zh => format!("满载  0.00 件/s ({}f)", seg_flow.window_frames),
                        Lang::En => format!("Cap  0.00/s ({}f)", seg_flow.window_frames),
                    })
                    .monospace()
                    .color(MUTED)
                    .size(11.0),
                );
            }
            if self.model.flow_probe().is_some() {
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(2.0);
                self.probe_flow_panel(ui);
            }
        });

        // Card 4: Item Queue Table
        let o = self.model.sim.object(id).unwrap();
        ui.add_space(8.0);
        let mut extract_requested = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(
                    egui::RichText::new(tr(lang, "物品队列", "Item Queue"))
                        .size(12.5)
                        .color(Color32::from_rgb(218, 232, 232)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.monospace(
                        egui::RichText::new(format!("{}", o.queue.len()))
                            .color(MUTED)
                            .size(11.5),
                    );
                });
            });
            ui.label(
                egui::RichText::new(tr(
                    lang,
                    "d_0 到出口；其余 d_i 为前件间距",
                    "d_0 to outlet; d_i = gap to predecessor",
                ))
                .size(10.5)
                .color(MUTED),
            );
            ui.add_space(4.0);
            if o.queue.is_empty() {
                ui.label(
                    egui::RichText::new(tr(lang, "队列为空", "Queue empty"))
                        .color(MUTED)
                        .size(12.0),
                );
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
            egui::ScrollArea::vertical()
                .id_salt("queue")
                .max_height(240.0)
                .show(ui, |ui| {
                    egui::Grid::new("queue_values")
                        .num_columns(4)
                        .striped(true)
                        .spacing([10.0, 4.0])
                        .show(ui, |ui| {
                            ui.label(tr(lang, "序", "#"));
                            ui.label(tr(lang, "物品", "Item"));
                            ui.label("d_i (m)");
                            ui.label(tr(lang, "操作", "Act"));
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
                                ui.monospace(format!("{meters:.4}"))
                                    .on_hover_text(match lang {
                                        Lang::Zh => {
                                            format!(
                                                "{d} 单位（1 格 = {} 单位）",
                                                cfg.units_per_meter
                                            )
                                        }
                                        Lang::En => {
                                            format!(
                                                "{d} units (1 m = {} units)",
                                                cfg.units_per_meter
                                            )
                                        }
                                    });
                                if ui.small_button(tr(lang, "摘", "Pop")).clicked() {
                                    extract_requested = Some(*item);
                                }
                                ui.end_row();
                            }
                        });
                });
        });
        if let Some(item) = extract_requested {
            match self.model.extract_mid_belt_item(item) {
                Ok((seg, pos)) => {
                    self.error = false;
                    self.message = match lang {
                        Lang::Zh => {
                            format!("已摘除 #{}（段 S{} · 位置 {:.4} m）", item.0, seg.0, pos)
                        }
                        Lang::En => {
                            format!("Extracted #{} (Seg S{} @ {:.4} m)", item.0, seg.0, pos)
                        }
                    };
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
                self.message = match self.lang {
                    Lang::Zh => format!(
                        "已{} {} 格 · 自动更新段边界",
                        if gesture.erase { "删除" } else { "建造" },
                        count
                    ),
                    Lang::En => format!(
                        "{} {} cells · segment bounds updated",
                        if gesture.erase { "Erased" } else { "Built" },
                        count
                    ),
                };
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
        } else if !self.fit && self.canvas_rect != Rect::NOTHING && rect != self.canvas_rect {
            // Preserve the world position under the canvas top-left and mouse cursor
            // when the right inspector opens/closes or the viewport resizes.
            self.pan += self.canvas_rect.center() - rect.center();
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
                                self.message = match self.lang {
                                    Lang::Zh => format!("已选中无限物品源 ({}, {})", p.x, p.y),
                                    Lang::En => {
                                        format!("Selected infinite source ({}, {})", p.x, p.y)
                                    }
                                };
                            } else if let Some((arm, local, _)) = self.model.project_arm(world_pt) {
                                self.selected = Some(arm.position);
                                self.selected_arm = Some(arm);
                                self.model.set_flow_probe(Some((arm, local)));
                                self.error = false;
                                let kind = arm_kind(self.lang, arm.incoming);
                                if let Some(seg) = self.model.segment_of_arm(arm) {
                                    self.message = match self.lang {
                                        Lang::Zh => format!(
                                            "已选中段 S{} @ ({}, {}) {kind} {:.2}m · 已挂截面流量探针",
                                            seg.0, arm.position.x, arm.position.y, local
                                        ),
                                        Lang::En => format!(
                                            "Selected S{} @ ({}, {}) {kind} {:.2}m · flow probe attached",
                                            seg.0, arm.position.x, arm.position.y, local
                                        ),
                                    };
                                }
                            } else {
                                self.selected = None;
                                self.selected_arm = None;
                                self.model.set_flow_probe(None);
                                self.error = false;
                                self.message = tr(
                                    self.lang,
                                    "已清除选择与流量探针",
                                    "Selection and flow probe cleared",
                                )
                                .into();
                            }
                        } else if secondary {
                            self.selected = None;
                            self.selected_arm = None;
                            self.model.set_flow_probe(None);
                            self.error = false;
                            self.message = tr(
                                self.lang,
                                "已清除选择与流量探针",
                                "Selection and flow probe cleared",
                            )
                            .into();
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
                                        let kind = arm_kind(self.lang, arm.incoming);
                                        self.message = match self.lang {
                                            Lang::Zh => format!(
                                                "中段放入 #{} [T{}] @ ({}, {}) {kind} {:.3} m",
                                                item.0, tag.0, p.x, p.y, local
                                            ),
                                            Lang::En => format!(
                                                "Inserted #{} [T{}] @ ({}, {}) {kind} {:.3} m",
                                                item.0, tag.0, p.x, p.y, local
                                            ),
                                        };
                                    }
                                    Err(err) => {
                                        self.error = true;
                                        self.message = err;
                                    }
                                }
                            } else {
                                self.error = true;
                                self.message = tr(
                                    self.lang,
                                    "请点击传送带格进行中段放入",
                                    "Click a belt cell to insert an item",
                                )
                                .into();
                            }
                        } else if secondary {
                            if let Some((item, _)) = self.model.nearest_item(world_pt, 0.38) {
                                match self.model.extract_mid_belt_item(item) {
                                    Ok((seg, pos)) => {
                                        self.error = false;
                                        self.message = match self.lang {
                                            Lang::Zh => format!(
                                                "中段摘除 #{}（段 S{} · 位置 {:.4} m）",
                                                item.0, seg.0, pos
                                            ),
                                            Lang::En => format!(
                                                "Extracted #{} (Seg S{} @ {:.4} m)",
                                                item.0, seg.0, pos
                                            ),
                                        };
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
                                        self.message = match self.lang {
                                            Lang::Zh => format!(
                                                "中段摘除 #{}（段 S{} · 位置 {:.4} m）",
                                                item.0, seg.0, pos
                                            ),
                                            Lang::En => format!(
                                                "Extracted #{} (Seg S{} @ {:.4} m)",
                                                item.0, seg.0, pos
                                            ),
                                        };
                                    }
                                    Ok(None) => {
                                        self.error = false;
                                        self.message = tr(
                                            self.lang,
                                            "该传送带臂上没有物品可摘除",
                                            "No item on this belt arm to extract",
                                        )
                                        .into();
                                    }
                                    Err(err) => {
                                        self.error = true;
                                        self.message = err;
                                    }
                                }
                            } else {
                                self.error = false;
                                self.message =
                                    tr(self.lang, "附近无物品可摘除", "No nearby item to extract")
                                        .into();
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
        let lang = self.lang;
        let state = if self.running {
            tr(lang, "运行中", "Running")
        } else {
            tr(lang, "已暂停", "Paused")
        };
        painter.text(
            rect.left_top() + Vec2::new(16.0, 14.0),
            egui::Align2::LEFT_TOP,
            format!("{}  ·  {state}", lang.scene_name(self.scene)),
            egui::FontId::proportional(14.5),
            Color32::from_rgb(205, 218, 222),
        );
        let help = match self.tool {
            Tool::Inspect => tr(
                lang,
                "左键点选段/半格臂并挂探针 · 右键清除",
                "LMB select segment/half-arm & probe · RMB clear",
            ),
            Tool::MidBelt => tr(
                lang,
                "左键带面放入（绿可放/红碰撞）· 右键摘除",
                "LMB insert on belt (green/red) · RMB extract",
            ),
            Tool::Belt => tr(
                lang,
                "左键拖拽建造/分支 · Shift 拐弯 · 右键框删",
                "LMB drag build/branch · Shift corner · RMB erase",
            ),
            Tool::Source => tr(
                lang,
                "左键放置无限源 · 右键框删",
                "LMB place source · RMB erase",
            ),
        };
        let nav_hint = tr(
            lang,
            "滚轮缩放 · 中键/空格平移 · F 居中 · P 运行 · . 单步",
            "Scroll zoom · MMB/Space pan · F fit · P run · . step",
        );
        painter.text(
            rect.left_bottom() + Vec2::new(16.0, -14.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{help}   |   {nav_hint}"),
            egui::FontId::proportional(11.5),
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
                let lang = self.lang;
                file.path.as_ref().map(|path| {
                    std::fs::read(path)
                        .map_err(|e| match lang {
                            Lang::Zh => format!("读取文件失败：{e}"),
                            Lang::En => format!("Failed to read file: {e}"),
                        })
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
        self.hits.clear();
        egui::TopBottomPanel::top("top_bar")
            .exact_height(38.0)
            .frame(
                egui::Frame::new()
                    .fill(PANEL_BG)
                    .stroke(Stroke::new(1.0_f32, PANEL_BORDER))
                    .inner_margin(egui::Margin::symmetric(12, 5)),
            )
            .show(ctx, |ui| self.top_bar(ui));
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(26.0)
            .frame(
                egui::Frame::new()
                    .fill(PANEL_BG)
                    .stroke(Stroke::new(1.0_f32, PANEL_BORDER))
                    .inner_margin(egui::Margin::symmetric(12, 4)),
            )
            .show(ctx, |ui| self.bottom_bar(ui));
        egui::SidePanel::left("toolbox")
            .exact_width(126.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(PANEL_BG)
                    .stroke(Stroke::new(1.0_f32, PANEL_BORDER))
                    .inner_margin(egui::Margin::symmetric(10, 10)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("toolbox_scroll")
                    .show(ui, |ui| self.left_toolbox(ui));
            });
        if self.selected.is_some() || self.model.flow_probe().is_some() {
            egui::SidePanel::right("inspector")
                .exact_width(292.0)
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(PANEL_BG)
                        .stroke(Stroke::new(1.0_f32, PANEL_BORDER))
                        .inner_margin(egui::Margin::symmetric(12, 10)),
                )
                .show(ctx, |ui| self.right_inspector(ui));
        }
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
    if let Some(lang) = args
        .windows(2)
        .find(|a| a[0] == "--lang")
        .and_then(|a| Lang::parse(&a[1]))
    {
        viewer.set_lang(lang);
    }
    if let Some((model, legacy)) = loaded {
        viewer.model = model;
        viewer.selected = viewer
            .model
            .cells
            .iter()
            .find(|(_, cell)| cell.is_merge())
            .map(|(&p, _)| p);
        viewer.message = if legacy {
            tr(
                viewer.lang,
                "已迁移旧快照布局与物品；帧、计数、身份和游标重新初始化",
                "Migrated legacy snapshot layout & items; frame, counters, IDs and cursors reset",
            )
            .into()
        } else {
            tr(
                viewer.lang,
                "已重放快照操作；点击运行继续观察",
                "Snapshot operations replayed; press Run to continue",
            )
            .into()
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
