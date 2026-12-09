use rust_conveyor::ports::{Input, Output};
use rust_conveyor::simulation::{Config, Fault, Simulator};
use rust_conveyor::{Error, ItemId};
#[path = "support/reference.rs"]
#[allow(dead_code)]
mod reference;

#[test]
fn random_integer_splits_match_single_route_through_stop_and_resume() {
    use rust_conveyor::{LogicalKey, SegmentId};
    for trial in 0..12 {
        for reverse in [false, true] {
            let mut seed = 0xA11CEu64 + trial;
            let mut boundaries = vec![0u32, 16];
            for _ in 0..8 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                boundaries.push(1 + (seed % 15) as u32);
            }
            boundaries.sort();
            boundaries.dedup();
            let mut positions = Vec::new();
            let mut position = 15.875;
            while position > 0.0 {
                positions.push(position);
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                position -= 0.25 + (seed % 5) as f64 / 32.0;
            }
            let config = Config::from_metric(1.0, 0.25, 0.25).unwrap();
            let mut single = Simulator::new(config).unwrap();
            let distances: Vec<_> = positions
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    if i == 0 {
                        16.0 - p
                    } else {
                        positions[i - 1] - p
                    }
                })
                .collect();
            let one = single
                .add_segment_with_key(LogicalKey(100), 16, &distances)
                .unwrap();
            let mut split = Simulator::new(config).unwrap();
            let count = boundaries.len() - 1;
            let mut ids = vec![SegmentId(0); count];
            let mut mapped = vec![ItemId(0); positions.len()];
            for j in 0..count {
                let i = if reverse { count - 1 - j } else { j };
                let selected: Vec<_> = positions
                    .iter()
                    .enumerate()
                    .filter(|&(_, &p)| p >= boundaries[i] as f64 && p < boundaries[i + 1] as f64)
                    .map(|(k, &p)| (k, p - boundaries[i] as f64))
                    .collect();
                let length = boundaries[i + 1] - boundaries[i];
                let distances: Vec<_> = selected
                    .iter()
                    .enumerate()
                    .map(|(k, &(_, p))| {
                        if k == 0 {
                            length as f64 - p
                        } else {
                            selected[k - 1].1 - p
                        }
                    })
                    .collect();
                ids[i] = split
                    .add_segment_with_key(LogicalKey(i as u128), length, &distances)
                    .unwrap();
                for (k, &(ordinal, _)) in selected.iter().enumerate() {
                    mapped[ordinal] = split.object(ids[i]).unwrap().queue.at(k).unwrap().0;
                }
            }
            for pair in ids.windows(2) {
                split.link(pair[0], pair[1], 0).unwrap();
            }
            for frame in 0..240 {
                let enabled = frame % 80 >= 40;
                let output = Output::Consumer { enabled, quota: 1 };
                single.set_output(one, output).unwrap();
                split.set_output(*ids.last().unwrap(), output).unwrap();
                single.step(None, None).unwrap();
                split.step(None, None).unwrap();
                for (i, &item) in mapped.iter().enumerate() {
                    match (single.locate(ItemId(i as u64 + 1)), split.locate(item)) {
                        (Ok((_, p)), Ok((owner, local))) => {
                            let index = ids.iter().position(|&id| id == owner).unwrap();
                            let actual = local + boundaries[index] as f64;
                            assert!(
                                (p - actual).abs() < 1e-12,
                                "trial={trial} frame={frame}: {p}/{actual}"
                            );
                        }
                        (Err(Error::InvalidItem), Err(Error::InvalidItem)) => {}
                        other => panic!("trial={trial} frame={frame}: {other:?}"),
                    }
                }
                assert_eq!(single.stats().consumed, split.stats().consumed);
            }
            split.validate().unwrap();
        }
    }
}
#[test]
fn continuous_handoff_uses_space_released_during_frame() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    // The decimal example has an exact 0.25 gap. Construct the same legal
    // gap in binary rather than a ~1e-17 real compensated shortfall.
    let a = sim.add_segment(1, &[0.25 - (1.0 - 0.76)]).unwrap();
    let b = sim.add_segment(1, &[0.76]).unwrap();
    sim.link(a, b, 0).unwrap();
    let expected = reference::continuous_route(
        &[(ItemId(2), 1.24), (ItemId(1), 0.99)],
        2.0,
        0.25,
        1.0 / 60.0,
    );
    sim.step(None, None).unwrap();
    for (item, position) in expected {
        let (owner, local) = sim.locate(item).unwrap();
        assert_eq!(owner, b);
        assert!((local - (position - 1.0)).abs() < 1e-12);
    }
    assert_eq!(sim.stats().transferred, 1);
    sim.validate().unwrap();
}

