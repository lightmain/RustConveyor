use rust_conveyor::grid::{Cell, CellId, Coord, Direction::*, GridEdit};
use rust_conveyor::ports::{EntryPolicy, ExitPolicy, Input, Output};
use rust_conveyor::simulation::{Config, Fault, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{Error, ItemId, LogicalKey, SegmentId};

fn stopped() -> Simulator {
    Simulator::new(Config {
        speed: 0.0,
        ..Config::default()
    })
    .unwrap()
}
fn create(s: &mut Simulator, key: u128, cells: Vec<Cell>) -> SegmentId {
    let f = s
        .step_grid(
            GridEdit::Create {
                key: LogicalKey(key),
                cells,
            },
            None,
        )
        .unwrap();
    let EditResult::Created(id) = f.edit.unwrap() else {
        panic!()
    };
    id
}
fn straight(n: usize) -> Vec<Cell> {
    (0..n)
        .map(|x| Cell::ordinary(Coord { x: x as i32, y: 0 }, West, East))
        .collect()
}
fn insert(s: &mut Simulator, segment: SegmentId, position: f64) -> ItemId {
    let f = s
        .step_grid(GridEdit::Insert { segment, position }, None)
        .unwrap();
    let EditResult::Inserted { item, .. } = f.edit.unwrap() else {
        panic!()
    };
    item
}

#[test]
fn turns_use_unit_path_length_and_boundary_item_stays_in_source() {
    let mut s = stopped();
    let id = create(
        &mut s,
        1,
        vec![
            Cell::ordinary(Coord { x: 0, y: 0 }, West, East),
            Cell::ordinary(Coord { x: 1, y: 0 }, West, South),
            Cell::ordinary(Coord { x: 1, y: 1 }, North, East),
        ],
    );
    for (position, expected, progress) in [
        (0.0, Coord { x: 0, y: 0 }, 0.0),
        (1.0, Coord { x: 1, y: 0 }, 0.0),
        (2.5, Coord { x: 1, y: 1 }, 0.5),
        (3.0, Coord { x: 1, y: 1 }, 1.0),
    ] {
        let item = insert(&mut s, id, position);
        let location = s.grid_location(item).unwrap();
        assert_eq!(location.position, expected);
        assert_eq!(location.progress, progress);
        assert_eq!(s.locate(item).unwrap(), (id, position));
    }
    assert_eq!(s.stats().blocks, 3);
    let f = s.step(None, None).unwrap();
    assert_eq!(f.geometry.read_nodes, 0);
    assert_eq!(f.geometry.visited_nodes, 0);
    s.validate().unwrap();
}

#[test]
fn occupied_disconnected_and_conflicting_cells_are_rejected_atomically() {
    let mut s = stopped();
    create(&mut s, 1, straight(2));
    let before = s.stats();
    for cells in [
        straight(1),
        vec![Cell::ordinary(Coord { x: 5, y: 5 }, West, West)],
        vec![
            Cell::ordinary(Coord { x: 5, y: 5 }, West, East),
            Cell::ordinary(Coord { x: 7, y: 5 }, West, East),
        ],
    ] {
        assert!(
            s.step_grid(
                GridEdit::Create {
                    key: LogicalKey(2),
                    cells
                },
                None
            )
            .is_err()
        );
        assert_eq!(s.stats(), before);
        s.validate().unwrap();
    }
    let cells = vec![Cell::ordinary(Coord { x: 4, y: 0 }, West, East)];
    assert_eq!(
        s.step_grid(
            GridEdit::Create {
                key: LogicalKey(2),
                cells: cells.clone()
            },
            Some(Fault::AfterCommit)
        )
        .unwrap_err(),
        Error::Injected
    );
    assert!(s.cell_at(Coord { x: 4, y: 0 }).is_none());
    assert_eq!(s.locate_cell(CellId(3)).unwrap_err(), Error::InvalidCell);
    let id = create(&mut s, 2, cells);
    assert_eq!(s.cell_at(Coord { x: 4, y: 0 }).unwrap().0, CellId(3));
    assert_eq!(s.locate_cell(CellId(3)).unwrap(), (id, 0));
    s.validate().unwrap();
}

#[test]
fn long_path_split_join_preserves_stable_cell_ids_with_bounded_seam_work() {
    let mut s = stopped();
    let old = create(&mut s, 1, straight(8192));
    let item = insert(&mut s, old, 4096.0);
    let f = s
        .step(
            Some(Edit::Cut {
                segment: old,
                at: 4096.0,
            }),
            None,
        )
        .unwrap();
    let EditResult::Cut {
        upstream,
        downstream,
    } = f.edit.unwrap()
    else {
        panic!()
    };
    assert!(f.geometry.moved_items <= 256);
    assert!(f.geometry.visited_nodes < 512);
    for (cell, expected) in [
        (CellId(1), (upstream, 0)),
        (CellId(4096), (upstream, 4095)),
        (CellId(4097), (downstream, 0)),
        (CellId(8192), (downstream, 4095)),
    ] {
        assert_eq!(s.locate_cell(cell).unwrap(), expected);
    }
    assert_eq!(s.locate(item).unwrap(), (downstream, 0.0));
    let before = s.export().unwrap();
    assert_eq!(
        s.step(
            Some(Edit::Connect {
                upstream,
                downstream
            }),
            Some(Fault::AfterEdit)
        )
        .unwrap_err(),
        Error::Injected
    );
    assert_eq!(s.export().unwrap(), before);
    assert_eq!(s.locate_cell(CellId(4097)).unwrap(), (downstream, 0));
    s.validate().unwrap();
    let f = s
        .step(
            Some(Edit::Connect {
                upstream,
                downstream,
            }),
            None,
        )
        .unwrap();
    let EditResult::Connected(joined) = f.edit.unwrap() else {
        panic!()
    };
    assert!(f.geometry.moved_items <= 256);
    assert!(f.geometry.visited_nodes < 512);
    assert_eq!(s.locate_cell(CellId(8192)).unwrap(), (joined, 8191));
    assert_eq!(s.locate(item).unwrap(), (joined, 4096.0));
    s.validate().unwrap();
}

#[test]
fn merge_and_split_share_one_path_and_directions_control_links() {
    let mut s = stopped();
    let id = create(
        &mut s,
        1,
        vec![
            Cell::merge(Coord { x: 0, y: 0 }, [West, North], East),
            Cell::split(Coord { x: 1, y: 0 }, West, [East, South]),
        ],
    );
    assert_eq!(s.object(id).unwrap().length(), 2);
    assert_eq!(s.object(id).unwrap().entry, EntryPolicy::Merge);
    assert_eq!(s.object(id).unwrap().exit, ExitPolicy::Split);
    let side = create(
        &mut s,
        2,
        vec![Cell::ordinary(Coord { x: 1, y: 1 }, North, South)],
    );
    assert_eq!(
        s.link_ports(id, 0, side, 0).unwrap_err(),
        Error::InvalidCell
    );
    s.link_ports(id, 1, side, 0).unwrap();
    assert_eq!(
        s.set_policies(id, EntryPolicy::Single, ExitPolicy::Split)
            .unwrap_err(),
        Error::InvalidCell
    );
    assert_eq!(
        s.step(
            Some(Edit::Connect {
                upstream: id,
                downstream: side
            }),
            None
        )
        .unwrap_err(),
        Error::UnsupportedObject
    );
    s.validate().unwrap();
}

#[test]
fn insertion_preserves_neighbors_and_clear_delete_restore_all_identities() {
    let mut s = stopped();
    let id = create(&mut s, 1, straight(3));
    let a = insert(&mut s, id, 2.0);
    let b = insert(&mut s, id, 0.5);
    let middle = insert(&mut s, id, 1.25);
    let before = s.export().unwrap();
    assert_eq!(
        s.step_grid(
            GridEdit::Insert {
                segment: id,
                position: 1.125
            },
            None
        )
        .unwrap_err(),
        Error::InsufficientSpace
    );
    assert_eq!(s.export().unwrap(), before);
    for edit in [
        GridEdit::Clear { segment: id },
        GridEdit::Delete { segment: id },
    ] {
        assert_eq!(
            s.step_grid(edit, Some(Fault::AfterCommit)).unwrap_err(),
            Error::Injected
        );
        assert_eq!(s.export().unwrap(), before);
        assert_eq!(s.locate_cell(CellId(2)).unwrap(), (id, 1));
        s.validate().unwrap();
    }
    s.step_grid(GridEdit::Clear { segment: id }, None).unwrap();
    for item in [a, b, middle] {
        assert_eq!(s.locate(item).unwrap_err(), Error::InvalidItem);
    }
    assert_eq!(s.stats().removed, 3);
    s.set_output(
        id,
        Output::Consumer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    s.step_grid(GridEdit::Delete { segment: id }, None).unwrap();
    assert!(s.cell_at(Coord { x: 1, y: 0 }).is_none());
    assert_eq!(s.locate_cell(CellId(2)).unwrap_err(), Error::InvalidCell);
    assert_eq!(s.stats().objects, 0);
    s.validate().unwrap();
}

#[test]
fn deleting_one_cell_preserves_neighbor_positions_and_rolls_back_all_cuts() {
    let mut s = stopped();
    let old = s.add_grid_path(LogicalKey(1), &straight(8192)).unwrap();
    let before_cell = insert(&mut s, old, 4000.5);
    let inside = insert(&mut s, old, 4096.5);
    let after_cell = insert(&mut s, old, 5000.5);
    let before = s.export().unwrap();
    assert_eq!(
        s.step_grid(
            GridEdit::DeleteCell { cell: CellId(4097) },
            Some(Fault::AfterCommit)
        )
        .unwrap_err(),
        Error::Injected
    );
    assert_eq!(s.export().unwrap(), before);
    assert_eq!(s.locate_cell(CellId(4097)).unwrap(), (old, 4096));
    let f = s
        .step_grid(GridEdit::DeleteCell { cell: CellId(4097) }, None)
        .unwrap();
    assert!(f.geometry.visited_nodes < 512);
    assert!(f.topology_neighbors <= 8);
    assert_eq!(s.locate(inside).unwrap_err(), Error::InvalidItem);
    assert_eq!(s.grid_location(before_cell).unwrap().position.x, 4000);
    assert_eq!(s.grid_location(after_cell).unwrap().position.x, 5000);
    assert_eq!(s.stats().blocks, 8191);
    assert_eq!(s.stats().removed, 1);
    assert_eq!(s.locate_cell(CellId(4097)).unwrap_err(), Error::InvalidCell);
    s.validate().unwrap();
}

#[test]
fn internal_devices_cut_at_ownership_boundary_and_keep_main_route() {
    let mut s = stopped();
    let old = create(&mut s, 1, straight(8));
    let item = insert(&mut s, old, 4.5);
    let split_device = Cell::split(Coord { x: 5, y: 0 }, West, [East, South]);
    let f = s
        .step_grid(
            GridEdit::Replace {
                cell: CellId(6),
                device: split_device,
            },
            None,
        )
        .unwrap();
    let EditResult::Rewired(up) = f.edit.unwrap() else {
        panic!()
    };
    assert_eq!(s.object(up).unwrap().length(), 6);
    let down = s.locate_cell(CellId(7)).unwrap().0;
    assert_eq!(
        s.object(up).unwrap().output,
        Output::Downstream {
            segment: down,
            input: 0
        }
    );
    let merge_device = Cell::merge(Coord { x: 2, y: 0 }, [West, North], East);
    let before = s.export().unwrap();
    assert_eq!(
        s.step_grid(
            GridEdit::Replace {
                cell: CellId(3),
                device: merge_device
            },
            Some(Fault::AfterCommit)
        )
        .unwrap_err(),
        Error::Injected
    );
    assert_eq!(s.export().unwrap(), before);
    s.step_grid(
        GridEdit::Replace {
            cell: CellId(3),
            device: merge_device,
        },
        None,
    )
    .unwrap();
    let both = s.locate_cell(CellId(3)).unwrap().0;
    assert_eq!(s.object(both).unwrap().length(), 4);
    assert_eq!(s.object(both).unwrap().entry, EntryPolicy::Merge);
    assert_eq!(s.object(both).unwrap().exit, ExitPolicy::Split);
    assert_eq!(s.grid_location(item).unwrap().position.x, 4);
    let invalid = Cell::split(Coord { x: 5, y: 0 }, West, [North, South]);
    assert_eq!(
        s.step_grid(
            GridEdit::Replace {
                cell: CellId(6),
                device: invalid
            },
            None
        )
        .unwrap_err(),
        Error::OccupiedEndpoint
    );
    s.validate().unwrap();
}

#[test]
fn internal_source_and_terminal_form_explicit_disconnected_boundaries() {
    let mut s = stopped();
    create(&mut s, 1, straight(8));
    s.step_grid(
        GridEdit::InputAt {
            cell: CellId(3),
            slot: 0,
            input: Input::Producer {
                enabled: true,
                quota: 1,
            },
        },
        None,
    )
    .unwrap();
    let source = s.locate_cell(CellId(3)).unwrap().0;
    let preceding = s.locate_cell(CellId(2)).unwrap().0;
    assert_eq!(s.object(preceding).unwrap().output, Output::Free);
    assert_eq!(s.stats().produced, 1);
    s.step_grid(
        GridEdit::OutputAt {
            cell: CellId(6),
            slot: 0,
            output: Output::Consumer {
                enabled: true,
                quota: 1,
            },
        },
        None,
    )
    .unwrap();
    let terminal = s.locate_cell(CellId(6)).unwrap().0;
    assert_ne!(terminal, source);
    let remaining = s.locate_cell(CellId(7)).unwrap().0;
    assert_eq!(s.object(remaining).unwrap().inputs[0], Input::Free);
    assert_eq!(s.object(terminal).unwrap().length(), 4);
    s.validate().unwrap();
}

#[test]
fn bulk_deletion_visits_each_geometry_record_once() {
    let mut s = stopped();
    let id = s.add_grid_path(LogicalKey(1), &straight(8192)).unwrap();
    assert_eq!(s.stats().frame, 0);
    let f = s.step_grid(GridEdit::Delete { segment: id }, None).unwrap();
    assert_eq!(f.geometry.visited_items, 8192);
    assert_eq!(f.geometry.read_items, 0);
    assert!(f.geometry.visited_nodes < 8192);
    s.validate().unwrap();
}

#[test]
fn randomly_compressed_turning_route_matches_one_path_through_stop_and_resume() {
    fn side(a: Coord, b: Coord) -> rust_conveyor::grid::Direction {
        match (b.x - a.x, b.y - a.y) {
            (1, 0) => East,
            (-1, 0) => West,
            (0, 1) => South,
            (0, -1) => North,
            _ => panic!("nonneighbor"),
        }
    }
    let coords: Vec<_> = (0..8)
        .flat_map(|y| {
            (0..16).map(move |x| Coord {
                x: if y % 2 == 0 { x } else { 15 - x },
                y,
            })
        })
        .collect();
    let cells: Vec<_> = coords
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            Cell::ordinary(
                p,
                if i == 0 { West } else { side(p, coords[i - 1]) },
                if i + 1 == coords.len() {
                    West
                } else {
                    side(p, coords[i + 1])
                },
            )
        })
        .collect();
    for seed in 1u64..=8 {
        let mut whole = Simulator::new(Config {
            dt: 0.25,
            ..Config::default()
        })
        .unwrap();
        let mut pieces = Simulator::new(whole.config()).unwrap();
        let single = whole.add_grid_path(LogicalKey(1), &cells).unwrap();
        let mut ids = Vec::new();
        let mut at = 0;
        let mut state = seed;
        while at < cells.len() {
            state = state * 1664525 + 1013904223;
            state &= 0xffff_ffff;
            let end = (at + 1 + (state % 13) as usize).min(cells.len());
            let id = pieces
                .add_grid_path(LogicalKey(at as u128 + 1), &cells[at..end])
                .unwrap();
            if let Some(&previous) = ids.last() {
                pieces.link(previous, id, 0).unwrap();
            }
            ids.push(id);
            at = end;
        }
        whole
            .set_input(
                single,
                0,
                Input::Producer {
                    enabled: true,
                    quota: 1,
                },
            )
            .unwrap();
        pieces
            .set_input(
                ids[0],
                0,
                Input::Producer {
                    enabled: true,
                    quota: 1,
                },
            )
            .unwrap();
        for frame in 0..720 {
            let enabled = frame % 137 < 93;
            whole
                .set_output(single, Output::Consumer { enabled, quota: 2 })
                .unwrap();
            pieces
                .set_output(*ids.last().unwrap(), Output::Consumer { enabled, quota: 2 })
                .unwrap();
            whole.step(None, None).unwrap();
            pieces.step(None, None).unwrap();
            assert_eq!(whole.stats().consumed, pieces.stats().consumed);
            assert_eq!(whole.stats().produced, pieces.stats().produced);
            for (item, _, _) in whole.export().unwrap() {
                let a = whole.grid_location(item).unwrap();
                let b = pieces.grid_location(item).unwrap();
                assert_eq!(a.cell, b.cell);
                assert_eq!(a.position, b.position);
                assert!((a.progress - b.progress).abs() < 1e-10);
            }
        }
        whole.validate().unwrap();
        pieces.validate().unwrap();
    }
}
