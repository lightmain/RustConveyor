use rust_conveyor::api::{
    Config, DeviceCommand, EntryPolicy, Event, ExitPolicy, ItemId, Network, Seed, SeedGap,
    SegmentKey, SegmentSpec,
};
use rust_conveyor::api::{Frame, PieceId, PieceSpec};

#[test]
fn final_review_join_rejects_nonzero_port_return_links_atomically() {
    for (exit, slot) in [(ExitPolicy::Split, 1), (ExitPolicy::Split3, 2)] {
        for weighted in [false, true] {
            let mut net = world();
            let a = SegmentSpec::new(SegmentKey(1), 1.0);
            let mut b = SegmentSpec::new(SegmentKey(2), 1.0);
            b.exit = exit;
            for spec in [a, b] {
                if weighted {
                    net.add_path(
                        spec,
                        &[PieceSpec {
                            id: PieceId(spec.key.0),
                            length: 1.0,
                        }],
                        &[],
                    )
                    .unwrap();
                } else {
                    net.add_segment(spec, &[]).unwrap();
                }
            }
            net.connect(b.key, slot, a.key, 0).unwrap();
            let before = net.snapshot().unwrap();
            let result = if weighted {
                net.join_paths(a.key, b.key, SegmentKey(3)).map(|_| ())
            } else {
                net.join(a.key, b.key, SegmentKey(3))
            };
            assert_eq!(result, Err(rust_conveyor::Error::Cycle));
            assert_eq!(net.snapshot().unwrap(), before);
            assert_eq!(net.links().len(), 1);
            assert!(net.failure().is_none());
            net.validate().unwrap();
            Network::restore(&before).unwrap().validate().unwrap();
            net.tick().unwrap();
        }
    }
}

#[test]
fn final_review_removal_retires_upstream_merge_reservations_before_checkpoint() {
    for slot in 0..3 {
        let mut net = world();
        let source = SegmentSpec::new(SegmentKey(1), 0.5);
        let mut target = SegmentSpec::new(SegmentKey(2), 1.0);
        target.entry = EntryPolicy::Merge3;
        net.add_segment(
            source,
            &[Seed {
                id: ItemId(1),
                position: 0.0,
            }],
        )
        .unwrap();
        net.add_segment(target, &[]).unwrap();
        net.connect(source.key, 0, target.key, slot).unwrap();
        net.tick().unwrap();
        assert_eq!(net.locate(ItemId(1)).unwrap().segment, source.key);
        assert_eq!(net.remove_segment(source.key).unwrap(), vec![ItemId(1)]);
        assert!(net.links().is_empty());
        assert_eq!((net.stats().items, net.stats().removed), (0, 1));
        net.validate().unwrap();
        let mut restored = Network::restore(&net.snapshot().unwrap())
            .expect("removal must leave an immediately restorable checkpoint");
        for _ in 0..3 {
            assert_eq!(net.tick().unwrap().events, restored.tick().unwrap().events);
            assert_eq!(net.stats(), restored.stats());
        }
    }
}

#[test]
fn final_review_automatic_production_enters_at_inlet_once_without_creation_motion() {
    for speed in [0.0, 1.0] {
        for quota in [1, 4, 64] {
            let mut net = Network::new(Config {
                speed,
                ..Config::default()
            })
            .unwrap();
            let key = SegmentKey(1);
            net.add_segment(
                SegmentSpec::new(key, 1.0),
                &[Seed {
                    id: ItemId(1),
                    position: 0.5,
                }],
            )
            .unwrap();
            net.set_producer(key, 0, true, quota).unwrap();
            let frame = net.tick().unwrap();
            assert_eq!(
                frame.events,
                vec![Event::Produced {
                    segment: key,
                    slot: 0,
                    item: ItemId(2),
                }]
            );
            assert_eq!(net.locate(ItemId(2)).unwrap().position, 0.0);
            assert_eq!(net.last_identity(), 2);
            let mut restored = Network::restore(&net.snapshot().unwrap()).unwrap();
            assert_eq!(restored.locate(ItemId(2)).unwrap().position, 0.0);
            assert_eq!(net.tick().unwrap().events, restored.tick().unwrap().events);
            net.validate().unwrap();
        }
    }
}

fn tiny_middle_path() -> Network {
    let mut net = world();
    net.add_path(
        SegmentSpec::new(SegmentKey(1), 2.0),
        &[
            PieceSpec {
                id: PieceId(1),
                length: 1.0,
            },
            PieceSpec {
                id: PieceId(2),
                length: 2.0_f64.powi(-54),
            },
            PieceSpec {
                id: PieceId(3),
                length: 1.0,
            },
        ],
        &[],
    )
    .unwrap();
    net
}

#[test]
fn final_review_split_before_keeps_identity_rank_despite_rounded_prefix_collision() {
    for cut in [PieceId(2), PieceId(3)] {
        let mut net = tiny_middle_path();
        assert_eq!(net.piece_location(PieceId(2)).unwrap().start, 1.0);
        assert_eq!(net.piece_location(PieceId(3)).unwrap().start, 1.0);
        net.split_before(cut, SegmentKey(2), SegmentKey(3)).unwrap();
        assert_eq!(
            net.piece_location(PieceId(1)).unwrap().segment,
            SegmentKey(2)
        );
        assert_eq!(
            net.piece_location(PieceId(2)).unwrap().segment,
            if cut == PieceId(2) {
                SegmentKey(3)
            } else {
                SegmentKey(2)
            }
        );
        assert_eq!(
            net.piece_location(cut).unwrap(),
            rust_conveyor::api::PieceLocation {
                segment: SegmentKey(3),
                rank: 0,
                start: 0.0,
                length: if cut == PieceId(2) {
                    2.0_f64.powi(-54)
                } else {
                    1.0
                },
            }
        );
        net.validate().unwrap();
        let mut restored = Network::restore(&net.snapshot().unwrap()).unwrap();
        assert_eq!(
            restored.piece_location(cut).unwrap(),
            net.piece_location(cut).unwrap()
        );
        net.join_paths(SegmentKey(2), SegmentKey(3), SegmentKey(4))
            .unwrap();
        restored
            .join_paths(SegmentKey(2), SegmentKey(3), SegmentKey(4))
            .unwrap();
        assert_eq!(net.snapshot().unwrap(), restored.snapshot().unwrap());
        assert_eq!(net.tick().unwrap().events, restored.tick().unwrap().events);
    }
}

