use rust_conveyor::alpha_bench::{Case, Layout};
use rust_conveyor::scenarios::Scenario;
use rust_conveyor::simulation::Simulator;
use std::io::{BufWriter, Write};
use std::time::Instant;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Timeval { sec: i64, usec: i32, pad: i32 }
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Usage { user: Timeval, sys: Timeval, values: [i64; 14] }
unsafe extern "C" { fn getrusage(who: i32, value: *mut Usage) -> i32; }
fn usage() -> Usage {
    let mut u = Usage::default();
    assert_eq!(unsafe { getrusage(0, &mut u) }, 0);
    u
}
fn ns(t: Timeval) -> i64 { t.sec * 1_000_000_000 + i64::from(t.usec) * 1000 }
fn build(name: &str) -> Simulator {
    match name {
        "ring" | "chain" | "empty_ring" => Case {
            name: "probe", segments: 8192, length: 1,
            layout: match name {
                "ring" => Layout::Internal, "chain" => Layout::Chain,
                _ => Layout::Empty,
            },
        }.build().unwrap(),
        "stable" | "empty" => Scenario {
            name: "probe", blocks: 1_000_000,
            items: if name == "stable" { 1_000_000 } else { 0 },
            segments: 4096, tight: name == "stable", tiny: false, flowing: false,
        }.build().unwrap(),
        _ => panic!("unknown case"),
    }
}
fn main() {
    assert_eq!(std::mem::size_of::<Usage>(), 144);
    let args = std::env::args().collect::<Vec<_>>();
    let name = &args[1];
    let frames: usize = args[2].parse().unwrap();
    let mut warm = build(name);
    for _ in 0..32 { warm.step(None, None).unwrap(); }
    drop(warm);
    let mut sim = build(name);
    let expected = sim.stats();
    // Allocate the result buffer before sampling. Output and validation follow sampling.
    let mut rows = Vec::with_capacity(frames);
    for attempt in 0..frames {
        let before = usage();
        let start = Instant::now();
        let f = sim.step(None, None).unwrap();
        let outer_ns = start.elapsed().as_nanos() as u64;
        let after = usage();
        assert!(f.success);
        assert_eq!(f.stats.items, expected.items);
        assert_eq!(f.stats.objects, expected.objects);
        rows.push((
            attempt, outer_ns, ns(after.user) - ns(before.user),
            ns(after.sys) - ns(before.sys), after.values[12] - before.values[12],
            after.values[13] - before.values[13],
            after.values[4] - before.values[4], after.values[5] - before.values[5],
            f,
        ));
    }
    sim.validate().unwrap();
    let mut out = BufWriter::new(std::io::stdout().lock());
    writeln!(out, "attempt,outer_ns,user_ns,sys_ns,nvcsw,nivcsw,minflt,majflt,frame_ns,plan_ns,motion_ns,commit_ns,stats_ns,transfers_delta,predictions,seed_predictions,queries,read_nodes,visited_nodes,visited_items,undo_entries,repairs,items,objects,K_work").unwrap();
    for (a, wall, u, s, v, iv, min, maj, f) in rows {
        writeln!(out, "{a},{wall},{u},{s},{v},{iv},{min},{maj},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            f.frame_total_ns, f.boundary_plan_ns, f.motion_ns, f.boundary_commit_ns,
            f.stats_ns, f.stats.transferred - f.before.transferred,
            f.planning.predictions, f.planning.seed_predictions, f.planning.trajectory_queries,
            f.work.read_nodes, f.work.visited_nodes, f.work.visited_items, f.work.undo_entries,
            f.work.numerical_repairs, f.stats.items, f.stats.objects, f.work.pushes + f.work.pops).unwrap();
    }
    out.flush().unwrap();
    eprintln!("VALIDATED case={name} frames={frames} items={} objects={}", expected.items, expected.objects);
}
