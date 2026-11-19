use rust_conveyor::grid::{Cell, Coord, Direction::*};
use rust_conveyor::simulation::{Config, Fault, JunctionMode, Simulator};
use rust_conveyor::{Error, ItemId};

fn p(x: i32, y: i32) -> Coord {
    Coord { x, y }
}
fn merge() -> Vec<Cell> {
    vec![
        Cell::ordinary(p(-1, 0), West, East),
        Cell::ordinary(p(0, -1), North, South),
        Cell::merge(p(0, 0), [West, North], East),
        Cell::ordinary(p(1, 0), West, East),
    ]
}
fn split() -> Vec<Cell> {
    vec![
        Cell::ordinary(p(-1, 0), West, East),
        Cell::split(p(0, 0), West, [East, South]),
        Cell::ordinary(p(1, 0), West, East),
        Cell::ordinary(p(0, 1), North, South),
    ]
}
fn sim(cells: &[Cell], mode: JunctionMode) -> Simulator {
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.set_junction_mode(mode);
    sim.rebuild_centerlines(cells, &[]).unwrap();
    sim
}

#[test]
fn junction_centers_are_shared_and_have_no_queue_object() {
    let s = sim(&merge(), JunctionMode::C1);
    assert_eq!(s.stats().objects, 3);
    let selected = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    let output = s.object(selected).unwrap();
    assert_eq!(output.input_count(), 2);
    assert_eq!(output.metric_length(), 1.5);
    assert_eq!(s.line_path(selected).unwrap()[0].point(0.0), [0.5, 0.5]);
    assert_eq!(
        s.locate_cell(s.cell_at(p(1, 0)).unwrap().0).unwrap(),
        (selected, 1)
    );
    let s = sim(&split(), JunctionMode::C1);
    let selected = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    assert_eq!(s.object(selected).unwrap().output_count(), 2);
    assert_eq!(
        s.line_path(selected).unwrap().last().unwrap().point(0.5),
        [0.5, 0.5]
    );
}

#[test]
fn side_merge_and_side_split_move_continuously_through_the_center() {
    for mode in [JunctionMode::C1, JunctionMode::C2] {
        for cells in [merge(), split()] {
            let mut s = sim(&cells, mode);
            let start = if cells[2].is_merge() {
                p(0, -1)
            } else {
                p(-1, 0)
            };
            let mut seeds = vec![(start, 0.75)];
            if cells[1].is_split() {
                seeds.extend([
                    (p(0, 0), 0.75),
                    (p(1, 0), 0.0),
                    (p(1, 0), 0.25),
                    (p(1, 0), 0.5),
                    (p(1, 0), 0.75),
                    (p(1, 0), 1.0),
                ]);
            }
            s.seed_grid_items(&seeds).unwrap();
            let mut previous = s.grid_point(ItemId(1)).unwrap();
            for _ in 0..100 {
                s.step(None, None).unwrap();
                let point = s.grid_point(ItemId(1)).unwrap();
                let travel = (point[0] - previous[0]).abs() + (point[1] - previous[1]).abs();
                assert!(
                    travel <= s.config().speed * s.config().dt + 1e-12,
                    "{mode:?} {previous:?} -> {point:?}"
                );
                previous = point;
            }
            s.validate().unwrap();
        }
    }
}

#[test]
fn only_reserved_merge_input_can_approach_inside_quarter_cell() {
    let mut s = sim(&merge(), JunctionMode::C1);
    s.seed_grid_items(&[(p(0, 0), 0.6), (p(0, 0), 0.35), (p(0, -1), 1.0)])
        .unwrap();
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    s.step(None, None).unwrap();
    assert_eq!(
        s.object(common).unwrap().node_reservation().unwrap().0,
        ItemId(2)
    );
    let ahead = s.grid_point(ItemId(1)).unwrap()[0] - 0.5;
    let behind = 0.5 - s.grid_point(ItemId(2)).unwrap()[0];
    assert!((ahead + behind - 0.25).abs() < 1e-12);
    for _ in 0..90 {
        s.step(None, None).unwrap();
        if s.object(common)
            .unwrap()
            .node_reservation()
            .is_some_and(|(id, _)| id == ItemId(2))
            && s.locate(ItemId(2)).unwrap().0 != common
        {
            let point = s.grid_point(ItemId(3)).unwrap();
            assert!(0.5 - point[1] >= 0.25 - 1e-12);
        }
    }
}

