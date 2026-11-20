use rust_conveyor::Error;
use rust_conveyor::centerline_delta::{CellChange, CenterlineDelta, SourceChange};
use rust_conveyor::grid::{Cell, Coord, Direction as D, LineArm};
use rust_conveyor::simulation::{Config, Fault, Simulator};

fn cell(x: i32) -> Cell {
    Cell::ordinary(Coord { x, y: 0 }, D::West, D::East)
}
fn change(before: Option<Cell>, after: Option<Cell>) -> CenterlineDelta {
    CenterlineDelta {
        cells: vec![CellChange {
            position: before.or(after).unwrap().position,
            before,
            after,
        }],
        sources: vec![],
    }
}
fn line(n: i32) -> Simulator {
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(&(0..n).map(cell).collect::<Vec<_>>(), &[])
        .unwrap();
    sim
}

#[test]
fn local_delete_and_rebuild_preserve_positions_and_invalidate_old_identities() {
    let mut sim = line(1000);
    sim.seed_grid_items(&[
        (cell(1).position, 0.375),
        (cell(500).position, 0.5),
        (cell(900).position, 0.625),
    ])
    .unwrap();
    let items = sim.export().unwrap();
    let points: Vec<_> = items
        .iter()
        .map(|i| {
            (
                i.0,
                sim.grid_point(i.0).unwrap(),
                sim.grid_location(i.0).unwrap().position,
            )
        })
        .collect();
    let old_cell = sim.cell_at(cell(500).position).unwrap().0;
    let old_arm = sim
        .arm_id(LineArm {
            position: cell(500).position,
            side: D::East,
            incoming: false,
        })
        .unwrap();
    let frame = sim
        .apply_centerline_delta(change(Some(cell(500)), None), None)
        .unwrap();
    assert_eq!(frame.stats.frame, 0);
    assert_eq!(frame.stats.items, 2);
    assert_eq!(frame.stats.removed, 1);
    assert!(sim.locate_cell(old_cell).is_err());
    assert!(sim.locate_arm(old_arm).is_err());
    for (id, point, p) in points {
        if p.x != 500 {
            assert_eq!(sim.grid_point(id).unwrap(), point);
        } else {
            assert!(sim.locate(id).is_err());
        }
    }
    sim.validate().unwrap();
    sim.apply_centerline_delta(change(None, Some(cell(500))), None)
        .unwrap();
    assert_ne!(sim.cell_at(cell(500).position).unwrap().0, old_cell);
    assert!(sim.locate_arm(old_arm).is_err());
    assert_eq!(sim.stats().segments, 1);
    sim.validate().unwrap();
}

#[test]
fn every_frame_failure_restores_edit_and_successful_retry() {
    for fault in [
        Fault::AfterEdit,
        Fault::AfterSeed,
        Fault::AfterRequest,
        Fault::AfterReservation,
        Fault::AfterPlan,
        Fault::AfterMotion(1),
        Fault::AfterCommit,
        Fault::FinalCheck,
    ] {
        let setup = || {
            let mut sim = Simulator::new(Config::default()).unwrap();
            let mut cells: Vec<_> = (0..16).map(cell).collect();
            cells.extend([
                Cell::ordinary(Coord { x: 30, y: 30 }, D::South, D::East),
                Cell::ordinary(Coord { x: 31, y: 30 }, D::West, D::South),
                Cell::ordinary(Coord { x: 31, y: 31 }, D::North, D::West),
                Cell::ordinary(Coord { x: 30, y: 31 }, D::East, D::North),
            ]);
            sim.rebuild_centerlines(&cells, &[]).unwrap();
            sim.seed_grid_items(&[(cell(1).position, 0.5), (cell(15).position, 1.0)])
                .unwrap();
            sim.apply_centerline_delta(
                CenterlineDelta {
                    cells: vec![],
                    sources: [-1, 16]
                        .map(|x| SourceChange {
                            position: cell(x).position,
                            before: false,
                            after: true,
                        })
                        .into(),
                },
                None,
            )
            .unwrap();
            sim
        };
        let mut sim = setup();
        let mut control = setup();
        let stats = sim.stats();
        let export = sim.export().unwrap();
        let old = sim.cell_at(cell(8).position).unwrap().0;
        let delta = change(Some(cell(8)), None);
        assert_eq!(
            sim.step_centerline(Some(delta.clone()), Some(fault))
                .unwrap_err(),
            Error::Injected,
            "{fault:?}"
        );
        assert_eq!(sim.stats(), stats);
        assert_eq!(sim.export().unwrap(), export);
        assert_eq!(sim.cell_at(cell(8).position).unwrap().0, old);
        let attempt = sim.last_attempt().unwrap();
        assert_eq!(attempt.edit_work.map_restored, attempt.edit_work.map_writes);
        sim.validate().unwrap();
        sim.step_centerline(Some(delta.clone()), None).unwrap();
        control.step_centerline(Some(delta), None).unwrap();
        assert_eq!(sim.stats(), control.stats());
        assert_eq!(sim.export().unwrap(), control.export().unwrap());
        assert_eq!(
            sim.active_ids().collect::<Vec<_>>(),
            control.active_ids().collect::<Vec<_>>()
        );
        sim.validate().unwrap();
    }
}

