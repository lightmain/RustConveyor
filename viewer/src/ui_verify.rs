//! Opt-in native verification. All actions pass through egui's real input
//! handling; images are screenshots returned by the actual GL viewport.
use crate::{SCENES, Viewer, coord};
use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2};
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
}
pub struct Verification {
    path: std::path::PathBuf,
    actions: VecDeque<Action>,
    events: VecDeque<Event>,
    capture: Option<String>,
    started: std::time::Instant,
    settle: bool,
    drag_frame: u64,
}
impl Verification {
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
            Action::Click("C-2".into()),
            Action::Check(|v| {
                assert_eq!(
                    v.model.sim.junction_mode(),
                    rust_conveyor::simulation::JunctionMode::C2
                )
            }),
            Action::Click("预设".into()),
            Action::Click("preset-6".into()),
            Action::Drag(coord(0, 0), coord(0, 0), PointerButton::Primary),
            Action::Check(|v| {
                let id = v.selected.and_then(|p| v.model.segment_at(p)).unwrap();
                assert_eq!(v.model.sim.line_path(id).unwrap()[0].point(0.0), [0.5, 0.5]);
                assert_eq!(v.model.sim.object(id).unwrap().input_count(), 2);
                assert_eq!(v.model.segment_at(coord(1, 0)), Some(id));
            }),
            Action::Capture("c2-merge-selection.png".into()),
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
            Action::Capture("c2-split-selection.png".into()),
            Action::Click("C-2".into()),
            Action::Check(|v| {
                assert_eq!(
                    v.model.sim.junction_mode(),
                    rust_conveyor::simulation::JunctionMode::C1
                )
            }),
            Action::Capture("c1-mode-switch.png".into()),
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
                assert_eq!(v.model.paths.len(), 1);
            }),
            Action::Drag(coord(0, 0), coord(0, 3), PointerButton::Primary),
            Action::Check(|v| {
                assert!(v.model.cells[&coord(0, 0)].is_split());
                assert_eq!(v.model.paths.len(), 3);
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
                assert_eq!(v.model.paths.len(), 4);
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
                assert_eq!(v.model.paths.len(), 3);
            }),
            Action::Drag(coord(0, 1), coord(0, 3), PointerButton::Secondary),
            Action::Check(|v| {
                assert!(v.running);
                assert!(!v.model.cells[&coord(0, 0)].is_split());
                assert_eq!(v.model.paths.len(), 1);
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
        Self {
            path,
            actions,
            events: VecDeque::new(),
            capture: None,
            started: std::time::Instant::now(),
            settle: false,
            drag_frame: 0,
        }
    }
    pub fn input(&mut self, raw: &mut egui::RawInput) {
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
        assert!(!viewer.error, "UI failed: {}", viewer.message);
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
                self.capture = Some(name);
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
            None => {
                println!(
                    "PASS native grid UI: all presets, drag/branch, queue selection, sources, debug toggle, erase/rejoin"
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}
