use rust_conveyor::grid::{Cell, Coord, Direction};
use rust_conveyor::simulation::{Config, Simulator};
use rust_conveyor::{Error, ItemId, LogicalKey};

fn cell(x: i32) -> Cell {
    Cell::ordinary(Coord { x, y: 0 }, Direction::West, Direction::East)
}

#[test]
fn failed_world_join_preserves_all_queues_cells_stats_and_ids() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    let a = sim.add_grid_path(LogicalKey(10), &[cell(0)]).unwrap();
    let b = sim.add_grid_path(LogicalKey(11), &[cell(1)]).unwrap();
    // Free neighboring paths may be closer than the minimum across their
    // disconnected seam. Joining that seam must reject rather than move items.
    sim.seed_grid_items(&[(cell(0).position, 0.99), (cell(1).position, 0.0)])
        .unwrap();
    let before = sim.export().unwrap();
    let stats = sim.stats();
    let cell_ids = [
        sim.cell_at(cell(0).position).unwrap().0,
        sim.cell_at(cell(1).position).unwrap().0,
    ];
    assert!(sim.rebuild_grid(&[vec![cell(0), cell(1)]], &[]).is_err());
    assert_eq!(sim.export().unwrap(), before);
    assert_eq!(sim.stats(), stats);
    assert_eq!(sim.locate_cell(cell_ids[0]).unwrap(), (a, 0));
    assert_eq!(sim.locate_cell(cell_ids[1]).unwrap(), (b, 0));
    sim.validate().unwrap();
}

#[test]
fn failed_initial_seed_does_not_publish_items_or_allocate_ids() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_grid(&[vec![cell(0), cell(1)]], &[]).unwrap();
    assert!(
        sim.seed_grid_items(&[(cell(0).position, 0.5), (cell(0).position, 0.6)])
            .is_err()
    );
    assert_eq!(sim.stats().items, 0);
    assert_eq!(sim.stats().initial, 0);
    assert!(sim.locate(ItemId(1)).is_err());
    sim.seed_grid_items(&[(cell(0).position, 0.5)]).unwrap();
    assert_eq!(
        sim.grid_location(ItemId(1)).unwrap().position,
        cell(0).position
    );
    assert_eq!(sim.stats().frame, 0);
    sim.validate().unwrap();
}

#[test]
fn source_collision_and_duplicate_geometry_do_not_publish_topology() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_grid(&[vec![cell(0), cell(1)]], &[]).unwrap();
    sim.seed_grid_items(&[(cell(0).position, 0.5)]).unwrap();
    sim.step(None, None).unwrap();
    let before = sim.export().unwrap();
    let stats = sim.stats();
    let id = sim.cell_at(cell(0).position).unwrap().0;
    assert!(
        sim.rebuild_grid(&[vec![cell(0), cell(1)]], &[cell(1).position])
            .is_err()
    );
    assert!(
        sim.rebuild_grid(&[vec![cell(0)], vec![cell(0)]], &[])
            .is_err()
    );
    assert_eq!(sim.export().unwrap(), before);
    assert_eq!(sim.stats(), stats);
    assert_eq!(sim.cell_at(cell(0).position).unwrap().0, id);
    sim.validate().unwrap();
}

#[test]
fn initial_seed_rejects_even_single_unit_minimum_spacing_shortfall() {
    let config = Config::default();
    let mut sim = Simulator::new(config).unwrap();
    sim.rebuild_grid(&[vec![cell(0), cell(1)]], &[]).unwrap();
    let half = config.half_cell_units().unwrap();
    let just_above_half = config.units_to_meters(half + 1);
    assert_eq!(
        sim.seed_grid_items(&[
            (cell(0).position, 0.75),
            (cell(0).position, just_above_half)
        ]),
        Err(Error::InsufficientSpace)
    );
    assert_eq!(sim.stats().items, 0);
    assert_eq!(sim.stats().initial, 0);
    sim.seed_grid_items(&[(cell(0).position, 0.75), (cell(0).position, 0.5)])
        .unwrap();
    assert_eq!(sim.stats().items, 2);
    sim.validate().unwrap();
}

#[test]
fn rebuilding_a_grid_keeps_exact_single_unit_motion() {
    let config = Config::fixed(10_000_000, 1, 2_500_000);
    let paths = [vec![cell(0), cell(1)]];
    let mut edited = Simulator::new(config).unwrap();
    let mut reference = Simulator::new(config).unwrap();
    for sim in [&mut edited, &mut reference] {
        sim.rebuild_grid(&paths, &[]).unwrap();
        sim.seed_grid_items(&[(cell(0).position, 0.75), (cell(0).position, 0.5)])
            .unwrap();
    }
    let before = reference.export().unwrap();
    for _ in 0..800 {
        edited.step(None, None).unwrap();
        reference.step(None, None).unwrap();
        edited.rebuild_grid(&paths, &[]).unwrap();
        let locations = |sim: &Simulator| {
            sim.export()
                .unwrap()
                .into_iter()
                .map(|(id, _, position)| (id, position))
                .collect::<Vec<_>>()
        };
        assert_eq!(locations(&edited), locations(&reference));
    }
    assert_ne!(reference.export().unwrap(), before);
    edited.validate().unwrap();
}

#[test]
fn exact_fixed_point_cell_boundary_and_one_unit_interior_ownership() {
    let config = Config::default();
    // 30 ticks of 1/60 m from 0.5 m reaches cell(1) at progress 0.0 exactly.
    let mut exact = Simulator::new(config).unwrap();
    exact.rebuild_grid(&[vec![cell(0), cell(1)]], &[]).unwrap();
    exact.seed_grid_items(&[(cell(0).position, 0.5)]).unwrap();
    for _ in 0..30 {
        exact.step(None, None).unwrap();
    }
    let at_boundary = exact.grid_location(ItemId(1)).unwrap();
    assert_eq!(at_boundary.position, cell(1).position);
    assert_eq!(at_boundary.progress, 0.0);

    // Starting 1 unit earlier stays strictly inside cell(0) after 30 ticks.
    let half = config.half_cell_units().unwrap();
    let mut sim = Simulator::new(config).unwrap();
    sim.rebuild_grid(&[vec![cell(0), cell(1)]], &[]).unwrap();
    sim.seed_grid_items(&[(cell(0).position, config.units_to_meters(half - 1))])
        .unwrap();
    for _ in 0..30 {
        sim.step(None, None).unwrap();
    }
    let before = sim.grid_location(ItemId(1)).unwrap();
    assert_eq!(before.position, cell(0).position);
    sim.rebuild_grid(&[vec![cell(0)]], &[]).unwrap();
    let after = sim.grid_location(ItemId(1)).unwrap();
    assert_eq!(after.cell, before.cell);
    assert_eq!(after.position, before.position);
    assert_eq!(after.progress, before.progress);
    assert_eq!(sim.stats().removed, 0);
    sim.validate().unwrap();
}
