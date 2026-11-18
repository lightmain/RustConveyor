use crate::model::*;
use rust_conveyor::grid::Direction;
use rust_conveyor::ports::{Input, Output};
use std::collections::BTreeSet;

#[test]
fn all_presets_run_and_match_grid_indices() {
    for scene in 0..SCENES.len() {
        let mut m = Model::new(scene).unwrap_or_else(|e| panic!("preset {scene}: {e}"));
        for _ in 0..600 {
            m.step().unwrap();
        }
        m.validate_layout().unwrap();
    }
}
#[test]
fn full_ring_stops_and_one_item_gap_moves() {
    let mut full = Model::new(4).unwrap();
    let mut gap = Model::new(5).unwrap();
    assert_eq!(full.sim.stats().items, full.cells.len() * 4);
    assert_eq!(gap.sim.stats().items + 1, full.sim.stats().items);
    let full_before = full.sim.export().unwrap();
    let gap_before = gap.sim.export().unwrap();
    for _ in 0..180 {
        full.step().unwrap();
        gap.step().unwrap();
    }
    assert_eq!(full.sim.export().unwrap(), full_before);
    assert_ne!(gap.sim.export().unwrap(), gap_before);
}
#[test]
fn dragging_creates_branch_and_erasing_rejoins() {
    let mut m = Model::new(9).unwrap();
    let mut world = m.world.clone();
    draw_belts(
        &mut world,
        &route(coord(-3, 0), coord(3, 0), false),
        Direction::East,
    );
    m.apply_world(world).unwrap();
    m.sim
        .seed_grid_items(&[(coord(-1, 0), 0.5), (coord(2, 0), 0.5)])
        .unwrap();
    for _ in 0..7 {
        m.step().unwrap();
    }
    let before: Vec<_> = m
        .sim
        .export()
        .unwrap()
        .into_iter()
        .map(|(i, _, _)| (i, m.sim.grid_location(i).unwrap()))
        .collect();
    let stable_cell = m.sim.cell_at(coord(0, 0)).unwrap().0;
    let mut world = m.world.clone();
    draw_belts(
        &mut world,
        &route(coord(0, 0), coord(0, 3), false),
        Direction::South,
    );
    m.apply_world(world).unwrap();
    assert!(m.cells[&coord(0, 0)].is_split());
    assert_eq!(m.paths.len(), 3);
    assert_eq!(m.sim.cell_at(coord(0, 0)).unwrap().0, stable_cell);
    assert_eq!(m.sim.stats().frame, 7);
    for (i, location) in before {
        let after = m.sim.grid_location(i).unwrap();
        assert_eq!(after.cell, location.cell);
        assert!((after.progress - location.progress).abs() < 1e-9);
    }
    let mut world = m.world.clone();
    for y in 1..=3 {
        world.remove(&coord(0, y));
    }
    m.apply_world(world).unwrap();
    assert!(!m.cells[&coord(0, 0)].is_split());
    assert_eq!(m.paths.len(), 1);
    m.validate_layout().unwrap();
}
#[test]
fn source_side_feeding_merges_and_black_hole_consumes() {
    let mut m = Model::new(9).unwrap();
    let mut world = World::new();
    draw_belts(
        &mut world,
        &route(coord(0, 0), coord(6, 0), false),
        Direction::East,
    );
    world.insert(coord(-1, 0), Tile::Source);
    world.insert(coord(3, -1), Tile::Source);
    world.insert(coord(7, 0), Tile::Source);
    m.apply_world(world).unwrap();
    let s = m.segment_at(coord(3, 0)).unwrap();
    assert!(m.cells[&coord(3, 0)].is_merge());
    assert!(
        m.sim
            .object(s)
            .unwrap()
            .inputs
            .iter()
            .filter_map(|i| i.source())
            .any(|(upstream, _)| matches!(
                m.sim.object(upstream).unwrap().inputs[0],
                Input::Producer { .. }
            ))
    );
    for _ in 0..1200 {
        m.step().unwrap();
    }
    assert!(m.sim.stats().produced > 20);
    assert!(m.sim.stats().consumed > 10);
    assert!(m.sim.active_ids().any(|id| matches!(
        m.sim.object(id).unwrap().output,
        Output::Consumer { quota: 64, .. }
    )));
    m.validate_layout().unwrap();
}
#[test]
fn two_two_and_three_port_presets_use_real_core_policies() {
    let m = Model::new(6).unwrap();
    let id = m.segment_at(coord(0, 0)).unwrap();
    assert_eq!(m.segment_at(coord(1, 0)), Some(id));
    let o = m.sim.object(id).unwrap();
    assert_eq!(o.input_count(), 2);
    assert_eq!(o.output_count(), 2);
    let m = Model::new(7).unwrap();
    assert_eq!(
        m.sim
            .object(m.segment_at(coord(0, 0)).unwrap())
            .unwrap()
            .input_count(),
        3
    );
    let m = Model::new(8).unwrap();
    assert_eq!(
        m.sim
            .object(m.segment_at(coord(0, 0)).unwrap())
            .unwrap()
            .output_count(),
        3
    );
}
#[test]
fn deleting_occupied_cells_accounts_for_items_and_failed_edit_is_atomic() {
    let mut m = Model::new(0).unwrap();
    let before = m.sim.stats();
    let occupied = m
        .sim
        .grid_location(m.sim.export().unwrap()[0].0)
        .unwrap()
        .position;
    let mut world = m.world.clone();
    world.remove(&occupied);
    m.apply_world(world).unwrap();
    assert_eq!(m.sim.stats().items + 1, before.items);
    assert_eq!(m.sim.stats().removed, 1);
    let world_before = m.world.clone();
    let export_before = m.sim.export().unwrap();
    let mut invalid = m.world.clone();
    invalid.insert(coord(10, -1), Tile::Source);
    draw_belts(
        &mut invalid,
        &route(coord(10, 0), coord(10, 2), false),
        Direction::South,
    );
    assert!(m.apply_world(invalid).is_err());
    assert_eq!(m.world, world_before);
    assert_eq!(m.sim.export().unwrap(), export_before);
    m.validate_layout().unwrap();
}