#[test]
fn handoff_at_frame_start_spends_only_one_frame_of_motion() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    let a = sim.add_segment(1, &[0.0]).unwrap();
    let b = sim.add_segment(1, &[]).unwrap();
    sim.link(a, b, 0).unwrap();
    sim.step(None, None).unwrap();
    assert_eq!(sim.locate(ItemId(1)).unwrap().0, b);
    assert!((sim.locate(ItemId(1)).unwrap().1 - sim.config().step_meters()).abs() < 1e-12);
}

#[test]
fn continuous_handoff_stops_with_the_actual_frontier_mid_frame() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    let b = sim.add_segment(1, &[0.01, 0.25, 0.25, 0.25]).unwrap();
    let space = sim.object(b).unwrap().entrance_space();
    let a = sim.add_segment(1, &[0.25 - space]).unwrap();
    sim.link(a, b, 0).unwrap();
    sim.step(None, None).unwrap();
    assert_eq!(sim.locate(ItemId(5)).unwrap().0, b);
    assert!(sim.locate(ItemId(5)).unwrap().1.abs() < 1e-12);
    assert!((sim.locate(ItemId(4)).unwrap().1 - 0.25).abs() < 1e-12);
    sim.validate().unwrap();
}

#[test]
fn empty_target_keeps_the_next_boundary_in_its_safety_horizon() {
    let mut sim = Simulator::new(Config::from_metric(1.0, 0.25, 1.0).unwrap()).unwrap();
    let a = sim.add_segment(1, &[0.0]).unwrap();
    let empty = sim.add_segment(1, &[]).unwrap();
    let b = sim.add_segment(1, &[1.0]).unwrap();
    let c = sim.add_segment(1, &[0.0, 1.0]).unwrap();
    sim.link(a, empty, 0).unwrap();
    sim.link(empty, b, 0).unwrap();
    sim.link(b, c, 0).unwrap();
    sim.step(None, None).unwrap();
    assert_eq!(sim.locate(ItemId(1)).unwrap(), (empty, 0.0));
    assert_eq!(sim.locate(ItemId(2)).unwrap(), (b, 0.0));
    sim.validate().unwrap();
}

#[test]
fn transparent_port_counts_both_endpoints_when_delta_equals_minimum() {
    let mut sim = Simulator::new(Config::from_metric(1.0, 0.25, 0.25).unwrap()).unwrap();
    let a = sim.add_segment(1, &[0.0, 0.25]).unwrap();
    let b = sim.add_segment(1, &[]).unwrap();
    sim.link(a, b, 0).unwrap();
    let frame = sim.step(None, None).unwrap();
    assert_eq!(frame.stats.transferred, 2);
    assert_eq!(sim.locate(ItemId(1)).unwrap(), (b, 0.25));
    assert_eq!(sim.locate(ItemId(2)).unwrap(), (b, 0.0));
    sim.validate().unwrap();
}

#[test]
fn segment_length_configuration_is_checked_before_allocating_ids() {
    for minimum in [1.0, 1.25] {
        let mut sim = Simulator::new(Config::from_metric(1.0, 0.25, minimum).unwrap()).unwrap();
        if minimum == 1.0 {
            assert!(sim.add_segment(1, &[]).is_ok());
        } else {
            assert_eq!(sim.add_segment(1, &[]), Err(Error::InvalidConfig));
            assert_eq!(sim.add_segment(2, &[]).unwrap().0, 1);
        }
    }
    let mut sim = Simulator::new(Config::from_metric(1.0, 1.0, 1.0).unwrap()).unwrap();
    assert_eq!(sim.add_segment(1, &[]), Err(Error::InvalidConfig));
}

