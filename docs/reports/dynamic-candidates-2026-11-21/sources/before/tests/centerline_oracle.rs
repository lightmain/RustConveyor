use std::collections::{BTreeMap, BTreeSet};

use rust_conveyor::Error;
use rust_conveyor::centerline_delta::{CellChange, CenterlineDelta};
use rust_conveyor::grid::{Cell, Coord, Direction as D, LineArm};
use rust_conveyor::ports::Output;
use rust_conveyor::simulation::{Config, Fault, Simulator};

type Graph = (BTreeSet<LineArm>, BTreeSet<(LineArm, LineArm)>);
fn arm(p: Coord, side: D, incoming: bool) -> LineArm {
    LineArm {
        position: p,
        side,
        incoming,
    }
}
// Independent, uncompressed physical graph: all input-output center pairs
// plus facing half-arms in neighboring cells. No production topology helper.
fn reference(cells: &BTreeMap<Coord, Cell>) -> Graph {
    let mut nodes = BTreeSet::new();
    let mut edges = BTreeSet::new();
    for (&p, c) in cells {
        for i in c.inputs.into_iter().flatten() {
            nodes.insert(arm(p, i, true));
            for o in c.outputs.into_iter().flatten() {
                edges.insert((arm(p, i, true), arm(p, o, false)));
            }
        }
        for o in c.outputs.into_iter().flatten() {
            nodes.insert(arm(p, o, false));
            let (dx, dy) = match o {
                D::North => (0, -1),
                D::East => (1, 0),
                D::South => (0, 1),
                D::West => (-1, 0),
            };
            let next = Coord {
                x: p.x + dx,
                y: p.y + dy,
            };
            if cells
                .get(&next)
                .is_some_and(|c| c.inputs.contains(&Some(o.opposite())))
            {
                edges.insert((arm(p, o, false), arm(next, o.opposite(), true)));
            }
        }
    }
    (nodes, edges)
}
fn actual(sim: &Simulator) -> Graph {
    let mut nodes = BTreeSet::new();
    let mut edges = BTreeSet::new();
    for id in sim.active_ids() {
        let path: Vec<_> = sim.line_path(id).unwrap().iter().map(|r| r.arm).collect();
        for &a in &path {
            assert!(nodes.insert(a), "duplicate physical arm {a:?}");
        }
        edges.extend(path.windows(2).map(|w| (w[0], w[1])));
        let object = sim.object(id).unwrap();
        for slot in 0..object.output_count() {
            if let Output::Downstream { segment, .. } = object.output_at(slot).unwrap() {
                edges.insert((
                    *path.last().unwrap(),
                    sim.line_path(segment).unwrap().first().unwrap().arm,
                ));
            }
        }
    }
    (nodes, edges)
}
fn verify(sim: &Simulator, cells: &BTreeMap<Coord, Cell>) {
    sim.validate().unwrap();
    let expected = reference(cells);
    assert_eq!(actual(sim), expected);
    let mut rebuilt = Simulator::new(Config::default()).unwrap();
    rebuilt
        .rebuild_centerlines(&cells.values().copied().collect::<Vec<_>>(), &[])
        .unwrap();
    assert_eq!(actual(&rebuilt), expected);
    for (a, id) in expected.0.iter().map(|&a| (a, sim.arm_id(a).unwrap())) {
        let at = sim.locate_arm(id).unwrap();
        assert_eq!(
            sim.line_path(at.segment)
                .unwrap()
                .arm_at(at.rank)
                .unwrap()
                .arm,
            a
        );
    }
}
fn random(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state
}
fn device(p: Coord, variant: usize) -> Cell {
    match variant % 8 {
        0 => Cell::ordinary(p, D::West, D::East),
        1 => Cell::ordinary(p, D::North, D::South),
        2 => Cell::ordinary(p, D::South, D::East),
        3 => Cell::ordinary(p, D::West, D::North),
        4 => Cell::merge(p, [D::West, D::North], D::East),
        5 => Cell::split(p, D::West, [D::East, D::South]),
        6 => Cell::merge3(p, [D::West, D::North, D::South], D::East),
        _ => Cell::split3(p, D::West, [D::North, D::East, D::South]),
    }
}

