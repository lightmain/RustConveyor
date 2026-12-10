use rust_conveyor::api::{
    Config, EntryPolicy, Error, ExitPolicy, ItemId, ItemTag, Network, PieceId, PieceSpec,
    RatioMode, Seed, SegmentKey, SegmentSpec, SlotFilter, SplitRouting,
};
use rust_conveyor::grid::{Cell, Coord, Direction};
use rust_conveyor::simulation::Simulator;

/// Independent discrete-microstep reference oracle for linear chains of mixed-speed segments.
/// Advances `T = lcm(steps)` substeps per tick; at each substep `k in 0..T`, a segment with
/// `step` units/tick attempts to advance by `floor((k+1)*step/T) - floor(k*step/T)` units
/// (which is in `{0, 1}` whenever `step <= T`).
struct ChainOracle {
    lengths: Vec<i64>,
    steps: Vec<i64>,
    minimum: i64,
    /// Per-segment items ordered downstream-first: `(ItemId, pos_from_entrance)`.
    items: Vec<Vec<(ItemId, i64)>>,
}

impl ChainOracle {
    fn new(lengths: Vec<i64>, steps: Vec<i64>, minimum: i64) -> Self {
        let n = lengths.len();
        Self {
            lengths,
            steps,
            minimum,
            items: vec![Vec::new(); n],
        }
    }

    fn gcd(mut a: i64, mut b: i64) -> i64 {
        while b != 0 {
            let r = a % b;
            a = b;
            b = r;
        }
        a
    }

    fn horizon(&self) -> i64 {
        let mut lcm = 1i64;
        for &s in &self.steps {
            if s > 0 {
                lcm = (lcm / Self::gcd(lcm, s)) * s;
            }
        }
        lcm
    }

    fn tick(&mut self) {
        let horizon = self.horizon();
        let n = self.lengths.len();
        for k in 0..horizon {
            // Process segments downstream-to-upstream.
            for seg in (0..n).rev() {
                let s = self.steps[seg];
                if s <= 0 {
                    continue;
                }
                let prev = (s as i128 * k as i128 / horizon as i128) as i64;
                let next = (s as i128 * (k + 1) as i128 / horizon as i128) as i64;
                let delta = next - prev;
                if delta <= 0 {
                    continue;
                }
                debug_assert!(delta == 1);
                // Advance items downstream-first on `seg`.
                let seg_len = self.lengths[seg];
                let mut i = 0;
                while i < self.items[seg].len() {
                    let (id, pos) = self.items[seg][i];
                    let target = pos + 1;
                    // Compute blocking ceiling from item ahead (on this segment or next).
                    let ceiling = if i > 0 {
                        self.items[seg][i - 1].1 - self.minimum
                    } else if seg + 1 < n {
                        if let Some(&(_, down_tail)) = self.items[seg + 1].last() {
                            seg_len + down_tail - self.minimum
                        } else {
                            // Empty downstream segment: check one further segment if any.
                            let down_len = self.lengths[seg + 1];
                            if seg + 2 < n {
                                if let Some(&(_, next_tail)) = self.items[seg + 2].last() {
                                    seg_len + down_len + next_tail - self.minimum
                                } else {
                                    seg_len + down_len + self.lengths[seg + 2]
                                }
                            } else {
                                seg_len + down_len
                            }
                        }
                    } else {
                        seg_len
                    };
                    let new_pos = target.min(ceiling).max(pos);
                    if new_pos >= seg_len && seg + 1 < n {
                        // Crosses onto `seg + 1` as soon as it reaches the seam!
                        self.items[seg].remove(i);
                        self.items[seg + 1].push((id, new_pos - seg_len));
                        // Don't increment `i`; next item shifted into `i`.
                    } else {
                        self.items[seg][i].1 = new_pos;
                        i += 1;
                    }
                }
            }
        }
    }
}

