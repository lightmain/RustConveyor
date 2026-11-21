#![allow(unexpected_cfgs)]
//! Identical public-API driver for clean timing and untimed exact replays.
#[allow(dead_code)]
#[path = "trajectory_leaf_retest.rs"]
mod ordinary;
#[allow(dead_code)]
#[path = "query_centerline_fixture.rs"]
mod centerline;

#[cfg(alloc_probe)]
mod alloc_probe;

use rust_conveyor::centerline_delta::{CellChange, CenterlineDelta, SourceChange};
use rust_conveyor::grid::{Cell, Coord, Direction as D};
use rust_conveyor::metrics::{BUFFER_CAPACITY, Recorder};
use rust_conveyor::simulation::{Config, Fault, Frame, Simulator};
use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufWriter, Write};
use std::time::Instant;

unsafe extern "C" {
    fn clock_gettime_nsec_np(clock_id: i32) -> u64;
}

fn p(x: i32, y: i32) -> Coord {
    Coord { x, y }
}

fn merge_cells(n: usize) -> (Vec<Cell>, Vec<Coord>) {
    let mut cells = Vec::new();
    let mut sources = Vec::new();
    for i in 0..n as i32 {
        let x = i * 10;
        cells.extend([
            Cell::ordinary(p(x - 1, 0), D::West, D::East),
            Cell::ordinary(p(x, -1), D::North, D::South),
            Cell::merge(p(x, 0), [D::West, D::North], D::East),
            Cell::ordinary(p(x + 1, 0), D::West, D::East),
        ]);
        sources.extend([p(x - 2, 0), p(x, -2), p(x + 2, 0)]);
    }
    (cells, sources)
}

fn build(name: &str) -> Simulator {
    if name.starts_with("centerline_") && name != "centerline_merges" && name != "centerline_dynamic" {
        return centerline::build(name);
    }
    if matches!(name, "centerline_merges" | "centerline_dynamic") {
        let (cells, sources) = merge_cells(if name == "centerline_merges" { 1024 } else { 2 });
        let mut sim = Simulator::new(Config::default()).unwrap();
        sim.rebuild_centerlines(&cells, &sources).unwrap();
        return sim;
    }
    if matches!(name, "candidate_changes" | "zero_speed" | "multi_gaps") {
        return ordinary::dynamic::build(name).unwrap();
    }
    if name == "cohort" {
        return ordinary::cohort().unwrap();
    }
    if name == "long_ring" {
        return rust_conveyor::alpha_bench::Case {
            name: "long_ring",
            segments: 8192,
            length: 1,
            layout: rust_conveyor::alpha_bench::Layout::Internal,
        }.build().unwrap();
    }
    if matches!(name, "segments_stable" | "segments_empty") {
        return rust_conveyor::scenarios::Scenario {
            name: "query_retest",
            blocks: 1_000_000,
            items: if name == "segments_stable" { 1_000_000 } else { 0 },
            segments: 4096,
            tiny: false,
            tight: name == "segments_stable",
            flowing: false,
        }.build().unwrap();
    }
    panic!("unknown case {name}")
}

fn step(sim: &mut Simulator, name: &str, tick: usize, fault: Option<Fault>) -> Result<Frame, rust_conveyor::Error> {
    if matches!(name, "candidate_changes" | "zero_speed" | "multi_gaps") {
        return ordinary::dynamic::step(sim, name, tick);
    }
    if name == "centerline_dynamic" {
        // Change priorities and port identity after motion has occupied holds.
        if tick == 75 || tick == 180 {
            let (mut cells, sources) = merge_cells(2);
            if tick == 75 {
                cells[2] = Cell::merge(p(0, 0), [D::North, D::West], D::East);
            }
            sim.rebuild_centerlines(&cells, &sources)?;
        }
        if tick == 50 || tick == 120 {
            let id = sim.locate_cell(sim.cell_at(p(0, 0)).unwrap().0)?.0;
            sim.set_merge_priorities(id, if tick == 50 { &[3, 7] } else { &[0, 0] })?;
        }
        let delta = if tick == 300 || tick == 420 {
            let cell = Cell::ordinary(p(11, 0), D::West, D::East);
            Some(CenterlineDelta {
                cells: vec![CellChange {
                    position: cell.position,
                    before: (tick == 300).then_some(cell),
                    after: (tick == 420).then_some(cell),
                }],
                sources: vec![],
            })
        } else if tick == 520 || tick == 620 {
            Some(CenterlineDelta {
                cells: vec![],
                sources: vec![SourceChange {
                    position: p(10, -2),
                    before: tick == 520,
                    after: tick == 620,
                }],
            })
        } else {
            None
        };
        return sim.step_centerline(delta, fault);
    }
    if name.starts_with("centerline_") {
        sim.step_centerline(None, fault)
    } else {
        sim.step(None, fault)
    }
}