#[test]
fn random_batches_match_independent_graph_and_full_builder_and_keep_remote_identities() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    let mut cells = BTreeMap::new();
    let mut state = 23019u64;
    for turn in 0..600 {
        let mut changes = BTreeMap::new();
        for _ in 0..1 + turn % 9 {
            let x = (random(&mut state) % 7) as i32 - 3;
            let y = (random(&mut state) % 7) as i32 - 3;
            let p = Coord { x, y };
            let after = (!random(&mut state).is_multiple_of(5))
                .then(|| device(p, (random(&mut state) >> 32) as usize));
            changes.insert(p, after);
        }
        let delta = CenterlineDelta {
            cells: changes
                .iter()
                .map(|(&p, &after)| CellChange {
                    position: p,
                    before: cells.get(&p).copied(),
                    after,
                })
                .collect(),
            sources: vec![],
        };
        let old: Vec<_> = actual(&sim)
            .0
            .into_iter()
            .map(|a| (a, sim.arm_id(a).unwrap()))
            .collect();
        if turn % 7 == 0 {
            let graph = actual(&sim);
            let stats = sim.stats();
            assert_eq!(
                sim.apply_centerline_delta(delta.clone(), Some(Fault::AfterEdit))
                    .unwrap_err(),
                Error::Injected
            );
            assert_eq!(actual(&sim), graph);
            assert_eq!(sim.stats(), stats);
            verify(&sim, &cells);
        }
        sim.apply_centerline_delta(delta, None).unwrap();
        for (p, after) in changes {
            if let Some(c) = after {
                cells.insert(p, c);
            } else {
                cells.remove(&p);
            }
        }
        verify(&sim, &cells);
        let surviving = reference(&cells).0;
        for (a, id) in old {
            if surviving.contains(&a) {
                assert_eq!(sim.arm_id(a), Some(id));
            } else {
                assert!(sim.locate_arm(id).is_err());
            }
        }
    }
}

#[test]
fn junction_direction_reorder_retains_valid_hold_and_removed_approach_invalidates_it() {
    let j = Coord { x: 0, y: 0 };
    let a = Coord { x: -1, y: 0 };
    let b = Coord { x: 0, y: -1 };
    let out = Coord { x: 1, y: 0 };
    let original = Cell::merge(j, [D::West, D::North], D::East);
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(
        &[
            Cell::ordinary(a, D::West, D::East),
            Cell::ordinary(b, D::North, D::South),
            original,
            Cell::ordinary(out, D::West, D::East),
        ],
        &[],
    )
    .unwrap();
    let jid = sim.cell_at(j).unwrap().0;
    let owner = sim.locate_cell(jid).unwrap().0;
    sim.set_merge_priorities(owner, &[7, 2]).unwrap();
    // J's output has no entrance gap; the west approach has entered C-1.
    sim.seed_grid_items(&[(j, 0.4), (j, 0.75)]).unwrap();
    sim.step_centerline(None, None).unwrap();
    let state = sim.junction_state(jid).unwrap();
    let (item, side) = state.hold.expect("occupied west approach must be held");
    assert_eq!(side, D::West);
    let point = sim.grid_point(item).unwrap();
    let swapped = Cell::merge(j, [D::North, D::West], D::East);
    let delta = |before, after| CenterlineDelta {
        cells: vec![CellChange {
            position: j,
            before: Some(before),
            after: Some(after),
        }],
        sources: vec![],
    };
    sim.apply_centerline_delta(delta(original, swapped), None)
        .unwrap();
    let owner = sim.locate_cell(jid).unwrap().0;
    assert_eq!(sim.object(owner).unwrap().merge_priorities(), &[2, 7]);
    assert_eq!(sim.junction_state(jid).unwrap(), state);
    assert_eq!(
        sim.object(owner).unwrap().node_reservation(),
        Some((item, 1))
    );
    assert_eq!(sim.grid_point(item).unwrap(), point);
    sim.validate().unwrap();
    let removed = Cell::merge(j, [D::North, D::South], D::East);
    sim.apply_centerline_delta(delta(swapped, removed), None)
        .unwrap();
    assert_eq!(sim.junction_state(jid).unwrap().hold, None);
    assert_eq!(
        sim.object(sim.locate_cell(jid).unwrap().0)
            .unwrap()
            .merge_priorities(),
        &[2, 0]
    );
    // Its old west incoming half-arm at J was removed.
    assert!(sim.locate(item).is_err());
    assert_eq!(sim.stats().removed, 1);
    sim.validate().unwrap();
}