fn check_chain_matches_oracle(
    lengths: &[u64],
    steps: &[u64],
    minimum: u64,
    unit_scale: u64,
    seeds: &[(usize, Vec<(ItemId, u64)>)],
    ticks: usize,
) {
    let config = Config::fixed(unit_scale, steps[0], minimum);
    let mut net = Network::new(config).unwrap();
    let mut oracle = ChainOracle::new(
        lengths.iter().map(|&l| l as i64).collect(),
        steps.iter().map(|&s| s as i64).collect(),
        minimum as i64,
    );
    for (idx, (&len, &step)) in lengths.iter().zip(steps).enumerate() {
        let key = SegmentKey(idx as u64 + 1);
        let seg_seeds = seeds
            .iter()
            .find(|(s, _)| *s == idx)
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[]);
        net.add_segment_units(key, len, EntryPolicy::Single, ExitPolicy::Single, seg_seeds)
            .unwrap();
        net.set_segment_step_units(key, step).unwrap();
        for &(id, pos) in seg_seeds {
            oracle.items[idx].push((id, pos as i64));
        }
    }
    for idx in 0..lengths.len() - 1 {
        net.connect(SegmentKey(idx as u64 + 1), 0, SegmentKey(idx as u64 + 2), 0)
            .unwrap();
    }

    for tick in 0..ticks {
        net.tick().unwrap();
        oracle.tick();
        net.validate().unwrap();
        for idx in 0..lengths.len() {
            let key = SegmentKey(idx as u64 + 1);
            let (actual, _) = net.sample_units(key, 0, lengths[idx], 1024).unwrap();
            let expected: Vec<(ItemId, u64)> = oracle.items[idx]
                .iter()
                .map(|&(id, pos)| (id, pos as u64))
                .collect();
            assert_eq!(
                actual.len(),
                expected.len(),
                "count mismatch at tick {tick} seg {idx}: actual={actual:?} expected={expected:?}"
            );
            for (a, b) in actual.iter().zip(&expected) {
                assert_eq!(a.0, b.0, "id mismatch at tick {tick} seg {idx}");
                // Exact integer units or within 1 unit for discrete microstep phase rounding
                assert!(
                    a.1.abs_diff(b.1) <= 1,
                    "position drift at tick {tick} seg {idx} item {:?}: actual={} expected={}",
                    a.0,
                    a.1,
                    b.1
                );
            }
        }
    }
}

#[test]
fn cross_speed_chains_match_independent_microstep_oracle() {
    // Use compact integer units (scale=100, min=24) so microstep oracle is fast and exact.
    // 1. Fast -> Slow (16 -> 8): tightly packed items experience smooth backpressure.
    check_chain_matches_oracle(
        &[200, 200],
        &[16, 8],
        24,
        100,
        &[(
            0,
            vec![
                (ItemId(1), 180),
                (ItemId(2), 156),
                (ItemId(3), 132),
                (ItemId(4), 100),
                (ItemId(5), 60),
            ],
        )],
        40,
    );

    // 2. Slow -> Fast (8 -> 24): gap widens naturally on crossing, zero lost displacement.
    check_chain_matches_oracle(
        &[200, 300],
        &[8, 24],
        24,
        100,
        &[(
            0,
            vec![
                (ItemId(1), 196),
                (ItemId(2), 172),
                (ItemId(3), 148),
                (ItemId(4), 124),
            ],
        )],
        40,
    );

    // 3. Slow -> Fast -> Slow (8 -> 24 -> 8) 3-segment sandwich with downstream queue.
    check_chain_matches_oracle(
        &[150, 150, 150],
        &[8, 24, 8],
        24,
        100,
        &[
            (0, vec![(ItemId(1), 144), (ItemId(2), 120), (ItemId(3), 96)]),
            (2, vec![(ItemId(4), 120), (ItemId(5), 96)]),
        ],
        60,
    );

    // 4. Fast -> Slow -> Fast (24 -> 8 -> 16) with coprime-ish speeds.
    check_chain_matches_oracle(
        &[150, 150, 200],
        &[24, 8, 16],
        24,
        100,
        &[(
            0,
            vec![
                (ItemId(1), 138),
                (ItemId(2), 114),
                (ItemId(3), 90),
                (ItemId(4), 66),
            ],
        )],
        60,
    );
}

#[test]
fn fast_to_slow_and_slow_to_fast_steady_state_throughput_matches_bottleneck() {
    // Default scale: 1x = 64_000, 2x = 128_000, 3x = 192_000, min = 960_000.
    // 1x steady-state rate = 64_000 / 960_000 = 1 item per 15 ticks.
    for (up_step, down_step) in [(192_000u64, 64_000u64), (64_000u64, 192_000u64)] {
        let mut net = Network::new(Config::default()).unwrap();
        let up = SegmentKey(1);
        let down = SegmentKey(2);
        net.add_segment(SegmentSpec::new(up, 2.0), &[]).unwrap();
        net.add_segment(SegmentSpec::new(down, 2.0), &[]).unwrap();
        net.set_segment_step_units(up, up_step).unwrap();
        net.set_segment_step_units(down, down_step).unwrap();
        net.connect(up, 0, down, 0).unwrap();
        net.set_producer(up, 0, true, 1).unwrap();
        net.set_consumer(down, 0, true, 4).unwrap();

        // Warm up for 300 ticks so pipeline reaches steady state.
        for _ in 0..300 {
            net.tick().unwrap();
        }
        let consumed_before = net.stats().consumed;
        // Measure over 300 ticks: at 1 item / 15 ticks, expect exactly 20 items!
        for _ in 0..300 {
            net.tick().unwrap();
        }
        net.validate().unwrap();
        let consumed_delta = net.stats().consumed - consumed_before;
        assert_eq!(
            consumed_delta, 20,
            "bottleneck throughput mismatch for ({up_step} -> {down_step})"
        );
    }
}

