//! Selected historical >10ms cases, using original fixtures and Recorder.
//! cargo run --release --example tail_retest -- <scaling|rings|topology|cohort> <csv>
#[allow(dead_code)]
#[path = "trajectory_leaf_retest.rs"]
mod fixtures;
use conveyor_bench::alpha_bench::{self, Case, Layout};
use conveyor_bench::scenarios::{self, Scenario};
use rust_conveyor::metrics::{BUFFER_CAPACITY, Recorder};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::time::Instant;

fn cohort(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let n = 4096;
    let mut s = fixtures::cohort()?;
    let mut rows = Vec::with_capacity(256);
    for sample in 0..288 {
        s.step(None, None)?;
        let f = s.last_attempt().unwrap();
        if sample >= 32 {
            rows.push((
                sample - 32,
                [
                    f.frame_total_ns,
                    f.boundary_plan_ns,
                    f.motion_ns,
                    f.boundary_commit_ns,
                    f.rollback_ns,
                    f.planning.graph_visits,
                    f.work.read_nodes,
                    f.work.undo_entries,
                ],
            ));
        }
    }
    s.validate()?;
    let mut out = BufWriter::new(File::create(path)?);
    writeln!(
        out,
        "case,n,sample,total_ns,plan_ns,motion_ns,commit_ns,rollback_ns,graph_visits,read_nodes,undo_entries"
    )?;
    for (sample, values) in rows {
        write!(out, "cohort_success,{n},{sample}")?;
        for v in values {
            write!(out, ",{v}")?;
        }
        writeln!(out)?;
    }
    out.flush()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let suite = args.get(1).ok_or("missing suite")?;
    let path = args.get(2).ok_or("missing CSV path")?;
    if suite == "cohort" {
        return cohort(path);
    }
    let mut recorder = Recorder::new(BufWriter::new(File::create(path)?), BUFFER_CAPACITY)?;
    match suite.as_str() {
        "scaling" => {
            for (name, blocks, items, segments, tiny) in [
                ("tiny_excess", 10000, 10000, 16, true),
                ("scaling_stable", 1000000, 1000000, 16, false),
                ("segments_stable", 1000000, 1000000, 4096, false),
                ("segments_empty", 1000000, 0, 4096, false),
            ] {
                let case = Scenario {
                    name,
                    blocks,
                    items,
                    segments,
                    tiny,
                    tight: !tiny && items > 0,
                    flowing: false,
                };
                for repeat in 0..5 {
                    scenarios::run(case, 10000, repeat, &mut recorder)?;
                    eprintln!("DONE {name} repeat={repeat}");
                }
            }
        }
        "rings" => {
            for (name, layout) in [
                ("alpha11_empty_ring", Layout::Empty),
                ("alpha11_long_ring", Layout::Internal),
                ("alpha11_long_chain", Layout::Chain),
            ] {
                let case = Case {
                    name,
                    segments: 8192,
                    length: 1,
                    layout,
                };
                for repeat in 0..5 {
                    let mut warm = case.build()?;
                    for _ in 0..32 {
                        warm.step(None, None)?;
                    }
                    drop(warm);
                    let mut s = case.build()?;
                    for attempt in 0..10000 {
                        let start = Instant::now();
                        let frame = s.step(None, None)?;
                        assert_eq!(frame.stats.items, frame.before.items);
                        recorder.record(name, repeat, attempt, frame, start)?;
                    }
                    s.validate()?;
                    eprintln!("DONE {name} repeat={repeat}");
                }
            }
        }
        "topology" => alpha_bench::edits(10000, 120, 5, &mut recorder)?,
        _ => return Err("unknown suite".into()),
    }
    recorder.finish()?;
    Ok(())
}