#[test]
fn editing_a_moving_gap_ring_preserves_every_item_and_cell() {
    let mut m = Model::new(5).unwrap();
    for _ in 0..113 {
        m.step().unwrap();
    }
    let before: Vec<_> = m
        .sim
        .export()
        .unwrap()
        .into_iter()
        .map(|(id, _, _)| (id, m.sim.grid_location(id).unwrap()))
        .collect();
    let mut world = m.world.clone();
    draw_belts(
        &mut world,
        &route(coord(0, 2), coord(-3, 2), false),
        Direction::West,
    );
    m.apply_world(world).unwrap();
    assert_eq!(m.sim.stats().frame, 113);
    assert_eq!(m.sim.stats().removed, 0);
    for (id, location) in before {
        let after = m.sim.grid_location(id).unwrap();
        assert_eq!(after.cell, location.cell);
        assert!((after.progress - location.progress).abs() < 1e-9);
    }
    for _ in 0..120 {
        m.step().unwrap();
    }
    m.validate_layout().unwrap();
}

#[test]
fn connecting_an_empty_feeder_to_a_running_ring_never_requires_item_space() {
    let mut m = Model::new(2).unwrap();
    for _ in 0..1500 {
        m.step().unwrap();
        let original = m.world.clone();
        let mut with_input = original.clone();
        draw_belts(
            &mut with_input,
            &route(coord(14, 2), coord(9, 2), false),
            Direction::West,
        );
        with_input.insert(coord(15, 2), Tile::Source);
        m.apply_world(with_input)
            .unwrap_or_else(|e| panic!("ring frame {}: {e}", m.sim.stats().frame));
        m.apply_world(original)
            .unwrap_or_else(|e| panic!("ring restore frame {}: {e}", m.sim.stats().frame));
    }
    m.validate_layout().unwrap();
    for scene in [1, 4, 5] {
        let mut m = Model::new(scene).unwrap();
        for _ in 0..600 {
            m.step().unwrap_or_else(|e| {
                panic!("step scene {scene} frame {}: {e}", m.sim.stats().frame)
            });
            let original = m.world.clone();
            let mut with_source = original.clone();
            with_source.insert(coord(-1, 2), Tile::Source);
            m.apply_world(with_source)
                .unwrap_or_else(|e| panic!("scene {scene} frame {}: {e}", m.sim.stats().frame));
            m.apply_world(original).unwrap_or_else(|e| {
                panic!("restore scene {scene} frame {}: {e}", m.sim.stats().frame)
            });
        }
    }
}

#[test]
fn diagnostic_json_replays_edits_and_preserves_future_motion() {
    use crate::diagnostics::{Operation, Snapshot};
    let mut m = Model::new(5).unwrap();
    for _ in 0..113 {
        m.step().unwrap();
    }
    let mut world = m.world.clone();
    world.insert(coord(-1, 2), Tile::Source);
    m.apply_world(world).unwrap();
    for _ in 0..170 {
        m.step().unwrap();
    }
    let mut world = m.world.clone();
    world.remove(&coord(-1, 2));
    m.apply_world(world).unwrap();
    let snapshot = Snapshot::capture(&m, None);
    assert!(matches!(
        snapshot.operations[0],
        Operation::Steps { count: 113 }
    ));
    let json = serde_json::to_vec_pretty(&snapshot).unwrap();
    let snapshot: Snapshot = serde_json::from_slice(&json).unwrap();
    let mut replay = snapshot.replay().unwrap();
    for _ in 0..600 {
        m.step().unwrap();
        replay.step().unwrap();
        assert_eq!(m.sim.export().unwrap(), replay.sim.export().unwrap());
        assert_eq!(m.sim.stats(), replay.sim.stats());
    }
}

