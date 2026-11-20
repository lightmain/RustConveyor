use rust_conveyor::ports::{Input, Output};
use rust_conveyor::simulation::{Config, Fault, ObjectKind, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{Error, ItemId, LogicalKey};

#[test]
fn folded_merge_has_no_hidden_one_item_gate_at_first_cell_tail() {
    let mut s = Simulator::new(Config {
        dt: 0.25,
        ..Config::default()
    })
    .unwrap();
    let old = s.add_segment(3, &[0.0, 0.25]).unwrap();
    s.set_output(
        old,
        Output::Consumer {
            enabled: true,
            quota: 2,
        },
    )
    .unwrap();
    let f = s
        .step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
            }),
            None,
        )
        .unwrap();
    let EditResult::Junction {
        node, downstream, ..
    } = f.edit.unwrap()
    else {
        panic!()
    };
    assert_eq!(downstream, None);
    assert_eq!(s.object(node).unwrap().length(), 3);
    assert_eq!(f.stats.blocks, 3);
    assert_eq!(f.stats.consumed, 2);
    assert_eq!(f.stats.items, 0);
    s.validate().unwrap();
}

#[test]
fn frozen_ring_source_keeps_follower_motion_when_head_is_admitted_later() {
    for followers in [0, 1, 2] {
        let mut sim = Simulator::new(Config::default()).unwrap();
        let old = sim.add_segment_with_key(LogicalKey(100), 1, &[]).unwrap();
        let f = sim
            .step_with_keys(
                Some(Edit::Junction {
                    segment: old,
                    at: 0.0,
                    side: None,
                }),
                &[LogicalKey(20)],
                None,
            )
            .unwrap();
        let EditResult::Junction { node, .. } = f.edit.unwrap() else {
            panic!()
        };
        let mut distances = vec![0.005];
        if followers > 0 {
            distances.push(0.26);
        }
        if followers > 1 {
            distances.push(0.25);
        }
        let source = sim
            .add_segment_with_key(LogicalKey(10), 1, &distances)
            .unwrap();
        sim.link(source, node, 0).unwrap();
        sim.link(node, source, 0).unwrap();
        let before = sim.export().unwrap();
        assert_eq!(
            sim.step(None, Some(Fault::AfterReservation)).unwrap_err(),
            Error::Injected
        );
        assert_eq!(sim.export().unwrap(), before);
        assert!(sim.last_attempt().unwrap().planning.finalizations > 0);
        sim.validate().unwrap();
        let f = sim.step(None, None).unwrap();
        assert_eq!(f.planning.seeds, 1);
        assert_eq!(sim.locate(ItemId(1)).unwrap(), (node, 0.0));
        if followers > 0 {
            assert!((sim.locate(ItemId(2)).unwrap().1 - 0.75).abs() < 1e-12);
        }
        sim.validate().unwrap();
    }
}

#[test]
fn safe_arrival_tie_is_round_robin_and_unselected_near_head_stays_isolated() {
    let mut sim = Simulator::new(Config {
        dt: 1.0 / 64.0,
        ..Config::default()
    })
    .unwrap();
    let old = sim.add_segment(1, &[0.7734375]).unwrap();
    let f = sim
        .step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
            }),
            None,
        )
        .unwrap();
    let EditResult::Junction { node, .. } = f.edit.unwrap() else {
        panic!()
    };
    // After the edit frame, the node's tail starts at .2421875.
    // Safe admission is .0078125, later than both raw head arrivals.
    let a = sim.add_segment(1, &[0.001, 0.25]).unwrap();
    let b = sim.add_segment(1, &[0.002, 0.25]).unwrap();
    sim.link(a, node, 0).unwrap();
    sim.link(b, node, 1).unwrap();
    let f = sim.step(None, None).unwrap();
    // Safe times tie, so priority 0 wins; b remains isolated.
    assert_eq!(f.stats.transferred, 1);
    assert_eq!(sim.locate(ItemId(2)).unwrap().0, node);
    assert_eq!(sim.locate(ItemId(4)).unwrap(), (b, 1.0));
    assert_eq!(sim.locate(ItemId(5)).unwrap(), (b, 0.75));
    sim.validate().unwrap();
}