#[test]
fn weighted_terminal_lookup_uses_piece_endpoint_after_fractional_cut() {
    let mut net = world();
    net.add_path(
        SegmentSpec::new(SegmentKey(1), 1.2),
        &[
            PieceSpec {
                id: PieceId(1),
                length: 0.4,
            },
            PieceSpec {
                id: PieceId(2),
                length: 0.8,
            },
        ],
        &[Seed {
            id: ItemId(1),
            position: 0.4 + 0.8,
        }],
    )
    .unwrap();
    net.split_before(PieceId(2), SegmentKey(2), SegmentKey(3))
        .unwrap();
    assert_eq!(net.locate_on_path(ItemId(1)).unwrap(), (PieceId(2), 0.8));
    net = Network::restore(&net.snapshot().unwrap()).unwrap();
    assert_eq!(net.locate_on_path(ItemId(1)).unwrap(), (PieceId(2), 0.8));
}

#[test]
fn weighted_origin_upstream_only_survives_join_and_restore() {
    let mut net = tiny_middle_path();
    net.insert_items(SegmentKey(1), 0, &[ItemId(1)], 1).unwrap();
    net.split_before(PieceId(3), SegmentKey(2), SegmentKey(3))
        .unwrap();
    net.join_paths(SegmentKey(2), SegmentKey(3), SegmentKey(4))
        .unwrap();
    assert_eq!(net.locate_on_path(ItemId(1)).unwrap(), (PieceId(1), 0.0));
    Network::restore(&net.snapshot().unwrap())
        .unwrap()
        .validate()
        .unwrap();
}

#[test]
fn weighted_origin_terminal_cut_rejects_without_clamping_or_retirement() {
    let tiny = 2.0_f64.powi(-54);
    let mut net = world();
    net.add_path(
        SegmentSpec::new(SegmentKey(1), 2.0),
        &[
            PieceSpec {
                id: PieceId(1),
                length: 1.0,
            },
            PieceSpec {
                id: PieceId(2),
                length: 3.0 * tiny,
            },
            PieceSpec {
                id: PieceId(3),
                length: 1.0,
            },
        ],
        &[Seed {
            id: ItemId(1),
            position: 2.0,
        }],
    )
    .unwrap();
    let before = net.snapshot().unwrap();
    assert_eq!(
        net.split_before(PieceId(3), SegmentKey(2), SegmentKey(3)),
        Err(rust_conveyor::Error::InsufficientSpace)
    );
    assert_eq!(net.snapshot().unwrap(), before);
    assert!(net.failure().is_none());
    assert_eq!(net.locate(ItemId(1)).unwrap().segment, SegmentKey(1));
    Network::restore(&before).unwrap().validate().unwrap();
}

#[test]
fn weighted_origin_exact_terminal_is_last_piece_and_rounded_interior_is_not() {
    let tiny = 2.0_f64.powi(-54);
    for remaining in [0.0, tiny] {
        let mut net = world();
        net.add_path_gaps(
            SegmentSpec::new(SegmentKey(1), 1.0),
            &[
                PieceSpec {
                    id: PieceId(1),
                    length: 1.0,
                },
                PieceSpec {
                    id: PieceId(2),
                    length: tiny,
                },
                PieceSpec {
                    id: PieceId(3),
                    length: tiny,
                },
            ],
            &[SeedGap {
                id: ItemId(1),
                distance: remaining,
                correction: 0.0,
            }],
        )
        .unwrap();
        assert_eq!(net.piece_at(SegmentKey(1), 1.0).unwrap().id, PieceId(3));
        for _ in 0..2 {
            let (piece, offset) = net.locate_on_path(ItemId(1)).unwrap();
            assert_eq!(
                piece,
                if remaining == 0.0 {
                    PieceId(3)
                } else {
                    PieceId(1)
                }
            );
            if remaining == 0.0 {
                assert_eq!(offset, tiny);
            }
            net = Network::restore(&net.snapshot().unwrap()).unwrap();
        }
    }
}

#[test]
fn weighted_origin_fractional_cut_preserves_exact_local_coordinate() {
    let mut net = world();
    net.add_path(
        SegmentSpec::new(SegmentKey(1), 10.3),
        &[
            PieceSpec {
                id: PieceId(1),
                length: 0.3,
            },
            PieceSpec {
                id: PieceId(2),
                length: 10.0,
            },
        ],
        &[Seed {
            id: ItemId(1),
            position: 0.5,
        }],
    )
    .unwrap();
    let expected = net.locate_on_path(ItemId(1)).unwrap();
    net.split_before(PieceId(2), SegmentKey(2), SegmentKey(3))
        .unwrap();
    assert_eq!(net.locate_on_path(ItemId(1)).unwrap(), expected);
    net = Network::restore(&net.snapshot().unwrap()).unwrap();
    assert_eq!(net.locate_on_path(ItemId(1)).unwrap(), expected);
    net.join_paths(SegmentKey(2), SegmentKey(3), SegmentKey(4))
        .unwrap();
    assert_eq!(net.locate_on_path(ItemId(1)).unwrap(), expected);
}

#[test]
fn compensated_item_lookup_preserves_piece_and_local_offset_through_restore_and_edits() {
    let tiny = 2.0_f64.powi(-54);
    for (correction, expected) in [(-2.0 * tiny, tiny), (-4.0 * tiny, 3.0 * tiny)] {
        let mut net = world();
        net.add_path_gaps(
            SegmentSpec::new(SegmentKey(1), 2.0),
            &[
                PieceSpec {
                    id: PieceId(1),
                    length: 1.0,
                },
                PieceSpec {
                    id: PieceId(2),
                    length: tiny,
                },
                PieceSpec {
                    id: PieceId(3),
                    length: 1.0,
                },
            ],
            &[SeedGap {
                id: ItemId(1),
                distance: 1.0,
                correction,
            }],
        )
        .unwrap();
        assert_eq!(
            net.locate_on_path(ItemId(1)).unwrap(),
            (PieceId(3), expected)
        );
        net = Network::restore(&net.snapshot().unwrap()).unwrap();
        assert_eq!(
            net.locate_on_path(ItemId(1)).unwrap(),
            (PieceId(3), expected)
        );
        net.split_before(PieceId(3), SegmentKey(2), SegmentKey(3))
            .unwrap();
        assert_eq!(
            net.locate_on_path(ItemId(1)).unwrap(),
            (PieceId(3), expected)
        );
        net.join_paths(SegmentKey(2), SegmentKey(3), SegmentKey(4))
            .unwrap();
        assert_eq!(
            net.locate_on_path(ItemId(1)).unwrap(),
            (PieceId(3), expected)
        );
        net = Network::restore(&net.snapshot().unwrap()).unwrap();
        assert_eq!(
            net.locate_on_path(ItemId(1)).unwrap(),
            (PieceId(3), expected)
        );
        net.validate().unwrap();
    }
}

