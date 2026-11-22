//! Opt-in native verification. All actions pass through egui's real input
//! handling; images are screenshots returned by the actual native viewport.
use crate::{SCENES, Viewer, coord};
use egui::{self, Event, Modifiers, PointerButton, Pos2};
use rust_conveyor::grid::Coord;
use std::collections::VecDeque;

enum Action {
    Click(String),
    Drag(Coord, Coord, PointerButton),
    Capture(String),
    Check(fn(&Viewer)),
    SceneCheck(usize),
    WaitFrame(u64),
    Key(egui::Key),
    AdjustPriority(usize),
    HoldDrag(Coord, Coord, PointerButton),
    WaitDragFrames(u64),
    ReleaseDrag(Coord, PointerButton),
    Scroll(f32),
    Pan,
    ReleaseOutside,
    ExpectError(bool),
    WaitUpdates(usize),
    Resize(egui::Vec2),
}
pub struct Verification {
    path: std::path::PathBuf,
    actions: VecDeque<Action>,
    events: VecDeque<Event>,
    capture: Option<String>,
    started: std::time::Instant,
    settle: bool,
    drag_frame: u64,
    expected_error: bool,
    input_time: f64,
    capture_state: Option<serde_json::Value>,
}
impl Verification {
    pub fn resized(path: String) -> Self {
        let mut verification = Self::new(path);
        verification.actions = [
            Action::WaitUpdates(10),
            Action::Resize(egui::vec2(850.0, 600.0)),
            Action::WaitUpdates(20),
            Action::Capture("resize-min.png".into()),
            Action::Resize(egui::vec2(1600.0, 1000.0)),
            Action::WaitUpdates(20),
            Action::Capture("resize-large.png".into()),
            Action::Resize(egui::vec2(1280.0, 820.0)),
            Action::WaitUpdates(20),
            Action::Capture("resize-restored.png".into()),
        ]
        .into();
        verification
    }

    pub fn loaded(path: String) -> Self {
        let mut verification = Self::new(path);
        verification.actions = [
            Action::Check(|v| {
                v.diagnostic_snapshot().replay().unwrap();
            }),
            Action::Capture("loaded-start.png".into()),
            Action::Key(egui::Key::Period),
            Action::Capture("loaded-step.png".into()),
            Action::Key(egui::Key::F8),
            Action::Check(|v| {
                crate::diagnostics::Snapshot::read(v.last_snapshot.as_ref().unwrap())
                    .unwrap()
                    .replay()
                    .unwrap();
            }),
        ]
        .into();
        verification
    }

    pub fn is_capturing(&self) -> bool {
        self.capture.is_some()
    }

