//! Standalone harness linked against the unchanged release rlib.
//! All CSV writes are outside measured calls. Diagnostics are off in timing runs.
use rust_conveyor::grid::{Cell, Coord, Direction::*};
use rust_conveyor::ports::Output;
use rust_conveyor::scenarios::Scenario;
use rust_conveyor::simulation::{Config, Frame, Simulator};
use rust_conveyor::{ItemId, SegmentId};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::time::Instant;

fn p(x: i32, y: i32) -> Coord { Coord { x, y } }
fn ns(t: Instant) -> u64 { t.elapsed().as_nanos() as u64 }
fn merge(inputs: usize, dt: f64, priorities: bool, absent: bool) -> (Simulator, SegmentId) {
    let mut cells = vec![
        Cell::ordinary(p(-1, 0), West, East),
        Cell::ordinary(p(0, -1), North, South),
        Cell::merge(p(0, 0), [West, North], East),
        Cell::ordinary(p(1, 0), West, East),
    ];
    let mut sources = vec![p(-2, 0), p(0, -2), p(2, 0)];
    if inputs == 3 {
        cells[2] = Cell::merge3(p(0, 0), [West, North, South], East);
        cells.push(Cell::ordinary(p(0, 1), South, North));
        sources.push(p(0, 2));
    }
    if absent { sources.retain(|&x| x != p(0, -2)); }
    let mut s = Simulator::new(Config { dt, ..Config::default() }).unwrap();
    s.rebuild_centerlines(&cells, &sources).unwrap();
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    if priorities { s.set_merge_priorities(common, if absent { &[2, 9, 2] } else { &[0, 7, 7] }).unwrap(); }
    (s, common)
}
fn split3() -> Simulator {
    let cells = [
        Cell::ordinary(p(-1, 0), West, East),
        Cell::split3(p(0, 0), West, [East, North, South]),
        Cell::ordinary(p(1, 0), West, East),
        Cell::ordinary(p(0, -1), South, North),
        Cell::ordinary(p(0, 1), North, South),
    ];
    let mut s = Simulator::new(Config::default()).unwrap();
    // East has no consumer and will fill; north and south remain available.
    s.rebuild_centerlines(&cells, &[p(-2, 0), p(0, -2), p(0, 2)]).unwrap();
    s
}
fn shared() -> Simulator {
    let cells = [
        Cell::ordinary(p(-1, 0), West, East),
        Cell::ordinary(p(0, -1), North, South),
        Cell::merge(p(0, 0), [West, North], East),
        Cell::split(p(1, 0), West, [East, South]),
        Cell::ordinary(p(2, 0), West, East),
        Cell::ordinary(p(1, 1), North, South),
    ];
    let mut s = Simulator::new(Config::default()).unwrap();
    s.rebuild_centerlines(&cells, &[p(-2, 0), p(0, -2), p(3, 0), p(1, 2)]).unwrap();
    s
}
fn ring(n: usize, gap: bool) -> Simulator {
    assert_eq!(n % 4, 0);
    let side = (n / 4) as i32;
    let mut cells = Vec::new();
    for x in 0..side { cells.push(Cell::ordinary(p(x, 0), if x == 0 { South } else { West }, East)); }
    for y in 0..side { cells.push(Cell::ordinary(p(side, y), if y == 0 { West } else { North }, South)); }
    for x in (1..=side).rev() { cells.push(Cell::ordinary(p(x, side), if x == side { North } else { East }, West)); }
    for y in (1..=side).rev() { cells.push(Cell::ordinary(p(0, y), if y == side { East } else { South }, North)); }
    let mut s = Simulator::new(Config::default()).unwrap();
    s.rebuild_centerlines(&cells, &[]).unwrap();
    let mut seeds = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        for j in 0..4 {
            if !(gap && i == 0 && j == 0) { seeds.push((c.position, 0.125 + j as f64 * 0.25)); }
        }
    }
    s.seed_grid_items(&seeds).unwrap();
    s
}
fn build(case: &str, n: usize) -> Simulator {
    match case {
        "merge2_equal" => merge(2, 1.0/60.0, false, false).0,
        "merge3_equal" => merge(3, 1.0/60.0, false, false).0,
        "merge3_dt017" => merge(3, 0.017, false, false).0,
        "merge3_dt025" => merge(3, 0.25, false, false).0,
        "merge3_priority" => merge(3, 0.017, true, false).0,
        "merge3_absent_priority" => merge(3, 0.017, true, true).0,
        "split3_blocked" => split3(),
        "shared_2to2" => shared(),
        "ring_full" => ring(n, false),
        "ring_gap" => ring(n, true),
        "stable" => Scenario { name: "stable", blocks: 1000, items: 1000, segments: 16,
            tight: true, tiny: false, flowing: false }.build().unwrap(),
        _ => panic!("unknown case"),
    }
}
fn check(f: &Frame) {
    assert!(f.success);
    assert_eq!(f.stats.items as u64 + f.stats.consumed + f.stats.removed, f.stats.initial + f.stats.produced);
    assert_eq!(f.planning.finalizations, f.stats.objects as u64);
    assert_eq!(f.work.undo_entries, f.work.undo_released);
    assert_eq!(f.geometry.undo_entries, f.geometry.undo_released);
    if f.diagnostics.is_empty() && f.reservations.is_empty() {
        assert_eq!(f.planning.trajectory_nodes, f.planning.trajectory_released);
    } else {
        // Diagnostic reservation profiles retain Rc trajectories in this Frame
        // and Simulator::last_attempt; instantaneous release is not expected.
        assert!(f.planning.trajectory_released <= f.planning.trajectory_nodes);
    }
}
fn functional(out: &mut impl Write) {
    writeln!(out, "case,dt,transfers,slot0,slot1,slot2,consumed,checked").unwrap();
    for (inputs, dt, pri, absent) in [
        (2, 1.0/60.0, false, false), (3, 1.0/60.0, false, false),
        (3, 0.017, false, false), (3, 0.25, false, false),
        (3, 0.017, true, false), (3, 0.017, true, true),
    ] {
        let (mut s, common) = merge(inputs, dt, pri, absent);
        s.capture_diagnostics(true);
        let mut slots = Vec::new();
        let mut times = Vec::new();
        for _ in 0..(30.0 / dt) as usize {
            let f = s.step(None, None).unwrap();
            check(&f);
            for r in f.reservations {
                if let Output::Downstream { segment, input } = r.target {
                    if segment == common && s.time() > 10.0 {
                        slots.push(input);
                        times.push(s.time() - dt + r.time);
                    }
                }
            }
            s.validate().unwrap();
        }
        assert!(slots.len() >= 78);
        for pair in slots.windows(2) {
            if pri {
                assert_ne!(pair[0], pair[1]);
                assert!(if absent { pair[0] != 1 && pair[1] != 1 } else { pair[0] != 0 && pair[1] != 0 });
            } else { assert_eq!(pair[1], (pair[0] + 1) % inputs); }
        }
        for pair in times.windows(2) { assert!((pair[1] - pair[0] - 0.25).abs() < 1e-11); }
        writeln!(out, "merge{inputs}_pri{pri}_absent{absent},{dt},{},{},{},{},{},true",
            slots.len(), slots.iter().filter(|&&x| x == 0).count(),
            slots.iter().filter(|&&x| x == 1).count(), slots.iter().filter(|&&x| x == 2).count(),
            s.stats().consumed).unwrap();
    }
    let mut s = split3();
    for _ in 0..1800 { check(&s.step(None, None).unwrap()); s.validate().unwrap(); }
    let blocked = s.locate_cell(s.cell_at(p(1, 0)).unwrap().0).unwrap().0;
    assert!(s.object(blocked).unwrap().queue.len() >= 4);
    assert!(s.stats().consumed >= 80);
    writeln!(out, "split3_blocked,{},{},0,0,0,{},true", s.config().dt, s.stats().transferred, s.stats().consumed).unwrap();
}
fn c1(out: &mut impl Write, frames: usize, repeats: usize) {
    writeln!(out, "case,n,repeat,attempt,total_ns,plan_ns,motion_ns,commit_ns,stats_ns,objects,items,probes,candidates,requests,graph_visits,trajectory_queries,read_nodes,visited_nodes,undo_entries,scratch_bytes,consumed_delta,transferred_delta").unwrap();
    let mut cases = vec![
        ("merge2_equal", 4), ("merge3_equal", 5), ("merge3_dt017", 5), ("merge3_dt025", 5),
        ("merge3_priority", 5), ("merge3_absent_priority", 5), ("split3_blocked", 5), ("shared_2to2", 6),
    ];
    for n in [64, 1024, 16384] { cases.push(("ring_full", n)); cases.push(("ring_gap", n)); }
    for (case, n) in cases {
        for repeat in 0..repeats {
            let mut warm = build(case, n);
            for _ in 0..32 { warm.step(None, None).unwrap(); }
            drop(warm);
            let mut s = build(case, n);
            let mut rows = Vec::with_capacity(frames);
            let initial = s.export().unwrap();
            for attempt in 0..frames {
                let f = s.step(None, None).unwrap();
                check(&f);
                let w = f.planning;
                rows.push((attempt, [f.frame_total_ns, f.boundary_plan_ns, f.motion_ns,
                    f.boundary_commit_ns, f.stats_ns, f.stats.objects as u64, f.stats.items as u64,
                    w.outlet_probes, w.candidates, w.requests, w.graph_visits, w.trajectory_queries,
                    f.work.read_nodes, f.work.visited_nodes, f.work.undo_entries, w.scratch_bytes as u64,
                    f.stats.consumed - f.before.consumed, f.stats.transferred - f.before.transferred]));
            }
            s.validate().unwrap();
            if case == "ring_full" { assert_eq!(s.export().unwrap(), initial); }
            if case == "ring_gap" {
                assert_eq!(s.stats().items, n * 4 - 1);
                assert!(s.export().unwrap() != initial);
            }
            for (attempt, values) in rows {
                write!(out, "{case},{n},{repeat},{attempt}").unwrap();
                for x in values { write!(out, ",{x}").unwrap(); }
                writeln!(out).unwrap();
            }
        }
        eprintln!("C1 {case} n={n} done");
    }
}
fn live_edits(out: &mut impl Write, ops: usize, repeats: usize) {
    writeln!(out, "case,n,occupied,repeat,attempt,edit_wall_ns,followup_frame_ns,items,time_preserved,positions_preserved").unwrap();
    for n in [64, 1024, 16384] {
        for occupied in [false, true] {
            let cells: Vec<_> = (0..n).map(|x| Cell::ordinary(p(x as i32, 0), West, East)).collect();
            let mut added = cells.clone();
            added.push(Cell::ordinary(p(0, 2), West, East));
            for repeat in 0..repeats {
                let mut s = Simulator::new(Config::default()).unwrap();
                s.rebuild_centerlines(&cells, &[]).unwrap();
                if occupied {
                    s.seed_grid_items(&cells.iter().map(|c| (c.position, 0.5)).collect::<Vec<_>>()).unwrap();
                }
                for _ in 0..32 { s.step(None, None).unwrap(); }
                let mut rows = Vec::new();
                for attempt in 0..ops {
                    s.step(None, None).unwrap();
                    let before = s.stats();
                    let time = s.time();
                    let points: Vec<_> = if occupied {
                        [ItemId(1), ItemId(n as u64 / 2), ItemId(n as u64)].into_iter()
                            .map(|id| (id, s.grid_point(id).unwrap())).collect()
                    } else { Vec::new() };
                    let t = Instant::now();
                    s.rebuild_centerlines(if attempt % 2 == 0 { &added } else { &cells }, &[]).unwrap();
                    let elapsed = ns(t);
                    assert_eq!(s.time(), time);
                    assert_eq!(s.stats().items, before.items);
                    assert_eq!(s.stats().removed, before.removed);
                    for (id, point) in points { assert_eq!(s.grid_point(id).unwrap(), point); }
                    let f = s.step(None, None).unwrap();
                    check(&f);
                    rows.push((attempt, elapsed, f.frame_total_ns, s.stats().items));
                }
                s.validate().unwrap();
                for (attempt, elapsed, followup, items) in rows {
                    writeln!(out, "{},{n},{occupied},{repeat},{attempt},{elapsed},{followup},{items},true,true",
                        if attempt % 2 == 0 { "create" } else { "delete" }).unwrap();
                }
            }
            eprintln!("live edits n={n} occupied={occupied} done");
        }
    }
}