#[test]
fn final_review_piece_lookup_uses_compensated_boundaries() {
    let net = tiny_middle_path();
    assert_eq!(net.piece_at(SegmentKey(1), 1.0).unwrap().id, PieceId(2));
    assert_eq!(
        net.piece_at(SegmentKey(1), f64::from_bits(1.0_f64.to_bits() + 1))
            .unwrap()
            .id,
        PieceId(3)
    );
    assert_eq!(net.piece_at(SegmentKey(1), 2.0).unwrap().id, PieceId(3));
}

#[test]
fn final_review_coordinate_cut_rejects_ambiguous_rounded_boundaries_atomically() {
    let mut net = tiny_middle_path();
    let before = net.snapshot().unwrap();
    assert_eq!(
        net.split(SegmentKey(1), 1.0, SegmentKey(2), SegmentKey(3)),
        Err(rust_conveyor::Error::InvalidCut)
    );
    assert_eq!(net.snapshot().unwrap(), before);
    assert!(net.failure().is_none());
    net.validate().unwrap();
}

#[test]
fn final_review_identity_cut_classifies_items_against_compensated_prefix() {
    let mut net = world();
    net.add_path(
        SegmentSpec::new(SegmentKey(1), 2.0),
        &[
            PieceSpec {
                id: PieceId(1),
                length: 1.0,
            },
            PieceSpec {
                id: PieceId(2),
                length: 2.0_f64.powi(-54),
            },
            PieceSpec {
                id: PieceId(3),
                length: 1.0,
            },
        ],
        &[
            Seed {
                id: ItemId(1),
                position: 1.0,
            },
            Seed {
                id: ItemId(2),
                position: 0.0,
            },
        ],
    )
    .unwrap();
    net.split_before(PieceId(3), SegmentKey(2), SegmentKey(3))
        .unwrap();
    assert_eq!(net.locate(ItemId(1)).unwrap().segment, SegmentKey(2));
    assert_eq!(net.locate(ItemId(2)).unwrap().position, 0.0);
    net.validate().unwrap();
    Network::restore(&net.snapshot().unwrap())
        .unwrap()
        .validate()
        .unwrap();
}

#[test]
fn reconnect_after_detached_motion_respects_physical_spacing_live_and_restored() {
    for (reverse_creation, unrelated_branch) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        for (exit, entry, ticks) in [
            (ExitPolicy::Single, EntryPolicy::Single, 16),
            (ExitPolicy::Single, EntryPolicy::Merge3, 16),
            (ExitPolicy::Split3, EntryPolicy::Single, 16),
            (ExitPolicy::Split3, EntryPolicy::Merge3, 16),
        ] {
            let mut net = world();
            let mut a = SegmentSpec::new(SegmentKey(1), 0.5);
            a.exit = exit;
            let mut b = SegmentSpec::new(SegmentKey(2), 0.5);
            b.entry = entry;
            if reverse_creation {
                net.add_segment(
                    b,
                    &[Seed {
                        id: ItemId(2),
                        position: 0.0,
                    }],
                )
                .unwrap();
                net.add_segment(
                    a,
                    &[Seed {
                        id: ItemId(1),
                        position: 0.5,
                    }],
                )
                .unwrap();
            } else {
                net.add_segment(
                    a,
                    &[Seed {
                        id: ItemId(1),
                        position: 0.5,
                    }],
                )
                .unwrap();
                net.add_segment(
                    b,
                    &[Seed {
                        id: ItemId(2),
                        position: 0.0,
                    }],
                )
                .unwrap();
            }
            if unrelated_branch {
                let mut unrelated = SegmentSpec::new(SegmentKey(99), 0.5);
                unrelated.exit = ExitPolicy::Split3;
                net.add_segment(unrelated, &[]).unwrap();
            }
            if exit == ExitPolicy::Single && entry == EntryPolicy::Single {
                assert!(net.connect(SegmentKey(1), 0, SegmentKey(2), 0).is_err());
            }
            for _ in 0..ticks {
                net.tick().unwrap();
            }
            let mut restored = Network::restore(&net.snapshot().unwrap()).unwrap();
            for network in [&mut net, &mut restored] {
                network
                    .connect(SegmentKey(1), 0, SegmentKey(2), 0)
                    .unwrap_or_else(|e| panic!("connect {exit:?}/{entry:?} ticks={ticks}: {e:?}"));
                for tick in 0..40 {
                    network.tick().unwrap_or_else(|e| {
                        panic!("{exit:?}/{entry:?} ticks={ticks} tick={tick}: {e:?}")
                    });
                }
                assert_eq!(network.stats().items, 2);
                let a = network.locate(ItemId(1)).unwrap();
                let b = network.locate(ItemId(2)).unwrap();
                let gap = if a.segment == b.segment {
                    b.position - a.position
                } else {
                    0.5 - a.position + b.position
                };
                assert!(gap >= 0.25 - 1e-12, "gap={gap}, a={a:?}, b={b:?}");
                network.validate().unwrap();
            }
        }
    }
}

#[test]
fn committed_transfer_reports_real_source_and_target_slots() {
    let mut net = world();
    let mut source = SegmentSpec::new(SegmentKey(10), 1.0);
    source.exit = ExitPolicy::Split3;
    let mut target = SegmentSpec::new(SegmentKey(20), 1.0);
    target.entry = EntryPolicy::Merge3;
    net.add_segment(
        source,
        &[Seed {
            id: ItemId(71),
            position: 1.0,
        }],
    )
    .unwrap();
    net.add_segment(target, &[]).unwrap();
    net.connect(source.key, 2, target.key, 1).unwrap();
    let frame: Frame = net.tick().unwrap();
    assert_eq!(
        frame.events,
        vec![Event::Transferred {
            source: source.key,
            output: 2,
            target: target.key,
            input: 1,
            item: ItemId(71),
        }]
    );
    assert_eq!(net.locate(ItemId(71)).unwrap().segment, target.key);
    assert_eq!(net.entry_route(ItemId(71)).unwrap().unwrap().input, 1);
    let restored = Network::restore(&net.snapshot().unwrap()).unwrap();
    assert_eq!(
        restored.entry_route(ItemId(71)).unwrap(),
        net.entry_route(ItemId(71)).unwrap()
    );
    assert!(net.tick().unwrap().events.is_empty());
}