#[test]
fn diagnostic_failed_edit_is_frozen_after_more_steps_and_edits() {
    use crate::diagnostics::Snapshot;
    let mut m = Model::new(0).unwrap();
    for _ in 0..17 {
        m.step().unwrap();
    }
    let mut invalid = m.world.clone();
    invalid.insert(coord(10, -1), Tile::Source);
    draw_belts(
        &mut invalid,
        &route(coord(10, 0), coord(10, 2), false),
        Direction::South,
    );
    let error = m.apply_world(invalid).unwrap_err();
    let frozen = m
        .recorder
        .as_ref()
        .unwrap()
        .failure
        .as_ref()
        .unwrap()
        .clone();
    for _ in 0..30 {
        m.step().unwrap();
    }
    let mut world = m.world.clone();
    world.remove(&coord(8, 0));
    m.apply_world(world).unwrap();
    let retained = m.recorder.as_ref().unwrap().failure.as_ref().unwrap();
    assert_eq!(retained.state.as_ref().unwrap().frame, 17);
    assert_eq!(retained.error.as_ref(), Some(&error));
    assert_eq!(retained.operations.len(), frozen.operations.len());
    let json = serde_json::to_string(retained).unwrap();
    let decoded: Snapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.replay().unwrap().sim.stats().frame, 17);
    // Current-state capture also replays earlier failed edits and their rollback.
    Snapshot::capture(&m, None).replay().unwrap();
}

#[test]
fn diagnostic_replay_reports_changed_errors_and_state() {
    use crate::diagnostics::{Operation, Snapshot};
    let m = Model::new(4).unwrap();
    let mut snapshot = Snapshot::capture(&m, None);
    snapshot.state.as_mut().unwrap().frame += 1;
    assert!(
        snapshot
            .replay()
            .err()
            .expect("state mismatch")
            .contains("状态不一致")
    );
    let mut snapshot = Snapshot::capture(&m, None);
    snapshot.operations.push(Operation::FailedStep {
        error: "InsufficientSpace".into(),
    });
    snapshot.error = Some("InsufficientSpace".into());
    assert!(
        snapshot
            .replay()
            .err()
            .expect("error mismatch")
            .contains("预期错误")
    );
}

#[test]
fn both_modes_run_all_presets_and_replay_runtime_switches() {
    use crate::diagnostics::Snapshot;
    use rust_conveyor::simulation::JunctionMode;
    for mode in [JunctionMode::C1, JunctionMode::C2] {
        for scene in 0..SCENES.len() {
            let mut m = Model::new(scene).unwrap();
            m.set_mode(mode);
            for _ in 0..600 {
                m.step().unwrap();
            }
            let before = m.sim.export().unwrap();
            m.set_mode(if mode == JunctionMode::C1 {
                JunctionMode::C2
            } else {
                JunctionMode::C1
            });
            assert_eq!(m.sim.export().unwrap(), before);
            for _ in 0..120 {
                m.step().unwrap();
            }
            m.validate_layout().unwrap();
            Snapshot::capture(&m, None).replay().unwrap();
        }
    }
}

#[test]
fn fed_full_ring_has_no_extra_node_slot_and_feeder_removal_rejoins() {
    use rust_conveyor::simulation::JunctionMode;
    for mode in [JunctionMode::C1, JunctionMode::C2] {
        let mut m = Model::new(4).unwrap();
        m.set_mode(mode);
        let ring: BTreeSet<_> = m.cells.keys().copied().collect();
        assert_eq!(ring.len(), 28);
        let mut world = m.world.clone();
        draw_belts(
            &mut world,
            &route(coord(-3, 2), coord(0, 2), false),
            Direction::East,
        );
        world.insert(coord(-4, 2), Tile::Source);
        m.apply_world(world).unwrap();
        for _ in 0..3600 {
            m.step().unwrap();
        }
        let count = m
            .sim
            .export()
            .unwrap()
            .iter()
            // The feeder's final half-cell lies inside the merge tile but
            // belongs to the incoming side arm, outside the cyclic route.
            .filter(|(_, segment, _)| {
                m.sim
                    .line_path(*segment)
                    .unwrap()
                    .iter()
                    .all(|arm| ring.contains(&arm.position))
            })
            .count();
        assert!(count <= 112, "{mode:?} ring accepted {count} items");
        let mut world = m.world.clone();
        world.remove(&coord(-1, 2));
        m.apply_world(world).unwrap();
        assert!(!m.cells[&coord(0, 2)].is_merge());
        m.validate_layout().unwrap();
        for _ in 0..120 {
            m.step().unwrap();
        }
    }
}
