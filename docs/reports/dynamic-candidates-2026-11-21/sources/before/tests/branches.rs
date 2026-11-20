use rust_conveyor::ports::{EntryPolicy, ExitPolicy, Input, Output};
use rust_conveyor::simulation::{Config, Fault, Simulator};
use rust_conveyor::topology::Edit;
use rust_conveyor::{Error, ItemId, LogicalKey, SegmentId};

fn world() -> Simulator {
    Simulator::new(Config {
        dt: 0.25,
        ..Config::default()
    })
    .unwrap()
}
fn split(s: &mut Simulator, key: u128, items: &[f64]) -> SegmentId {
    let id = s.add_segment_with_key(LogicalKey(key), 1, items).unwrap();
    s.set_policies(id, EntryPolicy::Single, ExitPolicy::Split)
        .unwrap();
    id
}
fn merge(s: &mut Simulator, key: u128) -> SegmentId {
    let id = s.add_segment_with_key(LogicalKey(key), 2, &[]).unwrap();
    s.set_policies(id, EntryPolicy::Merge, ExitPolicy::Single)
        .unwrap();
    id
}

#[test]
fn symmetric_branches_alternate_with_continuous_remaining_time_and_fifo() {
    let mut s = world();
    let source = split(&mut s, 1, &[0.0, 0.25, 0.25, 0.25, 0.25]);
    let a = s.add_segment(3, &[]).unwrap();
    let b = s.add_segment(3, &[]).unwrap();
    s.link_ports(source, 0, a, 0).unwrap();
    s.link_ports(source, 1, b, 0).unwrap();
    for item in 1..=5 {
        let frame = s.step(None, None).unwrap();
        assert_eq!(
            s.locate(ItemId(item)).unwrap().0,
            if item % 2 == 1 { a } else { b }
        );
        assert!((s.locate(ItemId(item)).unwrap().1 - 0.25).abs() < 1e-12);
        assert!(frame.planning.requests <= frame.planning.candidates);
        assert_eq!(
            s.object(source).unwrap().output_priority,
            (item % 2) as usize
        );
        s.validate().unwrap();
    }
}

#[test]
fn blocked_preference_does_not_stop_other_branch_and_full_stops_head() {
    let mut s = world();
    let source = split(&mut s, 1, &[0.125, 0.25]);
    let full = s.add_segment(1, &[0.0, 0.25, 0.25, 0.25, 0.25]).unwrap();
    let open = s.add_segment(2, &[]).unwrap();
    s.link_ports(source, 0, full, 0).unwrap();
    s.link_ports(source, 1, open, 0).unwrap();
    s.step(None, None).unwrap();
    assert_eq!(s.locate(ItemId(1)).unwrap(), (open, 0.125));
    s.step(
        Some(Edit::UnlinkPort {
            upstream: source,
            output: 1,
        }),
        None,
    )
    .unwrap();
    assert_eq!(s.locate(ItemId(2)).unwrap(), (source, 1.0));
    let priority = s.object(source).unwrap().output_priority;
    s.step(None, None).unwrap();
    assert_eq!(s.object(source).unwrap().output_priority, priority);
    s.validate().unwrap();
}

#[test]
fn two_sources_compete_then_loser_retries_second_merge_once() {
    for reverse in [false, true] {
        let mut s = world();
        let (a, b) = if reverse {
            let b = split(&mut s, 2, &[0.0]);
            let a = split(&mut s, 1, &[0.0]);
            (a, b)
        } else {
            (split(&mut s, 1, &[0.0]), split(&mut s, 2, &[0.0]))
        };
        let m1 = merge(&mut s, 10);
        let m2 = merge(&mut s, 11);
        for (source, input) in [(a, 0), (b, 1)] {
            s.link_ports(source, 0, m1, input).unwrap();
            s.link_ports(source, 1, m2, input).unwrap();
        }
        let a_item = s.object(a).unwrap().queue.at(0).unwrap().0;
        let b_item = s.object(b).unwrap().queue.at(0).unwrap().0;
        let f = s.step(None, None).unwrap();
        assert_eq!(s.locate(a_item).unwrap(), (m1, 0.25));
        assert_eq!(s.locate(b_item).unwrap(), (m2, 0.25));
        assert_eq!(f.planning.retries, 1);
        assert_eq!(f.planning.rejections, 1);
        assert!(f.planning.requests <= f.planning.candidates);
        assert_eq!(s.stats().items, 2);
        s.validate().unwrap();
    }
}

#[test]
fn earlier_fallback_replaces_later_tentative_winner_before_confirmation() {
    let mut s = world();
    let a = split(&mut s, 1, &[0.1]);
    let b = split(&mut s, 2, &[0.0]);
    let c = split(&mut s, 3, &[0.2]);
    let m1 = merge(&mut s, 10);
    let m2 = merge(&mut s, 11);
    s.link_ports(a, 0, m1, 0).unwrap();
    s.link_ports(a, 1, m2, 0).unwrap();
    s.link_ports(b, 0, m1, 1).unwrap();
    s.link_ports(c, 0, m2, 1).unwrap();
    let f = s.step(None, None).unwrap();
    assert_eq!(s.locate(ItemId(1)).unwrap().0, m2);
    assert_eq!(s.locate(ItemId(2)).unwrap().0, m1);
    assert_eq!(s.locate(ItemId(3)).unwrap(), (c, 1.0));
    assert_eq!(f.planning.tentative_replacements, 2);
    assert!(f.planning.requests <= f.planning.candidates);
    s.validate().unwrap();
}

