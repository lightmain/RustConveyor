//! Alpha-1.1 frame matrix. Every repeat uses independent warmup and reconstruction.
use rust_conveyor::metrics::Recorder;
use rust_conveyor::ports::Input;
use rust_conveyor::simulation::{Config, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{Error, LogicalKey, SegmentId};
use std::io::Write;
use std::time::Instant;

#[derive(Clone, Copy)]
pub enum Layout {
    Chain,
    Internal,
    Scattered,
    Tight,
    Empty,
    Device,
}
#[derive(Clone, Copy)]
pub struct Case {
    pub name: &'static str,
    pub segments: usize,
    pub length: u32,
    pub layout: Layout,
}
impl Case {
    pub fn build(self) -> Result<Simulator, Error> {
        let per = self.length as usize * 4;
        let total = per * self.segments;
        let micro = matches!(self.layout, Layout::Internal | Layout::Scattered);
        let config = if micro {
            let base = ((total as u64).saturating_mul(128))
                .div_ceil(60)
                .next_power_of_two()
                .max(64_000);
            let scale = 60 * base;
            Config::fixed(scale, base, scale / 4 - 1)
        } else {
            Config::default()
        };
        let unit = 1.0 / config.units_per_meter as f64;
        let slack = per as f64 * unit;
        let minimum = config.minimum_meters();
        let mut sim = Simulator::new(config)?;
        let mut ids = Vec::new();
        for i in 0..self.segments {
            let head = 0.125
                - if matches!(self.layout, Layout::Internal) {
                    (self.segments - 1 - i) as f64 * slack
                } else {
                    0.0
                };
            ids.push(sim.add_generated_with_key(
                LogicalKey(i as u128 + 1),
                self.length,
                if matches!(self.layout, Layout::Empty) {
                    0
                } else {
                    per
                },
                |j| {
                    if j == 0 {
                        head
                    } else {
                        minimum
                            + if j == per / 2 {
                                match self.layout {
                                    Layout::Internal if i == 0 => self.segments as f64 * slack,
                                    Layout::Scattered => slack,
                                    _ => 0.0,
                                }
                            } else {
                                0.0
                            }
                    }
                },
            )?);
        }
        for pair in ids.windows(2) {
            sim.link(pair[0], pair[1], 0)?;
        }
        if !matches!(self.layout, Layout::Chain) {
            sim.link(*ids.last().unwrap(), ids[0], 0)?;
        }
        if matches!(self.layout, Layout::Device) {
            let frame = sim.step_with_keys(
                Some(Edit::Junction {
                    segment: ids[0],
                    at: 0.0,
                    side: None,
                }),
                &[LogicalKey(100_000_001), LogicalKey(100_000_002)],
                None,
            )?;
            let EditResult::Junction { node, .. } = frame.edit.unwrap() else {
                unreachable!()
            };
            sim.set_input(
                node,
                1,
                Input::Producer {
                    enabled: true,
                    quota: 1,
                },
            )?;
        }
        Ok(sim)
    }
}
pub fn cases() -> Vec<Case> {
    let mut cases = vec![
        Case {
            name: "alpha11_two_internal",
            segments: 2,
            length: 1,
            layout: Layout::Internal,
        },
        Case {
            name: "alpha11_multi_internal",
            segments: 32,
            length: 1,
            layout: Layout::Internal,
        },
        Case {
            name: "alpha11_scattered",
            segments: 32,
            length: 1,
            layout: Layout::Scattered,
        },
        Case {
            name: "alpha11_tight",
            segments: 32,
            length: 1,
            layout: Layout::Tight,
        },
        Case {
            name: "alpha11_empty_ring",
            segments: 8192,
            length: 1,
            layout: Layout::Empty,
        },
        Case {
            name: "alpha11_device_full",
            segments: 2,
            length: 2,
            layout: Layout::Device,
        },
    ];
    for segments in [16, 128, 1024, 8192] {
        cases.push(Case {
            name: "alpha11_long_ring",
            segments,
            length: 1,
            layout: Layout::Internal,
        });
        cases.push(Case {
            name: "alpha11_long_chain",
            segments,
            length: 1,
            layout: Layout::Chain,
        });
    }
    for length in [125, 1250, 12500, 125000] {
        cases.push(Case {
            name: "alpha11_deep_internal",
            segments: 2,
            length,
            layout: Layout::Internal,
        });
    }
    cases
}
pub fn run<W: Write>(
    frames: usize,
    repeats: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    for case in cases() {
        for repeat in 0..repeats {
            let mut warm = case.build()?;
            for _ in 0..32 {
                warm.step(None, None)?;
            }
            drop(warm);
            let mut sim = case.build()?;
            eprintln!(
                "{} repeat={} I={} M={}",
                case.name,
                repeat,
                sim.stats().items,
                sim.stats().objects
            );
            for attempt in 0..frames {
                let start = Instant::now();
                let f = sim.step(None, None)?;
                recorder.record(case.name, repeat, attempt, f, start)?;
            }
            sim.validate()?;
        }
    }
    Ok(())
}
/// Close, split, restore, and unlink an empty ordinary ring; each edit has 120+
/// subsequent measured frames. Empty queues isolate topology from seam legality.
pub fn edits<W: Write>(
    operations: usize,
    followup: usize,
    repeats: usize,
    recorder: &mut Recorder<W>,
) -> Result<(), Box<dyn std::error::Error>> {
    for repeat in 0..repeats {
        let mut sim = Case {
            name: "alpha11_topology",
            segments: 128,
            length: 2,
            layout: Layout::Empty,
        }
        .build()?;
        sim.step(
            Some(Edit::Unlink {
                upstream: SegmentId(128),
            }),
            None,
        )?;
        for _ in 0..32 {
            sim.step(None, None)?;
        }
        drop(sim);
        let mut sim = Case {
            name: "alpha11_topology",
            segments: 128,
            length: 2,
            layout: Layout::Empty,
        }
        .build()?;
        // This measured world is rebuilt after warmup; remove closure before measuring.
        sim.step(
            Some(Edit::Unlink {
                upstream: SegmentId(128),
            }),
            None,
        )?;
        let mut first = SegmentId(1);
        let last = SegmentId(128);
        let mut halves = None;
        let mut attempt = 0;
        for operation in 0..operations {
            let edit = match operation % 4 {
                0 => Edit::Link {
                    upstream: last,
                    downstream: first,
                    input: 0,
                },
                1 => Edit::Cut {
                    segment: first,
                    at: 1.0,
                },
                2 => {
                    let (upstream, downstream) = halves.unwrap();
                    Edit::Connect {
                        upstream,
                        downstream,
                    }
                }
                _ => Edit::Unlink { upstream: last },
            };
            for offset in 0..=followup.max(120) {
                let start = Instant::now();
                let f = sim.step(if offset == 0 { Some(edit) } else { None }, None)?;
                match f.edit {
                    Some(EditResult::Cut {
                        upstream,
                        downstream,
                    }) => halves = Some((upstream, downstream)),
                    Some(EditResult::Connected(id)) => {
                        first = id;
                        halves = None;
                    }
                    _ => {}
                }
                recorder.record(
                    if offset == 0 {
                        "alpha11_topology"
                    } else {
                        "alpha11_topology_followup"
                    },
                    repeat,
                    attempt,
                    f,
                    start,
                )?;
                attempt += 1;
            }
        }
        sim.validate()?;
    }
    Ok(())
}
