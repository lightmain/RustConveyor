//! cargo run --release --example centerline_avl_bench > results.csv
//! Wall samples exclude initialization, validation and CSV output. They include
//! transaction publication, cleanup and returned Frame destruction.
use rust_conveyor::allocation;
use rust_conveyor::centerline_delta::{CellChange, CenterlineDelta};
use rust_conveyor::grid::{Cell, Coord, Direction as D};
use rust_conveyor::simulation::{Config, Fault, Frame, Simulator};
use std::time::Instant;

fn cells(b: usize, m: usize) -> Vec<Cell> {
    (0..b)
        .map(|i| {
            Cell::ordinary(
                Coord {
                    x: (i % (b / m)) as i32,
                    y: (i / (b / m) * 3) as i32,
                },
                D::West,
                D::East,
            )
        })
        .collect()
}
fn patch(cs: &[Cell], remove: bool) -> CenterlineDelta {
    CenterlineDelta {
        cells: cs
            .iter()
            .map(|&c| CellChange {
                position: c.position,
                before: remove.then_some(c),
                after: (!remove).then_some(c),
            })
            .collect(),
        sources: vec![],
    }
}
#[allow(clippy::too_many_arguments)] // Explicit CSV dimensions and sample operation.
fn output(
    kind: &str,
    b: usize,
    m: usize,
    i: usize,
    k: usize,
    sim: &mut Simulator,
    delta: Option<CenterlineDelta>,
    motion: bool,
    fail: bool,
) {
    let before = allocation::counts();
    let start = Instant::now();
    let result = if motion {
        sim.step_centerline(delta, None)
    } else {
        sim.apply_centerline_delta(delta.unwrap(), fail.then_some(Fault::AfterEdit))
    };
    if fail {
        assert!(result.is_err());
        assert!(sim.failure().is_some());
    } else {
        assert!(result.is_ok());
    }
    drop(result);
    let wall = start.elapsed().as_nanos();
    let after = allocation::counts();
    let f: &Frame = sim.last_attempt().unwrap();
    let counters = [
        f.frame_total_ns,
        f.edit_ns,
        f.rollback_ns,
        f.geometry.read_nodes,
        f.geometry.visited_nodes,
        f.geometry.moved_items,
        f.work.read_nodes,
        f.work.visited_nodes,
        f.work.moved_items,
        f.edit_work.splits as u64,
        f.edit_work.joins as u64,
        f.edit_work.self_edge_checks as u64,
        f.edit_work.map_writes as u64,
        f.edit_work.map_restored as u64,
        f.edit_work.map_released as u64,
        after.allocated_nodes - before.allocated_nodes,
        after.released_nodes - before.released_nodes,
        after.live_nodes,
        f.stats.segments as u64,
        f.planning.graph_visits,
    ]
    .map(|n| n.to_string())
    .join(",");
    println!("{kind},{b},{m},{i},{k},{wall},{counters}");
}
fn setup(b: usize, m: usize, stride: usize) -> (Simulator, Vec<Cell>) {
    let cs = cells(b, m);
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(&cs, &[]).unwrap();
    if stride > 0 {
        sim.seed_grid_items(
            &cs.iter()
                .step_by(stride)
                .map(|c| (c.position, 0.375))
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
    (sim, cs)
}
fn main() {
    allocation::enable();
    println!(
        "kind,B,m_before,I_before,k,wall_ns,core_ns,edit_ns,rollback_ns,geometry_read_nodes,geometry_visit_nodes,geometry_moved,queue_read_nodes,queue_visit_nodes,queue_moved,splits,joins,self_edge_checks,map_writes,map_restored,map_released,allocated_nodes,released_nodes,live_nodes,m_after,graph_visits"
    );
    for power in 10..=20 {
        let b = 1 << power;
        let (mut sim, cs) = setup(b, 1, 0);
        let one = [cs[b / 2]];
        for _ in 0..5 {
            output(
                "delete",
                b,
                1,
                0,
                1,
                &mut sim,
                Some(patch(&one, true)),
                false,
                false,
            );
            output(
                "create",
                b - 1,
                2,
                0,
                1,
                &mut sim,
                Some(patch(&one, false)),
                false,
                false,
            );
            output("idle", b, 1, 0, 0, &mut sim, None, true, false);
        }
        output(
            "failure_stop",
            b,
            1,
            0,
            1,
            &mut sim,
            Some(patch(&one, true)),
            false,
            true,
        );
        assert!(matches!(
            sim.step(None, None),
            Err(rust_conveyor::Error::Stopped)
        ));
        drop(sim);
        assert_eq!(allocation::counts().live_nodes, 0);
    }
    for k in [1, 16, 256, 4096] {
        for contiguous in [false, true] {
            let (mut sim, cs) = setup(32768, 1, 4);
            let removed: Vec<_> = (0..k)
                .map(|i| cs[if contiguous { i + 2 } else { 4 * i + 2 }])
                .collect();
            for _ in 0..3 {
                let i = sim.stats().items;
                output(
                    if contiguous {
                        "batch_contiguous"
                    } else {
                        "batch_spaced"
                    },
                    32768,
                    1,
                    i,
                    k,
                    &mut sim,
                    Some(patch(&removed, true)),
                    false,
                    false,
                );
                let i = sim.stats().items;
                let m = sim.stats().segments;
                output(
                    "batch_restore",
                    32768 - k,
                    m,
                    i,
                    k,
                    &mut sim,
                    Some(patch(&removed, false)),
                    false,
                    false,
                );
            }
        }
    }
    for m in [1, 16, 256, 1024] {
        for stride in [0, 16, 4, 1] {
            let (mut sim, cs) = setup(16384, m, stride);
            for _ in 0..5 {
                let i = sim.stats().items;
                output("density_idle", 16384, m, i, 0, &mut sim, None, true, false);
            }
            let one = [cs[cs.len() / 2 + 2]];
            let i = sim.stats().items;
            output(
                "density_edit",
                16384,
                m,
                i,
                1,
                &mut sim,
                Some(patch(&one, true)),
                false,
                false,
            );
        }
    }
    assert_eq!(allocation::counts().live_nodes, 0);
}
