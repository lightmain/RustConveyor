use rust_conveyor::belt_operation::{build, delete};
use rust_conveyor::centerline_delta::{CellChange, CenterlineDelta};
use rust_conveyor::grid::{Cell, Coord, Direction as D, LineArm, PortState as P};
use rust_conveyor::simulation::{Config, Simulator};
use std::collections::{BTreeMap, BTreeSet};

fn p(x: i32, y: i32) -> Coord {
    Coord { x, y }
}
fn line(x: i32, y: i32) -> Cell {
    Cell::ordinary(p(x, y), D::West, D::East)
}
fn world(cells: &[Cell]) -> BTreeMap<Coord, Cell> {
    cells.iter().map(|c| (c.position, *c)).collect()
}
fn resolve(w: &BTreeMap<Coord, Cell>, path: &[Coord], boxes: &[Coord]) -> CenterlineDelta {
    build(
        path,
        D::East,
        |p| w.get(&p).copied(),
        |p| boxes.contains(&p),
    )
    .unwrap()
}
fn result(w: &BTreeMap<Coord, Cell>, delta: CenterlineDelta) -> BTreeMap<Coord, Cell> {
    let mut w = w.clone();
    for c in delta.cells {
        if let Some(a) = c.after {
            w.insert(c.position, a);
        } else {
            w.remove(&c.position);
        }
    }
    w
}

#[test]
fn all_eighty_one_port_combinations_have_exactly_forty_four_legal_states() {
    let mut legal = 0;
    for mut code in 0..81 {
        let mut ports = [P::Closed; 4];
        for s in &mut ports {
            *s = [P::Closed, P::Input, P::Output][code % 3];
            code /= 3;
        }
        let inputs = ports.iter().filter(|&&s| s == P::Input).count();
        let outputs = ports.iter().filter(|&&s| s == P::Output).count();
        let expected = inputs > 0 && outputs > 0 && (inputs == 1 || outputs == 1);
        assert_eq!(Cell::from_ports(p(0, 0), ports).is_ok(), expected);
        legal += usize::from(expected);
    }
    assert_eq!(legal, 44);
}

#[test]
fn endpoint_turn_and_closed_extra_ports_use_opposite_neighbor_ports_only() {
    let w = world(&[
        line(16, 4),
        Cell::ordinary(p(16, 3), D::South, D::North),
        Cell::ordinary(p(16, 5), D::West, D::East),
    ]);
    let a = result(&w, resolve(&w, &[p(16, 4), p(15, 4)], &[]));
    let ports = a[&p(16, 4)].ports();
    assert_eq!(ports[D::East as usize], P::Input);
    assert_eq!(ports[D::West as usize], P::Output);
    assert_eq!(ports[D::North as usize], P::Output);
    assert_eq!(ports[D::South as usize], P::Closed);
    assert_eq!(a[&p(16, 3)], w[&p(16, 3)]);
    assert_eq!(a[&p(16, 5)], w[&p(16, 5)]);
    // An unsupported forward port disappears when extending an open endpoint.
    let w = world(&[line(16, 4)]);
    let a = result(&w, resolve(&w, &[p(16, 4), p(16, 3)], &[]));
    assert_eq!(
        a[&p(16, 4)].ports(),
        Cell::ordinary(p(16, 4), D::West, D::North).ports()
    );
}

#[test]
fn two_inputs_two_outputs_keep_confirmed_input_and_extra_output() {
    let w = world(&[line(0, 0), Cell::ordinary(p(0, -1), D::South, D::North)]);
    let a = result(&w, resolve(&w, &[p(-1, 0), p(0, 0), p(1, 0)], &[p(0, 1)]));
    assert_eq!(
        a[&p(0, 0)].ports(),
        Cell::split(p(0, 0), D::West, [D::East, D::North]).ports()
    );
    assert_eq!(a[&p(-1, 0)].inputs, [Some(D::West), None, None]);
}

#[test]
fn conflicting_repeated_cell_and_box_collision_reject_whole_build() {
    let w = world(&[line(0, 0)]);
    assert!(
        build(
            &[p(0, 0), p(1, 0), p(0, 0), p(0, 1)],
            D::East,
            |p| w.get(&p).copied(),
            |_| false
        )
        .is_err()
    );
    assert!(
        build(
            &[p(0, 0), p(1, 0)],
            D::East,
            |p| w.get(&p).copied(),
            |q| q == p(1, 0)
        )
        .is_err()
    );
}

