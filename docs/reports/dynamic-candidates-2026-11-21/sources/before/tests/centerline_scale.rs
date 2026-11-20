use rust_conveyor::Error;
use rust_conveyor::allocation;
use rust_conveyor::centerline_delta::{CellChange, CenterlineDelta};
use rust_conveyor::grid::{Cell, Coord, Direction as D, LineArm};
use rust_conveyor::simulation::{Config, Fault, Simulator};

fn cell(x: usize, y: usize) -> Cell {
    Cell::ordinary(
        Coord {
            x: x as i32,
            y: y as i32,
        },
        D::West,
        D::East,
    )
}
fn patch(cells: &[Cell], remove: bool) -> CenterlineDelta {
    CenterlineDelta {
        cells: cells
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

#[test]
fn million_cell_fixed_segment_edits_have_height_work_and_release_all_owned_nodes() {
    allocation::enable();
    let initial = allocation::counts().live_nodes;
    for power in 10..=20 {
        let n = 1usize << power;
        let mut sim = Simulator::new(Config::default()).unwrap();
        sim.rebuild_centerlines(&(0..n).map(|x| cell(x, 0)).collect::<Vec<_>>(), &[])
            .unwrap();
        let c = [cell(n / 2, 0)];
        let far = sim
            .arm_id(LineArm {
                position: cell(0, 0).position,
                side: D::West,
                incoming: true,
            })
            .unwrap();
        let height = sim
            .line_path(sim.active_ids().next().unwrap())
            .unwrap()
            .height() as u64;
        let before = allocation::counts();
        let stats = sim.stats();
        assert_eq!(
            sim.apply_centerline_delta(patch(&c, true), Some(Fault::AfterEdit))
                .unwrap_err(),
            Error::Injected
        );
        assert_eq!(allocation::counts().live_nodes, before.live_nodes);
        assert_eq!(sim.stats(), stats);
        let attempt = sim.last_attempt().unwrap();
        assert!(attempt.geometry.undo_restored > 0);
        assert_eq!(attempt.edit_work.map_writes, attempt.edit_work.map_restored);
        for _ in 0..3 {
            let f = sim.apply_centerline_delta(patch(&c, true), None).unwrap();
            assert_eq!(f.stats.segments, 2);
            assert_eq!(f.edit_work.splits, 3);
            assert!(f.edit_work.joins <= 2);
            assert!(f.edit_work.self_edge_checks <= 8);
            assert!(
                f.geometry.read_nodes <= 1024 * height + 4096,
                "{n}: {:?}",
                f.geometry
            );
            assert!(f.geometry.moved_items <= 1024, "{n}: {:?}", f.geometry);
            assert_eq!(f.edit_work.map_writes, f.edit_work.map_released);
            let f = sim.apply_centerline_delta(patch(&c, false), None).unwrap();
            assert_eq!(f.stats.segments, 1);
            assert_eq!(f.edit_work.splits, 0);
            assert_eq!(f.edit_work.joins, 3);
            assert!(f.edit_work.self_edge_checks <= 8);
            assert!(f.geometry.moved_items <= 3 * 256);
            assert_eq!(
                sim.arm_id(LineArm {
                    position: cell(0, 0).position,
                    side: D::West,
                    incoming: true
                }),
                Some(far)
            );
            assert!(allocation::counts().live_nodes <= before.live_nodes + 16);
        }
        // Validate only the AVL roots here. Full index traversal is covered by
        // the small oracle; it is deliberately outside the edit budget.
        for id in sim.active_ids() {
            sim.line_path(id).unwrap().validate().unwrap();
        }
        drop(sim);
        assert_eq!(allocation::counts().live_nodes, initial, "B={n}");
    }
}

#[test]
fn batch_many_cuts_on_same_segment_keep_items_and_have_linear_number_of_operations() {
    for k in [1usize, 16, 256, 4096] {
        let n = 32768usize;
        let mut sim = Simulator::new(Config::default()).unwrap();
        sim.rebuild_centerlines(&(0..n).map(|x| cell(x, 0)).collect::<Vec<_>>(), &[])
            .unwrap();
        let removed: Vec<_> = (0..k).map(|i| cell(4 * i + 2, 0)).collect();
        let kept: Vec<_> = (0..k).map(|i| (cell(4 * i, 0).position, 0.375)).collect();
        sim.seed_grid_items(&kept).unwrap();
        let points: Vec<_> = sim
            .export()
            .unwrap()
            .into_iter()
            .map(|(id, _, _)| (id, sim.grid_point(id).unwrap()))
            .collect();
        let f = sim
            .apply_centerline_delta(patch(&removed, true), None)
            .unwrap();
        assert_eq!(f.stats.items, k);
        assert_eq!(f.stats.segments, k + 1);
        assert_eq!(f.edit_work.splits, 3 * k);
        assert!(f.edit_work.joins <= k);
        assert!(f.edit_work.self_edge_checks <= 12 * k);
        assert!(f.geometry.moved_items <= 2048 * k as u64);
        let f = sim
            .apply_centerline_delta(patch(&removed, false), None)
            .unwrap();
        assert_eq!(f.stats.segments, 1);
        assert_eq!(f.edit_work.joins, 3 * k);
        assert!(f.edit_work.self_edge_checks <= 12 * k);
        for (id, point) in points {
            assert_eq!(sim.grid_point(id).unwrap(), point);
        }
        sim.validate().unwrap();
    }
}

#[test]
fn long_success_failure_history_keeps_remote_segment_and_bounds_live_nodes() {
    allocation::enable();
    let initial = allocation::counts().live_nodes;
    let mut sim = Simulator::new(Config::default()).unwrap();
    let cells: Vec<_> = (0..2048).flat_map(|x| [cell(x, 0), cell(x, 3)]).collect();
    sim.rebuild_centerlines(&cells, &[]).unwrap();
    let baseline = allocation::counts().live_nodes;
    let remote_cell = sim.cell_at(cell(0, 3).position).unwrap().0;
    let remote = sim.locate_cell(remote_cell).unwrap();
    let edited = [cell(997, 0)];
    for _ in 0..1000 {
        let live = allocation::counts().live_nodes;
        assert_eq!(
            sim.apply_centerline_delta(patch(&edited, true), Some(Fault::AfterEdit))
                .unwrap_err(),
            Error::Injected
        );
        assert_eq!(allocation::counts().live_nodes, live);
        sim.apply_centerline_delta(patch(&edited, true), None)
            .unwrap();
        sim.apply_centerline_delta(patch(&edited, false), None)
            .unwrap();
        assert_eq!(sim.stats().segments, 2);
        assert_eq!(sim.locate_cell(remote_cell).unwrap(), remote);
        assert!(allocation::counts().live_nodes <= baseline + 16);
    }
    sim.validate().unwrap();
    drop(sim);
    assert_eq!(allocation::counts().live_nodes, initial);
}
