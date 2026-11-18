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
fn initial_seed_rejects_even_sub_ulp_minimum_spacing_shortfall() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_grid(&[vec![cell(0), cell(1)]], &[]).unwrap();
    let just_above_half = f64::from_bits(0.5f64.to_bits() + 1);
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
fn rebuilding_a_grid_keeps_sub_ulp_motion_compensation() {
    let config = Config {
        speed: 1e-18,
        dt: 1.0,
        minimum: 0.25,
    };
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
fn rounded_cell_boundary_does_not_reassign_or_delete_an_item() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.rebuild_grid(&[vec![cell(0), cell(1)]], &[]).unwrap();
    sim.seed_grid_items(&[(cell(0).position, 0.5)]).unwrap();
    for _ in 0..30 {
        sim.step(None, None).unwrap();
    }
    // 30 * the binary dt is just below 0.5, despite the display rounding to 1.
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
