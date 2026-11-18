use crate::model::*;
use rust_conveyor::grid::Direction;
use rust_conveyor::ports::{Input, Output};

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
            .any(|i| matches!(i, Input::Producer { .. }))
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
