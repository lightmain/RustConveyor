use rust_conveyor::api::{
    Config, EntryPolicy, Error, Event, ExitPolicy, ItemId, ItemTag, MAX_FILTER_TAGS, Network,
    RatioMode, SegmentKey, SegmentSpec, SlotFilter, SmallTagSet, SplitRouting,
};

fn build_splitter_network(exit: ExitPolicy, consumers: bool) -> Network {
    let cfg = Config::fixed(256, 64, 64); // 1 item per tick step = min spacing for fast high-volume tests!
    let mut net = Network::new(cfg).unwrap();
    let count = exit.port_count();
    net.add_segment_units(SegmentKey(1), 1024, EntryPolicy::Single, exit, &[])
        .unwrap();
    for slot in 0..count {
        let out_key = SegmentKey((slot + 2) as u64);
        net.add_segment_units(out_key, 1024, EntryPolicy::Single, ExitPolicy::Single, &[])
            .unwrap();
        net.connect(SegmentKey(1), slot, out_key, 0).unwrap();
        if consumers {
            net.set_consumer(out_key, 0, true, 1).unwrap();
        }
    }
    net
}

#[test]
fn filter_routing_sorts_strictly_overflows_when_relaxed_and_never_cross_contaminates() {
    // 3-output splitter: slot 0 = Only(1), slot 1 = Set({2, 3}), slot 2 = Any (overflow).
    let set23 = SmallTagSet::from_slice(&[ItemTag(3), ItemTag(2), ItemTag(2)]).unwrap();
    assert_eq!(set23.as_slice(), &[ItemTag(2), ItemTag(3)]);

    // 1. Strict = true: matched items NEVER spill to Any even when their outlet backs up.
    let mut net = build_splitter_network(ExitPolicy::Split3, true);
    net.set_split_routing(
        SegmentKey(1),
        SplitRouting::Filter {
            filters: [
                SlotFilter::Only(ItemTag(1)),
                SlotFilter::Set(set23),
                SlotFilter::Any,
            ],
            strict: true,
        },
    )
    .unwrap();
    let mut id_counter = 1u64;
    let mut consumed_by_slot = [Vec::new(), Vec::new(), Vec::new()];
    // Feed mixed tags 1, 2, 3, 4 through inlet; record every consumed item's tag by output segment.
    for round in 0..40 {
        let tag = ItemTag((round % 4) as u32 + 1);
        let id = ItemId(id_counter);
        if net
            .insert_item_at_units_with_tag(SegmentKey(1), 0, id, tag)
            .is_ok()
        {
            id_counter += 1;
        }
        let tick = net.tick().unwrap();
        for ev in tick.events {
            if let Event::Transferred {
                source: SegmentKey(1),
                output,
                item,
                ..
            } = ev
            {
                consumed_by_slot[output].push(net.item_tag(item).unwrap());
            }
        }
    }
    for _ in 0..40 {
        let tick = net.tick().unwrap();
        for ev in tick.events {
            if let Event::Transferred {
                source: SegmentKey(1),
                output,
                item,
                ..
            } = ev
            {
                consumed_by_slot[output].push(net.item_tag(item).unwrap());
            }
        }
    }
    assert!(!consumed_by_slot[0].is_empty());
    assert!(!consumed_by_slot[1].is_empty());
    assert!(!consumed_by_slot[2].is_empty());
    assert!(consumed_by_slot[0].iter().all(|&t| t == ItemTag(1)));
    assert!(
        consumed_by_slot[1]
            .iter()
            .all(|&t| t == ItemTag(2) || t == ItemTag(3))
    );
    assert!(consumed_by_slot[2].iter().all(|&t| t == ItemTag(4)));

    // Block slot 0 completely (disable consumer & fill SegmentKey(2)), then send Tag(1):
    // under strict=true, Tag(1) MUST wait on SegmentKey(1) and NEVER enter SegmentKey(4) (Any).
    net.set_consumer(SegmentKey(2), 0, false, 1).unwrap();
    net.set_producer_with_tag(SegmentKey(1), 0, true, 1, ItemTag(1))
        .unwrap();
    for _ in 0..80 {
        let tick = net.tick().unwrap();
        for ev in tick.events {
            if let Event::Transferred {
                source: SegmentKey(1),
                output,
                ..
            } = ev
            {
                assert_eq!(output, 0, "strict filter leaked Tag(1) to slot {output}");
            }
        }
    }
    assert!(net.count(SegmentKey(4), 0.0, 4.0).unwrap() == 0);
    net.validate().unwrap();

    // 2. Switch to strict = false: blocked Tag(1) now overflows to slot 2 (Any), NEVER to slot 1!
    net.set_split_routing(
        SegmentKey(1),
        SplitRouting::Filter {
            filters: [
                SlotFilter::Only(ItemTag(1)),
                SlotFilter::Set(set23),
                SlotFilter::Any,
            ],
            strict: false,
        },
    )
    .unwrap();
    let mut spilled_to_any = 0usize;
    for _ in 0..40 {
        let tick = net.tick().unwrap();
        for ev in tick.events {
            if let Event::Transferred {
                source: SegmentKey(1),
                output,
                ..
            } = ev
            {
                assert_ne!(
                    output, 1,
                    "Tag(1) must never contaminate Set({{2,3}}) slot 1"
                );
                if output == 2 {
                    spilled_to_any += 1;
                }
            }
        }
    }
    assert!(spilled_to_any > 0, "relaxed filter should overflow to Any");

    // Re-enable slot 0 consumer: once slot 0 drains space, Tag(1) returns to slot 0!
    net.set_consumer(SegmentKey(2), 0, true, 1).unwrap();
    let mut resumed_slot0 = 0usize;
    for _ in 0..40 {
        let tick = net.tick().unwrap();
        for ev in tick.events {
            if let Event::Transferred {
                source: SegmentKey(1),
                output: 0,
                ..
            } = ev
            {
                resumed_slot0 += 1;
            }
        }
    }
    assert!(resumed_slot0 > 0);
    net.validate().unwrap();
}

