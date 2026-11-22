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
    m.build(&route(coord(0, 0), coord(0, 3), false), Direction::South)
        .unwrap();
    assert!(m.cells[&coord(0, 0)].is_split());
    assert_eq!(m.sim.stats().segments, 3);
    assert_eq!(m.sim.cell_at(coord(0, 0)).unwrap().0, stable_cell);
    assert_eq!(m.sim.stats().frame, 7);
    for (i, location) in before {
        let after = m.sim.grid_location(i).unwrap();
        assert_eq!(after.cell, location.cell);
        assert!((after.progress - location.progress).abs() < 1e-9);
    }
    m.erase(&(1..=3).map(|y| coord(0, y)).collect::<Vec<_>>())
        .unwrap();
    assert!(!m.cells[&coord(0, 0)].is_split());
    assert_eq!(m.sim.stats().segments, 1);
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
fn editing_a_moving_gap_ring_clears_only_the_changed_cell() {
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
    m.build(&route(coord(0, 2), coord(-3, 2), false), Direction::West)
        .unwrap();
    assert_eq!(m.sim.stats().frame, 113);
    let removed = before
        .iter()
        .filter(|(_, loc)| loc.position == coord(0, 2))
        .count();
    assert_eq!(m.sim.stats().removed, removed as u64);
    for (id, location) in before {
        if location.position == coord(0, 2) {
            assert!(m.sim.locate(id).is_err());
            continue;
        }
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
    let error = m
        .apply_patch(
            [(
                coord(10, 0),
                Some(Tile::Ports {
                    ports: [rust_conveyor::grid::PortState::Input; 4],
                }),
            )]
            .into(),
        )
        .unwrap_err();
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
    assert_eq!(retained.frame, 17);
    assert_eq!(&retained.error, &error);
    assert_eq!(retained.operation_count, frozen.operation_count);
    let json = serde_json::to_string(&Snapshot::failure(&m).unwrap()).unwrap();
    let decoded: Snapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.replay().unwrap().sim.stats().frame, 17);
    let resumed = decoded.resume().unwrap();
    // Export immediately after loading a previously rejected edit must also
    // retain that error and compare against the newly reconstructed state.
    Snapshot::failure(&resumed).unwrap().replay().unwrap();
    // Current-state capture also replays earlier edits rejected before mutation.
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
fn all_presets_run_and_replay() {
    use crate::diagnostics::Snapshot;
    for scene in 0..SCENES.len() {
        let mut m = Model::new(scene).unwrap();
        for _ in 0..720 {
            m.step().unwrap();
        }
        m.validate_layout().unwrap();
        Snapshot::capture(&m, None).replay().unwrap();
    }
}

#[test]
fn fed_full_ring_has_no_extra_node_slot_and_feeder_removal_rejoins() {
    let mut m = Model::new(4).unwrap();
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
    assert!(count <= 112, "ring accepted {count} items");
    m.erase(&[coord(-1, 2)]).unwrap();
    assert!(!m.cells[&coord(0, 2)].is_merge());
    m.validate_layout().unwrap();
    for _ in 0..120 {
        m.step().unwrap();
    }
}

#[test]
fn legacy_route_spacing_snapshots_load_but_removed_mode_is_rejected() {
    use crate::diagnostics::Snapshot;
    use serde_json::{Value, json};
    let mut m = Model::new(7).unwrap();
    for _ in 0..90 {
        m.step().unwrap();
    }
    let mut value = serde_json::to_value(Snapshot::capture(&m, None)).unwrap();
    assert!(value["state"].get("conservative").is_none());
    assert!(
        value["operations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|op| op["operation"] != "mode")
    );
    value["state"]["conservative"] = Value::Bool(false);
    for segment in value["state"]["segments"].as_array_mut().unwrap() {
        segment["node_hold"] =
            format!("{} / output None", segment["node_hold"].as_str().unwrap()).into();
    }
    value["operations"].as_array_mut().unwrap().insert(
        0,
        json!({
            "operation": "mode", "conservative": false
        }),
    );
    let old = Snapshot::decode(&serde_json::to_vec(&value).unwrap()).unwrap();
    old.replay().unwrap();
    assert_eq!(
        old.resume().unwrap().sim.export().unwrap(),
        m.sim.export().unwrap()
    );
    value["operations"][0]["conservative"] = Value::Bool(true);
    assert!(
        Snapshot::decode(&serde_json::to_vec(&value).unwrap())
            .unwrap_err()
            .contains("已删除")
    );
    value["operations"][0]["conservative"] = Value::Bool(false);
    value["state"]["conservative"] = Value::Bool(true);
    assert!(
        Snapshot::decode(&serde_json::to_vec(&value).unwrap())
            .unwrap_err()
            .contains("已删除")
    );
}

#[test]
fn merge_priority_edits_replay_and_resume_with_a_continuous_journal() {
    use crate::diagnostics::Snapshot;
    let mut m = Model::new(7).unwrap();
    for _ in 0..231 {
        m.step().unwrap();
    }
    m.set_merge_priorities(coord(0, 0), &[0, 4, 4]).unwrap();
    for _ in 0..369 {
        m.step().unwrap();
    }
    let snapshot: Snapshot =
        serde_json::from_slice(&serde_json::to_vec(&Snapshot::capture(&m, None)).unwrap()).unwrap();
    let mut resumed = snapshot.resume().unwrap();
    snapshot.replay().unwrap();
    for _ in 0..600 {
        m.step().unwrap();
        resumed.step().unwrap();
        assert_eq!(m.sim.export().unwrap(), resumed.sim.export().unwrap());
        assert_eq!(m.sim.stats(), resumed.sim.stats());
    }
    Snapshot::capture(&resumed, None).replay().unwrap();
    let mut obsolete = Snapshot::capture(&m, None);
    obsolete.state.as_mut().unwrap().frame += 1;
    assert!(obsolete.replay().is_err());
    assert_eq!(
        obsolete.replay_operations().unwrap().sim.stats(),
        m.sim.stats()
    );
}

#[test]
fn user_snapshot_layout_with_unequal_input_lengths_rotates_with_current_behavior() {
    use crate::diagnostics::Snapshot;
    // Portable geometry of snapshot-1795086702279236000-frame-654:
    // the two turning inputs are longer than the straight input.
    let mut original = Model::new(9).unwrap();
    let mut world = World::new();
    for y in -1..=1 {
        draw_belts(
            &mut world,
            &route(coord(-6, y), coord(-3, y), false),
            Direction::East,
        );
        world.insert(coord(-7, y), Tile::Source);
    }
    for (y, facing, input) in [
        (-1, Direction::South, Direction::North),
        (1, Direction::North, Direction::South),
    ] {
        world.insert(
            coord(-3, y),
            Tile::Belt {
                facing,
                input,
                branches: Vec::new(),
            },
        );
    }
    draw_belts(
        &mut world,
        &route(coord(-3, 0), coord(1, 0), false),
        Direction::East,
    );
    world.insert(coord(2, 0), Tile::Source);
    original.apply_world(world).unwrap();
    for _ in 0..654 {
        original.step().unwrap();
    }
    let snapshot = Snapshot::capture(&original, None);
    let mut m = snapshot.replay_operations().unwrap();
    let common = m.segment_at(coord(-3, 0)).unwrap();
    m.sim.capture_diagnostics(true);
    let mut slots = Vec::new();
    let consumed = m.sim.stats().consumed;
    for _ in 0..1200 {
        let frame = m.sim.step(None, None).unwrap();
        for r in frame.reservations {
            if let Output::Downstream { segment, input } = r.target
                && segment == common
            {
                slots.push(input);
            }
        }
        m.validate_layout().unwrap();
    }
    assert_eq!(slots.len(), 80);
    assert_eq!(m.sim.stats().consumed - consumed, 80);
    assert!(slots.windows(2).all(|pair| pair[1] == (pair[0] + 1) % 3));
}

#[test]
fn player_delete_updates_neighbors_and_preserves_remote_identities() {
    let mut m = Model::new(9).unwrap();
    m.apply_patch(draw_patch(
        &m.world,
        &route(coord(-4, 0), coord(4, 0), false),
        Direction::East,
    ))
    .unwrap();
    m.apply_patch(draw_patch(
        &m.world,
        &route(coord(0, 0), coord(0, 2), false),
        Direction::South,
    ))
    .unwrap();
    let remote = coord(50, 50);
    m.apply_patch(
        [(
            remote,
            Some(Tile::Belt {
                facing: Direction::East,
                input: Direction::West,
                branches: vec![],
            }),
        )]
        .into(),
    )
    .unwrap();
    let remote_id = m.segment_at(remote).unwrap();
    let remote_cell = m.sim.cell_at(remote).unwrap().0;
    m.erase(&[coord(0, 1), coord(0, 2)]).unwrap();
    assert!(!m.cells[&coord(0, 0)].is_split());
    assert!(matches!(&m.world[&coord(0, 0)], Tile::Ports { .. }));
    assert_eq!(m.segment_at(remote), Some(remote_id));
    assert_eq!(m.sim.cell_at(remote).unwrap().0, remote_cell);
    assert!(m.last_patch_work <= 100);
    m.validate_layout().unwrap();
    crate::diagnostics::Snapshot::capture(&m, None)
        .replay()
        .unwrap();
}

#[test]
fn single_tile_patch_work_is_independent_of_world_size() {
    for n in [1024, 16384] {
        let mut m = Model::new(9).unwrap();
        let path: Vec<_> = (0..n).map(|x| coord(x, 0)).collect();
        m.apply_patch(draw_patch(&m.world, &path, Direction::East))
            .unwrap();
        let p = coord(n / 2, 0);
        m.apply_patch([(p, None)].into()).unwrap();
        assert!(m.last_patch_work <= 50);
        assert_eq!(m.sim.stats().segments, 2);
        assert!(m.sim.last_attempt().unwrap().edit_work.splits <= 4);
        m.apply_patch(draw_patch(&m.world, &[p], Direction::East))
            .unwrap();
        assert_eq!(m.sim.stats().segments, 1);
        m.validate_layout().unwrap();
    }
}

#[test]
fn ten_thousand_successful_and_failed_patches_keep_history_and_indices_bounded() {
    let mut m = Model::new(9).unwrap();
    let p = coord(0, 0);
    m.apply_patch([(coord(1, 0), Some(Tile::Source))].into())
        .unwrap();
    let initial_operations = m.recorder.as_ref().unwrap().operations.len();
    let invalid = Tile::Belt {
        facing: Direction::East,
        input: Direction::West,
        branches: vec![Direction::East; 3],
    };
    for i in 0..10_000 {
        if i % 4 == 0 {
            assert!(m.apply_patch([(p, Some(invalid.clone()))].into()).is_err());
        } else if m.world.contains_key(&p) {
            m.apply_patch([(p, None)].into()).unwrap();
        } else {
            m.apply_patch(draw_patch(&m.world, &[p], Direction::East))
                .unwrap();
        }
        assert!(m.last_patch_work <= 10);
        assert!(m.sim.stats().segments <= 1);
        assert!(m.sim.stats().storage_blocks <= 1);
        assert_eq!(
            m.recorder.as_ref().unwrap().operations.len(),
            initial_operations + i + 1
        );
        if i % 101 == 0 {
            m.validate_layout().unwrap();
        }
    }
    let snapshot = crate::diagnostics::Snapshot::failure(&m).unwrap();
    assert_eq!(snapshot.operations.len(), initial_operations + 9_997);
    snapshot.replay().unwrap();
    crate::diagnostics::Snapshot::capture(&m, None)
        .replay()
        .unwrap();
}

#[test]
fn legacy_schema_refuses_replay_and_explicitly_migrates_final_physical_state() {
    use crate::diagnostics::Snapshot;
    let mut m = Model::new(0).unwrap();
    m.step().unwrap();
    m.apply_patch([(coord(-1, 2), Some(Tile::Source))].into())
        .unwrap();
    let mut value = serde_json::to_value(Snapshot::capture(&m, None)).unwrap();
    value["schema"] = 3.into();
    // A real legacy tile has only facing/input/branches; arm records retain
    // the complete physical ports independently of that display shorthand.
    for row in value["state"]["world"].as_array_mut().unwrap() {
        let tile = &row[2];
        if tile["kind"] == "ports" {
            let ports = tile["ports"].as_array().unwrap();
            let inputs: Vec<_> = ports
                .iter()
                .enumerate()
                .filter(|(_, p)| p.as_u64() == Some(1))
                .map(|(i, _)| i)
                .collect();
            let outputs: Vec<_> = ports
                .iter()
                .enumerate()
                .filter(|(_, p)| p.as_u64() == Some(2))
                .map(|(i, _)| i)
                .collect();
            row[2] = serde_json::json!({"kind":"belt","input":inputs[0],
                "facing":outputs[0],"branches":outputs[1..]});
        }
    }
    value["state"]["frame"] = 999.into();
    let old = Snapshot::decode(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(old.replay().err().unwrap().contains("旧快照不支持严格重放"));
    assert!(old.replay_operations().is_err());
    let migrated = old.resume().unwrap();
    assert_eq!(migrated.sim.stats().frame, 0);
    assert_eq!(migrated.sim.stats().items, m.sim.stats().items);
    assert_eq!(migrated.world, m.world);
    let points = |m: &Model| {
        let mut points: Vec<_> = m
            .sim
            .export()
            .unwrap()
            .iter()
            .map(|i| m.sim.grid_point(i.0).unwrap())
            .collect();
        points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        points
    };
    assert!(
        points(&migrated)
            .iter()
            .zip(points(&m))
            .all(|(a, b)| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12))
    );
    Snapshot::capture(&migrated, None).replay().unwrap();
    let layout = old.import_layout().unwrap();
    assert_eq!(layout.world, m.world);
    assert_eq!(layout.sim.stats().items, 0);
    Snapshot::capture(&layout, None).replay().unwrap();
}