#[test]
fn same_gesture_opens_matching_extra_pair_without_iteration_or_history_order() {
    let a = line(0, 0);
    let b = Cell::ordinary(p(0, 1), D::North, D::West);
    let w = world(&[a, b]);
    let path = [p(0, 0), p(1, 0), p(1, 1), p(0, 1)];
    let built = result(&w, resolve(&w, &path, &[]));
    assert_eq!(built[&p(0, 0)].ports()[D::South as usize], P::Output);
    assert_eq!(built[&p(0, 1)].ports()[D::North as usize], P::Input);
    assert!(built[&p(0, 0)].is_split());
    assert!(built[&p(0, 1)].is_merge());
    // Swap array representation: endpoint selection still uses N/E/S/W.
    let mut b = b;
    b.inputs = [Some(D::North), None, None];
    let reversed_world = world(&[b, a]);
    assert_eq!(
        built,
        result(&reversed_world, resolve(&reversed_world, &path, &[]))
    );
    // A new route cell must keep its unconfirmed sides closed; it cannot
    // preserve a dangling extra output on its already-built neighbor.
    let a = Cell::split(p(0, 0), D::West, [D::East, D::South]);
    let w = world(&[a]);
    let built = result(&w, resolve(&w, &path, &[]));
    assert_eq!(built[&p(0, 0)].ports()[D::South as usize], P::Closed);
    assert_eq!(built[&p(0, 1)].ports()[D::North as usize], P::Closed);
}

#[test]
fn deletion_processes_all_neighbors_once_and_uses_the_old_type() {
    let w = world(&[
        Cell::split(p(0, 0), D::West, [D::East, D::South]),
        line(1, 0),
        Cell::ordinary(p(0, 1), D::North, D::South),
        line(-1, 0),
        Cell::merge(p(4, 0), [D::West, D::North], D::South),
        line(3, 0),
        Cell::ordinary(p(4, -1), D::North, D::South),
    ]);
    let region = [p(1, 0), p(0, 1), p(3, 0), p(4, -1)];
    let delta = delete(&region, |p| w.get(&p).copied(), |_| false).unwrap();
    let a = result(&w, delta);
    assert_eq!(a[&p(0, 0)].ports(), line(0, 0).ports());
    assert_eq!(
        a[&p(4, 0)].ports(),
        Cell::ordinary(p(4, 0), D::North, D::South).ports()
    );
    assert_eq!(a[&p(-1, 0)], w[&p(-1, 0)]);
    let reversed: Vec<_> = region.into_iter().rev().collect();
    assert_eq!(
        a,
        result(
            &w,
            delete(&reversed, |p| w.get(&p).copied(), |_| false).unwrap()
        )
    );
    // Removing air or a box cannot trigger a belt update.
    assert!(
        delete(&[p(0, -1)], |p| w.get(&p).copied(), |_| true)
            .unwrap()
            .cells
            .is_empty()
    );
    let ordinary = world(&[line(0, 0), line(1, 0)]);
    assert_eq!(
        result(
            &ordinary,
            delete(&[p(1, 0)], |p| ordinary.get(&p).copied(), |_| false).unwrap()
        )[&p(0, 0)],
        line(0, 0)
    );
}

#[test]
fn every_actual_shape_change_clears_all_old_arms_and_noop_keeps_items() {
    for before in [
        line(0, 0),
        Cell::split(p(0, 0), D::West, [D::North, D::East]),
        Cell::merge(p(0, 0), [D::North, D::West], D::East),
    ] {
        let mut sim = Simulator::new(Config::default()).unwrap();
        sim.rebuild_centerlines(&[before, line(1, 0)], &[]).unwrap();
        let mut seeds = vec![(
            LineArm {
                position: p(1, 0),
                side: D::East,
                incoming: false,
            },
            0.25,
        )];
        for (incoming, sides) in [(true, before.inputs), (false, before.outputs)] {
            for side in sides.into_iter().flatten() {
                seeds.push((
                    LineArm {
                        position: p(0, 0),
                        side,
                        incoming,
                    },
                    0.125,
                ));
            }
        }
        sim.seed_arm_items(&seeds).unwrap();
        let ids: Vec<_> = sim.export().unwrap().into_iter().map(|i| i.0).collect();
        let survivor = ids
            .iter()
            .copied()
            .find(|&i| sim.grid_location(i).unwrap().position == p(1, 0))
            .unwrap();
        let point = sim.grid_point(survivor).unwrap();
        let mut reordered = before;
        if before.inputs[1].is_some() {
            reordered.inputs.swap(0, 1);
        }
        if before.outputs[1].is_some() {
            reordered.outputs.swap(0, 1);
        }
        sim.apply_centerline_delta(
            CenterlineDelta {
                cells: vec![CellChange {
                    position: p(0, 0),
                    before: Some(before),
                    after: Some(reordered),
                }],
                sources: vec![],
            },
            None,
        )
        .unwrap();
        assert_eq!(sim.stats().items, seeds.len());
        let after = Cell::ordinary(p(0, 0), D::West, D::South);
        let frame = sim
            .apply_centerline_delta(
                CenterlineDelta {
                    cells: vec![CellChange {
                        position: p(0, 0),
                        before: Some(reordered),
                        after: Some(after),
                    }],
                    sources: vec![],
                },
                None,
            )
            .unwrap();
        assert_eq!(sim.stats().items, 1);
        assert_eq!(sim.stats().removed, seeds.len() as u64 - 1);
        assert_eq!(
            frame.centerline_edit.unwrap().removed_items,
            seeds.len() - 1
        );
        assert_eq!(sim.grid_point(survivor).unwrap(), point);
        sim.validate().unwrap();
    }
}