#[test]
fn mixed_speed_merge_and_split_with_filter_and_ratio_preserve_invariants() {
    let mut net = Network::new(Config::default()).unwrap();
    // Fast input (3x = 192k) + Slow input (0.5x = 32k) -> Merge (1x = 64k) -> Split (2x = 128k)
    // -> Out0 (3x = 192k, Filter Only(Tag 1)) and Out1 (0.5x = 32k, Any overflow).
    let fast_in = SegmentKey(1);
    let slow_in = SegmentKey(2);
    let merge = SegmentKey(3);
    let split = SegmentKey(4);
    let fast_out = SegmentKey(5);
    let slow_out = SegmentKey(6);

    net.add_segment(SegmentSpec::new(fast_in, 2.0), &[])
        .unwrap();
    net.add_segment(SegmentSpec::new(slow_in, 2.0), &[])
        .unwrap();
    net.add_segment(
        SegmentSpec {
            key: merge,
            length: 2.0,
            entry: EntryPolicy::Merge,
            exit: ExitPolicy::Single,
        },
        &[],
    )
    .unwrap();
    net.add_segment(
        SegmentSpec {
            key: split,
            length: 2.0,
            entry: EntryPolicy::Single,
            exit: ExitPolicy::Split,
        },
        &[],
    )
    .unwrap();
    net.add_segment(SegmentSpec::new(fast_out, 2.0), &[])
        .unwrap();
    net.add_segment(SegmentSpec::new(slow_out, 2.0), &[])
        .unwrap();

    net.set_segment_step_units(fast_in, 192_000).unwrap();
    net.set_segment_step_units(slow_in, 32_000).unwrap();
    net.set_segment_step_units(merge, 64_000).unwrap();
    net.set_segment_step_units(split, 128_000).unwrap();
    net.set_segment_step_units(fast_out, 192_000).unwrap();
    net.set_segment_step_units(slow_out, 32_000).unwrap();

    net.connect(fast_in, 0, merge, 0).unwrap();
    net.connect(slow_in, 0, merge, 1).unwrap();
    net.connect(merge, 0, split, 0).unwrap();
    net.connect(split, 0, fast_out, 0).unwrap();
    net.connect(split, 1, slow_out, 0).unwrap();

    net.set_producer_with_tag(fast_in, 0, true, 1, ItemTag(1))
        .unwrap();
    net.set_producer_with_tag(slow_in, 0, true, 1, ItemTag(2))
        .unwrap();
    net.set_consumer(fast_out, 0, true, 4).unwrap();
    net.set_consumer(slow_out, 0, true, 4).unwrap();
    net.set_split_routing(
        split,
        SplitRouting::Filter {
            filters: [
                SlotFilter::Only(ItemTag(1)),
                SlotFilter::Any,
                SlotFilter::Any,
            ],
            strict: true,
        },
    )
    .unwrap();

    let mut out0_count = 0usize;
    let mut out1_count = 0usize;
    for tick in 0..900 {
        let report = net.tick().unwrap();
        for ev in report.events {
            if let rust_conveyor::api::Event::Transferred {
                source,
                target,
                item,
                ..
            } = ev
                && source == split
            {
                let tag = net.item_tag(item).unwrap();
                if target == fast_out {
                    assert_eq!(tag, ItemTag(1), "tick {tick}: wrong tag on fast_out");
                    out0_count += 1;
                } else if target == slow_out {
                    assert_eq!(tag, ItemTag(2), "tick {tick}: wrong tag on slow_out");
                    out1_count += 1;
                }
            }
        }
        if tick % 25 == 0 {
            net.validate().unwrap();
        }
    }
    net.validate().unwrap();
    assert!(out0_count > 10, "expected Tag(1) transfers: {out0_count}");
    assert!(out1_count > 5, "expected Tag(2) transfers: {out1_count}");

    // Switch to Ratio(Strict 2:1) with slow_out blocked -> must backpressure without violating spacing.
    net.set_consumer(slow_out, 0, false, 4).unwrap();
    net.set_split_routing(
        split,
        SplitRouting::Ratio {
            weights: [2, 1, 0],
            mode: RatioMode::Strict,
        },
    )
    .unwrap();
    for _ in 0..300 {
        net.tick().unwrap();
    }
    net.validate().unwrap();
}