#[test]
fn independent_edit_failure_is_local_and_retries_ids() {
    let mut sim = line(128);
    let ids: Vec<_> = sim.active_ids().collect();
    let stats = sim.stats();
    assert_eq!(
        sim.apply_centerline_delta(change(Some(cell(60)), None), Some(Fault::AfterEdit))
            .unwrap_err(),
        Error::Injected
    );
    assert_eq!(sim.stats(), stats);
    assert_eq!(sim.active_ids().collect::<Vec<_>>(), ids);
    sim.validate().unwrap();
    let f = sim
        .apply_centerline_delta(change(Some(cell(60)), None), None)
        .unwrap();
    assert!(f.centerline_edit.unwrap().removed_arms.len() == 2);
    sim.validate().unwrap();
}

#[test]
fn delete_old_exit_keeps_zero_distance_item_on_the_deleted_arm() {
    let mut sim = line(4);
    sim.seed_grid_items(&[(cell(3).position, 1.0), (cell(2).position, 0.75)])
        .unwrap();
    let export = sim.export().unwrap();
    let removed = export
        .iter()
        .find(|i| sim.grid_location(i.0).unwrap().position.x == 3)
        .unwrap()
        .0;
    sim.apply_centerline_delta(change(Some(cell(3)), None), None)
        .unwrap();
    assert!(sim.locate(removed).is_err());
    assert_eq!(sim.stats().removed, 1);
    sim.validate().unwrap();
}

#[test]
fn source_delta_changes_only_neighbor_ports_and_stale_input_is_rejected() {
    let mut sim = line(8);
    let source = Coord { x: -1, y: 0 };
    let delta = CenterlineDelta {
        cells: vec![],
        sources: vec![SourceChange {
            position: source,
            before: false,
            after: true,
        }],
    };
    sim.apply_centerline_delta(delta.clone(), None).unwrap();
    assert!(sim.apply_centerline_delta(delta, None).is_err());
    sim.step_centerline(None, None).unwrap();
    assert_eq!(sim.stats().produced, 1);
    sim.validate().unwrap();
}

#[test]
fn fixed_m_edit_work_grows_with_height_and_repeated_edits_leave_no_seams() {
    for n in [1024, 16384, 262144] {
        let mut sim = line(n);
        let c = cell(n / 2);
        let f = sim
            .apply_centerline_delta(change(Some(c), None), None)
            .unwrap();
        assert!(f.edit_work.splits <= 4);
        assert!(f.edit_work.joins <= 4);
        assert!(f.geometry.moved_items <= 2048);
        assert!(f.geometry.read_nodes < 10000);
        for _ in 0..10 {
            sim.apply_centerline_delta(change(None, Some(c)), None)
                .unwrap();
            assert_eq!(sim.stats().segments, 1);
            sim.apply_centerline_delta(change(Some(c), None), None)
                .unwrap();
            assert_eq!(sim.stats().segments, 2);
        }
        sim.validate().unwrap();
    }
}

#[test]
fn cycle_guards_are_stable_local_and_removed_when_opened() {
    let ring = [
        Cell::ordinary(Coord { x: 0, y: 0 }, D::South, D::East),
        Cell::ordinary(Coord { x: 1, y: 0 }, D::West, D::South),
        Cell::ordinary(Coord { x: 1, y: 1 }, D::North, D::West),
        Cell::ordinary(Coord { x: 0, y: 1 }, D::East, D::North),
    ];
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(&ring, &[]).unwrap();
    let guards: Vec<_> = sim.self_edge_guards().collect();
    assert_eq!(guards.len(), 2);
    assert_eq!(
        sim.apply_centerline_delta(change(Some(ring[0]), None), Some(Fault::AfterEdit))
            .unwrap_err(),
        Error::Injected
    );
    assert_eq!(sim.self_edge_guards().collect::<Vec<_>>(), guards);
    sim.validate().unwrap();
    for _ in 0..100 {
        let f = sim
            .apply_centerline_delta(change(Some(ring[0]), None), None)
            .unwrap();
        assert_eq!(sim.self_edge_guards().count(), 0);
        assert_eq!(sim.stats().segments, 1);
        assert_eq!(f.edit_work.guards_removed, 2);
        assert_eq!(f.edit_work.map_writes, f.edit_work.map_released);
        sim.validate().unwrap();
        sim.apply_centerline_delta(change(None, Some(ring[0])), None)
            .unwrap();
        assert_eq!(sim.stats().segments, 2);
        assert_eq!(sim.self_edge_guards().count(), 2);
        sim.validate().unwrap();
    }
}