#[test]
fn splitter_approaches_and_crosses_open_exit_while_other_exit_is_full() {
    let cells = [
        Cell::ordinary(p(15, 4), D::West, D::East),
        Cell::split(p(16, 4), D::West, [D::North, D::East]),
        Cell::ordinary(p(16, 3), D::South, D::North),
        line(17, 4),
        line(18, 4),
    ];
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(&cells, &[p(19, 4)]).unwrap();
    sim.seed_arm_items(&[
        (
            LineArm {
                position: p(16, 4),
                side: D::West,
                incoming: true,
            },
            0.25,
        ),
        (
            LineArm {
                position: p(16, 4),
                side: D::North,
                incoming: false,
            },
            0.0,
        ),
        (
            LineArm {
                position: p(16, 4),
                side: D::North,
                incoming: false,
            },
            0.25,
        ),
        (
            LineArm {
                position: p(16, 3),
                side: D::South,
                incoming: true,
            },
            0.0,
        ),
        (
            LineArm {
                position: p(16, 3),
                side: D::South,
                incoming: true,
            },
            0.25,
        ),
        (
            LineArm {
                position: p(16, 3),
                side: D::North,
                incoming: false,
            },
            0.0,
        ),
        (
            LineArm {
                position: p(16, 3),
                side: D::North,
                incoming: false,
            },
            0.25,
        ),
        (
            LineArm {
                position: p(16, 3),
                side: D::North,
                incoming: false,
            },
            0.5,
        ),
    ])
    .unwrap();
    let head = rust_conveyor::ItemId(1);
    let cursor = sim
        .junction_state(sim.cell_at(p(16, 4)).unwrap().0)
        .unwrap()
        .output_cursor;
    let before = sim.grid_point(head).unwrap();
    sim.step_centerline(None, None).unwrap();
    assert!(sim.grid_point(head).unwrap()[0] > before[0]);
    assert_eq!(
        sim.junction_state(sim.cell_at(p(16, 4)).unwrap().0)
            .unwrap()
            .output_cursor,
        cursor
    );
    for _ in 0..180 {
        sim.step_centerline(None, None).unwrap();
    }
    assert!(
        sim.locate(head).is_err(),
        "open exit must consume the formerly stalled head"
    );
    assert_eq!(sim.stats().consumed, 1);
    sim.validate().unwrap();
}

#[test]
fn equivalent_ring_cuts_and_allocated_identities_have_identical_motion() {
    let cells = [
        Cell::ordinary(p(0, 0), D::South, D::East),
        Cell::ordinary(p(1, 0), D::West, D::South),
        Cell::ordinary(p(1, 1), D::North, D::West),
        Cell::ordinary(p(0, 1), D::East, D::North),
    ];
    let mut a = Simulator::new(Config::default()).unwrap();
    let mut b = Simulator::new(Config::default()).unwrap();
    a.rebuild_centerlines(&cells, &[]).unwrap();
    for c in cells.into_iter().rev() {
        b.apply_centerline_delta(
            CenterlineDelta {
                cells: vec![CellChange {
                    position: c.position,
                    before: None,
                    after: Some(c),
                }],
                sources: vec![],
            },
            None,
        )
        .unwrap();
    }
    let seeds = [(p(0, 0), 0.125), (p(1, 0), 0.375), (p(0, 1), 0.875)];
    a.seed_grid_items(&seeds).unwrap();
    b.seed_grid_items(&seeds).unwrap();
    let geometry = |s: &Simulator| {
        s.active_ids()
            .map(|id| s.line_path(id).unwrap().first().unwrap().arm)
            .collect::<BTreeSet<_>>()
    };
    assert_ne!(geometry(&a), geometry(&b), "exercise different cuts");
    // An unrelated splitter forces the branch planner; the ring must retain
    // the same motion as it had in a world containing only ordinary belts.
    let extra = Cell::split(p(20, 20), D::West, [D::North, D::East]);
    b.apply_centerline_delta(
        CenterlineDelta {
            cells: vec![CellChange {
                position: extra.position,
                before: None,
                after: Some(extra),
            }],
            sources: vec![],
        },
        None,
    )
    .unwrap();
    for _ in 0..600 {
        a.step_centerline(None, None).unwrap();
        b.step_centerline(None, None).unwrap();
        for id in 1..=3 {
            let pa = a.grid_point(rust_conveyor::ItemId(id)).unwrap();
            let pb = b.grid_point(rust_conveyor::ItemId(id)).unwrap();
            assert!(
                pa.iter().zip(pb).all(|(x, y)| (x - y).abs() < 1e-12),
                "{pa:?} != {pb:?}"
            );
        }
    }
}