#[test]
fn layout_reports_all_policies_and_configured_devices_in_key_order() {
    let mut net = world();
    let mut spec = SegmentSpec::new(SegmentKey(9), 2.0);
    spec.entry = EntryPolicy::Merge3;
    spec.exit = ExitPolicy::Split;
    net.add_segment(spec, &[]).unwrap();
    net.add_segment(SegmentSpec::new(SegmentKey(2), 1.0), &[])
        .unwrap();
    net.set_producer(spec.key, 2, false, 7).unwrap();
    net.set_producer(spec.key, 1, true, 3).unwrap();
    net.set_consumer(spec.key, 1, true, 4).unwrap();
    assert_eq!(
        net.segment_specs()
            .iter()
            .map(|s| (s.key, s.entry.port_count(), s.exit.port_count()))
            .collect::<Vec<_>>(),
        vec![(SegmentKey(2), 1, 1), (spec.key, 3, 2)]
    );
    let restored = Network::restore(&net.snapshot().unwrap()).unwrap();
    let rows: Vec<_> = restored
        .active_devices()
        .iter()
        .map(|d| (d.segment, d.producer, d.slot, d.enabled, d.quota))
        .collect();
    assert_eq!(
        rows,
        vec![
            (spec.key, false, 1, true, 4),
            (spec.key, true, 1, true, 3),
            (spec.key, true, 2, false, 7)
        ]
    );
}

#[test]
fn explicit_identity_exchange_is_limited_and_rejection_is_atomic() {
    let mut net = world();
    let key = SegmentKey(1);
    net.set_identity_limit(100).unwrap();
    net.add_segment(SegmentSpec::new(key, 0.5), &[]).unwrap();
    let inserted = net
        .insert_items(key, 0, &[ItemId(40), ItemId(41), ItemId(42)], 2)
        .unwrap();
    assert_eq!(inserted.ids, vec![ItemId(40)]);
    assert_eq!(inserted.count, 1);
    for _ in 0..16 {
        net.tick().unwrap();
    }
    assert_eq!(
        net.insert_items(key, 0, &[ItemId(41)], 1).unwrap().ids,
        vec![ItemId(41)]
    );
    assert_eq!(net.last_identity(), 41);
    let before = net.snapshot().unwrap();
    assert!(
        net.insert_items(key, 0, &[ItemId(43), ItemId(41)], 2)
            .is_err()
    );
    assert!(net.insert_items(key, 0, &[ItemId(101)], 1).is_err());
    assert!(net.insert_items(key, 0, &[ItemId(43)], 65).is_err());
    assert_eq!(net.snapshot().unwrap(), before);
    assert_eq!(net.extract_items(key, 0, 2).unwrap().count, 0);
    net.set_consumer(key, 0, false, 1).unwrap();
    for _ in 0..40 {
        net.tick().unwrap();
    }
    let extracted = net.extract_items(key, 0, 1).unwrap();
    assert_eq!(extracted.ids, vec![ItemId(40)]);
    assert_eq!(extracted.count, 1);
    assert!(net.locate(ItemId(40)).is_err());
    let mut restored = Network::restore(&net.snapshot().unwrap()).unwrap();
    assert_eq!(restored.last_identity(), 41);
    restored.tick().unwrap();
    assert_eq!(restored.stats().items, 1);
}

#[test]
fn weighted_piece_identity_survives_logarithmic_network_edits_and_restore() {
    let mut net = world();
    let pieces: Vec<_> = (1..=4097)
        .map(|id| PieceSpec {
            id: PieceId(id),
            length: if id % 2 == 0 { 0.5_f64.hypot(0.5) } else { 0.5 },
        })
        .collect();
    let length = pieces.iter().fold(0.0, |sum, p| sum + p.length);
    // Length is computed by the package with compensated sums, not this fold.
    net.add_path(SegmentSpec::new(SegmentKey(1), length), &pieces, &[])
        .unwrap();
    let before = net.piece_location(PieceId(2000)).unwrap();
    assert_eq!(before.rank, 1999);
    assert_eq!(
        net.piece_at(SegmentKey(1), before.start).unwrap().id,
        PieceId(2000)
    );
    let change = net
        .split_before(PieceId(2000), SegmentKey(2), SegmentKey(3))
        .unwrap();
    assert!(change.visited_nodes < 200, "{change:?}");
    assert_eq!(
        net.piece_location(PieceId(1999)).unwrap().segment,
        SegmentKey(2)
    );
    let after = net.piece_location(PieceId(2000)).unwrap();
    assert_eq!(
        (after.segment, after.rank, after.start),
        (SegmentKey(3), 0, 0.0)
    );
    let change = net
        .join_paths(SegmentKey(2), SegmentKey(3), SegmentKey(4))
        .unwrap();
    assert!(change.visited_nodes < 200, "{change:?}");
    let joined = net.piece_location(PieceId(2000)).unwrap();
    assert!((joined.start - before.start).abs() < 1e-12);
    assert_eq!(joined.segment, SegmentKey(4));
    let bytes = net.snapshot().unwrap();
    let mut restored = Network::restore(&bytes).unwrap();
    assert_eq!(restored.piece_location(PieceId(2000)).unwrap(), joined);
    let checkpoint = restored.snapshot().unwrap();
    assert!(
        restored
            .split(SegmentKey(4), 0.3, SegmentKey(5), SegmentKey(6))
            .is_err()
    );
    assert_eq!(restored.snapshot().unwrap(), checkpoint);
    restored.remove_segment(SegmentKey(4)).unwrap();
    assert!(restored.piece_location(PieceId(2000)).is_err());
}