#[test]
fn ordinary_link_rejects_illegal_continuous_initial_spacing_atomically() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    let a = sim.add_segment(1, &[0.0]).unwrap();
    let b = sim.add_segment(1, &[0.76]).unwrap();
    let before = sim.export().unwrap();
    assert_eq!(sim.link(a, b, 0), Err(Error::InsufficientSpace));
    assert_eq!(sim.export().unwrap(), before);
    assert_eq!(sim.object(a).unwrap().output, Output::Free);
    assert_eq!(sim.object(b).unwrap().inputs[0], Input::Free);
    sim.validate().unwrap();
}

#[test]
fn production_uses_post_motion_space_and_compact_placement() {
    let mut s = Simulator::new(Config::default()).unwrap();
    let a = s.add_segment(4, &[3.76]).unwrap();
    s.set_input(
        a,
        0,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    let f = s.step(None, None).unwrap();
    assert_eq!(f.stats.produced, 1);
    assert!((s.locate(ItemId(2)).unwrap().1 - (0.24 + 1.0 / 60.0 - 0.25)).abs() < 1e-12);
    assert_eq!(
        s.object(a).unwrap().queue.at(1).unwrap().1,
        s.config().minimum as i64
    );
    s.validate().unwrap();
}

#[test]
fn transfers_continue_in_the_same_frame_and_keep_ids() {
    let mut s = Simulator::new(Config::default()).unwrap();
    let a = s.add_segment(1, &[0.0]).unwrap();
    let b = s.add_segment(1, &[]).unwrap();
    s.link(a, b, 0).unwrap();
    s.step(None, None).unwrap();
    assert_eq!(s.locate(ItemId(1)).unwrap().0, b);
    assert!((s.locate(ItemId(1)).unwrap().1 - 1.0 / 60.0).abs() < 1e-12);
    s.step(None, None).unwrap();
    assert!((s.locate(ItemId(1)).unwrap().1 - 2.0 / 60.0).abs() < 1e-12);
    assert_eq!(s.stats().transferred, 1);
    s.validate().unwrap();
}

#[test]
fn target_released_space_is_used_at_the_safe_arrival_time() {
    let mut s = Simulator::new(Config::default()).unwrap();
    let a = s.add_segment(1, &[0.25 - (1.0 - 0.76)]).unwrap();
    let b = s.add_segment(1, &[0.76]).unwrap();
    s.link(a, b, 0).unwrap();
    s.step(None, None).unwrap();
    assert_eq!(s.locate(ItemId(1)).unwrap().0, b);
    assert!((s.locate(ItemId(1)).unwrap().1 - (1.0 / 60.0 - 0.01)).abs() < 1e-12);
}

#[test]
fn all_failure_phases_report_original_error_and_stop_without_recovery() {
    for fault in [
        Fault::AfterEdit,
        Fault::AfterMotion(1),
        Fault::AfterCommit,
        Fault::FinalCheck,
    ] {
        let mut s = Simulator::new(Config::default()).unwrap();
        let a = s.add_segment(4, &[0.0, 0.251, 0.251]).unwrap();
        let b = s.add_segment(4, &[2.0]).unwrap();
        s.set_output(
            a,
            Output::Consumer {
                enabled: true,
                quota: 1,
            },
        )
        .unwrap();
        s.set_input(
            b,
            0,
            Input::Producer {
                enabled: true,
                quota: 1,
            },
        )
        .unwrap();
        assert_eq!(s.step(None, Some(fault)).unwrap_err(), Error::Injected);
        assert_eq!(s.failure(), Some(&Error::Injected));
        let attempt = s.last_attempt().unwrap();
        assert_eq!(attempt.rollback_ns, 0);
        assert_eq!(attempt.work.undo_entries, 0);
        assert_eq!(attempt.work.undo_restored, 0);
        assert_eq!(attempt.geometry.undo_entries, 0);
        assert_eq!(s.step(None, None).unwrap_err(), Error::Stopped);
        assert_eq!(s.add_segment(1, &[]).unwrap_err(), Error::Stopped);
        assert_eq!(s.set_output(a, Output::Free).unwrap_err(), Error::Stopped);
    }
}

#[test]
fn randomized_chain_matches_individual_positions_in_both_segment_orders() {
    for reverse in [false, true] {
        // Exact binary geometry makes port decisions identical in this
        // independent absolute-position model; default-dt error is tested in motion.
        let mut sim = Simulator::new(Config::from_metric(1.0, 1.0 / 64.0, 0.25).unwrap()).unwrap();
        let mut ids = [rust_conveyor::SegmentId(0); 4];
        let mut queues = vec![Vec::new(); 4];
        let mut last_id = 0;
        for j in 0..4 {
            let i = if reverse { 3 - j } else { j };
            ids[i] = sim
                .add_segment(4, &[0.0, 0.3125, 0.40625, 0.3125, 0.75])
                .unwrap();
            for k in 0..5 {
                last_id += 1;
                queues[i].push((ItemId(last_id), sim.locate(ItemId(last_id)).unwrap().1));
                assert_eq!(
                    sim.object(ids[i]).unwrap().queue.at(k).unwrap().0,
                    ItemId(last_id)
                );
            }
        }
        for i in 0..3 {
            sim.link(ids[i], ids[i + 1], 0).unwrap();
        }
        let mut reference = reference::Reference {
            queues,
            lengths: vec![4.0; 4],
            last_id,
            produced: 0,
            consumed: 0,
        };
        let mut seed = 0xC0FFEEu64;
        for frame in 0..1000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let producer = seed & 7 != 0;
            let consumer = seed & 16 != 0;
            sim.set_input(
                ids[0],
                0,
                Input::Producer {
                    enabled: producer,
                    quota: 1,
                },
            )
            .unwrap();
            sim.set_output(
                ids[3],
                Output::Consumer {
                    enabled: consumer,
                    quota: 1,
                },
            )
            .unwrap();
            reference.step(producer, consumer, 1.0 / 64.0);
            sim.step(None, None).unwrap();
            for (i, queue) in reference.queues.iter().enumerate() {
                assert_eq!(
                    sim.object(ids[i]).unwrap().queue.len(),
                    queue.len(),
                    "seed {seed} frame {frame}"
                );
                for (k, &(item, pos)) in queue.iter().enumerate() {
                    assert_eq!(sim.object(ids[i]).unwrap().queue.at(k).unwrap().0, item);
                    let (owner, actual) = sim.locate(item).unwrap();
                    assert_eq!(owner, ids[i]);
                    assert!(
                        (pos - actual).abs() < 1e-7,
                        "seed {seed} frame {frame}: {pos} vs {actual}"
                    );
                }
            }
            assert_eq!(sim.stats().produced, reference.produced);
            assert_eq!(sim.stats().consumed, reference.consumed);
            sim.validate().unwrap();
        }
    }
}