#[test]
fn a_junction_returning_to_itself_moves_equally_after_full_and_local_construction() {
    for split in [false, true] {
        let first = if split {
            Cell::split(p(0, 0), D::South, [D::East, D::West])
        } else {
            Cell::merge(p(0, 0), [D::South, D::West], D::East)
        };
        let feeder = if split {
            Cell::ordinary(p(-1, 0), D::East, D::West)
        } else {
            line(-1, 0)
        };
        let cells = [
            first,
            Cell::ordinary(p(1, 0), D::West, D::South),
            Cell::ordinary(p(1, 1), D::North, D::West),
            Cell::ordinary(p(0, 1), D::East, D::North),
            feeder,
        ];
        let mut a = Simulator::new(Config::default()).unwrap();
        let mut b = Simulator::new(Config::default()).unwrap();
        a.rebuild_centerlines(&cells, &[p(-2, 0)]).unwrap();
        for c in cells.into_iter().rev() {
            b.apply_centerline_delta(
                CenterlineDelta {
                    cells: vec![CellChange {
                        position: c.position,
                        before: None,
                        after: Some(c),
                    }],
                    sources: vec![],
                },
                None,
            )
            .unwrap();
        }
        b.apply_centerline_delta(
            CenterlineDelta {
                cells: vec![],
                sources: vec![rust_conveyor::centerline_delta::SourceChange {
                    position: p(-2, 0),
                    before: false,
                    after: true,
                }],
            },
            None,
        )
        .unwrap();
        let seeds = [(p(1, 0), 0.375), (p(0, 1), 0.875)];
        a.seed_grid_items(&seeds).unwrap();
        b.seed_grid_items(&seeds).unwrap();
        for frame in 0..300 {
            a.step_centerline(None, None).unwrap();
            b.step_centerline(None, None).unwrap();
            assert_eq!(
                a.stats().items,
                b.stats().items,
                "split={split} frame={frame}"
            );
            for (item, _, _) in a.export().unwrap() {
                let pa = a.grid_point(item).unwrap();
                let pb = b.grid_point(item).unwrap();
                assert!(
                    pa.iter().zip(pb).all(|(x, y)| (x - y).abs() < 1e-12),
                    "split={split} frame={frame} item={item:?}: {pa:?} != {pb:?}"
                );
            }
        }
    }
}

#[test]
fn full_reconstruction_remaps_the_split_cursor_by_direction() {
    let old = Cell::split(p(0, 0), D::West, [D::East, D::North]);
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(
        &[
            old,
            line(1, 0),
            Cell::ordinary(p(0, -1), D::South, D::North),
        ],
        &[],
    )
    .unwrap();
    sim.seed_arm_items(&[(
        LineArm {
            position: p(0, 0),
            side: D::West,
            incoming: true,
        },
        0.499,
    )])
    .unwrap();
    sim.step_centerline(None, None).unwrap();
    let jid = sim.cell_at(p(0, 0)).unwrap().0;
    let cursor = sim.junction_state(jid).unwrap().output_cursor;
    assert_eq!(cursor, D::North);
    let point = sim.grid_point(rust_conveyor::ItemId(1)).unwrap();
    let new = Cell::split(p(0, 0), D::West, [D::North, D::East]);
    sim.rebuild_centerlines(
        &[
            new,
            line(1, 0),
            Cell::ordinary(p(0, -1), D::South, D::North),
        ],
        &[],
    )
    .unwrap();
    assert_eq!(sim.junction_state(jid).unwrap().output_cursor, cursor);
    assert_eq!(sim.grid_point(rust_conveyor::ItemId(1)).unwrap(), point);
    assert_eq!(sim.stats().removed, 0);
}
