use rust_conveyor::grid::{Cell, Coord, Direction::*, GridEdit};
use rust_conveyor::ports::{EntryPolicy, ExitPolicy, Input, Output};
use rust_conveyor::simulation::{Config, Fault, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{Error, LogicalKey, SegmentId};

fn world() -> Simulator {
    let mut s = Simulator::new(Config {
        dt: 0.25,
        ..Config::default()
    })
    .unwrap();
    s.capture_diagnostics(true);
    s
}
fn split(s: &mut Simulator, key: u128, items: &[f64]) -> SegmentId {
    let id = s.add_segment_with_key(LogicalKey(key), 3, items).unwrap();
    s.set_policies(id, EntryPolicy::Single, ExitPolicy::Split3)
        .unwrap();
    id
}
fn merge(s: &mut Simulator, key: u128) -> SegmentId {
    let id = s.add_segment_with_key(LogicalKey(key), 3, &[]).unwrap();
    s.set_policies(id, EntryPolicy::Merge3, ExitPolicy::Single)
        .unwrap();
    id
}

#[test]
fn three_outputs_rotate_per_item_with_one_shared_quota_and_rollback() {
    let mut s = world();
    let id = split(
        &mut s,
        1,
        &[0.0, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25],
    );
    for slot in 0..3 {
        s.set_port_output(
            id,
            slot,
            Output::Consumer {
                enabled: true,
                quota: 64,
            },
        )
        .unwrap();
    }
    for i in 0..9 {
        let before = s.export().unwrap();
        let stats = s.stats();
        assert_eq!(
            s.step(None, Some(Fault::AfterCommit)).unwrap_err(),
            Error::Injected
        );
        assert_eq!(s.export().unwrap(), before);
        assert_eq!(s.stats(), stats);
        assert_eq!(s.object(id).unwrap().output_priority, i % 3);
        let f = s.step(None, None).unwrap();
        assert_eq!(f.reservations_from(id).count(), 1);
        assert_eq!(
            f.reservations_from(id).next().unwrap().output_slot,
            Some(i % 3)
        );
        assert_eq!(s.stats().consumed, i as u64 + 1);
        assert_eq!(s.object(id).unwrap().output_priority, (i + 1) % 3);
        s.validate().unwrap();
    }
}

#[test]
fn blocked_outputs_leave_the_third_route_available_and_all_blocked_preserves_cursor() {
    let mut s = world();
    let id = split(&mut s, 1, &[0.0, 0.25]);
    s.set_port_output(
        id,
        0,
        Output::Consumer {
            enabled: false,
            quota: 1,
        },
    )
    .unwrap();
    s.set_port_output(
        id,
        2,
        Output::Consumer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    let f = s.step(None, None).unwrap();
    assert_eq!(f.reservations_from(id).next().unwrap().output_slot, Some(2));
    assert_eq!(s.object(id).unwrap().output_priority, 0);
    s.set_port_output(id, 2, Output::Free).unwrap();
    let f = s.step(None, None).unwrap();
    assert_eq!(f.reservations_from(id).count(), 0);
    assert_eq!(s.object(id).unwrap().output_priority, 0);
    assert_eq!(s.object(id).unwrap().queue.len(), 1);
    s.validate().unwrap();
}

#[test]
fn three_sources_and_targets_use_third_attempt_without_duplicate_reservations() {
    for reverse in [false, true] {
        let mut s = world();
        let mut sources = [SegmentId(0); 3];
        let mut targets = [SegmentId(0); 3];
        for i in if reverse { [2, 1, 0] } else { [0, 1, 2] } {
            sources[i] = split(&mut s, i as u128 + 1, &[0.0]);
            targets[i] = merge(&mut s, i as u128 + 10);
        }
        for (input, &source) in sources.iter().enumerate() {
            for (outlet, &target) in targets.iter().enumerate() {
                s.link_ports(source, outlet, target, input).unwrap();
            }
        }
        let before = s.export().unwrap();
        assert_eq!(
            s.step(None, Some(Fault::AfterRequest)).unwrap_err(),
            Error::Injected
        );
        assert_eq!(s.export().unwrap(), before);
        let f = s.step(None, None).unwrap();
        assert_eq!(f.planning.candidates, 9);
        assert_eq!(f.planning.requests, 6);
        assert_eq!(f.planning.rejections, 3);
        assert_eq!(f.planning.reservations, 3);
        for i in 0..3 {
            let r = f.reservations_from(sources[i]).next().unwrap();
            assert_eq!(r.attempt, i + 1);
            assert_eq!(
                r.target,
                Output::Downstream {
                    segment: targets[i],
                    input: i
                }
            );
            assert_eq!(s.locate(r.item.unwrap()).unwrap(), (targets[i], 0.25));
            assert_eq!(f.reservations_into(targets[i]).count(), 1);
            assert_eq!(s.object(targets[i]).unwrap().priority, (i + 1) % 3);
        }
        s.validate().unwrap();
    }
}

#[test]
fn three_input_producers_rotate_and_compete_with_an_upstream_without_allocating_losers() {
    let mut s = world();
    let id = merge(&mut s, 10);
    for slot in 0..3 {
        s.set_input(
            id,
            slot,
            Input::Producer {
                enabled: true,
                quota: 64,
            },
        )
        .unwrap();
    }
    for i in 0..9 {
        let f = s.step(None, None).unwrap();
        let r = f.reservations_into(id).next().unwrap();
        assert_eq!(r.item, None);
        assert_eq!(
            r.target,
            Output::Downstream {
                segment: id,
                input: i % 3
            }
        );
        assert_eq!(s.stats().produced, i as u64 + 1);
        assert_eq!(s.object(id).unwrap().priority, (i + 1) % 3);
    }
    s.validate().unwrap();

    let mut s = world();
    let source = s.add_segment_with_key(LogicalKey(1), 1, &[0.25]).unwrap();
    let id = merge(&mut s, 10);
    s.set_input(
        id,
        0,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    s.set_input(
        id,
        1,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    s.link_ports(source, 0, id, 2).unwrap();
    // The upstream waits at the outlet, but the shared entrance only opens
    // at frame end. Safe-time ties rotate through producers 0/1 and inlet 2.
    for next_priority in [1, 2, 0] {
        let f = s.step(None, None).unwrap();
        assert_eq!(f.reservations_into(id).count(), 1);
        assert_eq!(s.object(id).unwrap().priority, next_priority);
    }
    assert_eq!(s.stats().produced, 2);
    assert_eq!(s.stats().transferred, 1);
    s.validate().unwrap();
}

#[test]
fn occupied_third_slots_prevent_policy_shrink_and_link_failure_restores_both_ends() {
    let mut s = world();
    let source = split(&mut s, 1, &[]);
    let target = merge(&mut s, 10);
    let edit = Edit::LinkPorts {
        upstream: source,
        output: 2,
        downstream: target,
        input: 2,
    };
    assert_eq!(
        s.step(Some(edit), Some(Fault::AfterEdit)).unwrap_err(),
        Error::Injected
    );
    assert_eq!(
        s.object(source).unwrap().output_at(2).unwrap(),
        Output::Free
    );
    assert_eq!(s.object(target).unwrap().inputs[2], Input::Free);
    s.step(Some(edit), None).unwrap();
    assert_eq!(
        s.set_policies(source, EntryPolicy::Single, ExitPolicy::Split)
            .unwrap_err(),
        Error::OccupiedEndpoint
    );
    assert_eq!(
        s.set_policies(target, EntryPolicy::Merge, ExitPolicy::Single)
            .unwrap_err(),
        Error::OccupiedEndpoint
    );
    s.step(
        Some(Edit::UnlinkPort {
            upstream: source,
            output: 2,
        }),
        None,
    )
    .unwrap();
    s.set_policies(source, EntryPolicy::Single, ExitPolicy::Split)
        .unwrap();
    s.set_policies(target, EntryPolicy::Merge, ExitPolicy::Single)
        .unwrap();
    assert_eq!(
        s.object(source).unwrap().output_at(2).unwrap_err(),
        Error::UnsupportedObject
    );
    s.validate().unwrap();
}

#[test]
fn grid_three_ports_obey_four_sides_and_delete_restore_all_three_neighbors() {
    let mut s = world();
    let target = s
        .add_grid_path(
            LogicalKey(10),
            &[
                Cell::merge3(Coord { x: 0, y: 0 }, [West, North, South], East),
                Cell::ordinary(Coord { x: 1, y: 0 }, West, East),
                Cell::split3(Coord { x: 2, y: 0 }, West, [East, North, South]),
            ],
        )
        .unwrap();
    let feeds = [
        Cell::ordinary(Coord { x: -1, y: 0 }, West, East),
        Cell::ordinary(Coord { x: 0, y: -1 }, North, South),
        Cell::ordinary(Coord { x: 0, y: 1 }, South, North),
    ];
    let outlets = [
        Cell::ordinary(Coord { x: 3, y: 0 }, West, East),
        Cell::ordinary(Coord { x: 2, y: -1 }, South, North),
        Cell::ordinary(Coord { x: 2, y: 1 }, North, South),
    ];
    let mut sources = Vec::new();
    for slot in 0..3 {
        let source = s
            .add_grid_path(LogicalKey(slot as u128 + 1), &[feeds[slot]])
            .unwrap();
        let down = s
            .add_grid_path(LogicalKey(slot as u128 + 20), &[outlets[slot]])
            .unwrap();
        s.link_ports(source, 0, target, slot).unwrap();
        s.link_ports(target, slot, down, 0).unwrap();
        sources.push(source);
    }
    assert_eq!(s.object(target).unwrap().input_count(), 3);
    assert_eq!(s.object(target).unwrap().output_count(), 3);
    let cell = s.cell_at(Coord { x: 0, y: 0 }).unwrap().0;
    let old = *s.cell_at(Coord { x: 0, y: 0 }).unwrap().1;
    let shrink = GridEdit::Replace {
        cell,
        device: Cell::merge(old.position, [West, North], East),
    };
    assert_eq!(
        s.step_grid(shrink, None).unwrap_err(),
        Error::OccupiedEndpoint
    );
    assert_eq!(
        s.step_grid(GridEdit::DeleteCell { cell }, Some(Fault::AfterCommit))
            .unwrap_err(),
        Error::Injected
    );
    assert_eq!(s.locate_cell(cell).unwrap(), (target, 0));
    for source in &sources {
        assert_ne!(s.object(*source).unwrap().output, Output::Free);
    }
    s.validate().unwrap();
    let f = s.step_grid(GridEdit::DeleteCell { cell }, None).unwrap();
    assert!(f.topology_neighbors <= 9);
    for source in sources {
        assert_eq!(s.object(source).unwrap().output, Output::Free);
    }
    s.validate().unwrap();

    for device in [
        Cell::merge3(Coord { x: 20, y: 0 }, [West, North, East], East),
        Cell {
            position: Coord { x: 20, y: 0 },
            inputs: [Some(West), None, Some(North)],
            outputs: [Some(East), None, None],
        },
        Cell {
            position: Coord { x: 20, y: 0 },
            inputs: [Some(West), Some(North), None],
            outputs: [Some(East), Some(South), None],
        },
    ] {
        assert_eq!(
            s.step_grid(
                GridEdit::Create {
                    key: LogicalKey(100),
                    cells: vec![device]
                },
                None
            )
            .unwrap_err(),
            Error::InvalidCell
        );
    }
}

#[test]
fn editing_internal_three_port_devices_preserves_path_ids_and_item_positions() {
    let mut s = Simulator::new(Config {
        speed: 0.0,
        ..Config::default()
    })
    .unwrap();
    let cells: Vec<_> = (0..8)
        .map(|x| Cell::ordinary(Coord { x, y: 0 }, West, East))
        .collect();
    let id = s.add_grid_path(LogicalKey(1), &cells).unwrap();
    let f = s
        .step_grid(
            GridEdit::Insert {
                segment: id,
                position: 4.5,
            },
            None,
        )
        .unwrap();
    let EditResult::Inserted { item, .. } = f.edit.unwrap() else {
        panic!()
    };
    let split_cell = s.cell_at(Coord { x: 5, y: 0 }).unwrap().0;
    let merge_cell = s.cell_at(Coord { x: 2, y: 0 }).unwrap().0;
    for (cell, device) in [
        (
            split_cell,
            Cell::split3(Coord { x: 5, y: 0 }, West, [East, North, South]),
        ),
        (
            merge_cell,
            Cell::merge3(Coord { x: 2, y: 0 }, [West, North, South], East),
        ),
    ] {
        let before = s.export().unwrap();
        assert_eq!(
            s.step_grid(GridEdit::Replace { cell, device }, Some(Fault::AfterCommit))
                .unwrap_err(),
            Error::Injected
        );
        assert_eq!(s.export().unwrap(), before);
        s.step_grid(GridEdit::Replace { cell, device }, None)
            .unwrap();
    }
    let shared = s.locate_cell(merge_cell).unwrap().0;
    assert_eq!(s.locate_cell(split_cell).unwrap().0, shared);
    assert_eq!(s.object(shared).unwrap().length(), 4);
    assert_eq!(s.object(shared).unwrap().entry, EntryPolicy::Merge3);
    assert_eq!(s.object(shared).unwrap().exit, ExitPolicy::Split3);
    assert_eq!(
        s.grid_location(item).unwrap().position,
        Coord { x: 4, y: 0 }
    );
    assert_eq!(s.grid_location(item).unwrap().progress, 0.5);
    s.validate().unwrap();
}