#[test]
fn mixed_speed_rings_conserve_items_across_sparse_medium_and_full_densities() {
    for count in [1usize, 6, 14] {
        let mut net = Network::new(Config::default()).unwrap();
        let fast = SegmentKey(1);
        let slow = SegmentKey(2);
        let seeds: Vec<Seed> = (0..count)
            .map(|i| Seed {
                id: ItemId(i as u64 + 1),
                position: 3.75 - i as f64 * 0.25,
            })
            .collect();
        net.add_segment(SegmentSpec::new(fast, 4.0), &seeds)
            .unwrap();
        net.add_segment(SegmentSpec::new(slow, 4.0), &[]).unwrap();
        net.set_segment_step_units(fast, 192_000).unwrap();
        net.set_segment_step_units(slow, 64_000).unwrap();
        net.connect(fast, 0, slow, 0).unwrap();
        net.connect(slow, 0, fast, 0).unwrap();

        let mut transfers_fast_to_slow = 0usize;
        let mut transfers_slow_to_fast = 0usize;
        for _ in 0..800 {
            let report = net.tick().unwrap();
            for ev in report.events {
                if let rust_conveyor::api::Event::Transferred { source, target, .. } = ev {
                    if source == fast && target == slow {
                        transfers_fast_to_slow += 1;
                    } else if source == slow && target == fast {
                        transfers_slow_to_fast += 1;
                    }
                }
            }
        }
        net.validate().unwrap();
        assert_eq!(net.stats().items, count);
        assert!(
            transfers_fast_to_slow > 0 && transfers_slow_to_fast > 0,
            "ring density {count} stalled: f->s={transfers_fast_to_slow}, s->f={transfers_slow_to_fast}"
        );
    }
}

#[test]
fn online_speed_changes_pause_and_snapshot_v3_round_trip() {
    assert!(!Network::capabilities().uniform_speed);
    let mut net = Network::new(Config::default()).unwrap();
    let a = SegmentKey(1);
    let b = SegmentKey(2);
    net.add_segment(
        SegmentSpec::new(a, 2.0),
        &[Seed {
            id: ItemId(1),
            position: 0.25,
        }],
    )
    .unwrap();
    net.add_segment(SegmentSpec::new(b, 2.0), &[]).unwrap();
    net.connect(a, 0, b, 0).unwrap();

    // Online upgrade to 2x via metric speed API.
    net.set_segment_speed(a, 2.0, 1.0 / 60.0).unwrap();
    assert_eq!(net.segment_step_units(a).unwrap(), 128_000);
    assert!((net.segment_step_meters(a).unwrap() - 2.0 / 60.0).abs() < 1e-12);
    // Online downgrade b to 0.5x via step_meters API.
    net.set_segment_step_meters(b, 0.5 / 60.0).unwrap();
    assert_eq!(net.segment_step_units(b).unwrap(), 32_000);

    for _ in 0..20 {
        net.tick().unwrap();
    }
    // Pause segment `a` online (step = 0): item on `a` must freeze completely!
    net.set_segment_step_units(a, 0).unwrap();
    let frozen_pos = net.locate_units(ItemId(1)).unwrap();
    for _ in 0..10 {
        net.tick().unwrap();
        assert_eq!(net.locate_units(ItemId(1)).unwrap(), frozen_pos);
    }
    // Resume `a` at 3x (192_000), snapshot and restore, then run both in lockstep!
    net.set_segment_step_units(a, 192_000).unwrap();
    let bytes = net.snapshot().unwrap();
    let mut restored = Network::restore(&bytes).unwrap();
    assert_eq!(restored.segment_step_units(a).unwrap(), 192_000);
    assert_eq!(restored.segment_step_units(b).unwrap(), 32_000);

    for _ in 0..100 {
        net.tick().unwrap();
        restored.tick().unwrap();
        assert_eq!(
            net.locate_units(ItemId(1)).unwrap(),
            restored.locate_units(ItemId(1)).unwrap()
        );
    }
    net.validate().unwrap();
    restored.validate().unwrap();
}

