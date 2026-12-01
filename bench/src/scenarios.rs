use rust_conveyor::metrics::{Recorder, nanos};
use rust_conveyor::ports::{Input, Output};
use rust_conveyor::simulation::{Config, Fault, Frame, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{Error, LogicalKey, SegmentId};
use std::io::Write;
use std::time::Instant;

pub const SEED: u64 = 0x72657374636f6e76;
struct Context {
    case: &'static str,
    repeat: usize,
    attempt: usize,
    start: Instant,
}
fn measured_step<W: Write>(
    sim: &mut Simulator,
    recorder: &mut Recorder<W>,
    edit: Option<Edit>,
    context: Context,
) -> Result<Frame, Box<dyn std::error::Error>> {
    match sim.step(edit, None) {
        Ok(frame) => Ok(frame),
        Err(error) => {
            if let Some(Edit::Connect {
                upstream,
                downstream,
            }) = edit
            {
                let up = sim.object(upstream)?;
                let down = sim.object(downstream)?;
                eprintln!(
                    "connect rejected: attempt={} up_head={:?} down_length={} down_sum={:.17} down_space={:.17}",
                    context.attempt,
                    up.queue.head_distance(),
                    down.length(),
                    down.queue.distance_sum(),
                    down.entrance_space()
                );
            }
            recorder.record(
                context.case,
                context.repeat,
                context.attempt,
                sim.last_attempt().unwrap().clone(),
                context.start,
            )?;
            Err(error.into())
        }
    }
}
#[derive(Clone, Copy)]
pub struct Scenario {
    pub name: &'static str,
    pub blocks: usize,
    pub items: usize,
    pub segments: usize,
    pub tight: bool,
    pub tiny: bool,
    pub flowing: bool,
}
impl Scenario {
    fn warmed_build(self) -> Result<Simulator, Error> {
        let mut warm = self.build()?;
        for _ in 0..32 {
            warm.step(None, None)?;
        }
        drop(warm);
        self.build()
    }
    pub fn build(self) -> Result<Simulator, Error> {
        if self.segments == 0 {
            if self.blocks != 0 || self.items != 0 {
                return Err(Error::InvalidConfig);
            }
            return Simulator::new(Config::default());
        }
        if self.blocks < self.segments || self.blocks > 1 << 30 || self.items > self.blocks * 4 {
            return Err(Error::InvalidConfig);
        }
        let mut sim = Simulator::new(Config::default())?;
        for i in 0..self.segments {
            let length = self.blocks / self.segments + usize::from(i < self.blocks % self.segments);
            let count = self.items / self.segments + usize::from(i < self.items % self.segments);
            let gap = if self.tiny {
                0.25 + 2f64.powi(-40)
            } else if self.tight {
                0.25
            } else {
                length as f64 / count.max(1) as f64
            };
            let id =
                sim.add_generated_with_key(LogicalKey(i as u128 + 1), length as u32, count, |i| {
                    if i == 0 { 0.0 } else { gap }
                })?;
            if self.flowing {
                sim.set_input(
                    id,
                    0,
                    Input::Producer {
                        enabled: true,
                        quota: 1,
                    },
                )?;
                sim.set_output(
                    id,
                    Output::Consumer {
                        enabled: true,
                        quota: 1,
                    },
                )?;
            }
        }
        Ok(sim)
    }
}
pub fn scaling() -> Vec<Scenario> {
    let mut cases = Vec::new();
    for n in [1_000, 10_000, 100_000, 1_000_000] {
        for segments in [1, 16] {
            cases.push(Scenario {
                name: "scaling_transient",
                blocks: n,
                items: n,
                segments,
                tight: false,
                tiny: false,
                flowing: false,
            });
            cases.push(Scenario {
                name: "scaling_stable",
                blocks: n,
                items: n,
                segments,
                tight: true,
                tiny: false,
                flowing: false,
            });
            cases.push(Scenario {
                name: "tiny_excess",
                blocks: n,
                items: n,
                segments,
                tight: false,
                tiny: true,
                flowing: false,
            });
        }
    }
    for segments in [256, 4096] {
        cases.push(Scenario {
            name: "segments_stable",
            blocks: 1_000_000,
            items: 1_000_000,
            segments,
            tight: true,
            tiny: false,
            flowing: false,
        });
        cases.push(Scenario {
            name: "segments_empty",
            blocks: 1_000_000,
            items: 0,
            segments,
            tight: false,
            tiny: false,
            flowing: false,
        });
    }
    for items in [0, 1000, 10000, 100000] {
        cases.push(Scenario {
            name: "loading",
            blocks: 1_000_000,
            items,
            segments: 16,
            tight: false,
            tiny: false,
            flowing: false,
        });
    }
    for blocks in [1000, 10000, 100000, 1_000_000] {
        cases.push(Scenario {
            name: "empty_length",
            blocks,
            items: 1000,
            segments: 16,
            tight: false,
            tiny: false,
            flowing: false,
        });
    }
    for items in [0, 1, 10, 63, 64, 65] {
        cases.push(Scenario {
            name: "short_flow",
            blocks: 128,
            items,
            segments: 1,
            tight: true,
            tiny: false,
            flowing: true,
        });
    }
    cases.push(Scenario {
        name: "empty_world",
        blocks: 0,
        items: 0,
        segments: 0,
        tight: false,
        tiny: false,
        flowing: false,
    });
    cases
}

pub struct Distribution {
    pub p50: u64,
    pub p95: u64,
    pub p99: u64,
    pub max: u64,
}
pub fn distribution(samples: &mut [u64]) -> Distribution {
    samples.sort_unstable();
    let at = |p: usize| samples[(samples.len().saturating_sub(1) * p / 100).min(samples.len() - 1)];
    Distribution {
        p50: at(50),
        p95: at(95),
        p99: at(99),
        max: *samples.last().unwrap(),
    }
}

pub fn run<W: Write>(
    scenario: Scenario,
    frames: usize,
    repeat: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Warm an independent instance; reconstruct the measured initial state.
    let mut sim = scenario.warmed_build()?;
    let mut last_terminal = Instant::now();
    for attempt in 0..frames {
        let start = Instant::now();
        let frame = measured_step(
            &mut sim,
            recorder,
            None,
            Context {
                case: scenario.name,
                repeat,
                attempt,
                start,
            },
        )?;
        if last_terminal.elapsed().as_secs() >= 1 {
            terminal(&frame);
            last_terminal = Instant::now();
        }
        recorder.record(scenario.name, repeat, attempt, frame, start)?;
    }
    Ok(())
}
pub fn terminal(f: &Frame) {
    eprintln!(
        "frame_ns={} edit_ns={} plan_ns={} motion_ns={} commit_ns={} stats_ns={} I={} M={}",
        f.frame_total_ns,
        f.edit_ns,
        f.boundary_plan_ns,
        f.motion_ns,
        f.boundary_commit_ns,
        f.stats_ns,
        f.stats.items,
        f.stats.segments
    );
}

/// Alternating cut/join keeps M=1/2, while moved-item counts reveal seam work.
/// Restores immediately or after 120 frames; every edit is followed by a
/// measured window to catch maintenance deferred to later frames.
pub fn edits<W: Write>(
    operations: usize,
    followup: usize,
    repeats: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    for repeat in 0..repeats {
        edits_once(operations, followup, repeat, recorder)?;
    }
    Ok(())
}
fn edits_once<W: Write>(
    operations: usize,
    followup: usize,
    repeat: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    let scenario = Scenario {
        name: "edits",
        blocks: 100_000,
        items: 100_000,
        segments: 1,
        tight: false,
        tiny: false,
        flowing: false,
    };
    let mut sim = scenario.warmed_build()?;
    // A working downstream consumer keeps reconnection physically legal:
    // two tightly packed stopped halves can close the seam after a cut.
    sim.set_output(
        SegmentId(1),
        Output::Consumer {
            enabled: true,
            quota: 1,
        },
    )?;
    let mut original = SegmentId(1);
    let mut split = None;
    let mut seed = SEED;
    let mut attempt = 0;
    for operation in 0..operations {
        let edit = if let Some((upstream, downstream)) = split {
            Edit::Connect {
                upstream,
                downstream,
            }
        } else {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let at = match operation % 8 {
                0 => 1000,
                2 => 50000,
                4 => 99000,
                _ => 1 + (seed as usize % 99999),
            };
            Edit::Cut {
                segment: original,
                at: at as f64,
            }
        };
        let start = Instant::now();
        let frame = measured_step(
            &mut sim,
            recorder,
            Some(edit),
            Context {
                case: "edits",
                repeat,
                attempt,
                start,
            },
        )?;
        match frame.edit.unwrap() {
            EditResult::Cut {
                upstream,
                downstream,
            } => split = Some((upstream, downstream)),
            EditResult::Connected(id) => {
                original = id;
                split = None;
            }
            _ => unreachable!(),
        }
        recorder.record("edits", repeat, attempt, frame, start)?;
        attempt += 1;
        let delay = if operation % 4 < 2 { 0 } else { followup };
        for _ in 0..delay {
            let start = Instant::now();
            let frame = measured_step(
                &mut sim,
                recorder,
                None,
                Context {
                    case: "edit_followup",
                    repeat,
                    attempt,
                    start,
                },
            )?;
            recorder.record("edit_followup", repeat, attempt, frame, start)?;
            attempt += 1;
        }
    }
    for _ in 0..followup {
        let start = Instant::now();
        let frame = measured_step(
            &mut sim,
            recorder,
            None,
            Context {
                case: "edit_followup",
                repeat,
                attempt,
                start,
            },
        )?;
        recorder.record("edit_followup", repeat, attempt, frame, start)?;
        attempt += 1;
    }
    sim.validate()?;
    Ok(())
}

pub fn mixed<W: Write>(
    frames: usize,
    repeats: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    for repeat in 0..repeats {
        mixed_once(frames, repeat, recorder)?;
    }
    Ok(())
}
fn mixed_once<W: Write>(
    frames: usize,
    repeat: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    let scenario = Scenario {
        name: "mixed",
        blocks: 100_000,
        items: 100_000,
        segments: 16,
        tight: false,
        tiny: false,
        flowing: true,
    };
    let mut sim = scenario.warmed_build()?;
    let mut original = SegmentId(1);
    let mut split = None;
    let mut seed = SEED;
    let mut last_terminal = Instant::now();
    for attempt in 0..frames {
        let start = Instant::now();
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        if attempt % 97 == 0 {
            for id in sim.active_ids().collect::<Vec<_>>() {
                if matches!(sim.object(id)?.output, Output::Consumer { .. }) {
                    sim.set_output(
                        id,
                        Output::Consumer {
                            enabled: seed & 1 != 0,
                            quota: 1,
                        },
                    )?;
                }
            }
        }
        let edit = if attempt % 31 == 0 {
            Some(if let Some((upstream, downstream)) = split {
                Edit::Connect {
                    upstream,
                    downstream,
                }
            } else {
                Edit::Cut {
                    segment: original,
                    at: 1.0 + (seed % 6248) as f64,
                }
            })
        } else {
            None
        };
        let frame = measured_step(
            &mut sim,
            recorder,
            edit,
            Context {
                case: "mixed",
                repeat,
                attempt,
                start,
            },
        )?;
        match frame.edit {
            Some(EditResult::Cut {
                upstream,
                downstream,
            }) => split = Some((upstream, downstream)),
            Some(EditResult::Connected(id)) => {
                original = id;
                split = None;
            }
            _ => {}
        }
        if last_terminal.elapsed().as_secs() >= 1 {
            terminal(&frame);
            last_terminal = Instant::now();
        }
        recorder.record("mixed", repeat, attempt, frame, start)?;
    }
    sim.validate()?;
    let _ = nanos(last_terminal);
    Ok(())
}

pub fn junctions<W: Write>(
    frames: usize,
    repeats: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    for nodes in [1, 16, 256] {
        for repeat in 0..repeats {
            let (mut warm, _) = junction_world(nodes)?;
            for _ in 0..32 {
                warm.step(None, None)?;
            }
            drop(warm);
            let (mut sim, ids) = junction_world(nodes)?;
            for attempt in 0..frames {
                let start = Instant::now();
                if attempt % 1000 == 0 || attempt % 1000 == 200 {
                    for &id in &ids {
                        sim.set_output(
                            id,
                            Output::Consumer {
                                enabled: attempt % 1000 != 0,
                                quota: 1,
                            },
                        )?;
                    }
                }
                let frame = measured_step(
                    &mut sim,
                    recorder,
                    None,
                    Context {
                        case: "junction",
                        repeat,
                        attempt,
                        start,
                    },
                )?;
                recorder.record("junction", repeat, attempt, frame, start)?;
            }
            sim.validate()?;
        }
    }
    Ok(())
}

fn junction_world(nodes: usize) -> Result<(Simulator, Vec<SegmentId>), Error> {
    let mut sim = Simulator::new(Config::default())?;
    let mut ids = Vec::with_capacity(nodes);
    for _ in 0..nodes {
        let old = sim.add_segment(1, &[])?;
        let f = sim.step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
            }),
            None,
        )?;
        let EditResult::Junction { node, .. } = f.edit.unwrap() else {
            unreachable!()
        };
        ids.push(node);
    }
    for &id in &ids {
        for slot in 0..2 {
            sim.set_input(
                id,
                slot,
                Input::Producer {
                    enabled: true,
                    quota: 1,
                },
            )?;
        }
        sim.set_output(
            id,
            Output::Consumer {
                enabled: true,
                quota: 1,
            },
        )?;
    }
    Ok((sim, ids))
}