#[test]
fn exhausted_ids_and_invalid_configuration_are_explicit_and_atomic() {
    for config in [
        Config::fixed(0, 1, 1),
        Config::fixed(256, 65, 64),
        Config::fixed(256, 0, 0),
    ] {
        assert!(matches!(Simulator::new(config), Err(Error::InvalidConfig)));
    }
    assert_eq!(
        Config::from_metric(f64::NAN, 1.0 / 60.0, 0.25),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        Config::from_metric(100.0, 1.0 / 60.0, 0.25),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        Config::from_metric(1.0, 0.0, 0.25),
        Err(Error::InvalidConfig)
    );
    let mut s = Simulator::new(Config::default()).unwrap();
    s.reserve_ids(u32::MAX - 2, 0).unwrap();
    let id = s.add_segment(4, &[1.0]).unwrap();
    let before = s.export().unwrap();
    assert_eq!(
        s.step(
            Some(rust_conveyor::topology::Edit::Cut {
                segment: id,
                at: 2.0
            }),
            None
        )
        .unwrap_err(),
        Error::IdExhausted
    );
    assert_eq!(s.export().unwrap(), before);
    s.validate().unwrap();
    assert_eq!(s.add_segment(1, &[]).unwrap().0, u32::MAX);
    let mut s = Simulator::new(Config::default()).unwrap();
    s.reserve_ids(0, u64::MAX).unwrap();
    let id = s.add_segment(4, &[]).unwrap();
    s.set_input(
        id,
        0,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    assert_eq!(s.step(None, None).unwrap_err(), Error::IdExhausted);
    assert_eq!(s.stats().frame, 0);
    s.validate().unwrap();
}

#[test]
fn item_exhaustion_after_partial_production_keeps_error_and_stops() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.reserve_ids(0, u64::MAX - 2).unwrap();
    let id = sim.add_segment(4, &[0.0]).unwrap();
    sim.set_input(
        id,
        0,
        Input::Producer {
            enabled: true,
            quota: 2,
        },
    )
    .unwrap();
    assert_eq!(sim.step(None, None).unwrap_err(), Error::IdExhausted);
    assert_eq!(sim.stats().produced, 1);
    assert_eq!(sim.locate(ItemId(u64::MAX)).unwrap().0, id);
    assert_eq!(sim.failure(), Some(&Error::IdExhausted));
    assert_eq!(sim.last_attempt().unwrap().work.undo_entries, 0);
    assert_eq!(sim.step(None, None).unwrap_err(), Error::Stopped);
}