#[test]
fn c2_requires_extra_space_and_switching_preserves_positions() {
    let mut c1 = sim(&merge(), JunctionMode::C1);
    let mut c2 = sim(&merge(), JunctionMode::C2);
    for s in [&mut c1, &mut c2] {
        s.seed_grid_items(&[(p(0, 0), 0.85), (p(0, 0), 0.49)])
            .unwrap();
    }
    c1.step(None, None).unwrap();
    c2.step(None, None).unwrap();
    assert_ne!(
        c1.locate(ItemId(2)).unwrap().0,
        c2.locate(ItemId(2)).unwrap().0
    );
    let before = c1.export().unwrap();
    let stats = c1.stats();
    c1.set_junction_mode(JunctionMode::C2);
    assert_eq!(c1.export().unwrap(), before);
    assert_eq!(c1.stats(), stats);
    for _ in 0..200 {
        c1.step(None, None).unwrap();
    }
    c1.validate().unwrap();
}

#[test]
fn blocked_split_exit_does_not_lock_the_available_route() {
    for mode in [JunctionMode::C1, JunctionMode::C2] {
        let mut s = sim(&split(), mode);
        s.seed_grid_items(&[
            (p(-1, 0), 0.8),
            (p(0, 0), 0.75),
            (p(1, 0), 0.0),
            (p(1, 0), 0.25),
            (p(1, 0), 0.5),
            (p(1, 0), 0.75),
            (p(1, 0), 1.0),
        ])
        .unwrap();
        for _ in 0..180 {
            s.step(None, None).unwrap();
        }
        assert_eq!(
            s.grid_location(ItemId(1)).unwrap().position,
            p(0, 1),
            "{mode:?}, point {:?}, segments {:?}",
            s.grid_point(ItemId(1)),
            s.export()
        );
        s.validate().unwrap();
    }
}

#[test]
fn deleted_neighbor_arm_removes_its_items_without_requiring_source_history() {
    let mut s = sim(&merge(), JunctionMode::C1);
    s.seed_grid_items(&[(p(0, 0), 0.35), (p(1, 0), 0.25)])
        .unwrap();
    let mut cells = merge();
    cells.retain(|c| c.position != p(-1, 0));
    cells[1] = Cell::ordinary(p(0, 0), North, East);
    let survivor = s.grid_point(ItemId(2)).unwrap();
    s.rebuild_centerlines(&cells, &[]).unwrap();
    assert_eq!(s.stats().removed, 1);
    assert_eq!(s.grid_point(ItemId(2)).unwrap(), survivor);
    assert_eq!(s.locate(ItemId(1)), Err(Error::InvalidItem));
    s.validate().unwrap();
}

#[test]
fn center_reservations_roll_back_with_a_failed_frame() {
    let mut s = sim(&merge(), JunctionMode::C2);
    s.seed_grid_items(&[(p(-1, 0), 0.9), (p(0, -1), 0.9)])
        .unwrap();
    let before = s.export().unwrap();
    let stats = s.stats();
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    for fault in [
        Fault::AfterPlan,
        Fault::AfterMotion(1),
        Fault::AfterCommit,
        Fault::FinalCheck,
    ] {
        assert_eq!(s.step(None, Some(fault)).unwrap_err(), Error::Injected);
        assert_eq!(s.object(common).unwrap().node_reservation(), None);
        assert_eq!(s.export().unwrap(), before);
        assert_eq!(s.stats(), stats);
        s.validate().unwrap();
    }
}

#[test]
fn seeds_reject_short_merge_seams_atomically_without_a_tolerance_allowance() {
    for seeds in [
        vec![(p(0, 0), 0.5), (p(0, 0), 0.49)],
        vec![
            (p(0, 0), f64::from_bits(0.25f64.to_bits() + 1)),
            (p(0, 0), 0.5),
        ],
    ] {
        let mut s = sim(&merge(), JunctionMode::C1);
        let before = s.export().unwrap();
        let stats = s.stats();
        assert_eq!(s.seed_grid_items(&seeds), Err(Error::InsufficientSpace));
        assert_eq!(s.export().unwrap(), before);
        assert_eq!(s.stats(), stats);
        s.seed_grid_items(&[(p(0, 0), 0.25), (p(0, 0), 0.5)])
            .unwrap();
        assert!(s.locate(ItemId(1)).is_ok());
        s.validate().unwrap();
    }
    let mut s = sim(&merge(), JunctionMode::C1);
    assert_eq!(
        s.seed_grid_items(&[(p(0, 0), 0.49), (p(0, -1), 1.3)]),
        Err(Error::InvalidCell)
    );
}

