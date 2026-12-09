use rust_conveyor::ports::{Input, Output};
use rust_conveyor::simulation::{Config, Fault, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{Error, ItemId, LogicalKey, SegmentId};
#[path = "support/reference.rs"]
#[allow(dead_code)]
mod reference;

#[test]
fn pointwise_interval_oracle_matches_conservative_ring_with_internal_gap() {
    for reverse in [false, true] {
        let (mut sim, ids) = single_gap_ring(8, reverse);
        let config = sim.config();
        let mut oracle = reference::RingReference {
            queues: ids
                .iter()
                .map(|&id| {
                    let o = sim.object(id).unwrap();
                    (0..o.queue.len())
                        .map(|i| {
                            (
                                o.queue.at(i).unwrap().0,
                                1.0
                                    - config.units_to_meters(
                                        o.queue.prefix_distance(i + 1).unwrap() as u64,
                                    ),
                            )
                        })
                        .collect()
                })
                .collect(),
            lengths: vec![1.0; ids.len()],
            minimum: config.minimum_meters(),
        };
        for frame in 0..1000 {
            oracle.step(config.step_meters());
            sim.step(None, None).unwrap();
            for (i, queue) in oracle.queues.iter().enumerate() {
                assert_eq!(sim.object(ids[i]).unwrap().queue.len(), queue.len());
                for &(item, pos) in queue {
                    let (owner, actual) = sim.locate(item).unwrap();
                    assert_eq!(owner, ids[i], "frame={frame} item={item:?}");
                    assert!((pos - actual).abs() < 1e-11, "frame={frame} {pos} {actual}");
                }
            }
        }
    }
}

fn ring(count: usize, minimum: f64, gap: f64, reverse: bool) -> (Simulator, Vec<SegmentId>) {
    let scale = 60 * 65_536;
    let config = Config::from_metric_scaled(scale, 1.0, 1.0 / 60.0, minimum).unwrap();
    let mut sim = Simulator::new(config).unwrap();
    let mut ids = vec![SegmentId(0); count];
    for ordinal in 0..count {
        let i = if reverse {
            count - 1 - ordinal
        } else {
            ordinal
        };
        // All entrances initially have less than minimum. Internal gap in
        // logical segment 0; rational binary fixtures avoid invalid seams.
        let distances = [
            0.125,
            minimum,
            minimum + if i == 0 { gap } else { 0.0 },
            minimum,
        ];
        ids[i] = sim
            .add_segment_with_key(LogicalKey(i as u128 + 10), 1, &distances)
            .unwrap();
    }
    for i in 0..count {
        sim.link(ids[i], ids[(i + 1) % count], 0).unwrap();
    }
    (sim, ids)
}

fn ordered_positions(sim: &Simulator, ids: &[SegmentId]) -> Vec<f64> {
    let config = sim.config();
    ids.iter()
        .flat_map(|&id| {
            let o = sim.object(id).unwrap();
            (0..o.queue.len()).map(move |i| {
                1.0 - config.units_to_meters(o.queue.prefix_distance(i + 1).unwrap() as u64)
            })
        })
        .collect()
}

fn single_gap_ring(count: usize, reverse: bool) -> (Simulator, Vec<SegmentId>) {
    let gap = 1.0 / 128.0;
    let slack = gap / count as f64;
    let minimum = (1.0 - slack) / 4.0;
    let scale = 60 * 65_536;
    let config = Config::from_metric_scaled(scale, 1.0, 1.0 / 60.0, minimum).unwrap();
    let mut sim = Simulator::new(config).unwrap();
    let mut ids = vec![SegmentId(0); count];
    for ordinal in 0..count {
        let i = if reverse {
            count - 1 - ordinal
        } else {
            ordinal
        };
        let head = 0.125 - (count - 1 - i) as f64 * slack;
        ids[i] = sim
            .add_segment_with_key(
                LogicalKey(10 + i as u128),
                1,
                &[
                    head,
                    minimum,
                    minimum + if i == 0 { gap } else { 0.0 },
                    minimum,
                ],
            )
            .unwrap();
    }
    for i in 0..count {
        let down = ids[(i + 1) % count];
        assert_eq!(
            sim.object(ids[i]).unwrap().queue.head_distance().unwrap()
                + sim.object(down).unwrap().entrance_space_units(),
            config.minimum as i64
        );
        sim.link(ids[i], down, 0).unwrap();
    }
    (sim, ids)
}

#[test]
fn sub_delta_internal_gap_progresses_propagates_and_keeps_cyclic_order() {
    // Exactly one internal gap < Δ; every initial cross-seam spacing is
    // exactly minimum. No accidentally helpful distributed seam gaps.
    for count in [2, 8, 32] {
        let (mut sim, ids) = single_gap_ring(count, false);
        assert!(
            ids.iter()
                .all(|&id| sim.object(id).unwrap().entrance_space() < sim.config().minimum_meters())
        );
        let initial: Vec<_> = sim.export().unwrap().iter().map(|x| x.0).collect();
        let circumference = count as f64;
        let global = |sim: &Simulator, item| {
            let (owner, pos) = sim.locate(item).unwrap();
            ids.iter().position(|&id| id == owner).unwrap() as f64 + pos
        };
        let mut previous: Vec<_> = initial.iter().map(|&item| global(&sim, item)).collect();
        let mut traveled = vec![0.0; initial.len()];
        for frame in 0..1200 {
            let f = sim
                .step(None, None)
                .unwrap_or_else(|e| panic!("count={count} frame={frame} {e:?}"));
            assert_eq!(f.planning.finalizations, count as u64);
            assert!(f.planning.seed_predictions <= count as u64);
            assert!(f.planning.notifications <= count as u64);
            assert!(f.planning.enqueues <= count as u64);
            for (i, &item) in initial.iter().enumerate() {
                let now = global(&sim, item);
                let moved = (now - previous[i]).rem_euclid(circumference);
                assert!(
                    moved <= sim.config().step_meters() + 1e-12,
                    "teleport {moved}"
                );
                traveled[i] += moved;
                previous[i] = now;
            }
            let mut positions = previous.clone();
            positions.sort_by(f64::total_cmp);
            for i in 0..positions.len() {
                let spacing =
                    (positions[(i + 1) % positions.len()] - positions[i]).rem_euclid(circumference);
                assert!(
                    spacing + 1e-12 >= sim.config().minimum_meters(),
                    "spacing={spacing}"
                );
            }
            assert_eq!(sim.stats().items, initial.len());
        }
        assert!(
            traveled.iter().all(|&d| d > 0.02),
            "gap never propagated: {traveled:?}"
        );
        sim.validate().unwrap();
    }
}

#[test]
fn logical_keys_determine_same_ring_despite_reversed_handle_allocation() {
    let (mut a, ids_a) = single_gap_ring(8, false);
    let (mut b, ids_b) = single_gap_ring(8, true);
    for _ in 0..1000 {
        a.step(None, None).unwrap();
        b.step(None, None).unwrap();
        assert_eq!(ordered_positions(&a, &ids_a), ordered_positions(&b, &ids_b));
    }
}

#[test]
fn full_ring_external_producer_waits_and_device_rewire_is_safe() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    // 9 items on `a` (0.0 + 8 * 0.25 = 2.0, zero entrance room) and 8 items on
    // `b` (0.0 + 7 * 0.25 = 1.75, 0.25 m entrance room) form a completely full
    // 17-item ring once `a` becomes a merge junction receiving `b` on its side port.
    let a = sim
        .add_generated_with_key(LogicalKey(100), 2, 9, |i| if i == 0 { 0.0 } else { 0.25 })
        .unwrap();
    let b = sim
        .add_generated_with_key(LogicalKey(200), 2, 8, |i| if i == 0 { 0.0 } else { 0.25 })
        .unwrap();
    sim.link(a, b, 0).unwrap();
    let f = sim
        .step(
            Some(Edit::Junction {
                segment: a,
                at: 0.0,
                side: Some(b),
            }),
            None,
        )
        .unwrap();
    let EditResult::Junction { node, .. } = f.edit.unwrap() else {
        panic!()
    };
    sim.set_input(
        node,
        0,
        Input::Producer {
            enabled: true,
            quota: 64,
        },
    )
    .unwrap();
    for frame in 0..1000 {
        sim.step(None, None)
            .unwrap_or_else(|e| panic!("device frame={frame} {e:?}"));
        assert_eq!(sim.stats().produced, 0);
        sim.validate().unwrap();
    }
    sim.step(
        Some(Edit::JunctionInput {
            node,
            slot: 0,
            input: Input::Free,
        }),
        None,
    )
    .unwrap();
    sim.validate().unwrap();
}

