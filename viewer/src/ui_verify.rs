//! Opt-in native UI regression: clicks use current egui widget rectangles,
//! injected before egui's input pass; screenshots come from the actual GL viewport.
use crate::{Model, SCENES, SegmentId, Viewer};
use eframe::egui::{self, Event, Pos2};
use std::collections::VecDeque;

enum Action {
    Scene(usize),
    Select(u32, u32),
    Position(f64),
    Click(&'static str),
    Capture(String),
}
pub struct Verification {
    path: std::path::PathBuf,
    actions: VecDeque<Action>,
    click: Option<(&'static str, Pos2, u8, u64, usize, bool)>,
    capture: Option<String>,
    ticks: usize,
}
impl Verification {
    pub fn new(path: String) -> Self {
        let path = std::path::PathBuf::from(path);
        assert!(path.is_dir(), "--verify-ui directory must already exist");
        let mut actions = VecDeque::new();
        for (scene, _) in SCENES.iter().enumerate() {
            actions.push_back(Action::Scene(scene));
            actions.push_back(Action::Click("Step"));
            actions.push_back(Action::Capture(format!("scene-{scene}.png")));
            actions.push_back(Action::Click("Run"));
            actions.push_back(Action::Click("Pause"));
            actions.push_back(Action::Click("Reset"));
        }
        actions.extend([
            Action::Scene(1),
            Action::Select(1, 1),
            Action::Click("Consumer enabled"),
            Action::Capture("consumer-paused.png".into()),
            Action::Click("Consumer enabled"),
            Action::Scene(8),
            Action::Select(2, 3),
            Action::Click("Merge queues"),
            Action::Capture("merged.png".into()),
            Action::Select(4, 4),
            Action::Click("Cut source"),
            Action::Select(5, 6),
            Action::Click("Link ports"),
            Action::Capture("linked-cut.png".into()),
            Action::Click("Unlink source output"),
            Action::Select(5, 5),
            Action::Click("Link ports"),
            Action::Capture("rejected-self-link.png".into()),
            Action::Scene(7),
            Action::Select(1, 2),
            Action::Click("Cut source"),
            Action::Select(9, 10),
            Action::Click("Link ports"),
            Action::Capture("reclosed-ring.png".into()),
            Action::Click("Unlink source output"),
            Action::Select(9, 10),
            Action::Position(0.0),
            Action::Click("Create junction"),
            Action::Capture("junction-edit.png".into()),
        ]);
        Self {
            path,
            actions,
            click: None,
            capture: None,
            ticks: 0,
        }
    }
    pub fn input(&mut self, raw: &mut egui::RawInput) {
        if let Some((_, position, phase, _, _, _)) = &mut self.click
            && *phase < 2
        {
            raw.events.push(Event::PointerMoved(*position));
            raw.events.push(Event::PointerButton {
                pos: *position,
                button: egui::PointerButton::Primary,
                pressed: *phase == 0,
                modifiers: egui::Modifiers::NONE,
            });
            *phase += 1;
        }
    }
    pub fn after_draw(&mut self, viewer: &mut Viewer, ctx: &egui::Context) {
        self.ticks += 1;
        assert!(self.ticks < 3000, "native verification timed out");
        ctx.request_repaint();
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
        if let Some((label, _, phase, frame, objects, running)) = self.click {
            if phase < 2 {
                return;
            }
            match label {
                "Step" | "Consumer enabled" => {
                    assert_eq!(viewer.model.sim.stats().frame, frame + 1);
                    if viewer.scene == 0 {
                        let (owner, position) = viewer.model.sim.locate(crate::ItemId(1)).unwrap();
                        assert_eq!(owner, SegmentId(2));
                        assert!((position - 1.0 / 60.0 + 0.01).abs() < 1e-12);
                    }
                }
                "Run" | "Pause" => assert_ne!(viewer.running, running),
                "Reset" => {
                    assert!(!viewer.running);
                    assert!(!viewer.error);
                }
                "Merge queues" => {
                    assert!(!viewer.error);
                    assert_eq!(viewer.model.sim.stats().objects, objects - 1);
                }
                "Cut source" => {
                    assert!(!viewer.error);
                    assert_eq!(viewer.model.sim.stats().objects, objects + 1);
                }
                "Create junction" => {
                    assert!(!viewer.error);
                    assert!(viewer.model.sim.stats().junctions > 0);
                }
                "Link ports" if viewer.source == viewer.target => {
                    assert!(viewer.error);
                    assert_eq!(viewer.model.sim.stats().frame, frame);
                }
                "Link ports" | "Unlink source output" => {
                    assert!(!viewer.error);
                    assert_eq!(viewer.model.sim.stats().objects, objects);
                }
                _ => {}
            }
            viewer.model.sim.validate().unwrap();
            viewer.model.validate_layout().unwrap();
            println!(
                "PASS UI {label}: scene={} frame={} objects={} message={}",
                viewer.scene,
                viewer.model.sim.stats().frame,
                viewer.model.sim.stats().objects,
                viewer.message
            );
            self.click = None;
        }
        match self.actions.pop_front() {
            Some(Action::Scene(scene)) => {
                viewer.scene = scene;
                viewer.reset();
                assert!(Model::new(scene).is_ok());
            }
            Some(Action::Select(source, target)) => {
                viewer.source = Some(SegmentId(source));
                viewer.target = Some(SegmentId(target));
            }
            Some(Action::Position(at)) => {
                viewer.cut = at;
            }
            Some(Action::Click(label)) => {
                let Some(rect) = viewer.hits.get(label) else {
                    self.actions.push_front(Action::Click(label));
                    return;
                };
                self.click = Some((
                    label,
                    rect.center(),
                    0,
                    viewer.model.sim.stats().frame,
                    viewer.model.sim.stats().objects,
                    viewer.running,
                ));
            }
            Some(Action::Capture(name)) => {
                self.capture = Some(name);
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            None => {
                println!("PASS native UI verification complete");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}