#[test]
fn half_cell_boundaries_keep_compensated_positions_through_rebuilds() {
    let cells = merge();
    let mut s = Simulator::new(Config {
        speed: 1e-14,
        ..Config::default()
    })
    .unwrap();
    s.rebuild_centerlines(&cells, &[]).unwrap();
    s.seed_grid_items(&[(p(0, 0), 0.5 - 2e-14)]).unwrap();
    let before = s.grid_point(ItemId(1)).unwrap();
    for _ in 0..800 {
        s.step(None, None).unwrap();
        s.rebuild_centerlines(&cells, &[]).unwrap();
    }
    let after = s.grid_point(ItemId(1)).unwrap();
    assert!(after[0] > 0.5, "{before:?} -> {after:?}");
    assert!((after[0] - before[0] - 800.0e-14 / 60.0).abs() < 2e-16);
    s.validate().unwrap();
}

#[test]
fn three_merge_inputs_have_only_one_inner_approach() {
    let cells = [
        Cell::ordinary(p(-1, 0), West, East),
        Cell::ordinary(p(0, -1), North, South),
        Cell::ordinary(p(0, 1), South, North),
        Cell::merge3(p(0, 0), [West, North, South], East),
        Cell::ordinary(p(1, 0), West, East),
    ];
    for mode in [JunctionMode::C1, JunctionMode::C2] {
        let mut s = sim(&cells, mode);
        s.seed_grid_items(&[
            (p(0, 0), 0.85),
            (p(0, 0), 0.25),
            (p(0, -1), 1.0),
            (p(0, 1), 1.0),
        ])
        .unwrap();
        let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
        for _ in 0..180 {
            s.step(None, None).unwrap();
            let o = s.object(common).unwrap();
            let inside = o
                .inputs
                .iter()
                .filter_map(|i| i.source())
                .filter(|(id, _)| {
                    let q = &s.object(*id).unwrap().queue;
                    !q.is_empty() && q.at(0).unwrap().1 < 0.25
                })
                .count();
            assert!(inside <= 1, "{mode:?} has {inside} inputs inside J");
            s.validate().unwrap();
        }
    }
}

#[test]
fn maximum_frame_travel_stays_valid_across_half_cell_segments() {
    for mode in [JunctionMode::C1, JunctionMode::C2] {
        let mut s = Simulator::new(Config {
            dt: 0.25,
            ..Config::default()
        })
        .unwrap();
        s.set_junction_mode(mode);
        s.rebuild_centerlines(&merge(), &[p(-2, 0), p(0, -2), p(2, 0)])
            .unwrap();
        for _ in 0..180 {
            s.step(None, None).unwrap();
            s.validate().unwrap();
        }
        assert!(s.stats().consumed > 20, "{mode:?}: {:?}", s.stats());
    }
}

#[test]
fn shared_merge_split_segment_keeps_both_end_reservations_independent() {
    let cells = [
        Cell::ordinary(p(-1, 0), West, East),
        Cell::ordinary(p(0, -1), North, South),
        Cell::merge(p(0, 0), [West, North], East),
        Cell::split(p(1, 0), West, [East, South]),
        Cell::ordinary(p(2, 0), West, East),
        Cell::ordinary(p(1, 1), North, South),
    ];
    let mut s = Simulator::new(Config::default()).unwrap();
    s.set_junction_mode(JunctionMode::C2);
    s.rebuild_centerlines(&cells, &[p(-2, 0), p(0, -2), p(3, 0), p(1, 2)])
        .unwrap();
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    assert_eq!(
        common,
        s.locate_cell(s.cell_at(p(1, 0)).unwrap().0).unwrap().0
    );
    assert_eq!(s.locate_cell(s.cell_at(p(1, 0)).unwrap().0).unwrap().1, 1);
    assert_eq!(s.object(common).unwrap().metric_length(), 1.0);
    let mut simultaneous = false;
    for _ in 0..600 {
        s.step(None, None).unwrap();
        s.validate().unwrap();
        let o = s.object(common).unwrap();
        if let (Some(input), Some(output)) = (o.node_reservation(), o.output_reservation()) {
            assert_ne!(input.0, output.0);
            let before = s.export().unwrap();
            let stats = s.stats();
            assert_eq!(
                s.step(None, Some(Fault::AfterCommit)).unwrap_err(),
                Error::Injected
            );
            let o = s.object(common).unwrap();
            assert_eq!(o.node_reservation(), Some(input));
            assert_eq!(o.output_reservation(), Some(output));
            assert_eq!(s.export().unwrap(), before);
            assert_eq!(s.stats(), stats);
            simultaneous = true;
            break;
        }
    }
    assert!(simultaneous);
}