#[test]
fn filter_direct_consumers_without_downstream_segments_respect_tags() {
    let cfg = Config::fixed(256, 64, 64);
    let mut net = Network::new(cfg).unwrap();
    net.add_segment_units(
        SegmentKey(1),
        512,
        EntryPolicy::Single,
        ExitPolicy::Split,
        &[],
    )
    .unwrap();
    net.set_consumer(SegmentKey(1), 0, true, 1).unwrap();
    net.set_consumer(SegmentKey(1), 1, true, 1).unwrap();
    net.set_split_routing(
        SegmentKey(1),
        SplitRouting::Filter {
            filters: [
                SlotFilter::Only(ItemTag(10)),
                SlotFilter::Only(ItemTag(20)),
                SlotFilter::Any,
            ],
            strict: true,
        },
    )
    .unwrap();
    net.insert_item_at_units_with_tag(SegmentKey(1), 512, ItemId(1), ItemTag(10))
        .unwrap();
    net.insert_item_at_units_with_tag(SegmentKey(1), 448, ItemId(2), ItemTag(20))
        .unwrap();
    net.insert_item_at_units_with_tag(SegmentKey(1), 384, ItemId(3), ItemTag(99))
        .unwrap();
    let mut consumed = Vec::new();
    for _ in 0..20 {
        let tick = net.tick().unwrap();
        for ev in tick.events {
            if let Event::Consumed { slot, item, .. } = ev {
                consumed.push((slot, item));
            }
        }
    }
    assert_eq!(consumed, vec![(0, ItemId(1)), (1, ItemId(2))]);
    // Unmatched Tag(99) waits strictly on SegmentKey(1), never consumed.
    assert_eq!(net.locate_units(ItemId(3)).unwrap().0, SegmentKey(1));
    net.validate().unwrap();
}

