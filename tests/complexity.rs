use rust_conveyor::LogicalKey;
use rust_conveyor::simulation::{Config, Fault, Simulator};
use rust_conveyor::topology::{Edit, EditResult};

#[test]
fn long_ring_uses_bounded_predictions_and_fragments_with_internal_micro_gap() {
    for count in [16, 128, 1024, 8192] {
        let base = ((count as u64) * 512)
            .div_ceil(60)
            .next_power_of_two()
            .max(64_000);
        let scale = 60 * base;
        let slack_units = 4u64;
        let min_units = (scale - slack_units) / 4;
        let config = Config::fixed(scale, base, min_units);
        let slack = config.units_to_meters(slack_units);
        let minimum = config.minimum_meters();
        let mut sim = Simulator::new(config).unwrap();
        let mut ids = Vec::new();
        for i in 0..count {
            let head = 0.125 - (count - 1 - i) as f64 * slack;
            ids.push(
                sim.add_segment_with_key(
                    LogicalKey(i as u128),
                    1,
                    &[
                        head,
                        minimum,
                        minimum
                            + if i == 0 {
                                config.units_to_meters(count as u64 * slack_units)
                            } else {
                                0.0
                            },
                        minimum,
                    ],
                )
                .unwrap(),
            );
        }
        for i in 0..count {
            sim.link(ids[i], ids[(i + 1) % count], 0).unwrap();
        }
        for _ in 0..4 {
            let f = sim.step(None, None).unwrap();
            assert_eq!(f.planning.finalizations, count as u64);
            assert!(f.planning.seed_predictions <= count as u64);
            assert!(f.planning.notifications <= count as u64);
            assert!(f.planning.enqueues <= count as u64);
            assert!(f.planning.trajectory_nodes < 80 * count as u64);
            assert!(f.planning.trajectory_queries < 80 * count as u64);
            assert!(f.planning.query_depth < 32);
        }
    }
}

#[test]
fn long_chain_plans_once_and_does_not_chase_trajectory_references() {
    for count in [10, 100, 1000, 10000] {
        let mut sim = Simulator::new(Config::default()).unwrap();
        let mut previous = None;
        for _ in 0..count {
            let id = sim.add_segment(1, &[0.125, 0.25, 0.25, 0.25]).unwrap();
            if let Some(previous) = previous {
                sim.link(previous, id, 0).unwrap();
            }
            previous = Some(id);
        }
        let f = sim.step(None, None).unwrap();
        assert_eq!(f.planning.finalizations, count);
        assert_eq!(f.planning.seed_predictions, 0);
        assert_eq!(f.planning.notifications, count - 1);
        assert!(f.planning.enqueues <= count);
        assert!(f.planning.trajectory_nodes < 40 * count);
        assert!(f.planning.trajectory_queries < 40 * count);
        assert!(f.planning.query_depth < 32);
    }
}

#[test]
fn tiny_gaps_cover_in_logarithmic_work_and_failure_stops() {
    for count in [1000, 10000, 100000, 1000000] {
        let scale = ((count as u64) * 64)
            .div_ceil(60)
            .next_power_of_two()
            .max(64_000)
            * 60;
        let config = Config::fixed(scale, scale / 60, scale / 4);
        let mut s = Simulator::new(config).unwrap();
        let tiny_gap = config.units_to_meters(config.minimum + 1);
        let id = s
            .add_generated(
                count,
                count as usize,
                |i| if i == 0 { 0.0 } else { tiny_gap },
            )
            .unwrap();
        let height = s.object(id).unwrap().queue.height() as u64;
        let initial = s.object(id).unwrap().queue.excess();
        assert!(initial > 0);
        let f = s.step(None, None).unwrap();
        let work = f.work;
        assert!(work.visited_nodes < 100 * height + 100);
        assert!(work.visited_items < 1024);
        assert!(f.work.visited_items < 1024);
        assert_eq!(s.object(id).unwrap().queue.excess(), 0);
        s.validate().unwrap();
        assert_eq!(
            s.step(None, Some(Fault::FinalCheck)).unwrap_err(),
            rust_conveyor::Error::Injected
        );
        assert_eq!(
            s.step(None, None).unwrap_err(),
            rust_conveyor::Error::Stopped
        );
    }
}

#[test]
fn history_does_not_expand_active_registry_or_storage() {
    let mut s = Simulator::new(Config {
        step: 0,
        ..Config::default()
    })
    .unwrap();
    let mut id = s
        .add_generated(10000, 10000, |i| if i == 0 { 0.0 } else { 0.25 })
        .unwrap();
    for i in 0..1000 {
        let cut = s
            .step(
                Some(Edit::Cut {
                    segment: id,
                    at: (1 + i * 7919 % 9999) as f64,
                }),
                None,
            )
            .unwrap();
        let EditResult::Cut {
            upstream,
            downstream,
        } = cut.edit.unwrap()
        else {
            panic!()
        };
        assert_eq!(s.stats().objects, 2);
        assert!(cut.work.moved_items <= 64);
        let join = s
            .step(
                Some(Edit::Connect {
                    upstream,
                    downstream,
                }),
                None,
            )
            .unwrap();
        let EditResult::Connected(next) = join.edit.unwrap() else {
            panic!()
        };
        id = next;
        assert!(join.work.moved_items <= 256);
        assert_eq!(s.stats().objects, 1);
        assert!(s.stats().storage_blocks <= 10000 / 32 + 2);
    }
    s.validate().unwrap();
}

#[test]
fn large_competition_cohort_has_bounded_requests_and_graph_visits() {
    use rust_conveyor::ports::{EntryPolicy, ExitPolicy};
    for n in [16, 128, 1024] {
        let mut s = Simulator::new(Config::default()).unwrap();
        let mut sources = Vec::new();
        let mut targets = Vec::new();
        for i in 0..n {
            let a = s
                .add_segment_with_key(LogicalKey(i + 1), 1, &[0.0])
                .unwrap();
            s.set_policies(a, EntryPolicy::Single, ExitPolicy::Split)
                .unwrap();
            sources.push(a);
            let b = s
                .add_segment_with_key(LogicalKey(n + i + 1), 1, &[])
                .unwrap();
            s.set_policies(b, EntryPolicy::Merge, ExitPolicy::Single)
                .unwrap();
            targets.push(b);
        }
        for i in 0..n as usize {
            s.link_ports(sources[i], 0, targets[i], 0).unwrap();
            s.link_ports(sources[i], 1, targets[(i + 1) % n as usize], 1)
                .unwrap();
        }
        let f = s.step(None, None).unwrap();
        assert_eq!(f.planning.finalizations, 2 * n as u64);
        assert_eq!(f.planning.reservations, n as u64);
        assert!(f.planning.requests <= f.planning.candidates);
        assert!(f.planning.candidates <= 2 * n as u64);
        assert!(f.planning.graph_visits < 64 * n as u64);
        assert!(f.planning.trajectory_queries < 64 * n as u64);
        assert!(f.planning.scratch_bytes > 0);
        assert!(f.planning.scratch_bytes < 4096 * n as usize);
        s.validate().unwrap();
    }
}