pub fn rollback<W: Write>(
    frames: usize,
    repeats: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    for n in [1000, 10000, 100000, 1000000] {
        for segments in [1, 16] {
            for repeat in 0..repeats {
                let scenario = Scenario {
                    name: "rollback",
                    blocks: n,
                    items: n,
                    segments,
                    tight: false,
                    tiny: true,
                    flowing: false,
                };
                for attempt in 0..frames {
                    let mut sim = scenario.warmed_build()?;
                    let start = Instant::now();
                    let fault = if attempt % 2 == 0 {
                        Fault::AfterMotion(segments.min(5))
                    } else {
                        Fault::FinalCheck
                    };
                    if !matches!(sim.step(None, Some(fault)), Err(Error::Injected)) {
                        return Err("unexpected failure outcome".into());
                    }
                    if !matches!(sim.step(None, None), Err(Error::Stopped)) {
                        return Err("failed world continued running".into());
                    }
                    let frame = sim.last_attempt().unwrap().clone();
                    recorder.record("failure_stop", repeat, attempt, frame, start)?;
                }
            }
        }
    }
    Ok(())
}

pub fn diagnostics<W: Write, A: Write>(
    operations: usize,
    recorder: &mut Recorder<W>,
    allocations: &mut A,
) -> Result<(), Box<dyn std::error::Error>> {
    use rust_conveyor::allocation::{counts, enable};
    enable();
    writeln!(
        allocations,
        "phase,attempt,allocated_nodes,allocated_node_bytes,released_nodes,live_nodes,peak_nodes"
    )?;
    let mut sim = Scenario {
        name: "diagnostics",
        blocks: 1_000_000,
        items: 1_000_000,
        segments: 1,
        tight: false,
        tiny: false,
        flowing: false,
    }
    .build()?;
    sim.set_output(
        SegmentId(1),
        Output::Consumer {
            enabled: true,
            quota: 1,
        },
    )?;
    let initial = counts();
    writeln!(
        allocations,
        "initialization,0,{},{},{},{},{}",
        initial.allocated_nodes,
        initial.allocated_node_bytes,
        initial.released_nodes,
        initial.live_nodes,
        initial.peak_nodes
    )?;
    let mut id = SegmentId(1);
    let mut split = None;
    for attempt in 0..operations {
        let start = Instant::now();
        let before = counts();
        let edit = if let Some((upstream, downstream)) = split {
            Edit::Connect {
                upstream,
                downstream,
            }
        } else {
            Edit::Cut {
                segment: id,
                at: 1.0 + (attempt * 7919 % 999999) as f64,
            }
        };
        let result = sim.step(Some(edit), None);
        if let Ok(ref frame) = result {
            match frame.edit.unwrap() {
                EditResult::Cut {
                    upstream,
                    downstream,
                } => split = Some((upstream, downstream)),
                EditResult::Connected(next) => {
                    id = next;
                    split = None;
                }
                _ => unreachable!(),
            }
        }
        let frame = sim.last_attempt().unwrap().clone();
        let after = counts();
        writeln!(
            allocations,
            "{},{},{},{},{},{},{}",
            if frame.success { "edit" } else { "rollback" },
            attempt,
            after.allocated_nodes - before.allocated_nodes,
            after.allocated_node_bytes - before.allocated_node_bytes,
            after.released_nodes - before.released_nodes,
            after.live_nodes,
            after.peak_nodes
        )?;
        recorder.record("diagnostics", 0, attempt, frame, start)?;
        if let Err(error) = result
            && error != Error::Injected
        {
            allocations.flush()?;
            return Err(error.into());
        }
    }
    let before = counts();
    drop(sim);
    let after = counts();
    writeln!(
        allocations,
        "teardown,{},0,0,{},{},{}",
        operations,
        after.released_nodes - before.released_nodes,
        after.live_nodes,
        after.peak_nodes
    )?;
    if after.live_nodes != 0 {
        return Err("AVL allocation leak".into());
    }
    allocations.flush()?;
    Ok(())
}