#[test]
fn priority_routing_prefers_high_level_overflows_on_block_and_resumes_immediately() {
    let mut net = build_splitter_network(ExitPolicy::Split3, true);
    net.set_split_routing(SegmentKey(1), SplitRouting::Priority { levels: [10, 5, 5] })
        .unwrap();
    net.set_producer(SegmentKey(1), 0, true, 1).unwrap();

    // Phase 1: all open -> 100% goes to slot 0 (level 10).
    let mut counts = [0usize; 3];
    for _ in 0..60 {
        for ev in net.tick().unwrap().events {
            if let Event::Transferred {
                source: SegmentKey(1),
                output,
                ..
            } = ev
            {
                counts[output] += 1;
            }
        }
    }
    assert!(counts[0] > 20);
    assert_eq!(counts[1], 0);
    assert_eq!(counts[2], 0);

    // Phase 2: disable slot 0 consumer until slot 0 backs up -> overflows 50/50 to slots 1 & 2.
    net.set_consumer(SegmentKey(2), 0, false, 1).unwrap();
    let mut overflow = [0usize; 3];
    for _ in 0..100 {
        for ev in net.tick().unwrap().events {
            if let Event::Transferred {
                source: SegmentKey(1),
                output,
                ..
            } = ev
            {
                overflow[output] += 1;
            }
        }
    }
    assert!(overflow[1] > 15 && overflow[2] > 15);
    assert!(overflow[1].abs_diff(overflow[2]) <= 1);

    // Phase 3: re-enable slot 0 consumer -> traffic snaps right back to slot 0!
    net.set_consumer(SegmentKey(2), 0, true, 1).unwrap();
    // Drain 20 ticks to let slot 0 clear a notch, then verify slot 0 takes over exclusively.
    for _ in 0..20 {
        net.tick().unwrap();
    }
    let mut resumed = [0usize; 3];
    for _ in 0..40 {
        for ev in net.tick().unwrap().events {
            if let Event::Transferred {
                source: SegmentKey(1),
                output,
                ..
            } = ev
            {
                resumed[output] += 1;
            }
        }
    }
    assert!(resumed[0] > 20);
    assert_eq!(resumed[1], 0);
    assert_eq!(resumed[2], 0);
    net.validate().unwrap();
}

#[test]
fn ratio_routing_achieves_smooth_weighted_precision_and_strict_vs_work_conserving() {
    // 1. Accuracy & smoothness over 10,000 items for 1:1, 2:1, and 3:2:1.
    for (exit, weights) in [
        (ExitPolicy::Split, [1u32, 1, 0]),
        (ExitPolicy::Split, [2, 1, 0]),
        (ExitPolicy::Split3, [3, 2, 1]),
    ] {
        let mut net = build_splitter_network(exit, true);
        net.set_split_routing(
            SegmentKey(1),
            SplitRouting::Ratio {
                weights,
                mode: RatioMode::Strict,
            },
        )
        .unwrap();
        net.set_producer(SegmentKey(1), 0, true, 1).unwrap();
        let total_w: u64 = weights.iter().map(|&w| u64::from(w)).sum();
        let target_items = 10_000u64;
        let mut counts = [0u64; 3];
        let mut total = 0u64;
        let mut max_run = [0u64; 3];
        let mut cur_run = [0u64; 3];
        while total < target_items {
            for ev in net.tick().unwrap().events {
                if let Event::Transferred {
                    source: SegmentKey(1),
                    output,
                    ..
                } = ev
                {
                    counts[output] += 1;
                    total += 1;
                    for s in 0..3 {
                        if s == output {
                            cur_run[s] += 1;
                            max_run[s] = max_run[s].max(cur_run[s]);
                        } else {
                            cur_run[s] = 0;
                        }
                    }
                    if total == target_items {
                        break;
                    }
                }
            }
        }
        // SWRR theoretical bound: |count[s] - total * w[s] / W| <= 1 for every slot.
        for s in 0..exit.port_count() {
            let expected = (total * u64::from(weights[s])) as f64 / total_w as f64;
            let err = (counts[s] as f64 - expected).abs();
            assert!(
                err <= 1.0 + 1e-9,
                "weights={weights:?} slot={s} count={} expected={expected:.2}",
                counts[s]
            );
            // Smoothness: max consecutive streak never exceeds ceil(w[s] / 1) (at most w[s]).
            assert!(
                max_run[s] <= u64::from(weights[s]).max(1),
                "bursty streak weights={weights:?} slot={s} max_run={}",
                max_run[s]
            );
        }
        net.validate().unwrap();
    }

    // 2. Strict vs WorkConserving when slot 0 is blocked.
    for mode in [RatioMode::Strict, RatioMode::WorkConserving] {
        let mut net = build_splitter_network(ExitPolicy::Split, true);
        net.set_split_routing(
            SegmentKey(1),
            SplitRouting::Ratio {
                weights: [2, 1, 0],
                mode,
            },
        )
        .unwrap();
        net.set_producer(SegmentKey(1), 0, true, 1).unwrap();
        net.set_consumer(SegmentKey(2), 0, false, 1).unwrap();
        // Run enough ticks for slot 0 to fill completely (17 items on 1024 units).
        for _ in 0..60 {
            net.tick().unwrap();
        }
        let mut late_slot1 = 0usize;
        for _ in 0..60 {
            for ev in net.tick().unwrap().events {
                if let Event::Transferred {
                    source: SegmentKey(1),
                    output: 1,
                    ..
                } = ev
                {
                    late_slot1 += 1;
                }
            }
        }
        if mode == RatioMode::Strict {
            assert_eq!(late_slot1, 0, "Strict ratio must stall when slot 0 is full");
        } else {
            assert!(
                late_slot1 > 30,
                "WorkConserving ratio must continue flowing via open slot 1"
            );
            // Unblock slot 0 and verify both slots share traffic without starving slot 1.
            net.set_consumer(SegmentKey(2), 0, true, 1).unwrap();
            for _ in 0..30 {
                net.tick().unwrap();
            }
            let mut after = [0usize; 2];
            for _ in 0..60 {
                for ev in net.tick().unwrap().events {
                    if let Event::Transferred {
                        source: SegmentKey(1),
                        output,
                        ..
                    } = ev
                    {
                        after[output] += 1;
                    }
                }
            }
            assert!(after[0] > 20 && after[1] > 10, "after unblock={after:?}");
        }
        net.validate().unwrap();
    }
}