#[test]
fn imported_entry_is_unknown_and_edits_do_not_guess_new_entry_slots() {
    let mut net = world();
    net.add_segment(
        SegmentSpec::new(SegmentKey(1), 1.0),
        &[Seed {
            id: ItemId(10),
            position: 0.8,
        }],
    )
    .unwrap();
    assert_eq!(net.entry_route(ItemId(10)).unwrap(), None);
    assert!(net.entry_route(ItemId(11)).is_err());
    net.add_segment(SegmentSpec::new(SegmentKey(2), 1.0), &[])
        .unwrap();
    net.connect(SegmentKey(1), 0, SegmentKey(2), 0).unwrap();
    for _ in 0..16 {
        net.tick().unwrap();
    }
    assert!(net.entry_route(ItemId(10)).unwrap().is_some());
    net.split(SegmentKey(2), 0.5, SegmentKey(3), SegmentKey(4))
        .unwrap();
    assert_eq!(net.entry_route(ItemId(10)).unwrap(), None);
    let restored = Network::restore(&net.snapshot().unwrap()).unwrap();
    assert_eq!(restored.entry_route(ItemId(10)).unwrap(), None);
}

#[test]
fn weighted_snapshot_corruption_is_rejected_and_live_network_unchanged() {
    let mut net = world();
    net.add_path(
        SegmentSpec::new(SegmentKey(1), 1.0),
        &[
            PieceSpec {
                id: PieceId(10),
                length: 0.5,
            },
            PieceSpec {
                id: PieceId(11),
                length: 0.5,
            },
        ],
        &[],
    )
    .unwrap();
    let bytes = net.snapshot().unwrap();
    for (offset, value) in [
        (bytes.len() - 16, 10_u64),
        (bytes.len() - 8, f64::NAN.to_bits()),
    ] {
        let mut corrupt = bytes.clone();
        corrupt[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        assert!(Network::restore(&corrupt).is_err());
        assert_eq!(net.snapshot().unwrap(), bytes);
    }
}

#[test]
fn retired_boundary_key_reuse_does_not_revive_entry_provenance() {
    let mut net = world();
    net.add_segment(SegmentSpec::new(SegmentKey(1), 1.0), &[])
        .unwrap();
    net.insert_items(SegmentKey(1), 0, &[ItemId(10)], 1)
        .unwrap();
    assert!(net.entry_route(ItemId(10)).unwrap().is_some());
    net.split(SegmentKey(1), 0.5, SegmentKey(2), SegmentKey(3))
        .unwrap();
    net.join(SegmentKey(2), SegmentKey(3), SegmentKey(1))
        .unwrap();
    assert_eq!(net.entry_route(ItemId(10)).unwrap(), None);
    assert_eq!(
        Network::restore(&net.snapshot().unwrap())
            .unwrap()
            .entry_route(ItemId(10))
            .unwrap(),
        None
    );
}

#[test]
fn weighted_edit_preserves_seeded_items_and_validates_avl_after_repeated_splits() {
    let mut net = world();
    let pieces: Vec<_> = (1..=129)
        .map(|id| PieceSpec {
            id: PieceId(id),
            length: 0.5,
        })
        .collect();
    net.add_path(
        SegmentSpec::new(SegmentKey(1), 64.5),
        &pieces,
        &[
            Seed {
                id: ItemId(1),
                position: 64.0,
            },
            Seed {
                id: ItemId(2),
                position: 0.0,
            },
        ],
    )
    .unwrap();
    assert_eq!(net.locate_on_path(ItemId(1)).unwrap(), (PieceId(129), 0.0));
    let mut key = SegmentKey(1);
    for id in 2..=129 {
        let up = SegmentKey(id * 2);
        let down = SegmentKey(id * 2 + 1);
        net.split_before(PieceId(id), up, down).unwrap();
        key = down;
        net.validate().unwrap();
    }
    assert_eq!(net.segment_spec(key).unwrap().length, 0.5);
    assert_eq!(net.locate_on_path(ItemId(1)).unwrap(), (PieceId(129), 0.0));
    assert_eq!(net.locate_on_path(ItemId(2)).unwrap(), (PieceId(1), 0.0));
    let checkpoint = net.snapshot().unwrap();
    Network::restore(&checkpoint).unwrap().validate().unwrap();
}

#[test]
fn explicit_exchange_rejects_linked_or_junction_boundaries_without_mutation() {
    let mut net = world();
    let mut spec = SegmentSpec::new(SegmentKey(1), 1.0);
    spec.entry = EntryPolicy::Merge;
    spec.exit = ExitPolicy::Split;
    // A combined junction shorter than two metres is outside the contract.
    spec.length = 2.0;
    net.add_segment(spec, &[]).unwrap();
    net.add_segment(SegmentSpec::new(SegmentKey(2), 1.0), &[])
        .unwrap();
    net.connect(SegmentKey(2), 0, spec.key, 0).unwrap();
    let before = net.snapshot().unwrap();
    assert!(net.insert_items(spec.key, 1, &[ItemId(1)], 1).is_err());
    assert!(net.extract_items(spec.key, 1, 1).is_err());
    assert!(net.extract_items(SegmentKey(2), 0, 1).is_err());
    assert_eq!(net.snapshot().unwrap(), before);
}

fn world() -> Network {
    Network::new(Config::default()).unwrap()
}

#[test]
fn route_snapshot_rejects_unknown_identity_owner_and_input() {
    let mut net = world();
    net.add_segment(SegmentSpec::new(SegmentKey(1), 0.5), &[])
        .unwrap();
    net.insert_items(SegmentKey(1), 0, &[ItemId(71)], 1)
        .unwrap();
    let bytes = net.snapshot().unwrap();
    // Version 2 ends with one [item, segment, input] route and no paths.
    for (offset, value) in [
        (bytes.len() - 32, 72_u64),
        (bytes.len() - 24, 2_u64),
        (bytes.len() - 16, 1_u64),
    ] {
        let mut corrupt = bytes.clone();
        corrupt[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        assert!(Network::restore(&corrupt).is_err());
        assert_eq!(net.snapshot().unwrap(), bytes);
    }
}

#[test]
fn failed_frame_after_transfer_does_not_publish_a_frame_or_provenance() {
    let mut net = world();
    net.set_identity_limit(i64::MAX as u64).unwrap();
    net.initialize_clock(0, i64::MAX as u64).unwrap();
    net.add_segment(
        SegmentSpec::new(SegmentKey(1), 0.5),
        &[Seed {
            id: ItemId(71),
            position: 0.5,
        }],
    )
    .unwrap();
    for key in [SegmentKey(2), SegmentKey(3)] {
        net.add_segment(SegmentSpec::new(key, 0.5), &[]).unwrap();
    }
    net.connect(SegmentKey(1), 0, SegmentKey(2), 0).unwrap();
    net.set_producer(SegmentKey(3), 0, true, 1).unwrap();
    let checkpoint = net.snapshot().unwrap();
    assert_eq!(net.tick().unwrap_err(), rust_conveyor::Error::IdExhausted);
    // The transfer committed internally before production exhausted the ID
    // range. No successful frame was returned, and this instance must stop.
    assert_eq!(net.stats().transferred, 1);
    assert_eq!(net.entry_route(ItemId(71)).unwrap(), None);
    assert!(net.snapshot().is_err());
    assert_eq!(net.tick().unwrap_err(), rust_conveyor::Error::Stopped);
    let restored = Network::restore(&checkpoint).unwrap();
    assert_eq!(restored.stats().transferred, 0);
    assert_eq!(restored.locate(ItemId(71)).unwrap().segment, SegmentKey(1));
}

#[test]
fn gap_import_keeps_exact_spacing_at_a_large_fractional_origin() {
    let mut net = world();
    let key = SegmentKey(1);
    let length = 5286.571067811866;
    net.add_segment_gaps(
        SegmentSpec::new(key, length),
        &[
            SeedGap {
                id: ItemId(1),
                distance: 0.0,
                correction: 0.0,
            },
            SeedGap {
                id: ItemId(2),
                distance: 0.25,
                correction: 0.0,
            },
            SeedGap {
                id: ItemId(3),
                distance: 0.25,
                correction: 0.0,
            },
        ],
    )
    .unwrap();
    assert_eq!(net.count(key, 0.0, length).unwrap(), 3);
    let before = net.snapshot().unwrap();
    assert!(
        net.add_segment_gaps(
            SegmentSpec::new(SegmentKey(2), 0.5),
            &[SeedGap {
                id: ItemId(4),
                distance: 0.5,
                correction: 1e-12
            },]
        )
        .is_err()
    );
    assert_eq!(net.snapshot().unwrap(), before);
    let restored = Network::restore(&before).unwrap();
    assert_eq!(restored.count(key, 0.0, length).unwrap(), 3);
}

#[test]
fn host_clock_and_retired_identity_survive_import() {
    let mut network = world();
    network.initialize_clock(60, 100).unwrap();
    assert_eq!(network.last_identity(), 100);
    assert_eq!(network.stats().frame, 60);
    network
        .add_segment(SegmentSpec::new(SegmentKey(7), 0.5), &[])
        .unwrap();
    assert_eq!(network.segments(), vec![(SegmentKey(7), 0.5)]);
    network.set_producer(SegmentKey(7), 0, true, 1).unwrap();
    let frame = network.tick().unwrap();
    assert!(frame.events.iter().any(|event| matches!(
        event,
        Event::Produced {
            item: ItemId(101),
            ..
        }
    )));
    let restored = Network::restore(&network.snapshot().unwrap()).unwrap();
    assert_eq!(restored.last_identity(), 101);
    assert_eq!(restored.stats().frame, 61);
    assert!(network.initialize_clock(0, 0).is_err());
}

#[test]
fn fractional_cut_preserves_an_item_exactly_at_the_original_entrance() {
    let mut net = world();
    net.add_segment(
        SegmentSpec::new(SegmentKey(1), 1.0),
        &[Seed {
            id: ItemId(1),
            position: 0.0,
        }],
    )
    .unwrap();
    net.split(SegmentKey(1), 0.3, SegmentKey(2), SegmentKey(3))
        .unwrap();
    let located = net.locate(ItemId(1)).unwrap();
    assert_eq!(located.segment, SegmentKey(2));
    assert!(located.position >= 0.0 && located.position < 1e-12);
    assert_eq!(net.count(SegmentKey(2), 0.0, 0.3).unwrap(), 1);
}

#[test]
fn combined_metric_join_rejects_overlapping_junction_regions_atomically() {
    let mut net = world();
    net.add_segment(
        SegmentSpec {
            key: SegmentKey(1),
            length: 0.5,
            entry: EntryPolicy::Merge,
            exit: ExitPolicy::Single,
        },
        &[],
    )
    .unwrap();
    net.add_segment(
        SegmentSpec {
            key: SegmentKey(2),
            length: 0.5,
            entry: EntryPolicy::Single,
            exit: ExitPolicy::Split,
        },
        &[],
    )
    .unwrap();
    let before = net.snapshot().unwrap();
    assert!(
        net.join(SegmentKey(1), SegmentKey(2), SegmentKey(3))
            .is_err()
    );
    assert_eq!(net.snapshot().unwrap(), before);
    assert!(net.failure().is_none());
}

#[test]
fn checkpoint_rejects_even_small_compensated_endpoint_overflow() {
    let mut net = world();
    net.add_segment(
        SegmentSpec::new(SegmentKey(1), 0.5),
        &[Seed {
            id: ItemId(1),
            position: 0.0,
        }],
    )
    .unwrap();
    let mut bytes = net.snapshot().unwrap();
    let at = bytes.len() - 16;
    bytes[at..at + 8].copy_from_slice(&0.50000001_f64.to_le_bytes());
    assert!(Network::restore(&bytes).is_err());
}

#[test]
fn metric_merge_reserves_spacing_across_unselected_approaches() {
    let mut net = world();
    for (key, item) in [(1, 1), (2, 2)] {
        net.add_segment(
            SegmentSpec::new(SegmentKey(key), 0.25),
            &[Seed {
                id: ItemId(item),
                position: 0.0,
            }],
        )
        .unwrap();
    }
    net.add_segment(
        SegmentSpec {
            key: SegmentKey(3),
            length: 0.5,
            entry: EntryPolicy::Merge,
            exit: ExitPolicy::Single,
        },
        &[],
    )
    .unwrap();
    net.connect(SegmentKey(1), 0, SegmentKey(3), 0).unwrap();
    net.connect(SegmentKey(2), 0, SegmentKey(3), 1).unwrap();
    for _ in 0..8 {
        net.tick().unwrap();
        let first = net.locate(ItemId(1)).unwrap();
        let second = net.locate(ItemId(2)).unwrap();
        assert_eq!(first.segment, SegmentKey(1));
        assert_eq!(second.segment, SegmentKey(2));
        assert!((0.25 - first.position) + (0.25 - second.position) >= 0.25);
    }
}

#[test]
fn signed_identity_exhaustion_cannot_publish_a_partial_device_batch() {
    let mut net = world();
    net.set_identity_limit(i64::MAX as u64).unwrap();
    net.initialize_clock(0, i64::MAX as u64 - 1).unwrap();
    for key in [SegmentKey(1), SegmentKey(2)] {
        net.add_segment(SegmentSpec::new(key, 0.5), &[]).unwrap();
        net.set_producer(key, 0, true, 1).unwrap();
    }
    let checkpoint = net.snapshot().unwrap();
    assert!(net.tick().is_err());
    assert!(net.failure().is_some());
    assert!(net.snapshot().is_err());
    assert!(net.tick().is_err());
    // A stopped instance may contain partial internal mutation. Recovery
    // adopts the last combined committed checkpoint, never the failed state.
    let restored = Network::restore(&checkpoint).unwrap();
    assert_eq!(restored.stats().items, 0);
    assert_eq!(restored.stats().produced, 0);
    assert_eq!(restored.last_identity(), i64::MAX as u64 - 1);
}

#[test]
fn metric_paths_move_at_surface_speed_and_preserve_imported_identity() {
    let mut net = world();
    let flat = SegmentKey(10);
    let slope = SegmentKey(20);
    net.add_segment(
        SegmentSpec::new(flat, 0.5),
        &[Seed {
            id: ItemId(400),
            position: 0.0,
        }],
    )
    .unwrap();
    net.add_segment(SegmentSpec::new(slope, 0.5_f64.hypot(0.5)), &[])
        .unwrap();
    net.connect(flat, 0, slope, 0).unwrap();
    for _ in 0..36 {
        net.tick().unwrap();
    }
    let at = net.locate(ItemId(400)).unwrap();
    assert_eq!(at.segment, slope);
    assert!((at.position - 0.1).abs() < 1e-9);
    for _ in 0..30 {
        net.tick().unwrap();
    }
    assert_eq!(net.locate(ItemId(400)).unwrap().segment, slope);
}

#[test]
fn device_events_are_actual_committed_identities_and_counted_once() {
    let mut net = world();
    let key = SegmentKey(7);
    net.add_segment(SegmentSpec::new(key, 0.5), &[]).unwrap();
    net.set_producer(key, 0, true, 2).unwrap();
    net.set_consumer(key, 0, true, 2).unwrap();
    let first = net.tick().unwrap();
    let inserted: Vec<ItemId> = first
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Produced { item, .. } => Some(*item),
            _ => None,
        })
        .collect();
    assert_eq!(inserted.len(), 1);
    net.set_producer(key, 0, false, 2).unwrap();
    let mut consumed = Vec::new();
    for _ in 0..40 {
        for event in net.tick().unwrap().events {
            if let Event::Consumed { item, .. } = event {
                consumed.push(item);
            }
        }
    }
    assert_eq!(consumed, inserted);
    assert_eq!(net.stats().items, 0);
}