#[test]
fn generated_input_is_evaluated_once_and_invalid_creation_restores_ids() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    let calls = std::cell::Cell::new(0);
    let id = sim
        .add_generated(4, 5, |i| {
            calls.set(calls.get() + 1);
            if i == 0 { 0.0 } else { 0.25 }
        })
        .unwrap();
    assert_eq!(calls.get(), 5);
    assert_eq!(id.0, 1);
    assert_eq!(
        sim.add_generated(4, 100, |_| 0.25).unwrap_err(),
        Error::InsufficientSpace
    );
    assert_eq!(sim.add_segment(1, &[]).unwrap().0, 2);
    sim.validate().unwrap();
}

#[test]
fn tree_sum_rejection_never_publishes_partial_initialization() {
    let config = Config::default();
    let mut sim = Simulator::new(config).unwrap();
    let length = 1u32 << 30;
    let over_min = config.units_to_meters(config.minimum + 1);
    assert_eq!(
        sim.add_generated(length, 2048, |i| if i == 0 {
            length as f64 - 2047.0 * 0.25
        } else {
            over_min
        })
        .unwrap_err(),
        Error::InsufficientSpace
    );
    assert_eq!(sim.stats().objects, 0);
    assert_eq!(sim.stats().initial, 0);
    assert_eq!(sim.active_ids().count(), 0);
    sim.validate().unwrap();
    assert_eq!(sim.add_segment(1, &[]).unwrap().0, 1);
}

#[test]
fn initial_distance_rejects_real_out_of_bounds_input() {
    let config = Config::default();
    let mut sim = Simulator::new(config).unwrap();
    assert_eq!(
        sim.add_segment(1, &[config.units_to_meters(config.units_per_meter + 1)])
            .unwrap_err(),
        Error::InsufficientSpace
    );
    assert_eq!(sim.stats().objects, 0);
    assert_eq!(sim.add_segment(1, &[]).unwrap().0, 1);
    sim.validate().unwrap();
}

#[test]
fn single_unit_entrance_shortfall_does_not_produce() {
    let config = Config::fixed(3_840_000, 1, 960_000);
    let mut sim = Simulator::new(config).unwrap();
    // After stepping 1 unit, entrance space will be (minimum - 1), 1 unit short.
    let initial = config.units_to_meters(config.units_per_meter - config.minimum + 2);
    let id = sim.add_segment(1, &[initial]).unwrap();
    sim.set_input(
        id,
        0,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    let frame = sim.step(None, None).unwrap();
    assert_eq!(frame.stats.produced, 0);
    assert_eq!(frame.stats.items, 1);
    sim.validate().unwrap();
}

#[test]
fn transfer_keeps_exact_single_unit_entrance_distance() {
    let config = Config::fixed(3_840_000, 1, 960_000);
    let mut sim = Simulator::new(config).unwrap();
    let source = sim.add_segment(1, &[0.0]).unwrap();
    let target = sim
        .add_segment(
            1,
            &[config.units_to_meters(config.units_per_meter - config.minimum - 1)],
        )
        .unwrap();
    sim.link(source, target, 0).unwrap();
    let frame = sim.step(None, None).unwrap();
    assert_eq!(frame.stats.transferred, 1);
    assert_eq!(sim.locate(ItemId(1)).unwrap().0, target);
    assert_eq!(
        sim.object(target).unwrap().entrance_space_units(),
        config.step as i64
    );
    sim.validate().unwrap();
}