#[test]
fn centerline_and_abstract_or_legacy_geometry_cannot_mix() {
    let p = Coord { x: 0, y: 0 };
    let c = device(p, 0);
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(&[c, device(Coord { x: 1, y: 0 }, 0)], &[])
        .unwrap();
    assert_eq!(sim.add_segment(4, &[]), Err(Error::UnsupportedObject));
    assert_eq!(
        sim.add_grid_path(
            rust_conveyor::LogicalKey(9),
            &[device(Coord { x: 20, y: 0 }, 0)]
        ),
        Err(Error::UnsupportedObject)
    );
    let id = sim.active_ids().next().unwrap();
    let stats = sim.stats();
    assert_eq!(
        sim.step(
            Some(rust_conveyor::topology::Edit::Cut {
                segment: id,
                at: 1.0
            }),
            None
        )
        .unwrap_err(),
        Error::UnsupportedObject
    );
    assert_eq!(
        sim.step_grid(
            rust_conveyor::grid::GridEdit::Create {
                key: rust_conveyor::LogicalKey(90),
                cells: vec![device(Coord { x: 20, y: 0 }, 0)]
            },
            None
        )
        .unwrap_err(),
        Error::UnsupportedObject
    );
    assert_eq!(sim.stats(), stats);
    sim.validate().unwrap();
    for legacy in [false, true] {
        let mut sim = Simulator::new(Config::default()).unwrap();
        if legacy {
            sim.add_grid_path(rust_conveyor::LogicalKey(3), &[c])
                .unwrap();
        } else {
            sim.add_segment(4, &[]).unwrap();
        }
        let stats = sim.stats();
        assert_eq!(
            sim.apply_centerline_delta(CenterlineDelta::default(), None)
                .unwrap_err(),
            Error::UnsupportedObject
        );
        assert_eq!(
            sim.step_centerline(None, None).unwrap_err(),
            Error::UnsupportedObject
        );
        assert_eq!(sim.stats(), stats);
    }
}

#[test]
fn public_policy_updates_reject_centerline_geometry_mismatch_before_mutating() {
    use rust_conveyor::ports::{EntryPolicy, ExitPolicy, Input};
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(&[device(Coord { x: 0, y: 0 }, 0)], &[])
        .unwrap();
    let id = sim.active_ids().next().unwrap();
    let stats = sim.stats();
    assert_eq!(
        sim.set_policies(id, EntryPolicy::Merge, ExitPolicy::Single),
        Err(Error::InvalidCell)
    );
    assert_eq!(
        sim.set_policies(id, EntryPolicy::Single, ExitPolicy::Split),
        Err(Error::InvalidCell)
    );
    assert_eq!(sim.object(id).unwrap().entry, EntryPolicy::Single);
    assert_eq!(sim.object(id).unwrap().exit, ExitPolicy::Single);
    assert_eq!(sim.stats(), stats);
    sim.set_input(
        id,
        0,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    sim.step_centerline(None, None).unwrap();
    assert_eq!(sim.stats().produced, 1);
    sim.validate().unwrap();
}

#[test]
fn merge_to_split_removes_deleted_hold_and_rollback_restores_it() {
    let j = Coord { x: 0, y: 0 };
    let original = Cell::merge(j, [D::West, D::North], D::East);
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_centerlines(&[original, device(Coord { x: 1, y: 0 }, 0)], &[])
        .unwrap();
    sim.seed_grid_items(&[(j, 0.4), (j, 0.75)]).unwrap();
    sim.step_centerline(None, None).unwrap();
    let jid = sim.cell_at(j).unwrap().0;
    let state = sim.junction_state(jid).unwrap();
    let (item, side) = state.hold.unwrap();
    assert_eq!(side, D::West);
    let split = Cell::split(j, D::North, [D::East, D::South]);
    let delta = CenterlineDelta {
        cells: vec![CellChange {
            position: j,
            before: Some(original),
            after: Some(split),
        }],
        sources: vec![],
    };
    assert_eq!(
        sim.apply_centerline_delta(delta.clone(), Some(Fault::AfterEdit))
            .unwrap_err(),
        Error::Injected
    );
    assert_eq!(sim.junction_state(jid), Some(state));
    assert!(sim.locate(item).is_ok());
    sim.apply_centerline_delta(delta, None).unwrap();
    assert!(sim.locate(item).is_err());
    assert_eq!(sim.junction_state(jid).unwrap().hold, None);
    assert_eq!(sim.stats().removed, 1);
    for _ in 0..10 {
        sim.step_centerline(None, None).unwrap();
        assert_eq!(sim.junction_state(jid).unwrap().hold, None);
    }
    sim.validate().unwrap();
}