#[test]
fn join_speed_mismatch_and_invalid_speed_configs_reject_atomically() {
    let mut net = Network::new(Config::default()).unwrap();
    let p1 = SegmentKey(1);
    let p2 = SegmentKey(2);
    net.add_path(
        SegmentSpec::new(p1, 2.0),
        &[
            PieceSpec {
                id: PieceId(10),
                length: 1.0,
            },
            PieceSpec {
                id: PieceId(11),
                length: 1.0,
            },
        ],
        &[],
    )
    .unwrap();
    net.add_path(
        SegmentSpec::new(p2, 1.0),
        &[PieceSpec {
            id: PieceId(12),
            length: 1.0,
        }],
        &[],
    )
    .unwrap();
    net.set_segment_step_units(p1, 128_000).unwrap();
    net.set_segment_step_units(p2, 64_000).unwrap();

    let before = net.snapshot().unwrap();
    // Joining segments or paths with different speeds must return Error::SpeedMismatch atomically.
    assert_eq!(net.join(p1, p2, SegmentKey(3)), Err(Error::SpeedMismatch));
    assert!(net.failure().is_none());
    assert_eq!(net.snapshot().unwrap(), before);
    assert_eq!(
        net.join_paths(p1, p2, SegmentKey(3)),
        Err(Error::SpeedMismatch)
    );
    assert!(net.failure().is_none());
    assert_eq!(net.snapshot().unwrap(), before);

    // Invalid speeds must reject atomically without mutating state.
    let min = net.config().minimum;
    assert_eq!(
        net.set_segment_step_units(p1, min + 1),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.set_segment_speed(p1, f64::NAN, 1.0 / 60.0),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.set_segment_speed(p1, -1.0, 1.0 / 60.0),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.set_segment_speed(p1, 1.0, 0.0),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.set_segment_speed(p1, 1e-12, 1.0 / 60.0),
        Err(Error::InvalidConfig)
    );
    assert!(net.failure().is_none());
    assert_eq!(net.snapshot().unwrap(), before);

    // Splitting a 2x path must propagate 2x speed to both children!
    net.split_before(PieceId(11), SegmentKey(4), SegmentKey(5))
        .unwrap();
    assert_eq!(net.segment_step_units(SegmentKey(4)).unwrap(), 128_000);
    assert_eq!(net.segment_step_units(SegmentKey(5)).unwrap(), 128_000);
    // Equalizing p2 to 128_000 allows join_paths cleanly.
    net.set_segment_step_units(p2, 128_000).unwrap();
    net.join_paths(SegmentKey(5), p2, SegmentKey(6)).unwrap();
    assert_eq!(net.segment_step_units(SegmentKey(6)).unwrap(), 128_000);
    net.validate().unwrap();
}

#[test]
fn centerline_grid_preserves_speed_boundaries_through_edits_and_ticks() {
    use rust_conveyor::centerline_delta::{CellChange, CenterlineDelta};
    let mut sim = Simulator::new(Config::default()).unwrap();
    let c0 = Cell::ordinary(Coord { x: 0, y: 0 }, Direction::West, Direction::East);
    let c1 = Cell::ordinary(Coord { x: 1, y: 0 }, Direction::West, Direction::East);
    let c2 = Cell::ordinary(Coord { x: 2, y: 0 }, Direction::West, Direction::East);
    sim.rebuild_centerlines(&[c0, c1], &[]).unwrap();
    let seg_fast = sim.active_ids().next().unwrap();
    sim.set_segment_step_units(seg_fast, 128_000).unwrap();

    // Append c2 (default 1x = 64_000) via incremental edit_centerlines:
    // must NOT merge c2 into the 2x segment!
    let mut delta = CenterlineDelta::default();
    delta.cells.push(CellChange {
        position: c2.position,
        before: None,
        after: Some(c2),
    });
    sim.apply_centerline_delta(delta, None).unwrap();
    sim.validate().unwrap();
    let segs: Vec<_> = sim.active_ids().collect();
    assert_eq!(
        segs.len(),
        2,
        "mismatched-speed centerline neighbor must stay separated"
    );
    let mut steps: Vec<u64> = segs
        .iter()
        .map(|&id| sim.segment_step_units(id).unwrap())
        .collect();
    steps.sort();
    assert_eq!(steps, vec![64_000, 128_000]);

    // Insert an item on the fast segment and tick across the transparent speed seam!
    let item = sim.insert_grid_item_at(Coord { x: 0, y: 0 }, 0.25).unwrap();
    for _ in 0..90 {
        sim.step_centerline(None, None).unwrap();
    }
    sim.validate().unwrap();
    let loc = sim.grid_location(item).unwrap();
    assert_eq!(
        loc.position,
        Coord { x: 2, y: 0 },
        "item should cross cleanly onto 1x cell"
    );
}