#[test]
fn snapshot_v3_persists_tags_and_routing_and_rejects_corrupt_routing() {
    let set = SmallTagSet::from_slice(&[ItemTag(2), ItemTag(5)]).unwrap();
    for routing in [
        SplitRouting::Priority { levels: [9, 3, 1] },
        SplitRouting::Filter {
            filters: [
                SlotFilter::Only(ItemTag(1)),
                SlotFilter::Set(set),
                SlotFilter::Any,
            ],
            strict: true,
        },
        SplitRouting::Ratio {
            weights: [3, 2, 1],
            mode: RatioMode::Strict,
        },
    ] {
        let mut net = build_splitter_network(ExitPolicy::Split3, true);
        net.set_split_routing(SegmentKey(1), routing).unwrap();
        net.set_producer_with_tag(SegmentKey(1), 0, true, 1, ItemTag(5))
            .unwrap();
        net.insert_item_at_units_with_tag(SegmentKey(1), 896, ItemId(1), ItemTag(1))
            .unwrap();
        net.insert_item_at_units_with_tag(SegmentKey(1), 768, ItemId(2), ItemTag(2))
            .unwrap();
        net.insert_item_at_units_with_tag(SegmentKey(1), 640, ItemId(3), ItemTag(9))
            .unwrap();
        // Advance a few ticks so ratio_weights / cursors are mid-cycle!
        for _ in 0..17 {
            net.tick().unwrap();
        }
        let snap = net.snapshot().unwrap();
        let mut restored = Network::restore(&snap).unwrap();
        assert_eq!(restored.split_routing(SegmentKey(1)).unwrap(), routing);
        assert_eq!(restored.producer_tag(SegmentKey(1), 0).unwrap(), ItemTag(5));
        assert_eq!(restored.snapshot().unwrap(), snap);

        // Evolution after restore must match tick-for-tick!
        for _ in 0..120 {
            let a = net.tick().unwrap();
            let b = restored.tick().unwrap();
            assert_eq!(a.events, b.events);
            assert_eq!(a.stats, b.stats);
        }
        assert_eq!(net.snapshot().unwrap(), restored.snapshot().unwrap());
        restored.validate().unwrap();
    }

    // Corrupt RCNV v3 routing kind byte -> must be rejected cleanly.
    let mut net = build_splitter_network(ExitPolicy::Split, true);
    net.set_split_routing(
        SegmentKey(1),
        SplitRouting::Ratio {
            weights: [2, 1, 0],
            mode: RatioMode::Strict,
        },
    )
    .unwrap();
    let valid_snap = net.snapshot().unwrap();
    let mut truncated = valid_snap.clone();
    truncated.truncate(truncated.len() - 8);
    assert!(Network::restore(&truncated).is_err());

    // Single-exit segment cannot hold non-RoundRobin routing even in a crafted snapshot:
    // find the routing_kind=0 word for SegmentKey(2) and overwrite with 99 (invalid kind).
    let mut net_single = Network::new(Config::default()).unwrap();
    net_single
        .add_segment(SegmentSpec::new(SegmentKey(1), 1.0), &[])
        .unwrap();
    let mut bad = net_single.snapshot().unwrap();
    // In a single empty segment snapshot, tail is:
    // [routing_kind=0 (8), item_count=0 (8), routes=0 (8), paths=0 (8)] => routing_kind at len - 32.
    let at = bad.len() - 32;
    assert_eq!(u64::from_le_bytes(bad[at..at + 8].try_into().unwrap()), 0);
    bad[at..at + 8].copy_from_slice(&99u64.to_le_bytes());
    assert_eq!(Network::restore(&bad).err(), Some(Error::InvalidConfig));
}