#[test]
fn exact_and_adjacent_ulp_center_boundaries_use_old_arm_ownership() {
    for progress in [
        f64::from_bits(0.5f64.to_bits() - 1),
        0.5,
        f64::from_bits(0.5f64.to_bits() + 1),
    ] {
        let mut sim = line(2);
        sim.seed_grid_items(&[(cell(0).position, progress)])
            .unwrap();
        let item = sim.export().unwrap()[0].0;
        let outgoing = sim.grid_location(item).unwrap().progress >= 0.5;
        assert_eq!(outgoing, progress >= 0.5);
        let after = Cell::ordinary(cell(0).position, D::West, D::South);
        sim.apply_centerline_delta(change(Some(cell(0)), Some(after)), None)
            .unwrap();
        assert_eq!(sim.stats().removed, u64::from(outgoing));
        assert_eq!(sim.locate(item).is_err(), outgoing);
        sim.validate().unwrap();
    }
}

#[test]
fn repeated_local_edits_preserve_compensated_sub_ulp_motion() {
    let mut sim = Simulator::new(Config {
        speed: 1e-14,
        ..Config::default()
    })
    .unwrap();
    sim.rebuild_centerlines(&(0..4).map(cell).collect::<Vec<_>>(), &[])
        .unwrap();
    sim.seed_grid_items(&[(cell(0).position, 0.5 - 2e-14)])
        .unwrap();
    let item = sim.export().unwrap()[0].0;
    let before = sim.grid_point(item).unwrap();
    for _ in 0..800 {
        sim.step_centerline(None, None).unwrap();
        sim.apply_centerline_delta(change(Some(cell(2)), None), None)
            .unwrap();
        sim.apply_centerline_delta(change(None, Some(cell(2))), None)
            .unwrap();
    }
    let after = sim.grid_point(item).unwrap();
    assert!(after[0] > 0.5);
    assert!(
        (after[0] - before[0] - 800.0e-14 / 60.0).abs() < 2e-16,
        "{before:?} -> {after:?}"
    );
    sim.validate().unwrap();
}

#[test]
fn reserved_merge_failure_rolls_back_combined_edit_and_directional_junction_state() {
    let setup = || {
        let mut sim = Simulator::new(Config {
            dt: 0.25,
            ..Config::default()
        })
        .unwrap();
        let a = Coord { x: -1, y: 0 };
        let b = Coord { x: 0, y: -1 };
        let j = Coord { x: 0, y: 0 };
        sim.rebuild_centerlines(
            &[
                Cell::split(a, D::West, [D::East, D::South]),
                Cell::split(b, D::North, [D::South, D::East]),
                Cell::merge(j, [D::West, D::North], D::East),
                Cell::ordinary(Coord { x: 1, y: 0 }, D::West, D::East),
            ],
            &[],
        )
        .unwrap();
        let owner = |p| sim.locate_cell(sim.cell_at(p).unwrap().0).unwrap().0;
        let (first, second) =
            if sim.object(owner(a)).unwrap().key < sim.object(owner(b)).unwrap().key {
                (a, b)
            } else {
                (b, a)
            };
        sim.seed_grid_items(&[(first, 0.4), (second, 0.5)]).unwrap();
        sim
    };
    let mut sim = setup();
    let mut control = setup();
    let stats = sim.stats();
    let export = sim.export().unwrap();
    let j = sim.cell_at(Coord { x: 0, y: 0 }).unwrap().0;
    let state = sim.junction_state(j);
    let c = Cell::ordinary(Coord { x: 20, y: 20 }, D::West, D::East);
    let delta = change(None, Some(c));
    assert_eq!(
        sim.step_centerline(Some(delta.clone()), Some(Fault::AfterReservation))
            .unwrap_err(),
        Error::Injected
    );
    assert_eq!(sim.stats(), stats);
    assert_eq!(sim.export().unwrap(), export);
    assert_eq!(sim.junction_state(j), state);
    assert!(sim.cell_at(c.position).is_none());
    sim.validate().unwrap();
    let frame = sim.step_centerline(Some(delta.clone()), None).unwrap();
    // C-1 reserves the input already at J before candidate competition, so
    // the later input cannot replace it during this frame.
    assert_eq!(frame.planning.reservations, 1);
    assert_eq!(frame.planning.tentative_replacements, 0);
    control.step_centerline(Some(delta), None).unwrap();
    assert_eq!(sim.stats(), control.stats());
    assert_eq!(sim.export().unwrap(), control.export().unwrap());
    assert_eq!(sim.junction_state(j), control.junction_state(j));
}