    pub fn new(path: String) -> Self {
        let path = std::path::PathBuf::from(path);
        assert!(path.is_dir(), "--verify-ui directory must exist");
        let mut actions = VecDeque::new();
        for i in 0..SCENES.len() {
            actions.push_back(Action::Click("预设".into()));
            actions.push_back(Action::Click(format!("preset-{i}")));
            actions.push_back(Action::SceneCheck(i));
            actions.push_back(Action::Click("单步".into()));
            actions.push_back(Action::Capture(format!("scene-{i}.png")));
            actions.push_back(Action::Click("运行".into()));
            actions.push_back(Action::Check(|v| assert!(v.running)));
            actions.push_back(Action::Click("暂停".into()));
            actions.push_back(Action::Click("重置".into()));
            actions.push_back(Action::Check(|v| {
                assert_eq!(v.model.sim.stats().frame, 0);
                assert!(!v.running);
            }));
        }
        actions.extend([
            Action::Click("预设".into()),
            Action::Click("preset-6".into()),
            Action::Drag(coord(0, 0), coord(0, 0), PointerButton::Primary),
            Action::Check(|v| {
                let id = v.selected.and_then(|p| v.model.segment_at(p)).unwrap();
                assert_eq!(
                    v.model
                        .sim
                        .line_path(id)
                        .unwrap()
                        .first()
                        .unwrap()
                        .point(0.0),
                    [0.5, 0.5]
                );
                assert_eq!(v.model.sim.object(id).unwrap().input_count(), 2);
                assert_eq!(v.model.segment_at(coord(1, 0)), Some(id));
            }),
            Action::Capture("merge-selection.png".into()),
            Action::Drag(coord(1, 0), coord(1, 0), PointerButton::Primary),
            Action::Check(|v| {
                let id = v.selected.and_then(|p| v.model.segment_at(p)).unwrap();
                assert_eq!(
                    v.model
                        .sim
                        .line_path(id)
                        .unwrap()
                        .last()
                        .unwrap()
                        .point(0.5),
                    [1.5, 0.5]
                );
                assert_eq!(v.model.sim.object(id).unwrap().output_count(), 2);
            }),
            Action::Click("运行".into()),
            Action::Check(|v| assert!(v.running)),
            Action::WaitFrame(600),
            Action::Click("暂停".into()),
            Action::Capture("split-selection.png".into()),
            Action::Click("预设".into()),
            Action::Click("preset-7".into()),
            Action::Drag(coord(0, 0), coord(0, 0), PointerButton::Primary),
            Action::AdjustPriority(1),
            Action::Check(|v| {
                let id = v.model.segment_at(coord(0, 0)).unwrap();
                let levels = v.model.sim.object(id).unwrap().merge_priorities();
                assert_eq!(levels.len(), 3);
                assert_eq!(levels[0], 0);
                assert!(levels[1] > 0);
                assert_eq!(levels[2], 0);
                crate::diagnostics::Snapshot::capture(&v.model, None)
                    .replay()
                    .unwrap();
            }),
            Action::Capture("merge-priorities.png".into()),
            Action::Click("运行".into()),
            Action::WaitFrame(600),
            Action::Click("暂停".into()),
            Action::Capture("priority-merge-running.png".into()),
            Action::Click("预设".into()),
            Action::Click("preset-9".into()),
        ]);
        actions.extend([
            Action::Drag(coord(-3, 0), coord(3, 0), PointerButton::Primary),
            Action::Check(|v| {
                assert_eq!(v.model.cells.len(), 7);
                assert_eq!(v.model.sim.stats().segments, 1);
            }),
            Action::Drag(coord(0, 0), coord(0, 3), PointerButton::Primary),
            Action::Check(|v| {
                assert!(v.model.cells[&coord(0, 0)].is_split());
                assert_eq!(v.model.sim.stats().segments, 3);
            }),
            Action::Capture("drag-branch.png".into()),
            Action::Drag(coord(0, 0), coord(0, 0), PointerButton::Primary),
            Action::Check(|v| assert!(v.selected.and_then(|p| v.model.segment_at(p)).is_some())),
            Action::Click("显示段边界".into()),
            Action::Check(|v| assert!(!v.debug)),
            Action::Capture("debug-off.png".into()),
            Action::Click("显示段边界".into()),
            Action::Click("无限源".into()),
            Action::Drag(coord(-4, 0), coord(-4, 0), PointerButton::Primary),
            Action::Drag(coord(4, 0), coord(4, 0), PointerButton::Primary),
            Action::Click("运行".into()),
            Action::WaitFrame(600),
            Action::Check(|v| {
                assert!(v.model.sim.stats().produced > 4);
                assert!(v.model.sim.stats().consumed > 0);
            }),
            Action::Click("暂停".into()),
            Action::Click("传送带".into()),
            Action::Drag(coord(-2, 0), coord(-2, 0), PointerButton::Primary),
            Action::Capture("sources-and-queue.png".into()),
            Action::Click("运行".into()),
            Action::HoldDrag(coord(-1, -2), coord(1, -2), PointerButton::Primary),
            Action::WaitDragFrames(6),
            Action::ReleaseDrag(coord(1, -2), PointerButton::Primary),
            Action::Check(|v| {
                assert!(v.running);
                assert!(v.model.cells.contains_key(&coord(0, -2)));
                assert_eq!(v.model.sim.stats().segments, 4);
                crate::diagnostics::Snapshot::capture(&v.model, None)
                    .replay()
                    .unwrap();
            }),
            Action::Capture("building-while-running.png".into()),
            Action::HoldDrag(coord(-1, -2), coord(1, -2), PointerButton::Secondary),
            Action::WaitDragFrames(6),
            Action::ReleaseDrag(coord(1, -2), PointerButton::Secondary),
            Action::Check(|v| {
                assert!(v.running);
                assert!(!v.model.cells.contains_key(&coord(0, -2)));
                assert_eq!(v.model.sim.stats().segments, 3);
            }),
            Action::Drag(coord(0, 1), coord(0, 3), PointerButton::Secondary),
            Action::Check(|v| {
                assert!(v.running);
                assert!(!v.model.cells[&coord(0, 0)].is_split());
                assert_eq!(v.model.sim.stats().segments, 1);
            }),
            Action::Capture("branch-erased.png".into()),
            Action::Click("暂停".into()),
            Action::Click("导出诊断快照 · F8".into()),
            Action::Check(|v| {
                let path = v.last_snapshot.as_ref().expect("snapshot button exported");
                crate::diagnostics::Snapshot::read(path)
                    .unwrap()
                    .replay()
                    .unwrap();
            }),
            Action::Key(egui::Key::F8),
            Action::Check(|v| {
                let path = v
                    .last_snapshot
                    .as_ref()
                    .expect("snapshot shortcut exported");
                crate::diagnostics::Snapshot::read(path)
                    .unwrap()
                    .replay()
                    .unwrap();
            }),
            Action::Capture("diagnostic-export.png".into()),
        ]);
        actions.extend([
            Action::Key(egui::Key::Period),
            Action::Check(|v| assert!(!v.running)),
            Action::Click("预设".into()),
            Action::Click("preset-9".into()),
            Action::Click("重置".into()),
            Action::HoldDrag(coord(-2, -1), coord(1, 2), PointerButton::Primary),
            Action::Capture("build-preview.png".into()),
            Action::Key(egui::Key::Escape),
            Action::ReleaseDrag(coord(1, 2), PointerButton::Primary),
            Action::Check(|v| {
                assert!(v.gesture.is_none());
                assert!(v.model.world.is_empty());
            }),
            Action::Key(egui::Key::Num2),
            Action::Key(egui::Key::R),
            Action::Check(|v| {
                assert!(matches!(v.tool, crate::Tool::Source));
                assert_eq!(v.facing, rust_conveyor::grid::Direction::South);
            }),
            Action::Key(egui::Key::Num1),
            Action::HoldDrag(coord(-2, -1), coord(1, 2), PointerButton::Primary),
            Action::ReleaseOutside,
            Action::Check(|v| {
                assert!(v.gesture.is_none());
                assert!(!v.model.world.is_empty());
            }),
            Action::HoldDrag(coord(-2, -1), coord(1, 2), PointerButton::Secondary),
            Action::Capture("erase-preview.png".into()),
            Action::Key(egui::Key::Escape),
            Action::ReleaseDrag(coord(1, 2), PointerButton::Secondary),
            Action::Pan,
            Action::Check(|v| assert!(v.pan.length() > 10.0)),
            Action::Capture("panned.png".into()),
            Action::Key(egui::Key::F),
            Action::Check(|v| assert_eq!(v.pan, egui::Vec2::ZERO)),
            Action::Scroll(10000.0),
            Action::Check(|v| assert_eq!(v.zoom, 3.0)),
            Action::Capture("zoom-max.png".into()),
            Action::WaitUpdates(120),
            Action::Scroll(-10000.0),
            Action::Check(|v| assert_eq!(v.zoom, 0.25)),
            Action::Capture("zoom-min.png".into()),
            Action::WaitUpdates(120),
            Action::Key(egui::Key::F),
            Action::Click("预设".into()),
            Action::Click("preset-0".into()),
            Action::Drag(coord(10, 0), coord(9, 0), PointerButton::Primary),
            Action::Check(|v| {
                use rust_conveyor::grid::Direction as D;
                assert!(!v.error);
                let c = v.model.cells[&coord(10, 0)];
                assert_eq!(c.inputs[0], Some(D::East));
                assert_eq!(c.outputs[0], Some(D::West));
                assert_eq!(v.model.sim.stats().frame, 0);
            }),
            Action::Capture("input-side-overwrite.png".into()),
            Action::Click("预设".into()),
            Action::Click("preset-9".into()),
            Action::Drag(coord(-1, -1), coord(1, -1), PointerButton::Primary),
            Action::Drag(coord(-1, 0), coord(1, 0), PointerButton::Primary),
            Action::Drag(coord(-1, 1), coord(1, 1), PointerButton::Primary),
            Action::HoldDrag(coord(-1, -1), coord(1, 1), PointerButton::Secondary),
            Action::Capture("rectangle-delete-preview.png".into()),
            Action::ReleaseDrag(coord(1, 1), PointerButton::Secondary),
            Action::Check(|v| {
                assert!(v.model.world.is_empty());
                crate::diagnostics::Snapshot::capture(&v.model, None)
                    .replay()
                    .unwrap();
            }),
            Action::Capture("rectangle-deleted.png".into()),
            Action::Click("重置".into()),
            Action::ExpectError(false),
        ]);
        Self {
            path,
            actions,
            events: VecDeque::new(),
            capture: None,
            started: std::time::Instant::now(),
            settle: false,
            drag_frame: 0,
            expected_error: false,
            input_time: 0.0,
            capture_state: None,
        }
    }
    pub fn input(&mut self, raw: &mut egui::RawInput) {
        if !self.is_capturing() {
            self.input_time += 1.0 / 60.0;
        }
        raw.time = Some(self.input_time);
        raw.predicted_dt = 1.0 / 60.0;
        if self.is_capturing() {
            raw.events.retain(|e| matches!(e, Event::Screenshot { .. }));
            return;
        }
        if let Some(event) = self.events.pop_front() {
            raw.events.push(event);
        }
    }
    fn click(&mut self, position: Pos2, button: PointerButton) {
        self.events.extend([
            Event::PointerMoved(position),
            Event::PointerButton {
                pos: position,
                button,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: position,
                button,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    pub fn after_draw(&mut self, viewer: &mut Viewer, ctx: &egui::Context) {
        assert!(
            self.started.elapsed() < std::time::Duration::from_secs(180),
            "UI verification timed out at frame {}, running={}, elapsed={:?}",
            viewer.model.sim.stats().frame,
            viewer.running,
            self.started.elapsed()
        );
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        if let Some(name) = &self.capture {
            assert_eq!(
                self.capture_state.as_ref().unwrap(),
                &Self::frozen_state(viewer),
                "state or view changed during asynchronous screenshot"
            );
            let image = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(image) = image {
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    self.path.join(name),
                    &bytes,
                    image.size[0] as u32,
                    image.size[1] as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                println!("SCREENSHOT {name}");
                self.capture = None;
                self.capture_state = None;
            } else {
                return;
            }
        }
        if !self.events.is_empty() {
            return;
        }
        if self.settle {
            self.settle = false;
            return;
        }
        assert!(
            self.expected_error || !viewer.error,
            "UI failed: {}",
            viewer.message
        );
        viewer.model.validate_layout().unwrap();
        match self.actions.pop_front() {
            Some(Action::Click(label)) => {
                let rect = *viewer
                    .hits
                    .get(&label)
                    .unwrap_or_else(|| panic!("missing widget {label}"));
                println!("UI CLICK {label}");
                self.click(rect.center(), PointerButton::Primary);
                self.settle = true;
            }
            Some(Action::Drag(a, b, button)) => {
                let start = viewer.screen_cell(a);
                let end = viewer.screen_cell(b);
                assert!(viewer.canvas_rect.contains(start) && viewer.canvas_rect.contains(end));
                self.events.extend([
                    Event::PointerMoved(start),
                    Event::PointerButton {
                        pos: start,
                        button,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                    Event::PointerMoved(start.lerp(end, 0.5)),
                    Event::PointerMoved(end),
                    Event::PointerButton {
                        pos: end,
                        button,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ]);
                self.settle = true;
                println!("UI DRAG {a:?} -> {b:?} {button:?}");
            }
            Some(Action::HoldDrag(a, b, button)) => {
                let start = viewer.screen_cell(a);
                let end = viewer.screen_cell(b);
                assert!(viewer.canvas_rect.contains(start) && viewer.canvas_rect.contains(end));
                self.drag_frame = viewer.model.sim.stats().frame;
                self.events.extend([
                    Event::PointerMoved(start),
                    Event::PointerButton {
                        pos: start,
                        button,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                    Event::PointerMoved(end),
                ]);
                self.settle = true;
            }
            Some(Action::WaitDragFrames(count)) => {
                assert!(viewer.running);
                assert!(
                    viewer.gesture.is_some(),
                    "drag released before advance check"
                );
                if viewer.model.sim.stats().frame < self.drag_frame + count {
                    self.actions.push_front(Action::WaitDragFrames(count));
                } else {
                    println!("PASS simulation advanced while dragging");
                }
            }
            Some(Action::ReleaseDrag(p, button)) => {
                let end = viewer.screen_cell(p);
                self.events.extend([
                    Event::PointerMoved(end),
                    Event::PointerButton {
                        pos: end,
                        button,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ]);
                self.settle = true;
            }
            Some(Action::Capture(name)) => {
                let metadata = serde_json::json!({
                    "frame": viewer.model.sim.stats().frame,
                    "canvas": [viewer.canvas_rect.min.x, viewer.canvas_rect.min.y,
                        viewer.canvas_rect.max.x, viewer.canvas_rect.max.y],
                    "pixels_per_point": ctx.pixels_per_point(),
                    "origin": [viewer.origin.x, viewer.origin.y],
                    "cell_size": viewer.cell_size,
                    "controls": viewer.hits.iter().map(|(k,r)| (k.clone(),
                        [r.min.x,r.min.y,r.max.x,r.max.y])).collect::<std::collections::BTreeMap<_,_>>(),
                    "state": crate::diagnostics::Snapshot::capture(&viewer.model, None),
                    "view": viewer.view_context(viewer.gesture.as_ref()),
                });
                std::fs::write(
                    self.path.join(format!("{name}.json")),
                    serde_json::to_vec_pretty(&metadata).unwrap(),
                )
                .unwrap();
                self.capture = Some(name);
                self.capture_state = Some(Self::frozen_state(viewer));
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            Some(Action::Check(check)) => {
                check(viewer);
                println!("PASS UI assertion");
            }
            Some(Action::SceneCheck(scene)) => {
                assert_eq!(viewer.scene, scene);
                println!("PASS UI preset {scene}");
            }
            Some(Action::WaitFrame(frame)) => {
                assert!(viewer.running, "waiting for frame while paused");
                if viewer.model.sim.stats().frame < frame {
                    self.actions.push_front(Action::WaitFrame(frame));
                }
            }
            Some(Action::Key(key)) => {
                self.events.extend([true, false].map(|pressed| Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }));
                self.settle = true;
            }
            Some(Action::AdjustPriority(slot)) => {
                let start = viewer.hits[&format!("merge-priority-{slot}")].center();
                let end = start + egui::vec2(12.0, 0.0);
                self.events.extend([
                    Event::PointerMoved(start),
                    Event::PointerButton {
                        pos: start,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                    Event::PointerMoved(start + egui::vec2(4.0, 0.0)),
                    Event::PointerMoved(end),
                    Event::PointerButton {
                        pos: end,
                        button: PointerButton::Primary,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ]);
                self.settle = true;
            }
            Some(Action::Scroll(delta)) => {
                self.events.extend([
                    Event::PointerMoved(viewer.canvas_rect.center()),
                    Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, delta),
                        modifiers: Modifiers::NONE,
                    },
                ]);
                self.settle = true;
            }
            Some(Action::Pan) => {
                let start = viewer.canvas_rect.center();
                let end = start + egui::vec2(40.0, 30.0);
                self.events.extend([
                    Event::PointerMoved(start),
                    Event::PointerButton {
                        pos: start,
                        button: PointerButton::Middle,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                    Event::PointerMoved(end),
                    Event::PointerButton {
                        pos: end,
                        button: PointerButton::Middle,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ]);
                self.settle = true;
            }
            Some(Action::ReleaseOutside) => {
                let end = viewer.canvas_rect.left_center() - egui::vec2(5.0, 0.0);
                self.events.extend([
                    Event::PointerMoved(end),
                    Event::PointerButton {
                        pos: end,
                        button: PointerButton::Primary,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ]);
                self.settle = true;
            }
            Some(Action::ExpectError(expected)) => self.expected_error = expected,
            Some(Action::WaitUpdates(count)) => {
                if count > 1 {
                    self.actions.push_front(Action::WaitUpdates(count - 1));
                }
            }
            Some(Action::Resize(size)) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            }
            None => {
                println!(
                    "PASS native grid UI: all presets, drag/branch, queue selection, sources, debug toggle, erase/rejoin"
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn frozen_state(viewer: &Viewer) -> serde_json::Value {
        let mut view = viewer.view_context(viewer.gesture.as_ref());
        view.timing_ns = [0; 8];
        serde_json::json!({
            "state": viewer.diagnostic_snapshot().state, "view": view,
            "origin": [viewer.origin.x, viewer.origin.y], "cell_size": viewer.cell_size,
        })
    }
}