#[test]
fn mixed_speed_figure_eight_loop_conserves_items_without_deadlock() {
    let mut net = Network::new(Config::default()).unwrap();
    let merge = SegmentKey(1);
    let split = SegmentKey(2);
    let fast_branch = SegmentKey(3);
    let slow_branch = SegmentKey(4);
    net.add_segment(
        SegmentSpec {
            key: merge,
            length: 2.0,
            entry: EntryPolicy::Merge,
            exit: ExitPolicy::Single,
        },
        &[
            Seed {
                id: ItemId(1),
                position: 1.5,
            },
            Seed {
                id: ItemId(2),
                position: 1.0,
            },
            Seed {
                id: ItemId(3),
                position: 0.5,
            },
        ],
    )
    .unwrap();
    net.add_segment(
        SegmentSpec {
            key: split,
            length: 2.0,
            entry: EntryPolicy::Single,
            exit: ExitPolicy::Split,
        },
        &[
            Seed {
                id: ItemId(4),
                position: 1.5,
            },
            Seed {
                id: ItemId(5),
                position: 1.0,
            },
        ],
    )
    .unwrap();
    net.add_segment(SegmentSpec::new(fast_branch, 3.0), &[])
        .unwrap();
    net.add_segment(SegmentSpec::new(slow_branch, 3.0), &[])
        .unwrap();

    net.set_segment_step_units(merge, 128_000).unwrap();
    net.set_segment_step_units(split, 64_000).unwrap();
    net.set_segment_step_units(fast_branch, 192_000).unwrap();
    net.set_segment_step_units(slow_branch, 32_000).unwrap();

    net.connect(merge, 0, split, 0).unwrap();
    net.connect(split, 0, fast_branch, 0).unwrap();
    net.connect(split, 1, slow_branch, 0).unwrap();
    net.connect(fast_branch, 0, merge, 0).unwrap();
    net.connect(slow_branch, 0, merge, 1).unwrap();

    let mut transfers = 0usize;
    for _ in 0..800 {
        let report = net.tick().unwrap();
        transfers += report
            .events
            .iter()
            .filter(|e| matches!(e, rust_conveyor::api::Event::Transferred { .. }))
            .count();
    }
    net.validate().unwrap();
    assert_eq!(net.stats().items, 5);
    assert!(transfers > 20, "figure-8 loop stalled: {transfers}");
}

#[test]
fn snapshot_v3_rejects_corrupted_segment_step_atomically() {
    let mut net = Network::new(Config::default()).unwrap();
    let k = SegmentKey(1);
    net.add_segment(SegmentSpec::new(k, 1.0), &[]).unwrap();
    net.set_segment_step_units(k, 128_000).unwrap();
    let bytes = net.snapshot().unwrap();
    // Header: 8 magic + 3*8 config + 10*8 stats = 112 bytes;
    // Segment 0: key (112..120), length_units (120..128), step (128..136).
    let step_offset = 8 + 3 * 8 + 10 * 8 + 16;
    assert_eq!(
        u64::from_le_bytes(bytes[step_offset..step_offset + 8].try_into().unwrap()),
        128_000
    );
    let mut bad = bytes.clone();
    let too_fast = net.config().minimum + 1;
    bad[step_offset..step_offset + 8].copy_from_slice(&too_fast.to_le_bytes());
    assert_eq!(Network::restore(&bad).err(), Some(Error::InvalidConfig));
}

#[test]
fn fast_splitter_into_equal_slower_branches_saturates_exact_minimum_spacing() {
    // 2x (128k) -> 1x (64k) + 1x (64k): tightly packed 0.25m input stream on trunk
    // (avoids Metric Producer integer-tick ceil(7.5)=8 quantization) must yield
    // exact 100% full 2x throughput (40 items / 300 ticks, exact 960_000u gaps on both 1x branches).
    let mut net = Network::new(Config::default()).unwrap();
    let trunk = SegmentKey(1);
    let out0 = SegmentKey(2);
    let out1 = SegmentKey(3);
    let seeds: Vec<Seed> = (0..120)
        .map(|i| Seed {
            id: ItemId(i as u64 + 1),
            position: 30.0 - i as f64 * 0.25,
        })
        .collect();
    net.add_segment(
        SegmentSpec {
            key: trunk,
            length: 30.0,
            entry: EntryPolicy::Single,
            exit: ExitPolicy::Split,
        },
        &seeds,
    )
    .unwrap();
    net.add_segment(SegmentSpec::new(out0, 2.0), &[]).unwrap();
    net.add_segment(SegmentSpec::new(out1, 2.0), &[]).unwrap();
    net.set_segment_step_units(trunk, 128_000).unwrap();
    net.set_segment_step_units(out0, 64_000).unwrap();
    net.set_segment_step_units(out1, 64_000).unwrap();
    net.connect(trunk, 0, out0, 0).unwrap();
    net.connect(trunk, 1, out1, 0).unwrap();
    net.set_consumer(out0, 0, true, 4).unwrap();
    net.set_consumer(out1, 0, true, 4).unwrap();

    for _ in 0..200 {
        net.tick().unwrap();
    }
    let before = net.stats().consumed;
    for _ in 0..300 {
        net.tick().unwrap();
    }
    net.validate().unwrap();
    // 2x full rate = 2 * 20 = 40 items / 300 ticks!
    assert_eq!(net.stats().consumed - before, 40);
    for out in [out0, out1] {
        let (items, _) = net.sample_units(out, 0, 2 * 3_840_000, 32).unwrap();
        assert!(items.len() >= 6);
        for pair in items.windows(2) {
            assert_eq!(
                pair[0].1 - pair[1].1,
                960_000,
                "expected exact 0.25m spacing on 1x split output"
            );
        }
    }

    // 3x (192k) -> 1x + 1x + 1x: exact 100% full throughput (60 items / 300 ticks).
    let mut net3 = Network::new(Config::default()).unwrap();
    let t3 = SegmentKey(1);
    net3.add_segment(
        SegmentSpec {
            key: t3,
            length: 2.0,
            entry: EntryPolicy::Single,
            exit: ExitPolicy::Split3,
        },
        &[],
    )
    .unwrap();
    net3.set_segment_step_units(t3, 192_000).unwrap();
    net3.set_producer(t3, 0, true, 1).unwrap();
    for slot in 0..3usize {
        let out = SegmentKey(slot as u64 + 2);
        net3.add_segment(SegmentSpec::new(out, 2.0), &[]).unwrap();
        net3.set_segment_step_units(out, 64_000).unwrap();
        net3.connect(t3, slot, out, 0).unwrap();
        net3.set_consumer(out, 0, true, 4).unwrap();
    }
    for _ in 0..300 {
        net3.tick().unwrap();
    }
    let before3 = net3.stats().consumed;
    for _ in 0..300 {
        net3.tick().unwrap();
    }
    net3.validate().unwrap();
    assert_eq!(net3.stats().consumed - before3, 60);
}

