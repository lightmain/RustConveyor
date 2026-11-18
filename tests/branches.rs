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