#[test]
fn unresolved_ring_branch_can_use_external_consumer_and_rollback_cursor() {
    for fault in [
        Fault::AfterReservation,
        Fault::AfterPlan,
        Fault::AfterMotion(1),
        Fault::AfterCommit,
        Fault::FinalCheck,
    ] {
        let mut s = world();
        let source = split(&mut s, 1, &[0.0, 0.25, 0.25, 0.25, 0.25]);
        let ring = s.add_segment(1, &[0.25, 0.25, 0.25, 0.25]).unwrap();
        s.link_ports(source, 0, ring, 0).unwrap();
        s.link(ring, source, 0).unwrap();
        s.set_port_output(
            source,
            1,
            Output::Consumer {
                enabled: true,
                quota: 64,
            },
        )
        .unwrap();
        let before = s.export().unwrap();
        let stats = s.stats();
        assert_eq!(s.step(None, Some(fault)).unwrap_err(), Error::Injected);
        assert_eq!(s.stats(), stats);
        assert_eq!(s.export().unwrap(), before);
        assert_eq!(s.object(source).unwrap().output_priority, 0);
        s.validate().unwrap();
        let f = s.step(None, None).unwrap();
        assert_eq!(f.stats.consumed, 1);
        assert!(f.planning.conservative_components > 0);
        assert_eq!(s.object(source).unwrap().output_priority, 0);
        s.validate().unwrap();
    }
}

#[test]
fn direct_production_shares_merge_quota_with_branch_requests() {
    let mut s = world();
    let source = split(&mut s, 1, &[0.25]);
    let m = merge(&mut s, 10);
    s.link(source, m, 0).unwrap();
    s.set_input(
        m,
        1,
        Input::Producer {
            enabled: true,
            quota: 64,
        },
    )
    .unwrap();
    s.step(None, None).unwrap();
    assert_eq!(s.locate(ItemId(1)).unwrap().0, m);
    assert_eq!(s.stats().produced, 0);
    assert_eq!(s.object(m).unwrap().priority, 1);
    s.step(None, None).unwrap();
    assert_eq!(s.stats().produced, 1);
    assert_eq!(s.object(m).unwrap().priority, 0);
    s.validate().unwrap();
}

#[test]
fn shared_confirmation_keeps_attempt_identity_and_exact_trajectory() {
    use rust_conveyor::simulation::{Diagnostic, RequestState};
    let mut s = world();
    s.capture_diagnostics(true);
    let a = split(&mut s, 1, &[0.1]);
    let b = split(&mut s, 2, &[0.0]);
    let c = split(&mut s, 3, &[0.2]);
    let m1 = merge(&mut s, 10);
    let m2 = merge(&mut s, 11);
    s.link_ports(a, 0, m1, 0).unwrap();
    s.link_ports(a, 1, m2, 0).unwrap();
    s.link_ports(b, 0, m1, 1).unwrap();
    s.link_ports(c, 0, m2, 1).unwrap();
    let f = s.step(None, None).unwrap();
    assert_eq!(f.reservations.len(), 2);
    let source = f.reservations_from(a).next().unwrap();
    let target = f.reservations_into(m2).next().unwrap();
    assert!(std::ptr::eq(source, target));
    assert_eq!(source.attempt, 2);
    assert_eq!(source.output_slot, Some(1));
    assert_eq!(source.item, Some(ItemId(1)));
    assert!((source.time - 0.1).abs() < 1e-12);
    assert!((source.position_at(0.0).unwrap() + 0.1).abs() < 1e-12);
    assert!(source.position_at(source.time).unwrap().abs() < 1e-12);
    assert!((source.position_at(0.25).unwrap() - 0.15).abs() < 1e-12);
    let attempts: Vec<_> = f
        .diagnostics
        .iter()
        .filter_map(|d| match d {
            Diagnostic::Request {
                id,
                attempt,
                state: RequestState::Proposed,
                ..
            } if id.source == LogicalKey(1) => Some((*id, *attempt)),
            _ => None,
        })
        .collect();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].0, attempts[1].0);
    assert_eq!((attempts[0].1, attempts[1].1), (1, 2));
}