#[test]
fn centerline_merge_route1_saturates_one_plus_one_into_two_and_rejoins_when_equalized() {
    // Reproduces the exact topology of the user's frame-590 snapshot:
    //   S(-4,-1) -> (-4,0)[1x] -> M(-4,1) -> (-3,1)..(-1,1)[2x] -> Y(0,1) -> (0,0)[1x] -> S(0,-1)
    //   S(-4, 3) -> (-4,2)[1x] -> M(-4,1)                          Y(0,1) -> (0,2)[1x] -> S(0, 3)
    let mut sim = Simulator::new(Config::default()).unwrap();
    let cells = vec![
        Cell::ordinary(Coord { x: -4, y: 0 }, Direction::North, Direction::South),
        Cell::ordinary(Coord { x: -4, y: 2 }, Direction::South, Direction::North),
        Cell::merge(
            Coord { x: -4, y: 1 },
            [Direction::North, Direction::South],
            Direction::East,
        ),
        Cell::ordinary(Coord { x: -3, y: 1 }, Direction::West, Direction::East),
        Cell::ordinary(Coord { x: -2, y: 1 }, Direction::West, Direction::East),
        Cell::ordinary(Coord { x: -1, y: 1 }, Direction::West, Direction::East),
        Cell::split(
            Coord { x: 0, y: 1 },
            Direction::West,
            [Direction::North, Direction::South],
        ),
        Cell::ordinary(Coord { x: 0, y: 0 }, Direction::South, Direction::North),
        Cell::ordinary(Coord { x: 0, y: 2 }, Direction::North, Direction::South),
    ];
    let sources = vec![
        Coord { x: -4, y: -1 },
        Coord { x: -4, y: 3 },
        Coord { x: 0, y: -1 },
        Coord { x: 0, y: 3 },
    ];
    sim.rebuild_centerlines(&cells, &sources).unwrap();
    assert_eq!(sim.active_ids().count(), 5);

    // Upgrade ONLY the middle merge->split trunk to 2x (128_000)!
    let (merge_cell_id, _) = sim.cell_at(Coord { x: -4, y: 1 }).unwrap();
    let (trunk_id, _) = sim.locate_cell(merge_cell_id).unwrap();
    sim.set_segment_step_units(trunk_id, 128_000).unwrap();
    sim.validate().unwrap();
    // Both 0.5m incoming arms inside M(-4,1) AND both 0.5m outgoing arms inside Y(0,1)
    // are cut out and set to 2x -> 5 + 2 + 2 = 9 segments.
    assert_eq!(sim.active_ids().count(), 9);

    // Warm up and measure steady-state throughput over 300 ticks:
    // Two 1x inputs merging into a 2x trunk and splitting into two 1x outputs MUST hit 40/300 (100%)!
    for _ in 0..450 {
        sim.step_centerline(None, None).unwrap();
    }
    let before = sim.stats().consumed;
    for _ in 0..300 {
        sim.step_centerline(None, None).unwrap();
    }
    sim.validate().unwrap();
    assert_eq!(
        sim.stats().consumed - before,
        40,
        "1x + 1x -> 2x -> 1x + 1x must achieve 100% full 2x throughput"
    );
    // Verify the 2x trunk itself has exact 0.25m (960_000u) spacing between every pair of items!
    let trunk_obj = sim.object(trunk_id).unwrap();
    assert!(trunk_obj.queue.len() >= 14);
    for i in 1..trunk_obj.queue.len() {
        let (_, gap) = trunk_obj.queue.at(i).unwrap();
        assert_eq!(gap, 960_000, "expected exact 0.25m spacing on 2x trunk");
    }

    // Downgrading the trunk back to 1x must automatically rejoin both 0.5m stubs -> back to 5 segments!
    sim.set_segment_step_units(trunk_id, 64_000).unwrap();
    sim.validate().unwrap();
    assert_eq!(sim.active_ids().count(), 5);
}