#[test]
fn interval_queries_have_downstream_boundary_ownership_and_explicit_limits() {
    let mut net = world();
    let key = SegmentKey(1);
    net.add_segment(
        SegmentSpec::new(key, 1.0),
        &[
            Seed {
                id: ItemId(3),
                position: 0.75,
            },
            Seed {
                id: ItemId(2),
                position: 0.5,
            },
            Seed {
                id: ItemId(1),
                position: 0.25,
            },
        ],
    )
    .unwrap();
    assert_eq!(net.count(key, 0.0, 0.5).unwrap(), 1);
    let page = net.sample(key, 0.5, 1.0, 1).unwrap();
    assert_eq!(page.required, 2);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, ItemId(3));
    assert_eq!(net.stats().frame, 0);
}

#[test]
fn rejected_imports_do_not_publish_partial_state() {
    let mut net = world();
    let key = SegmentKey(1);
    net.add_segment(
        SegmentSpec::new(key, 0.5),
        &[Seed {
            id: ItemId(9),
            position: 0.0,
        }],
    )
    .unwrap();
    assert!(
        net.add_segment(
            SegmentSpec::new(SegmentKey(2), 0.5),
            &[Seed {
                id: ItemId(9),
                position: 0.0
            }]
        )
        .is_err()
    );
    assert!(
        net.add_segment(SegmentSpec::new(SegmentKey(2), f64::NAN), &[])
            .is_err()
    );
    assert_eq!(net.stats().segments, 1);
    assert_eq!(net.locate(ItemId(9)).unwrap().segment, key);
    net.tick().unwrap();
}

