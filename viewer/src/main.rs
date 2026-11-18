mod model;
mod path;
mod ui_verify;
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use model::{Model, SCENES};
use rust_conveyor::ports::Output;
use rust_conveyor::simulation::{Diagnostic, ObjectKind};
use rust_conveyor::topology::Edit;
use rust_conveyor::{ItemId, SegmentId};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

struct Viewer {
    model: Model,
    scene: usize,
    running: bool,
    rate: f64,
    accumulator: f64,
    clock: Instant,
    source: Option<SegmentId>,
    target: Option<SegmentId>,
    slot: usize,
    cut: f64,
    track: u64,
    zoom: f32,
    pan: Vec2,
    labels: bool,
    capture: bool,
    message: String,
    error: bool,
    hits: BTreeMap<String, egui::Rect>,
    verification: Option<ui_verify::Verification>,
}
impl Viewer {
    fn new(scene: usize) -> Self {
        Self {
            model: Model::new(scene).expect("valid preset"),
            scene,
            running: false,
            rate: 1.0,
            accumulator: 0.0,
            clock: Instant::now(),
            source: None,
            target: None,
            slot: 0,
            cut: 1.0,
            track: 1,
            zoom: 1.0,
            pan: Vec2::ZERO,
            labels: true,
            capture: true,
            message: "Paused. Choose a preset, then Step or Run. Click a belt to select it.".into(),
            error: false,
            hits: BTreeMap::new(),
            verification: None,
        }
    }
    fn button(&mut self, ui: &mut egui::Ui, label: &str) -> egui::Response {
        let response = ui.button(label);
        self.hits.insert(label.into(), response.rect);
        response
    }
    fn reset(&mut self) {
        match Model::new(self.scene) {
            Ok(model) => {
                self.model = model;
                self.source = None;
                self.target = None;
                self.running = false;
                self.accumulator = 0.0;
                self.pan = Vec2::ZERO;
                self.zoom = 1.0;
                self.model.sim.capture_diagnostics(self.capture);
                self.message = "Preset reset; simulation paused.".into();
                self.error = false;
            }
            Err(e) => {
                self.message = e.to_string();
                self.error = true;
            }
        }
    }
    fn step(&mut self, edit: Option<Edit>) {
        let result = self.model.step(edit);
        match result {
            Ok(()) => {
                self.error = false;
                self.message = if let Some(edit) = edit {
                    format!("Applied {edit:?}; frame {}", self.model.sim.stats().frame)
                } else {
                    format!("Frame {} committed.", self.model.sim.stats().frame)
                };
                if self
                    .source
                    .is_some_and(|id| self.model.sim.object(id).is_err())
                {
                    self.source = None;
                }
                if self
                    .target
                    .is_some_and(|id| self.model.sim.object(id).is_err())
                {
                    self.target = None;
                }
            }
            Err(e) => {
                self.message = format!("Rejected: {e}. State restored.");
                self.error = true;
                self.running = false;
            }
        }
    }
    fn controls(&mut self, ui: &mut egui::Ui) {
        self.hits.clear();
        ui.heading("RustConveyor");
        ui.label("alpha-1.1 · real frame observer");
        ui.add_space(10.0);
        let old = self.scene;
        egui::ComboBox::from_id_salt("preset")
            .selected_text(SCENES[self.scene])
            .show_ui(ui, |ui| {
                for (i, name) in SCENES.iter().enumerate() {
                    ui.selectable_value(&mut self.scene, i, *name);
                }
            });
        if old != self.scene {
            self.reset();
        }
        ui.horizontal(|ui| {
            if self
                .button(ui, if self.running { "Pause" } else { "Run" })
                .clicked()
            {
                self.running = !self.running;
                self.accumulator = 0.0;
                self.clock = Instant::now();
            }
            if self.button(ui, "Step").clicked() {
                self.running = false;
                self.step(None);
            }
            if self.button(ui, "Reset").clicked() {
                self.reset();
            }
        });
        ui.add(
            egui::Slider::new(&mut self.rate, 0.05..=8.0)
                .logarithmic(true)
                .text("Playback ×"),
        );
        ui.label("dt = 1/60 s · no interpolation");
        ui.separator();
        ui.strong("Edit at next frame");
        let ids: Vec<_> = self.model.sim.active_ids().collect();
        for (label, selection) in [("Source", &mut self.source), ("Target", &mut self.target)] {
            egui::ComboBox::from_id_salt(label)
                .selected_text(selection.map_or("Choose".into(), |id| format!("Segment {}", id.0)))
                .show_ui(ui, |ui| {
                    ui.selectable_value(selection, None, "Choose");
                    for &id in &ids {
                        ui.selectable_value(
                            selection,
                            Some(id),
                            format!(
                                "Segment {} · L={}",
                                id.0,
                                self.model.sim.object(id).unwrap().length
                            ),
                        );
                    }
                });
        }
        ui.horizontal(|ui| {
            ui.label("Target input");
            ui.add(egui::DragValue::new(&mut self.slot).range(0..=1));
        });
        let mut edit = None;
        ui.horizontal(|ui| {
            if self
                .button(ui, "Link ports")
                .on_hover_text("Keep both segment boundaries. Can close a ring.")
                .clicked()
                && let (Some(upstream), Some(downstream)) = (self.source, self.target)
            {
                edit = Some(Edit::Link {
                    upstream,
                    downstream,
                    input: self.slot,
                });
            }
            if self
                .button(ui, "Merge queues")
                .on_hover_text("Combine two free adjoining ordinary segments.")
                .clicked()
                && let (Some(upstream), Some(downstream)) = (self.source, self.target)
            {
                edit = Some(Edit::Connect {
                    upstream,
                    downstream,
                });
            }
        });
        if self.button(ui, "Unlink source output").clicked()
            && let Some(upstream) = self.source
        {
            edit = Some(Edit::Unlink { upstream });
        }
        ui.horizontal(|ui| {
            ui.label("Position from entrance");
            ui.add(
                egui::DragValue::new(&mut self.cut)
                    .speed(1.0)
                    .range(0.0..=1000.0),
            );
        });
        ui.horizontal(|ui| {
            if self.button(ui, "Cut source").clicked()
                && let Some(segment) = self.source
            {
                edit = Some(Edit::Cut {
                    segment,
                    at: self.cut,
                });
            }
            if self.button(ui, "Create junction").clicked()
                && let Some(segment) = self.source
            {
                edit = Some(Edit::Junction {
                    segment,
                    at: self.cut,
                    side: None,
                });
            }
        });
        if let Some(edit) = edit {
            self.running = false;
            self.step(Some(edit));
        }
        if let Some(id) = self.source
            && let Ok(o) = self.model.sim.object(id)
        {
            ui.label(format!("S{} {:?} · logical key {}", id.0, o.kind, o.key.0));
            ui.label(format!(
                "Entrance space {:.9} / min {:.9}",
                o.entrance_space(),
                self.model.sim.config().minimum
            ));
            ui.label(format!(
                "Head to exit {:?} · {} items",
                o.queue.head_distance(),
                o.queue.len()
            ));
            ui.label(format!("In {:?} · Out {:?}", o.inputs, o.output));
            if let Output::Consumer { enabled, quota } = o.output {
                let mut enabled = enabled;
                let response = ui.checkbox(&mut enabled, "Consumer enabled");
                self.hits.insert("Consumer enabled".into(), response.rect);
                if response.changed() {
                    self.running = false;
                    self.step(Some(Edit::Output {
                        segment: id,
                        output: Output::Consumer { enabled, quota },
                    }));
                }
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Track ItemId");
            ui.add(egui::DragValue::new(&mut self.track).range(1..=u64::MAX));
        });
        match self.model.sim.locate(ItemId(self.track)) {
            Ok((id, p)) => {
                ui.label(format!("Item {} -> S{} @ {:.9}", self.track, id.0, p));
            }
            Err(_) => {
                ui.label("Tracked item is absent / consumed.");
            }
        }
        ui.checkbox(&mut self.labels, "Item IDs");
        if ui
            .checkbox(&mut self.capture, "Capture frame diagnostics")
            .changed()
        {
            self.model.sim.capture_diagnostics(self.capture);
        }
        ui.add(egui::Slider::new(&mut self.zoom, 0.5..=3.0).text("Zoom"));
        if ui.button("Fit canvas").clicked() {
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
        }
        ui.separator();
        ui.colored_label(
            if self.error {
                Color32::LIGHT_RED
            } else {
                Color32::LIGHT_GREEN
            },
            &self.message,
        );
    }
    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (response, painter) =
            ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let rect = response.rect;
        if response.dragged() {
            self.pan += response.drag_delta();
        }
        let points: Vec<_> = self.model.paths.values().flat_map(|p| p.0.iter()).collect();
        let minx = points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let maxx = points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let miny = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let maxy = points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        let scale = ((rect.width() - 120.0) as f64 / (maxx - minx).max(1.0))
            .min((rect.height() - 180.0) as f64 / (maxy - miny).max(1.0))
            as f32
            * self.zoom;
        let center = rect.center() + self.pan;
        let project = |p: path::Point| {
            Pos2::new(
                center.x + (p.x - (minx + maxx) / 2.0) as f32 * scale,
                center.y + (p.y - (miny + maxy) / 2.0) as f32 * scale,
            )
        };
        for (&id, path) in &self.model.paths {
            let o = self.model.sim.object(id).unwrap();
            let color = if self.source == Some(id) {
                Color32::from_rgb(75, 200, 255)
            } else if o.kind == ObjectKind::Junction {
                Color32::from_rgb(180, 130, 250)
            } else {
                Color32::from_rgb(90, 115, 145)
            };
            for w in path.0.windows(2) {
                painter.line_segment([project(w[0]), project(w[1])], Stroke::new(12.0_f32, color));
            }
            let a = project(path.at(path.length() * 0.47));
            let b = project(path.at(path.length() * 0.53));
            painter.arrow(a, b - a, Stroke::new(2.0_f32, Color32::WHITE));
            for p in [path.at(0.0), path.at(path.length())] {
                painter.circle_stroke(project(p), 8.0, Stroke::new(1.5_f32, Color32::WHITE));
            }
            painter.text(
                project(path.at(path.length() * 0.5)) + Vec2::new(0.0, -26.0),
                egui::Align2::CENTER_CENTER,
                format!(
                    "S{} · L={}{}",
                    id.0,
                    o.length,
                    if o.kind == ObjectKind::Junction {
                        " · J"
                    } else {
                        ""
                    }
                ),
                egui::FontId::proportional(14.0),
                Color32::WHITE,
            );
            if let Output::Downstream { segment, .. } = o.output {
                let a = project(path.at(path.length()));
                let b = project(self.model.paths[&segment].at(0.0));
                if a.distance(b) > 2.0 {
                    painter.line_segment(
                        [a, b],
                        Stroke::new(1.0_f32, Color32::from_rgb(70, 190, 160)),
                    );
                }
            }
        }
        let items = self.model.sim.export().unwrap();
        for &(item, id, pos) in &items {
            let p = project(self.model.paths[&id].at(pos));
            let hue = ((item.0.wrapping_mul(137) % 255) as u8).max(60);
            let color = Color32::from_rgb(hue, 220, 150);
            painter.circle_filled(p, 5.5, color);
            if self.model.observed && !self.model.moved.contains(&item) {
                painter.circle_stroke(
                    p,
                    7.0,
                    Stroke::new(1.5_f32, Color32::from_rgb(245, 165, 70)),
                );
            }
            if item.0 == self.track {
                painter.circle_stroke(p, 10.0, Stroke::new(2.0_f32, Color32::YELLOW));
            }
            if self.labels {
                painter.text(
                    p + Vec2::new(0.0, 17.0),
                    egui::Align2::CENTER_CENTER,
                    item.0.to_string(),
                    egui::FontId::monospace(11.0),
                    Color32::WHITE,
                );
            }
        }
        if let Some(pos) = response.hover_pos() {
            let nearest = items
                .iter()
                .map(|&(i, s, p)| (project(self.model.paths[&s].at(p)).distance(pos), i, s, p))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((distance, item, id, p)) = nearest
                && distance < 14.0
            {
                response
                    .clone()
                    .on_hover_text(format!("Item {} · S{} · position {:.9}", item.0, id.0, p));
                if response.clicked() {
                    self.track = item.0;
                    self.source = Some(id);
                }
            } else if response.clicked() {
                let nearest = self
                    .model
                    .paths
                    .iter()
                    .flat_map(|(&id, path)| {
                        path.0.windows(2).map(move |w| {
                            let a = project(w[0]);
                            let b = project(w[1]);
                            let ab = b - a;
                            let t = ((pos - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0);
                            ((a + ab * t).distance(pos), id)
                        })
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((distance, id)) = nearest
                    && distance < 15.0
                {
                    self.source = Some(id);
                }
            }
        }
        painter.text(rect.left_top()+Vec2::new(20.0,20.0),egui::Align2::LEFT_TOP,
            format!("{}   |   frame {}   t={:.6}s\nOrange outline: waiting last frame · stable item colors · yellow: tracked",
                SCENES[self.scene],self.model.sim.stats().frame,self.model.sim.time()),
            egui::FontId::proportional(15.0),Color32::LIGHT_GRAY);
    }
}
impl eframe::App for Viewer {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(verification) = &mut self.verification {
            verification.input(raw);
        }
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        if self.running {
            self.accumulator += (now - self.clock).as_secs_f64().min(0.25) * 60.0 * self.rate;
            let steps = (self.accumulator as usize).min(240);
            self.accumulator -= steps as f64;
            for _ in 0..steps {
                self.step(None);
                if !self.running {
                    break;
                }
            }
            ctx.request_repaint_after(Duration::from_millis(8));
        }
        self.clock = now;
        egui::SidePanel::left("controls")
            .exact_width(330.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.controls(ui));
            });
        egui::TopBottomPanel::bottom("diagnostics").resizable(true).default_height(150.0).show(ctx,|ui|{
            let stats=self.model.sim.stats();
            ui.label(format!("Items={} · ordinary={} · junctions={} · produced={} consumed={} transfers={}",
                stats.items,stats.segments,stats.junctions,stats.produced,stats.consumed,stats.transferred));
            if let Some(f)=self.model.sim.last_attempt() {
                if !f.success {ui.colored_label(Color32::LIGHT_RED,format!("Rejected attempt {:?}: all provisional events discarded.",f.error));}
                ui.label(format!("Frame {:.3} µs · predictions={} seeds={} finalized={} notifications={} · P nodes={} queries={} depth={}",
                    f.frame_total_ns as f64/1000.0,f.planning.predictions,f.planning.seeds,f.planning.finalizations,
                    f.planning.notifications,f.planning.trajectory_nodes,f.planning.trajectory_queries,f.planning.query_depth));
                egui::ScrollArea::vertical().max_height(90.0).show(ui,|ui|{
                    for d in f.diagnostics.iter().filter(|_|f.success) {
                        ui.monospace(match d {
                            Diagnostic::Request {id,attempt,target,state} => format!("Request {:?} #{} -> {:?}: {:?}",id,attempt,target,state),
                            Diagnostic::Planned {segment,seed} => format!("Plan S{} {}",segment.0,if *seed {"[space seed]"} else {"[ready / blocked]"}),
                            Diagnostic::Transfer {item,from,to,time} => format!("Item {}: S{} -> {:?} at t={:.9}s within frame",item.0,from.0,to.map(|s|s.0),time),
                        });
                    }
                });
            }
        });
        egui::CentralPanel::default().show(ctx, |ui| self.canvas(ui));
        if let Some(mut verification) = self.verification.take() {
            verification.after_draw(self, ctx);
            self.verification = Some(verification);
        }
    }
}
fn main() -> eframe::Result {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "--smoke") {
        for (scene, name) in SCENES.iter().enumerate() {
            let mut model = Model::new(scene).unwrap();
            for _ in 0..160 {
                model.step(None).unwrap();
            }
            model.sim.validate().unwrap();
            println!(
                "PASS {}: {} items, frame {}",
                name,
                model.sim.stats().items,
                model.sim.stats().frame
            );
        }
        let mut model = Model::new(8).unwrap();
        let original_ids: Vec<_> = model
            .sim
            .export()
            .unwrap()
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        let mut control = Model::new(1).unwrap();
        let ids: Vec<_> = model.sim.active_ids().collect();
        model
            .step(Some(Edit::Connect {
                upstream: ids[0],
                downstream: ids[1],
            }))
            .unwrap();
        control.step(None).unwrap();
        for &item in &original_ids {
            let (id, p) = model.sim.locate(item).unwrap();
            let (expected_id, expected_p) = control.sim.locate(item).unwrap();
            assert!(
                model.paths[&id]
                    .at(p)
                    .distance(control.paths[&expected_id].at(expected_p))
                    < 1e-9
            );
        }
        let id = model.sim.active_ids().next().unwrap();
        model
            .step(Some(Edit::Cut {
                segment: id,
                at: 4.0,
            }))
            .unwrap();
        control.step(None).unwrap();
        for &item in &original_ids {
            let (id, p) = model.sim.locate(item).unwrap();
            let (expected_id, expected_p) = control.sim.locate(item).unwrap();
            assert!(
                model.paths[&id]
                    .at(p)
                    .distance(control.paths[&expected_id].at(expected_p))
                    < 1e-9
            );
        }
        model.validate_layout().unwrap();
        println!("PASS merge / cut geometry and stable item lookup");
        return Ok(());
    }
    let scene = args
        .windows(2)
        .find(|a| a[0] == "--scene")
        .and_then(|a| a[1].parse::<usize>().ok())
        .unwrap_or(0)
        .min(SCENES.len() - 1);
    let verify_path = args
        .windows(2)
        .find(|a| a[0] == "--verify-ui")
        .map(|a| a[1].clone());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 820.0])
            .with_title("RustConveyor alpha-1.1"),
        ..Default::default()
    };
    eframe::run_native(
        "RustConveyor alpha-1.1",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            // A UI pass can commit a simulation transaction. Run one pass per
            // native frame so layout retries never repeat an input's effects.
            cc.egui_ctx.options_mut(|options| {
                options.max_passes = std::num::NonZeroUsize::new(1).unwrap()
            });
            let mut viewer = Viewer::new(scene);
            if let Some(path) = verify_path {
                viewer.verification = Some(ui_verify::Verification::new(path));
            }
            Ok(Box::new(viewer))
        }),
    )
}