#[test]
fn frame_end_upstream_and_producer_tie_uses_round_robin_priority() {
    let mut sim = Simulator::new(Config {
        dt: 0.25,
        ..Config::default()
    })
    .unwrap();
    let old = sim.add_segment(1, &[]).unwrap();
    let f = sim
        .step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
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
            quota: 1,
        },
    )
    .unwrap();
    sim.step(None, None).unwrap();
    assert_eq!(sim.object(node).unwrap().priority, 1);
    sim.set_input(node, 0, Input::Free).unwrap();
    sim.set_input(
        node,
        1,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    let a = sim.add_segment(1, &[0.25]).unwrap();
    sim.link(a, node, 0).unwrap();
    sim.step(None, None).unwrap();
    assert_eq!(sim.stats().produced, 2);
    assert_eq!(sim.locate(ItemId(2)).unwrap(), (a, 1.0));
    assert_eq!(sim.locate(ItemId(3)).unwrap(), (node, 0.0));
    assert_eq!(sim.object(node).unwrap().priority, 0);
    sim.validate().unwrap();
}

#[test]
fn earlier_safe_arrival_wins_before_round_robin_priority() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    let old = sim.add_segment(1, &[]).unwrap();
    let frame = sim
        .step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
            }),
            None,
        )
        .unwrap();
    let EditResult::Junction { node, .. } = frame.edit.unwrap() else {
        panic!()
    };
    // Build sources after the edit frame so their different arrival times
    // have not already been compressed against their closed free outlets.
    let a = sim.add_segment(1, &[0.012]).unwrap();
    let b = sim.add_segment(1, &[0.005]).unwrap();
    sim.link(a, node, 0).unwrap();
    sim.link(b, node, 1).unwrap();
    assert_eq!(sim.object(node).unwrap().priority, 0);
    sim.step(None, None).unwrap();
    assert_eq!(sim.locate(ItemId(2)).unwrap().0, node);
    assert_eq!(sim.locate(ItemId(1)).unwrap().0, a);
    assert!((sim.locate(ItemId(2)).unwrap().1 - (sim.config().dt - 0.005)).abs() < 1e-12);
    sim.validate().unwrap();
}

#[test]
fn middle_and_end_cells_keep_exact_ownership() {
    for at in [0.0, 1.0, 3.0] {
        let mut s = Simulator::new(Config {
            speed: 0.0,
            ..Config::default()
        })
        .unwrap();
        let old = s.add_segment(4, &[0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        let before = s.export().unwrap();
        let f = s
            .step(
                Some(Edit::Junction {
                    segment: old,
                    at,
                    side: None,
                }),
                None,
            )
            .unwrap();
        let EditResult::Junction {
            node,
            upstream,
            downstream,
        } = f.edit.unwrap()
        else {
            panic!()
        };
        assert_eq!(s.object(node).unwrap().kind, ObjectKind::Junction);
        assert_eq!(s.stats().junctions, 1);
        assert_eq!(s.stats().blocks, 4);
        assert_eq!(s.stats().segments, usize::from(at > 0.0));
        assert_eq!(downstream, None);
        assert_eq!(s.object(node).unwrap().length(), 4 - at as u32);
        for (item, _, pos) in before {
            let (owner, local) = s.locate(item).unwrap();
            if pos < at {
                assert_eq!(Some(owner), upstream);
                assert_eq!(local, pos);
            } else {
                assert_eq!(owner, node);
                assert_eq!(local, pos - at);
            }
        }
        s.validate().unwrap();
    }
}

#[test]
fn direct_producers_alternate_and_full_node_blocks_both() {
    let mut s = Simulator::new(Config::default()).unwrap();
    let old = s.add_segment(1, &[]).unwrap();
    let f = s
        .step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
            }),
            None,
        )
        .unwrap();
    let EditResult::Junction { node, .. } = f.edit.unwrap() else {
        panic!()
    };
    for slot in 0..2 {
        s.set_input(
            node,
            slot,
            Input::Producer {
                enabled: true,
                quota: 64,
            },
        )
        .unwrap();
    }
    for _ in 0..240 {
        let f = s.step(None, None).unwrap();
        assert!(f.stats.produced <= 5);
        assert_eq!(
            s.object(node).unwrap().priority,
            (f.stats.produced % 2) as usize
        );
    }
    let priority = s.object(node).unwrap().priority;
    s.step(None, None).unwrap();
    assert_eq!(s.stats().items, 5);
    assert_eq!(s.object(node).unwrap().priority, priority);
    s.validate().unwrap();
}