#[test]
fn deleting_another_split_arm_remaps_the_surviving_reservation_slot() {
    let mut cells = vec![
        Cell::ordinary(p(-1, 0), West, East),
        Cell::split3(p(0, 0), West, [East, North, South]),
        Cell::ordinary(p(1, 0), West, East),
        Cell::ordinary(p(0, -1), South, North),
        Cell::ordinary(p(0, 1), North, South),
    ];
    let mut s = Simulator::new(Config::default()).unwrap();
    s.set_junction_mode(JunctionMode::C2);
    s.rebuild_centerlines(&cells, &[p(-2, 0), p(2, 0), p(0, -2), p(0, 2)])
        .unwrap();
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    let mut held = None;
    for _ in 0..600 {
        s.step(None, None).unwrap();
        if let Some((item, 2)) = s.object(common).unwrap().output_reservation() {
            held = Some(item);
            break;
        }
    }
    let item = held.expect("third output gets a reservation");
    let point = s.grid_point(item).unwrap();
    cells.retain(|c| c.position != p(0, -1));
    cells[1] = Cell::split(p(0, 0), West, [East, South]);
    s.rebuild_centerlines(&cells, &[p(-2, 0), p(2, 0), p(0, 2)])
        .unwrap();
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    assert_eq!(s.grid_point(item).unwrap(), point);
    assert_eq!(
        s.object(common).unwrap().output_reservation(),
        Some((item, 1))
    );
    for _ in 0..120 {
        s.step(None, None).unwrap();
        s.validate().unwrap();
    }
}

fn saturated_merge(inputs: usize, dt: f64) -> (Simulator, rust_conveyor::SegmentId) {
    let mut cells = merge();
    if inputs == 3 {
        cells[2] = Cell::merge3(p(0, 0), [West, North, South], East);
        cells.push(Cell::ordinary(p(0, 1), South, North));
    }
    let mut s = Simulator::new(Config {
        dt,
        ..Config::default()
    })
    .unwrap();
    let mut sources = vec![p(-2, 0), p(0, -2), p(2, 0)];
    if inputs == 3 {
        sources.push(p(0, 2));
    }
    s.rebuild_centerlines(&cells, &sources).unwrap();
    s.capture_diagnostics(true);
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    (s, common)
}

#[test]
fn saturated_equal_priority_merges_rotate_without_losing_c1_capacity() {
    for inputs in [2, 3] {
        for dt in [1.0 / 60.0, 0.017, 0.25] {
            let (mut s, common) = saturated_merge(inputs, dt);
            let mut slots = Vec::new();
            let mut times = Vec::new();
            for _ in 0..(30.0 / dt) as usize {
                let frame = s.step(None, None).unwrap();
                for r in frame.reservations {
                    if let rust_conveyor::ports::Output::Downstream { segment, input } = r.target
                        && segment == common
                        && s.time() > 10.0
                    {
                        slots.push(input);
                        times.push(s.time() - dt + r.time);
                    }
                }
                s.validate().unwrap();
            }
            assert!(slots.len() >= 78, "{inputs} inputs, dt={dt}: {slots:?}");
            for pair in slots.windows(2) {
                assert_eq!(pair[1], (pair[0] + 1) % inputs, "dt={dt}: {slots:?}");
            }
            for pair in times.windows(2) {
                assert!(
                    (pair[1] - pair[0] - 0.25).abs() < 1e-11,
                    "dt={dt}: {times:?}"
                );
            }
        }
    }
}