#[test]
fn scattered_micro_gaps_progress_without_large_entrance_space() {
    let (mut sim, ids) = ring(8, 4095.0 / 16384.0, 1.0 / 16384.0, false);
    let before = ordered_positions(&sim, &ids);
    for _ in 0..240 {
        sim.step(None, None).unwrap();
    }
    assert_ne!(ordered_positions(&sim, &ids), before);
    sim.validate().unwrap();
}

#[test]
fn internal_gap_in_deep_avl_reaches_heads_without_scanning_items() {
    let length = 4096u32;
    let count = 16384usize;
    let scale = 60 * 65_536 * 64;
    let gap = 1.0 / 128.0;
    let minimum = (length as f64 - gap / 2.0) / count as f64;
    let config = Config::from_metric_scaled(scale, 1.0, 1.0 / 60.0, minimum).unwrap();
    let mut sim = Simulator::new(config).unwrap();
    let a = sim
        .add_generated_with_key(LogicalKey(10), length, count, |i| {
            if i == 0 {
                0.125 - gap / 2.0
            } else {
                minimum + if i == count / 2 { gap } else { 0.0 }
            }
        })
        .unwrap();
    let b = sim
        .add_generated_with_key(LogicalKey(20), length, count, |i| {
            if i == 0 { 0.125 } else { minimum }
        })
        .unwrap();
    sim.link(a, b, 0).unwrap();
    sim.link(b, a, 0).unwrap();
    let tracked = [
        ItemId(1),
        ItemId(count as u64 / 2),
        ItemId(count as u64),
        ItemId(count as u64 + 1),
    ];
    let global = |sim: &Simulator, item| {
        let (owner, pos) = sim.locate(item).unwrap();
        pos + if owner == b { length as f64 } else { 0.0 }
    };
    let before = tracked.map(|item| global(&sim, item));
    for _ in 0..600 {
        let f = sim.step(None, None).unwrap();
        assert!(f.work.visited_items < 1024);
        assert!(f.planning.boundary_queries < 40);
    }
    for (i, item) in tracked.into_iter().enumerate() {
        assert!((global(&sim, item) - before[i]).rem_euclid(length as f64 * 2.0) > 0.01);
    }
    sim.validate().unwrap();
}