#[test]
fn fractional_import_keeps_the_entrance_inside_full_range_queries() {
    let mut net = world();
    let key = SegmentKey(1);
    net.add_segment(
        SegmentSpec::new(key, 1.0),
        &[
            Seed {
                id: ItemId(1),
                position: 0.45,
            },
            Seed {
                id: ItemId(2),
                position: 0.0,
            },
        ],
    )
    .unwrap();
    assert_eq!(net.count(key, 0.0, 1.0).unwrap(), 2);
    assert_eq!(net.sample(key, 0.0, 1.0, 10).unwrap().items.len(), 2);
}

#[test]
fn repeated_device_settings_reject_a_stopped_network() {
    let mut net = world();
    let key = SegmentKey(1);
    net.add_segment(
        SegmentSpec::new(key, 1.0),
        &[Seed {
            id: ItemId(u64::MAX),
            position: 1.0,
        }],
    )
    .unwrap();
    net.set_producer(key, 0, true, 2).unwrap();
    net.set_consumer(key, 0, false, 2).unwrap();
    assert!(net.tick().is_err());
    assert_eq!(
        net.set_producer(key, 0, true, 2),
        Err(rust_conveyor::Error::Stopped)
    );
    assert_eq!(
        net.set_consumer(key, 0, false, 2),
        Err(rust_conveyor::Error::Stopped)
    );
}