#[test]
fn upstream_competition_and_output_block_release_are_deterministic() {
    let mut s = Simulator::new(Config::default()).unwrap();
    let old = s.add_segment(1, &[]).unwrap();
    let a = s.add_segment(1, &[0.0, 0.25]).unwrap();
    let b = s.add_segment(1, &[0.0, 0.25]).unwrap();
    let f = s
        .step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
            }),
            None,
        )
        .unwrap();
    let EditResult::Junction { node, .. } = f.edit.unwrap() else {
        panic!()
    };
    s.link(a, node, 0).unwrap();
    s.link(b, node, 1).unwrap();
    s.step(None, None).unwrap();
    assert_eq!(s.locate(ItemId(1)).unwrap().0, node);
    assert_eq!(s.locate(ItemId(3)).unwrap().0, b);
    for _ in 0..20 {
        s.step(None, None).unwrap();
    }
    assert_eq!(s.locate(ItemId(3)).unwrap().0, node);
    s.set_output(
        node,
        Output::Consumer {
            enabled: true,
            quota: 64,
        },
    )
    .unwrap();
    for _ in 0..120 {
        s.step(None, None).unwrap();
    }
    assert_eq!(s.stats().consumed, 4);
    s.validate().unwrap();
}

#[test]
fn creation_and_arbitration_rollback_restore_priority_ids_and_handles() {
    let mut s = Simulator::new(Config::default()).unwrap();
    let old = s.add_segment(1, &[]).unwrap();
    let before = s.stats();
    assert_eq!(
        s.step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None
            }),
            Some(Fault::AfterEdit)
        )
        .unwrap_err(),
        Error::Injected
    );
    assert_eq!(s.stats(), before);
    assert!(s.object(old).is_ok());
    let f = s
        .step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
            }),
            None,
        )
        .unwrap();
    let EditResult::Junction { node, .. } = f.edit.unwrap() else {
        panic!()
    };
    assert_eq!(node.0, old.0 + 1);
    s.set_input(
        node,
        0,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    s.set_input(
        node,
        1,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    assert!(s.step(None, Some(Fault::AfterCommit)).is_err());
    assert_eq!(s.object(node).unwrap().priority, 0);
    assert_eq!(s.stats().produced, 0);
    assert_eq!(
        s.step(
            Some(Edit::Cut {
                segment: node,
                at: 0.5
            }),
            None
        )
        .unwrap_err(),
        Error::UnsupportedObject
    );
    s.step(None, None).unwrap();
    assert_eq!(s.object(node).unwrap().priority, 1);
    s.validate().unwrap();
}

#[test]
fn specialized_input_rewire_is_atomic_and_keeps_reciprocal_links() {
    let mut sim = Simulator::new(Config {
        speed: 0.0,
        ..Config::default()
    })
    .unwrap();
    let old = sim.add_segment(1, &[]).unwrap();
    let a = sim.add_segment(1, &[0.0]).unwrap();
    let b = sim.add_segment(1, &[0.0]).unwrap();
    let frame = sim
        .step(
            Some(Edit::Junction {
                segment: old,
                at: 0.0,
                side: Some(a),
            }),
            None,
        )
        .unwrap();
    let EditResult::Junction { node, .. } = frame.edit.unwrap() else {
        panic!()
    };
    let before = sim.export().unwrap();
    assert_eq!(
        sim.step(
            Some(Edit::JunctionInput {
                node,
                slot: 1,
                input: Input::Upstream(b)
            }),
            Some(Fault::AfterEdit)
        )
        .unwrap_err(),
        Error::Injected
    );
    assert_eq!(sim.export().unwrap(), before);
    assert_eq!(sim.object(node).unwrap().inputs[1], Input::Upstream(a));
    sim.step(
        Some(Edit::JunctionInput {
            node,
            slot: 1,
            input: Input::Upstream(b),
        }),
        None,
    )
    .unwrap();
    assert_eq!(sim.object(a).unwrap().output, Output::Free);
    assert_eq!(sim.object(node).unwrap().inputs[1], Input::Upstream(b));
    sim.validate().unwrap();
}