#[test]
fn centerline_split_route1_saturates_three_into_two_plus_one_at_100_percent() {
    // Reproduces the exact topology of the user's frame-501 snapshot:
    //   S(-6,0) -> (-5,0)..(0,0)[3x] -> Y(0,0) -> (0,-1)..(0,-4)[2x] -> S(0,-5)
    //                                    Y(0,0) -> (1,0)..(5,0)[1x]   -> S(6,0)
    let mut sim = Simulator::new(Config::default()).unwrap();
    let mut cells = Vec::new();
    for x in -5..=-1 {
        cells.push(Cell::ordinary(
            Coord { x, y: 0 },
            Direction::West,
            Direction::East,
        ));
    }
    cells.push(Cell::split(
        Coord { x: 0, y: 0 },
        Direction::West,
        [Direction::North, Direction::East],
    ));
    for y in -4..=-1 {
        cells.push(Cell::ordinary(
            Coord { x: 0, y },
            Direction::South,
            Direction::North,
        ));
    }
    for x in 1..=5 {
        cells.push(Cell::ordinary(
            Coord { x, y: 0 },
            Direction::West,
            Direction::East,
        ));
    }
    let sources = vec![
        Coord { x: -6, y: 0 },
        Coord { x: 0, y: -5 },
        Coord { x: 6, y: 0 },
    ];
    sim.rebuild_centerlines(&cells, &sources).unwrap();
    assert_eq!(sim.active_ids().count(), 3);

    // Same order as user's snapshot: set North output to 2x first, then West input to 3x!
    let north_seg = sim
        .locate_cell(sim.cell_at(Coord { x: 0, y: -2 }).unwrap().0)
        .unwrap()
        .0;
    sim.set_segment_step_units(north_seg, 128_000).unwrap();
    let input_seg = sim
        .locate_cell(sim.cell_at(Coord { x: -4, y: 0 }).unwrap().0)
        .unwrap()
        .0;
    sim.set_segment_step_units(input_seg, 192_000).unwrap();
    sim.validate().unwrap();
    // Both 0.5m outgoing arms inside Y(0,0) are cut out at 3x -> 3 + 2 = 5 segments.
    assert_eq!(sim.active_ids().count(), 5);

    // Warm up and measure steady-state throughput over 300 ticks under default RoundRobin:
    // 3x full rate = 60 items / 300 ticks (40 on 2x North + 20 on 1x East)!
    for _ in 0..600 {
        sim.step_centerline(None, None).unwrap();
    }
    let before = sim.stats().consumed;
    for _ in 0..300 {
        sim.step_centerline(None, None).unwrap();
    }
    sim.validate().unwrap();
    assert_eq!(
        sim.stats().consumed - before,
        60,
        "3x -> 2x + 1x must saturate to 100% (60 items / 300 ticks)"
    );

    // Both downstream 2x (North) and 1x (East) segments must have exact 0.25m (960_000u) spacing!
    for coord in [Coord { x: 0, y: -2 }, Coord { x: 3, y: 0 }] {
        let seg_id = sim.locate_cell(sim.cell_at(coord).unwrap().0).unwrap().0;
        let obj = sim.object(seg_id).unwrap();
        assert!(obj.queue.len() >= 10);
        for i in 1..obj.queue.len() {
            let (_, gap) = obj.queue.at(i).unwrap();
            assert_eq!(
                gap, 960_000,
                "expected exact 0.25m spacing at {coord:?}, got {gap}"
            );
        }
    }

    // Equalizing speeds back to 1x must automatically rejoin both 0.5m stubs -> back to 3 segments!
    sim.set_segment_step_units(input_seg, 64_000).unwrap();
    let north_seg_after = sim
        .locate_cell(sim.cell_at(Coord { x: 0, y: -2 }).unwrap().0)
        .unwrap()
        .0;
    sim.set_segment_step_units(north_seg_after, 64_000).unwrap();
    sim.validate().unwrap();
    assert_eq!(sim.active_ids().count(), 3);
}