// SDK sys/resource.h: timeval is long seconds + 32-bit microseconds with padding,
// followed by 14 Darwin longs. RUSAGE_SELF=0. Only supported on this macOS ABI.
#[repr(C)]
#[derive(Default)]
struct Timeval { sec: i64, usec: i32, pad: i32 }
#[repr(C)]
#[derive(Default)]
struct Usage { user: Timeval, system: Timeval, fields: [i64; 14] }
unsafe extern "C" { fn getrusage(who: i32, usage: *mut Usage) -> i32; }
fn usage() -> Usage {
    let mut u = Usage::default();
    assert_eq!(unsafe { getrusage(0, &mut u) }, 0);
    u
}
fn cpu(u: &Usage) -> i64 { (u.user.sec + u.system.sec) * 1_000_000 + u.user.usec as i64 + u.system.usec as i64 }
fn tail(out: &mut impl Write, case: &str, mode: &str, frames: usize, repeats: usize) {
    assert_eq!(std::mem::size_of::<Usage>(), 144);
    writeln!(out, "case,mode,repeat,attempt,frame_ns,wall_ns,cpu_us,voluntary,involuntary,minor_faults,major_faults,plan_ns,motion_ns,stats_ns,read_nodes,visited_items,undo_entries,allocated_nodes,released_nodes").unwrap();
    let probe = mode != "plain";
    for repeat in 0..repeats {
        let mut warm = build(case, 0);
        for _ in 0..32 { warm.step(None, None).unwrap(); }
        drop(warm);
        let mut s = build(case, 0);
        let mut rows = Vec::with_capacity(frames);
        for attempt in 0..frames {
            let before = if probe { usage() } else { Usage::default() };
            let t = Instant::now();
            let f = s.step(None, None).unwrap();
            // Deliberately outside the engine: positive control for outer waiting.
            if mode == "control" && attempt == 5389 { std::thread::sleep(std::time::Duration::from_micros(2800)); }
            let wall = ns(t);
            let after = if probe { usage() } else { Usage::default() };
            check(&f);
            rows.push((attempt, [
                f.frame_total_ns, wall, (cpu(&after) - cpu(&before)) as u64,
                (after.fields[12] - before.fields[12]) as u64,
                (after.fields[13] - before.fields[13]) as u64,
                (after.fields[4] - before.fields[4]) as u64,
                (after.fields[5] - before.fields[5]) as u64,
                f.boundary_plan_ns, f.motion_ns, f.stats_ns, f.work.read_nodes,
                f.work.visited_items, f.work.undo_entries, f.work.allocated_nodes, f.work.released_nodes,
            ]));
        }
        s.validate().unwrap();
        for (attempt, values) in rows {
            write!(out, "{case},{mode},{repeat},{attempt}").unwrap();
            for x in values { write!(out, ",{x}").unwrap(); }
            writeln!(out).unwrap();
        }
        eprintln!("tail {case} {mode} repeat={repeat} done");
    }
}
fn main() {
    let a: Vec<_> = std::env::args().collect();
    if a[1] == "burn" {
        let mut v = 0u64;
        loop { v = std::hint::black_box(v.wrapping_mul(6364136223846793005).wrapping_add(1)); }
    }
    let mut out = BufWriter::new(File::create(&a[2]).unwrap());
    let frames = a.get(3).map_or(10000, |x| x.parse().unwrap());
    let repeats = a.get(4).map_or(5, |x| x.parse().unwrap());
    match a[1].as_str() {
        "functional" => functional(&mut out),
        "c1" => c1(&mut out, frames, repeats),
        "edits" => live_edits(&mut out, frames, repeats),
        "tail" => tail(&mut out, &a[5], &a[6], frames, repeats),
        _ => panic!("unknown command"),
    }
    out.flush().unwrap();
}