#[test]
fn higher_priority_wins_and_equal_high_priorities_rotate() {
    let (mut s, common) = saturated_merge(3, 0.017);
    s.set_merge_priorities(common, &[0, 7, 7]).unwrap();
    let mut slots = Vec::new();
    for _ in 0..1800 {
        let frame = s.step(None, None).unwrap();
        for r in frame.reservations {
            if let rust_conveyor::ports::Output::Downstream { segment, input } = r.target
                && segment == common
                && s.time() > 10.0
            {
                slots.push(input);
            }
        }
        s.validate().unwrap();
    }
    assert!(slots.len() >= 80);
    assert!(slots.iter().all(|&slot| slot == 1 || slot == 2));
    assert!(slots.windows(2).all(|pair| pair[0] != pair[1]));
    s.set_merge_priorities(common, &[0, 0, 0]).unwrap();
    assert!(s.object(common).unwrap().merge_priorities().is_empty());
}

#[test]
fn empty_high_priority_entrance_does_not_block_and_edits_remap_by_direction() {
    let (mut s, common) = saturated_merge(3, 0.017);
    s.set_merge_priorities(common, &[2, 9, 2]).unwrap();
    let mut cells = merge();
    cells[2] = Cell::merge3(p(0, 0), [West, South, North], East);
    cells.push(Cell::ordinary(p(0, 1), South, North));
    s.rebuild_centerlines(&cells, &[p(-2, 0), p(2, 0), p(0, 2)])
        .unwrap();
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    assert_eq!(s.object(common).unwrap().merge_priorities(), &[2, 2, 9]);
    let mut slots = Vec::new();
    for _ in 0..1800 {
        let frame = s.step(None, None).unwrap();
        for r in frame.reservations {
            if let rust_conveyor::ports::Output::Downstream { segment, input } = r.target
                && segment == common
                && s.time() > 10.0
            {
                slots.push(input);
            }
        }
        s.validate().unwrap();
    }
    assert!(slots.len() >= 80);
    assert!(slots.iter().all(|&slot| slot < 2));
    assert!(slots.windows(2).all(|pair| pair[0] != pair[1]));
    let before = s.export().unwrap();
    assert_eq!(
        s.set_merge_priorities(common, &[1]),
        Err(Error::InvalidConfig)
    );
    assert_eq!(s.object(common).unwrap().merge_priorities(), &[2, 2, 9]);
    assert_eq!(s.export().unwrap(), before);
    cells.retain(|c| c.position != p(0, -1));
    cells[1] = Cell::merge(p(0, 0), [South, West], East);
    s.rebuild_centerlines(&cells, &[p(-2, 0), p(2, 0), p(0, 2)])
        .unwrap();
    let common = s.locate_cell(s.cell_at(p(0, 0)).unwrap().0).unwrap().0;
    assert_eq!(s.object(common).unwrap().merge_priorities(), &[2, 2]);
}

#[test]
fn c1_handoff_rolls_back_after_motion_and_commit() {
    let (mut s, common) = saturated_merge(3, 0.017);
    s.set_merge_priorities(common, &[3, 3, 3]).unwrap();
    for _ in 0..1200 {
        let before = s.export().unwrap();
        let stats = s.stats();
        let hold = s.object(common).unwrap().node_reservation();
        let cursor = s.object(common).unwrap().priority;
        let frame = s.step(None, None).unwrap();
        if frame.reservations.iter().any(|r| {
            matches!(r.target, rust_conveyor::ports::Output::Downstream { segment, .. } if segment == common)
        }) {
            // A separate identical replay permits fault injection at that
            // crossing frame without modifying the successful simulator.
            let (mut replay, replay_common) = saturated_merge(3, 0.017);
            replay.set_merge_priorities(replay_common, &[3, 3, 3]).unwrap();
            for _ in 0..stats.frame { replay.step(None, None).unwrap(); }
            for fault in [Fault::AfterMotion(1), Fault::AfterCommit, Fault::FinalCheck] {
                assert_eq!(replay.step(None, Some(fault)).unwrap_err(), Error::Injected);
                assert_eq!(replay.export().unwrap(), before);
                assert_eq!(replay.stats(), stats);
                assert_eq!(replay.object(common).unwrap().node_reservation(), hold);
                assert_eq!(replay.object(common).unwrap().priority, cursor);
                assert_eq!(replay.object(common).unwrap().merge_priorities(), &[3, 3, 3]);
                replay.validate().unwrap();
            }
            replay.step(None, None).unwrap();
            assert_eq!(replay.export().unwrap(), s.export().unwrap());
            return;
        }
    }
    panic!("no merge crossing observed");
}