#[test]
fn invalid_split_routing_configurations_reject_atomically() {
    let mut net = Network::new(Config::default()).unwrap();
    net.add_segment(SegmentSpec::new(SegmentKey(1), 1.0), &[])
        .unwrap();
    net.add_segment(
        SegmentSpec {
            key: SegmentKey(2),
            length: 1.0,
            entry: EntryPolicy::Single,
            exit: ExitPolicy::Split,
        },
        &[],
    )
    .unwrap();
    let before = net.snapshot().unwrap();

    // SmallTagSet rejects > MAX_FILTER_TAGS distinct tags.
    let too_many: Vec<ItemTag> = (0..=(MAX_FILTER_TAGS as u32)).map(ItemTag).collect();
    assert_eq!(
        SmallTagSet::from_slice(&too_many),
        Err(Error::InvalidConfig)
    );

    // Non-RoundRobin on Single exit -> UnsupportedObject.
    assert_eq!(
        net.set_split_routing(SegmentKey(1), SplitRouting::Priority { levels: [1, 0, 0] }),
        Err(Error::UnsupportedObject)
    );
    // Unused slot 2 non-zero on 2-port Split -> InvalidConfig.
    assert_eq!(
        net.set_split_routing(SegmentKey(2), SplitRouting::Priority { levels: [1, 0, 5] }),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.set_split_routing(
            SegmentKey(2),
            SplitRouting::Filter {
                filters: [
                    SlotFilter::Any,
                    SlotFilter::Any,
                    SlotFilter::Only(ItemTag(1))
                ],
                strict: true,
            }
        ),
        Err(Error::InvalidConfig)
    );
    // Empty SlotFilter::Set -> InvalidConfig.
    assert_eq!(
        net.set_split_routing(
            SegmentKey(2),
            SplitRouting::Filter {
                filters: [
                    SlotFilter::Set(SmallTagSet::default()),
                    SlotFilter::Any,
                    SlotFilter::Any,
                ],
                strict: false,
            }
        ),
        Err(Error::InvalidConfig)
    );
    // All-zero Ratio weights or non-zero unused slot -> InvalidConfig.
    assert_eq!(
        net.set_split_routing(
            SegmentKey(2),
            SplitRouting::Ratio {
                weights: [0, 0, 0],
                mode: RatioMode::Strict,
            }
        ),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.set_split_routing(
            SegmentKey(2),
            SplitRouting::Ratio {
                weights: [1, 1, 1],
                mode: RatioMode::WorkConserving,
            }
        ),
        Err(Error::InvalidConfig)
    );

    // Network remained completely unchanged and healthy.
    assert!(net.failure().is_none());
    assert_eq!(net.snapshot().unwrap(), before);
    net.validate().unwrap();
}