#[test]
fn request_replacement_and_producer_confirmation_faults_leave_no_partial_state() {
    for fault in [Fault::AfterRequest, Fault::AfterReplacement] {
        let mut s = world();
        let a = split(&mut s, 1, &[0.1]);
        let b = split(&mut s, 2, &[0.0]);
        let m = merge(&mut s, 10);
        s.link_ports(a, 0, m, 0).unwrap();
        s.link_ports(b, 0, m, 1).unwrap();
        let before = s.export().unwrap();
        let stats = s.stats();
        assert_eq!(s.step(None, Some(fault)).unwrap_err(), Error::Injected);
        assert_eq!(s.export().unwrap(), before);
        assert_eq!(s.stats(), stats);
        assert_eq!(s.object(m).unwrap().priority, 0);
        let f = s.step(None, None).unwrap();
        assert_eq!(s.locate(ItemId(2)).unwrap().0, m);
        assert_eq!(f.planning.reservations, 1);
        s.validate().unwrap();
    }
    let mut s = world();
    split(&mut s, 1, &[]);
    let m = merge(&mut s, 10);
    s.set_input(
        m,
        0,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    let before = s.stats();
    assert_eq!(
        s.step(None, Some(Fault::AfterReservation)).unwrap_err(),
        Error::Injected
    );
    assert_eq!(s.stats(), before);
    s.capture_diagnostics(true);
    let f = s.step(None, None).unwrap();
    assert_eq!(f.reservations_into(m).count(), 1);
    assert_eq!(f.reservations[0].item, None);
    assert_eq!(s.locate(ItemId(1)).unwrap(), (m, 0.0));
}

#[test]
fn disjoint_splitter_preserves_unrelated_transparent_chain_positions() {
    fn make(with_split: bool) -> (Simulator, Vec<SegmentId>) {
        let mut s = world();
        let ids: Vec<_> = (0..6)
            .map(|i| {
                s.add_segment_with_key(LogicalKey(i + 1), 2, &[0.0, 0.25, 0.5, 0.25])
                    .unwrap()
            })
            .collect();
        for pair in ids.windows(2) {
            s.link(pair[0], pair[1], 0).unwrap();
        }
        if with_split {
            split(&mut s, 100, &[]);
        }
        (s, ids)
    }
    let (mut plain, a) = make(false);
    let (mut branch, b) = make(true);
    for frame in 0..120 {
        for (s, ids) in [(&mut plain, &a), (&mut branch, &b)] {
            s.set_output(
                ids[5],
                Output::Consumer {
                    enabled: frame % 17 < 9,
                    quota: 2,
                },
            )
            .unwrap();
            s.set_input(
                ids[0],
                0,
                Input::Producer {
                    enabled: frame % 7 < 4,
                    quota: 1,
                },
            )
            .unwrap();
            s.step(None, None).unwrap();
        }
        assert_eq!(plain.export().unwrap(), branch.export().unwrap());
        assert_eq!(plain.stats().consumed, branch.stats().consumed);
        assert_eq!(plain.stats().produced, branch.stats().produced);
    }
}

#[test]
fn branch_ring_with_external_production_and_switches_is_conserved_over_many_frames() {
    let mut s = world();
    let source = split(&mut s, 1, &[0.0, 0.25, 0.25, 0.25, 0.25]);
    // A two-cell shared path can have both boundary policies.
    let m = merge(&mut s, 10);
    s.link_ports(source, 0, m, 0).unwrap();
    s.link_ports(m, 0, source, 0).unwrap();
    s.set_input(
        m,
        1,
        Input::Producer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    for frame in 0..240 {
        s.set_port_output(
            source,
            1,
            Output::Consumer {
                enabled: frame % 23 < 17,
                quota: 1,
            },
        )
        .unwrap();
        if frame % 19 == 0 {
            let before = s.export().unwrap();
            let stats = s.stats();
            assert_eq!(
                s.step(None, Some(Fault::AfterCommit)).unwrap_err(),
                Error::Injected
            );
            assert_eq!(s.stats(), stats);
            assert_eq!(s.export().unwrap(), before);
        }
        let f = s.step(None, None).unwrap();
        assert!(f.planning.requests <= f.planning.candidates);
        assert_eq!(
            f.stats.initial + f.stats.produced,
            f.stats.items as u64 + f.stats.consumed + f.stats.removed
        );
        s.validate().unwrap();
    }
    assert!(s.stats().produced > 10);
    assert!(s.stats().consumed > 10);
}

#[test]
fn late_admission_is_distinct_from_reaching_outlet_and_open_route_wins() {
    for alternative in [false, true] {
        let mut s = world();
        s.capture_diagnostics(true);
        let source = split(&mut s, 1, &[0.0, 0.25]);
        let late = s.add_segment(1, &[0.125, 0.25, 0.25, 0.25]).unwrap();
        s.set_output(
            late,
            Output::Consumer {
                enabled: true,
                quota: 2,
            },
        )
        .unwrap();
        s.link_ports(source, 0, late, 0).unwrap();
        let open = s.add_segment(1, &[]).unwrap();
        if alternative {
            s.link_ports(source, 1, open, 0).unwrap();
        }
        let f = s.step(None, None).unwrap();
        let r = f.reservations_from(source).next().unwrap();
        assert_eq!(r.time, if alternative { 0.0 } else { 0.125 });
        assert_eq!(
            r.target,
            Output::Downstream {
                segment: if alternative { open } else { late },
                input: 0
            }
        );
        assert_eq!(
            s.locate(ItemId(1)).unwrap().1,
            if alternative { 0.25 } else { 0.125 }
        );
        assert_eq!(s.locate(ItemId(2)).unwrap().0, source);
        s.validate().unwrap();
    }
}