fn exact_state(sim: &Simulator, frame: &Frame) -> Result<u64, Box<dyn std::error::Error>> {
    let mut h = DefaultHasher::new();
    format!("{:?}", sim.stats()).hash(&mut h);
    for id in sim.active_ids() {
        id.hash(&mut h);
        let o = sim.object(id)?;
        format!("{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{:?}|{:?}",
                o.inputs, o.output, o.extra_outputs, o.entry, o.exit, o.key,
                o.priority, o.output_priority, o.merge_priorities(), o.node_reservation()).hash(&mut h);
        o.metric_length().to_bits().hash(&mut h);
        o.queue.len().hash(&mut h);
        o.queue.excess().to_bits().hash(&mut h);
        for i in 0..o.queue.len() {
            let (item, gap) = o.queue.at(i)?;
            item.hash(&mut h);
            gap.to_bits().hash(&mut h);
            let (owner, position) = sim.locate(item)?;
            owner.hash(&mut h);
            position.to_bits().hash(&mut h);
            if o.is_centerline() {
                sim.grid_point(item)?.map(f64::to_bits).hash(&mut h);
            }
        }
    }
    // Includes confirmation identity, route, attempt, trajectory and time bits.
    format!("{:?}|{:?}", frame.reservations, frame.diagnostics).hash(&mut h);
    Ok(h.finish())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args.get(1).ok_or("mode")?.as_str();
    let name = args.get(2).ok_or("case")?.as_str();
    let output = args.get(3).ok_or("output")?;
    let frames: usize = args.get(4).ok_or("frames")?.parse()?;
    if mode == "failure" {
        let mut out = BufWriter::new(File::create_new(output)?);
        for fault in [Fault::AfterEdit, Fault::AfterSeed, Fault::AfterRequest,
                      Fault::AfterReservation, Fault::AfterPlan, Fault::AfterMotion(1),
                      Fault::AfterCommit, Fault::FinalCheck] {
            let (mut cells, sources) = merge_cells(2);
            cells.extend([
                Cell::ordinary(p(30, 30), D::South, D::East),
                Cell::ordinary(p(31, 30), D::West, D::South),
                Cell::ordinary(p(31, 31), D::North, D::West),
                Cell::ordinary(p(30, 31), D::East, D::North),
            ]);
            let mut sim = Simulator::new(Config::default())?;
            sim.rebuild_centerlines(&cells, &sources)?;
            sim.capture_diagnostics(true);
            // Conditional faults need an actual seed/request/reservation.
            let mut failed_tick = None;
            for tick in 0..1000 {
                match sim.step_centerline(None, Some(fault)) {
                    Ok(_) => {}
                    Err(error) => {
                        assert_eq!(error, rust_conveyor::Error::Injected);
                        failed_tick = Some(tick);
                        break;
                    }
                }
            }
            let failed_tick = failed_tick.ok_or("fault condition never reached")?;
            let f = sim.last_attempt().unwrap();
            // Failure stops the partially mutated world; compare available
            // structural counts and diagnostics, without exporting invalid state.
            writeln!(out, "{fault:?}|{failed_tick}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
                     sim.failure(), f.before, f.stats, f.error, f.reservations, f.diagnostics)?;
            assert_eq!(sim.step(None, None).unwrap_err(), rust_conveyor::Error::Stopped);
        }
        return Ok(());
    }
    if mode == "time" {
        let mut warm = build(name);
        for tick in 0..120 {
            step(&mut warm, name, tick, None)?;
        }
        drop(warm);
        let mut sim = build(name);
        let label: &'static str = Box::leak(name.to_string().into_boxed_str());
        let mut recorder = Recorder::new(BufWriter::new(File::create_new(output)?), BUFFER_CAPACITY)?;
        let mut clocks = Vec::with_capacity(frames);
        let mut work = Vec::with_capacity(frames);
        for tick in 0..frames {
            let start = Instant::now();
            let wall = unsafe { clock_gettime_nsec_np(6) };
            let cpu = unsafe { clock_gettime_nsec_np(16) };
            let f = step(&mut sim, name, tick, None)?;
            clocks.push((unsafe { clock_gettime_nsec_np(6) } - wall,
                         unsafe { clock_gettime_nsec_np(16) } - cpu));
            work.push(f.planning);
            recorder.record(label, 0, tick, f, start)?;
        }
        recorder.finish()?;
        sim.validate()?;
        let mut out = BufWriter::new(File::create_new(format!("{output}.clocks"))?);
        writeln!(out, "wall_ns,cpu_ns")?;
        let mut details = BufWriter::new(File::create_new(format!("{output}.work"))?);
        for (tick, w) in work.iter().enumerate() {
            writeln!(details, "{tick}|{w:?}")?;
        }
        for (wall, cpu) in clocks {
            writeln!(out, "{wall},{cpu}")?;
        }
    } else {
        let mut sim = build(name);
        let mut out = BufWriter::new(File::create_new(output)?);
        writeln!(out, "tick,state_hash,stats,planning")?;
        for tick in 0..frames {
            sim.capture_diagnostics(mode == "check");
            #[cfg(query_probe)]
            rust_conveyor::metrics::query_reset();
            #[cfg(alloc_probe)]
            alloc_probe::start();
            let f = step(&mut sim, name, tick, None)?;
            #[cfg(alloc_probe)]
            let allocations = alloc_probe::stop();
            #[cfg(alloc_probe)]
            if mode == "count" {
                writeln!(out, "{tick}|{:?}|{}|{:?}", allocations, f.work.pushes + f.work.pops, f.planning)?;
            }
            if mode == "check" {
                sim.validate()?;
                writeln!(out, "{tick},{:016x},{:?},{:?}", exact_state(&sim, &f)?, f.stats,
                         f.planning)?;
            }
            #[cfg(query_probe)]
            if mode == "count" {
                writeln!(out, "{tick},{:?}", rust_conveyor::metrics::query_counts())?;
            }
        }
    }
    eprintln!("DONE {mode} {name} frames={frames}");
    Ok(())
}
