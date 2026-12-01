//! Untimed exact checkpoint comparison, compiled against both representations.
#[allow(dead_code)]
#[path = "trajectory_leaf_retest.rs"]
mod fixtures;
use conveyor_bench::alpha_bench::{Case, Layout};
use conveyor_bench::scenarios::Scenario;
use rust_conveyor::simulation::{Config, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use std::fs::File;
use std::io::{BufWriter, Write};

fn snapshot(
    out: &mut impl Write,
    attempt: usize,
    sim: &Simulator,
    frame: &rust_conveyor::simulation::Frame,
) -> Result<(), Box<dyn std::error::Error>> {
    let positions = sim.export()?;
    out.write_all(&(attempt as u64).to_le_bytes())?;
    out.write_all(&(positions.len() as u64).to_le_bytes())?;
    for (item, segment, position) in positions {
        out.write_all(&item.0.to_le_bytes())?;
        out.write_all(&segment.0.to_le_bytes())?;
        out.write_all(&position.to_bits().to_le_bytes())?;
    }
    // Include the public reservation identity, time, route and outcome.
    let reservations = format!("{:?}\n{:?}\n", frame.reservations, frame.diagnostics);
    out.write_all(&(reservations.len() as u64).to_le_bytes())?;
    out.write_all(reservations.as_bytes())?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let name = args.get(1).ok_or("missing case")?.as_str();
    let mut out = BufWriter::new(File::create_new(args.get(2).ok_or("missing path")?)?);
    let (mut sim, frames) = match name {
        "segments_stable" | "segments_empty" => (
            Scenario {
                name: "checkpoint",
                blocks: 1_000_000,
                items: if name == "segments_stable" {
                    1_000_000
                } else {
                    0
                },
                segments: 4096,
                tiny: false,
                tight: name == "segments_stable",
                flowing: false,
            }
            .build()?,
            10000,
        ),
        "empty_ring" | "long_ring" | "long_chain" => (
            Case {
                name: "checkpoint",
                segments: 8192,
                length: 1,
                layout: match name {
                    "empty_ring" => Layout::Empty,
                    "long_ring" => Layout::Internal,
                    _ => Layout::Chain,
                },
            }
            .build()?,
            10000,
        ),
        "cohort" => (fixtures::cohort()?, 256),
        "candidate_changes" | "zero_speed" | "multi_gaps" => {
            (fixtures::dynamic::build(name)?, 1500)
        }
        "gate" => {
            let mut sim = Simulator::new(Config {
                dt: 1.0 / 64.0,
                ..Config::default()
            })?;
            let old = sim.add_segment(1, &[0.7734375])?;
            let edited = sim.step(
                Some(Edit::Junction {
                    segment: old,
                    at: 0.0,
                    side: None,
                }),
                None,
            )?;
            let EditResult::Junction { node, .. } = edited.edit.unwrap() else {
                panic!("junction")
            };
            let a = sim.add_segment(1, &[0.001, 0.25])?;
            let b = sim.add_segment(1, &[0.002, 0.25])?;
            sim.link(a, node, 0)?;
            sim.link(b, node, 1)?;
            (sim, 256)
        }
        _ => return Err("unknown checkpoint case".into()),
    };
    let checkpoints = [0, 7, 60, 127, 1023, 3119, 9999];
    for attempt in 0..frames {
        let dynamic = matches!(name, "candidate_changes" | "zero_speed" | "multi_gaps");
        let selected = checkpoints.contains(&attempt)
            || attempt == frames - 1
            || (dynamic && (395..=405).contains(&attempt))
            || (dynamic && (795..=805).contains(&attempt));
        sim.capture_diagnostics(selected);
        let frame = if dynamic {
            fixtures::dynamic::step(&mut sim, name, attempt)?
        } else {
            sim.step(None, None)?
        };
        let stats = format!("{:?}\n", frame.stats);
        out.write_all(&(stats.len() as u64).to_le_bytes())?;
        out.write_all(stats.as_bytes())?;
        if selected {
            snapshot(&mut out, attempt, &sim, &frame)?;
        }
    }
    sim.validate()?;
    out.flush()?;
    Ok(())
}
