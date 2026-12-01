//! Opt-in real-window paired CPU measurements; never reports GPU time.
use crate::model::draw_patch;
use crate::{Gesture, Viewer, coord};
use rust_conveyor::grid_adapter::Direction;
use serde::Serialize;
use std::{path::PathBuf, time::Instant};

const CASES: [&str; 6] = [
    "empty",
    "normal",
    "long_dense",
    "zoomed",
    "running_edits",
    "paused",
];
const WARMUP: usize = 120;
const SAMPLES: usize = 600;

pub(crate) struct IdleProbe {
    path: PathBuf,
    started: Instant,
    updates: usize,
    done: bool,
}

impl IdleProbe {
    pub fn new(path: PathBuf) -> Self {
        std::fs::create_dir_all(&path).expect("idle probe directory");
        Self {
            path,
            started: Instant::now(),
            updates: 0,
            done: false,
        }
    }

    pub fn update(&mut self, ctx: &egui::Context) {
        if self.done {
            return;
        }
        self.updates += 1;
        let elapsed = self.started.elapsed().as_secs_f64();
        if elapsed < 5.0 {
            // Every egui pass resets its repaint deadline. Retain the same
            // end-of-measurement deadline after incidental startup updates.
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(5.0 - elapsed));
        } else {
            std::fs::write(
                self.path.join("idle.json"),
                serde_json::to_vec_pretty(&serde_json::json!({
                    "seconds_including_startup": self.started.elapsed().as_secs_f64(),
                    "shared_updates": self.updates,
                    "forced_redraw": false,
                }))
                .unwrap(),
            )
            .unwrap();
            self.done = true;
            println!("PASS natural idle probe: {} updates", self.updates);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

#[derive(Serialize)]
struct Sample {
    case: &'static str,
    frame: u64,
    cells: usize,
    items: usize,
    core_ns: u64,
    descriptions_ns: u64,
    item_extract_ns: u64,
    shared_update_ns: u64,
    edit_ns: u64,
    tessellation_ns: u64,
    mesh_prepare_ns: u64,
    host_cpu_ns: u64,
    interval_ns: u64,
    vertices: usize,
}

pub(crate) struct Profile {
    path: PathBuf,
    case: usize,
    tick: usize,
    started: Instant,
    previous_host: Instant,
    samples: Vec<Sample>,
    fingerprints: Vec<serde_json::Value>,
    first_host_seconds: Option<f64>,
}

impl Profile {
    pub fn new(path: PathBuf) -> Self {
        std::fs::create_dir_all(&path).expect("profile directory");
        Self {
            path,
            case: 0,
            tick: 0,
            started: Instant::now(),
            previous_host: Instant::now(),
            samples: Vec::with_capacity(SAMPLES * CASES.len()),
            fingerprints: Vec::new(),
            first_host_seconds: None,
        }
    }

    pub fn prepare(&mut self, viewer: &mut Viewer) {
        viewer.timing_ns[0] = 0;
        if self.case == CASES.len() {
            return;
        }
        if self.tick == 0 {
            viewer.scene = match self.case {
                0 => 9,
                2 => 9,
                _ => 6,
            };
            viewer.reset();
            viewer.running = self.case != 5;
            viewer.accumulator = 0.0;
            if self.case == 2 {
                let path: Vec<_> = (0..4096).map(|x| coord(x, 0)).collect();
                viewer
                    .model
                    .apply_patch(draw_patch(&viewer.model.world, &path, Direction::East))
                    .unwrap();
                let seeds: Vec<_> = path
                    .into_iter()
                    .flat_map(|p| [0.125, 0.375, 0.625, 0.875].map(|v| (p, v)))
                    .collect();
                viewer.model.seed_items(&seeds).unwrap();
            }
            if self.case == 3 {
                viewer.fit = false;
                viewer.center = egui::Vec2::ZERO;
                viewer.zoom = 0.25;
                viewer.pan = egui::Vec2::ZERO;
            }
        }
        if self.case == 4 && self.tick.is_multiple_of(30) {
            viewer.commit_gesture(Gesture {
                start: coord(-3, -8),
                end: coord(3, -8),
                erase: (self.tick / 30) % 2 == 1,
                vertical_first: false,
            });
            assert!(!viewer.error, "profile edit failed: {}", viewer.message);
        }
    }

    pub fn record(
        &mut self,
        viewer: &Viewer,
        ctx: &egui::Context,
        host_cpu_ns: u64,
        tessellation_ns: u64,
        mesh_prepare_ns: u64,
        vertices: usize,
    ) {
        let now = Instant::now();
        self.first_host_seconds
            .get_or_insert_with(|| self.started.elapsed().as_secs_f64());
        let interval_ns = now.duration_since(self.previous_host).as_nanos() as u64;
        self.previous_host = now;
        if self.case == CASES.len() {
            return;
        }
        if self.tick >= WARMUP {
            let stats = viewer.model.sim.stats();
            self.samples.push(Sample {
                case: CASES[self.case],
                frame: stats.frame,
                cells: viewer.model.cells.len(),
                items: stats.items,
                core_ns: viewer.timing_ns[5],
                descriptions_ns: viewer.timing_ns[6].saturating_sub(viewer.display_extract_ns),
                item_extract_ns: viewer.display_extract_ns,
                shared_update_ns: viewer.timing_ns[7],
                edit_ns: viewer.timing_ns[0],
                tessellation_ns,
                mesh_prepare_ns,
                host_cpu_ns,
                interval_ns,
                vertices,
            });
        }
        self.tick += 1;
        if self.tick == WARMUP + SAMPLES {
            self.fingerprints.push(serde_json::json!({
                "case": CASES[self.case], "state": viewer.diagnostic_snapshot().state,
                "canvas": [viewer.canvas_rect.min.x, viewer.canvas_rect.min.y, viewer.canvas_rect.max.x, viewer.canvas_rect.max.y],
                "origin": [viewer.origin.x, viewer.origin.y], "cell_size": viewer.cell_size,
                "dpr": ctx.pixels_per_point(),
            }));
            self.case += 1;
            self.tick = 0;
            if self.case == CASES.len() {
                std::fs::write(
                    self.path.join("samples.json"),
                    serde_json::to_vec(&self.samples).unwrap(),
                )
                .unwrap();
                std::fs::write(
                    self.path.join("cases.json"),
                    serde_json::to_vec_pretty(&self.fingerprints).unwrap(),
                )
                .unwrap();
                std::fs::write(
                    self.path.join("run.json"),
                    serde_json::to_vec_pretty(&serde_json::json!({
                        "warmup_per_case": WARMUP, "samples_per_case": SAMPLES,
                        "elapsed_seconds": self.started.elapsed().as_secs_f64(),
                    "first_host_seconds": self.first_host_seconds,
                        "clock": "fixed 1/60, full render every host frame",
                        "gpu_timing": "not measured",
                    }))
                    .unwrap(),
                )
                .unwrap();
                println!(
                    "PASS paired UI profile: {} samples, {}",
                    self.samples.len(),
                    self.path.display()
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        ctx.request_repaint();
    }
}
