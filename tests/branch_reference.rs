#[allow(dead_code)]
#[path = "support/reference.rs"]
mod reference;

use reference::BranchReference;
use rust_conveyor::ports::{EntryPolicy, ExitPolicy, Input, Output};
use rust_conveyor::simulation::{Config, Simulator};
use rust_conveyor::{ItemId, LogicalKey};

fn random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn randomized_split_remerge_matches_every_item_trace_and_confirmation() {
    for seed in 1..=32 {
        for speed in [0.0, 1.0] {
            for reverse in [false, true] {
                let mut state = seed;
                let mut s = Simulator::new(Config {
                    speed,
                    dt: 0.25,
                    ..Config::default()
                })
                .unwrap();
                s.capture_diagnostics(true);
                let mut handles = [rust_conveyor::SegmentId(0); 4];
                let mut queues = vec![Vec::new(); 4];
                let order = if reverse { [3, 2, 1, 0] } else { [0, 1, 2, 3] };
                let distances: Vec<Vec<f64>> = (0..4)
                    .map(|_| {
                        let count = (random(&mut state) % 8 + 1) as usize;
                        let head = (random(&mut state) % 3) as f64 * 0.125;
                        (0..count)
                            .map(|i| if i == 0 { head } else { 0.25 })
                            .collect()
                    })
                    .collect();
                for i in order {
                    handles[i] = s
                        .add_segment_with_key(LogicalKey(i as u128 + 1), 2, &distances[i])
                        .unwrap();
                    s.set_policies(
                        handles[i],
                        if i < 2 {
                            EntryPolicy::Single
                        } else {
                            EntryPolicy::Merge
                        },
                        if i < 2 {
                            ExitPolicy::Split
                        } else {
                            ExitPolicy::Single
                        },
                    )
                    .unwrap();
                }
                for source in 0..2 {
                    for target in 0..2 {
                        s.link_ports(handles[source], target, handles[2 + target], source)
                            .unwrap();
                    }
                }
                for (id, owner, position) in s.export().unwrap() {
                    let i = handles.iter().position(|&h| h == owner).unwrap();
                    queues[i].push((id, position));
                }
                for queue in &mut queues {
                    queue.sort_by(|a, b| b.1.total_cmp(&a.1));
                }
                let mut oracle = BranchReference {
                    last_id: s.stats().items as u64,
                    queues,
                    inlet: [0; 2],
                    outlet: [0; 2],
                    consumed: 0,
                    produced: 0,
                };
                for frame in 0..200 {
                    let consumers = [
                        !random(&mut state).is_multiple_of(4),
                        !random(&mut state).is_multiple_of(3),
                    ];
                    let producers = [
                        random(&mut state).is_multiple_of(3),
                        random(&mut state).is_multiple_of(3),
                    ];
                    for i in 0..2 {
                        s.set_output(
                            handles[2 + i],
                            Output::Consumer {
                                enabled: consumers[i],
                                quota: 2,
                            },
                        )
                        .unwrap();
                        s.set_input(
                            handles[i],
                            0,
                            Input::Producer {
                                enabled: producers[i],
                                quota: 1,
                            },
                        )
                        .unwrap();
                    }
                    let events = oracle.step(speed * 0.25, consumers, producers);
                    let f = s.step(None, None).unwrap();
                    assert_eq!(
                        s.stats().consumed,
                        oracle.consumed,
                        "seed {seed} frame {frame}"
                    );
                    assert_eq!(s.stats().produced, oracle.produced);
                    for (i, &handle) in handles.iter().enumerate() {
                        let mut actual: Vec<_> = s
                            .export()
                            .unwrap()
                            .into_iter()
                            .filter(|p| p.1 == handle)
                            .map(|(id, _, p)| (id, p))
                            .collect();
                        actual.sort_by_key(|p| p.0);
                        let mut expected = oracle.queues[i].clone();
                        expected.sort_by_key(|p| p.0);
                        assert_eq!(
                            actual.len(),
                            expected.len(),
                            "seed {seed} frame {frame} object {i}"
                        );
                        for (a, b) in actual.iter().zip(&expected) {
                            assert_eq!(a.0, b.0);
                            assert!(
                                (a.1 - b.1).abs() < 1e-10,
                                "seed {seed} frame {frame} object {i}: {a:?} != {b:?}"
                            );
                        }
                    }
                    for (item, source, target, time) in events {
                        let r = f
                            .reservations_from(handles[source])
                            .find(|r| r.item == Some(item))
                            .unwrap();
                        assert_eq!(
                            r.target,
                            Output::Downstream {
                                segment: handles[2 + target],
                                input: source
                            }
                        );
                        assert!(
                            (r.time - if speed == 0.0 { 0.0 } else { time / speed }).abs() < 1e-10,
                            "seed {seed} frame {frame} source {source}: {:?} != {time}",
                            r.time
                        );
                    }
                    for i in 0..2 {
                        assert_eq!(
                            s.object(handles[i]).unwrap().output_priority,
                            oracle.outlet[i]
                        );
                        assert_eq!(s.object(handles[2 + i]).unwrap().priority, oracle.inlet[i]);
                    }
                    assert!(f.planning.requests <= f.planning.candidates);
                    s.validate().unwrap();
                }
                assert!(
                    oracle
                        .queues
                        .iter()
                        .flatten()
                        .all(|p| p.0 <= ItemId(oracle.last_id))
                );
            }
        }
    }
}