#[test]
fn snapshots_keep_clock_ids_and_next_tick_behavior() {
    let mut net = world();
    let key = SegmentKey(3);
    net.add_segment(SegmentSpec::new(key, 0.5_f64.hypot(0.5)), &[])
        .unwrap();
    net.set_producer(key, 0, true, 2).unwrap();
    net.set_consumer(key, 0, true, 2).unwrap();
    for _ in 0..103 {
        net.tick().unwrap();
    }
    let bytes = net.snapshot().unwrap();
    let mut restored = Network::restore(&bytes).unwrap();
    assert_eq!(net.stats(), restored.stats());
    for _ in 0..100 {
        let a = net.tick().unwrap();
        let b = restored.tick().unwrap();
        assert_eq!(a.events, b.events);
        assert_eq!(a.stats, b.stats);
        assert_eq!(
            net.sample(key, 0.0, 1.0_f64.min(0.5_f64.hypot(0.5)), 100)
                .unwrap()
                .items,
            restored
                .sample(key, 0.0, 0.5_f64.hypot(0.5), 100)
                .unwrap()
                .items
        );
    }
    assert!(Network::restore(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn device_batch_rejection_keeps_preceding_valid_commands_unapplied() {
    let mut net = world();
    let key = SegmentKey(1);
    net.add_segment(SegmentSpec::new(key, 0.5), &[]).unwrap();
    assert!(
        net.configure_devices(&[
            DeviceCommand {
                segment: key,
                slot: 0,
                enabled: true,
                quota: 1,
                producer: true
            },
            DeviceCommand {
                segment: key,
                slot: 4,
                enabled: true,
                quota: 1,
                producer: false
            },
        ])
        .is_err()
    );
    assert!(net.tick().unwrap().events.is_empty());
    assert_eq!(net.stats().items, 0);
}

#[test]
fn identity_limits_survive_checkpoints_and_reject_large_imports() {
    let mut net = world();
    net.set_identity_limit(8).unwrap();
    let key = SegmentKey(1);
    assert!(
        net.add_segment(
            SegmentSpec::new(key, 1.0),
            &[Seed {
                id: ItemId(9),
                position: 0.0
            },]
        )
        .is_err()
    );
    assert!(
        net.add_segment(SegmentSpec::new(SegmentKey(9), 1.0), &[])
            .is_err()
    );
    net.initialize_clock(0, 8).unwrap();
    net.add_segment(
        SegmentSpec::new(key, 1.0),
        &[Seed {
            id: ItemId(7),
            position: 1.0,
        }],
    )
    .unwrap();
    net.set_producer(key, 0, true, 2).unwrap();
    let mut restored = Network::restore(&net.snapshot().unwrap()).unwrap();
    assert_eq!(restored.identity_limit(), 8);
    assert_eq!(
        restored.tick().unwrap_err(),
        rust_conveyor::Error::IdExhausted
    );
    assert_eq!(restored.failure(), Some(&rust_conveyor::Error::IdExhausted));
}

#[test]
fn snapshot_restores_merge_and_split_round_robin_continuation() {
    for split in [false, true] {
        let mut net = world();
        let key = SegmentKey(1);
        let mut spec = SegmentSpec::new(key, 1.0);
        if split {
            spec.exit = ExitPolicy::Split3;
        } else {
            spec.entry = EntryPolicy::Merge3;
        }
        net.add_segment(spec, &[]).unwrap();
        for slot in 0..if split { 1 } else { 3 } {
            net.set_producer(key, slot, true, 1).unwrap();
        }
        for slot in 0..if split { 3 } else { 1 } {
            net.set_consumer(key, slot, true, 1).unwrap();
        }
        for _ in 0..179 {
            net.tick().unwrap();
        }
        let before_produced = net.stats().produced;
        let before_consumed = net.stats().consumed;
        let mut slots_seen = std::collections::BTreeSet::new();
        let mut restored = Network::restore(&net.snapshot().unwrap()).unwrap();
        for _ in 0..180 {
            let a = net.tick().unwrap();
            let b = restored.tick().unwrap();
            assert_eq!(a.events, b.events);
            assert_eq!(a.stats, b.stats);
            for event in &a.events {
                match *event {
                    Event::Produced { slot, .. } if !split => {
                        slots_seen.insert(slot);
                    }
                    Event::Consumed { slot, .. } if split => {
                        slots_seen.insert(slot);
                    }
                    _ => {}
                }
            }
        }
        assert!(net.stats().produced > before_produced);
        assert!(net.stats().consumed > before_consumed);
        assert_eq!(slots_seen, [0, 1, 2].into_iter().collect());
    }
}

#[test]
fn metric_split_and_join_preserve_items_and_host_locations_without_ticking() {
    let mut net = world();
    let key = SegmentKey(1);
    let length = 0.5 + 0.5_f64.hypot(0.5);
    net.add_segment(
        SegmentSpec::new(key, length),
        &[
            Seed {
                id: ItemId(1),
                position: 0.75,
            },
            Seed {
                id: ItemId(2),
                position: 0.5,
            },
            Seed {
                id: ItemId(3),
                position: 0.1,
            },
        ],
    )
    .unwrap();
    net.split(key, 0.5, SegmentKey(2), SegmentKey(3)).unwrap();
    assert_eq!(net.locate(ItemId(1)).unwrap().segment, SegmentKey(3));
    assert!((net.locate(ItemId(1)).unwrap().position - 0.25).abs() < 1e-12);
    assert_eq!(net.locate(ItemId(2)).unwrap().segment, SegmentKey(3));
    assert_eq!(net.locate(ItemId(3)).unwrap().segment, SegmentKey(2));
    assert_eq!(net.stats().frame, 0);
    net.join(SegmentKey(2), SegmentKey(3), SegmentKey(4))
        .unwrap();
    assert!((net.locate(ItemId(3)).unwrap().position - 0.1).abs() < 1e-12);
    assert_eq!(net.stats().items, 3);
    net.validate().unwrap();
}

#[test]
fn rejected_metric_cut_preserves_original_transport_and_links() {
    let mut net = world();
    let key = SegmentKey(1);
    let up = SegmentKey(10);
    let down = SegmentKey(11);
    net.add_segment(SegmentSpec::new(up, 1.0), &[]).unwrap();
    net.add_segment(
        SegmentSpec::new(key, 1.0),
        &[Seed {
            id: ItemId(1),
            position: 0.5,
        }],
    )
    .unwrap();
    net.add_segment(SegmentSpec::new(down, 1.0), &[]).unwrap();
    net.connect(up, 0, key, 0).unwrap();
    net.connect(key, 0, down, 0).unwrap();
    let before_links = net.links();
    let before_snapshot = net.snapshot().unwrap();
    assert!(net.split(key, 0.1, SegmentKey(2), SegmentKey(3)).is_err());
    assert_eq!(net.locate(ItemId(1)).unwrap().segment, key);
    assert_eq!(net.stats().segments, 3);
    assert_eq!(net.links(), before_links);
    assert_eq!(net.snapshot().unwrap(), before_snapshot);
    net.tick().unwrap();
}