#[test]
fn tight_ring_without_boundary_items_stops_and_empty_ring_is_legal() {
    let (mut sim, _) = ring(8, 0.25, 0.0, false);
    let before = sim.export().unwrap();
    for _ in 0..120 {
        let f = sim.step(None, None).unwrap();
        assert_eq!(f.planning.seeds, 0);
        assert_eq!(sim.export().unwrap(), before);
    }
    let mut empty = Simulator::new(Config::default()).unwrap();
    let a = empty.add_segment(1, &[]).unwrap();
    let b = empty.add_segment(1, &[]).unwrap();
    empty.link(a, b, 0).unwrap();
    empty.link(b, a, 0).unwrap();
    empty.step(None, None).unwrap();
    empty.validate().unwrap();
}

#[test]
fn last_merge_self_link_bad_closure_and_duplicate_keys_are_atomic() {
    let mut sim = Simulator::new(Config {
        step: 0,
        ..Config::default()
    })
    .unwrap();
    let a = sim.add_segment_with_key(LogicalKey(10), 1, &[0.0]).unwrap();
    assert_eq!(sim.link(a, a, 0), Err(Error::Cycle));
    assert_eq!(
        sim.add_segment_with_key(LogicalKey(10), 1, &[]),
        Err(Error::DuplicateKey)
    );
    let b = sim.add_segment(1, &[0.0, 0.25, 0.25, 0.25, 0.25]).unwrap();
    assert_eq!(sim.link(a, b, 0), Err(Error::InsufficientSpace));
    let c = sim.add_segment(1, &[]).unwrap();
    sim.link(c, a, 0).unwrap();
    let before = sim.export().unwrap();
    assert_eq!(
        sim.step(
            Some(Edit::Connect {
                upstream: a,
                downstream: c
            }),
            None
        )
        .unwrap_err(),
        Error::Cycle
    );
    assert_eq!(sim.export().unwrap(), before);
    sim.validate().unwrap();
}

#[test]
fn seed_plan_motion_commit_failures_stop_world_without_recovery() {
    for fault in [
        Fault::AfterSeed,
        Fault::AfterPlan,
        Fault::AfterMotion(1),
        Fault::AfterCommit,
        Fault::FinalCheck,
    ] {
        let (mut a, _) = ring(2, 255.0 / 1024.0, 1.0 / 256.0, false);
        assert_eq!(a.step(None, Some(fault)).unwrap_err(), Error::Injected);
        assert!(a.last_attempt().unwrap().planning.seed_predictions > 0);
        assert_eq!(a.last_attempt().unwrap().work.undo_entries, 0);
        assert_eq!(a.failure(), Some(&Error::Injected));
        assert_eq!(a.step(None, None).unwrap_err(), Error::Stopped);
    }
}

#[test]
fn ring_cut_reconnect_and_explicit_edit_key_conflict_roll_back() {
    let mut sim = Simulator::new(Config {
        step: 0,
        ..Config::default()
    })
    .unwrap();
    let a = sim
        .add_segment_with_key(LogicalKey(100), 2, &[0.125, 0.25])
        .unwrap();
    let b = sim
        .add_segment_with_key(LogicalKey(200), 2, &[0.125, 0.25])
        .unwrap();
    sim.link(a, b, 0).unwrap();
    sim.link(b, a, 0).unwrap();
    let before = sim.export().unwrap();
    assert_eq!(
        sim.step_with_keys(
            Some(Edit::Cut {
                segment: a,
                at: 1.0
            }),
            &[LogicalKey(300), LogicalKey(200)],
            None
        )
        .unwrap_err(),
        Error::DuplicateKey
    );
    assert_eq!(sim.export().unwrap(), before);
    sim.validate().unwrap();
    let f = sim
        .step_with_keys(
            Some(Edit::Cut {
                segment: a,
                at: 1.0,
            }),
            &[LogicalKey(300), LogicalKey(400)],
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
    assert_eq!(sim.object(upstream).unwrap().key, LogicalKey(300));
    assert_eq!(
        sim.object(b).unwrap().output,
        Output::Downstream {
            segment: upstream,
            input: 0
        }
    );
    assert_eq!(
        sim.object(b).unwrap().inputs[0],
        Input::Upstream(downstream)
    );
    sim.link(upstream, downstream, 0).unwrap();
    sim.validate().unwrap();
    assert!(sim.locate(ItemId(1)).is_ok());
}
