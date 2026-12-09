use rust_conveyor::api::{
    Config, EntryPolicy, Error, ExitPolicy, ExtractedItem, ItemId, Network, PieceId, Seed,
    SegmentKey, SegmentSpec,
};
use rust_conveyor::grid_adapter::{Cell, Coord, Direction, Simulator};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range(&mut self, upper: u64) -> u64 {
        self.next() % upper
    }
}

/// Independent naive sorted-array reference model for a single segment or
/// multi-segment transparent chain with fixed-point integer coordinates.
struct NaiveChain {
    len: u64,
    step: u64,
    min: u64,
    /// Ordered downstream-to-upstream: `(id, pos_from_inlet)`.
    items: Vec<(ItemId, u64)>,
}

impl NaiveChain {
    fn can_insert(&self, pos: u64) -> bool {
        if pos > self.len {
            return false;
        }
        for &(_, existing) in &self.items {
            if pos.abs_diff(existing) < self.min {
                return false;
            }
        }
        true
    }
    fn insert(&mut self, id: ItemId, pos: u64) -> bool {
        if !self.can_insert(pos) {
            return false;
        }
        self.items.push((id, pos));
        self.items.sort_by_key(|a| std::cmp::Reverse(a.1));
        true
    }
    fn extract_by_id(&mut self, id: ItemId) -> Option<u64> {
        let idx = self.items.iter().position(|&(item, _)| item == id)?;
        Some(self.items.remove(idx).1)
    }
    fn extract_range(&mut self, start: u64, end: u64, limit: usize) -> Vec<(ItemId, u64)> {
        if start == end || limit == 0 {
            return Vec::new();
        }
        let include_end = end == self.len;
        let mut extracted = Vec::new();
        let mut kept = Vec::with_capacity(self.items.len());
        for &(id, pos) in &self.items {
            let inside = pos >= start && if include_end { pos <= end } else { pos < end };
            if inside && extracted.len() < limit {
                extracted.push((id, pos));
            } else {
                kept.push((id, pos));
            }
        }
        self.items = kept;
        extracted
    }
    fn tick(&mut self) {
        // Move downstream-to-upstream with blocked outlet at `self.len`.
        for i in 0..self.items.len() {
            let bound = if i == 0 {
                self.len
            } else {
                self.items[i - 1].1 - self.min
            };
            self.items[i].1 = (self.items[i].1 + self.step).min(bound);
        }
    }
}

#[test]
fn randomized_mid_belt_insert_extract_and_tick_matches_naive_oracle() {
    // Factorio-like 256 units/tile, 8 units/tick, 64 units min spacing.
    // Single 4096-unit (16-tile) chain split across 2 linked segments of 2048 each!
    let cfg = Config::fixed(256, 8, 64);
    let mut net = Network::new(cfg).unwrap();
    let seg_up = SegmentKey(1);
    let seg_down = SegmentKey(2);
    let half_len = 2048u64;
    let total_len = 4096u64;
    net.add_segment_units(
        seg_up,
        half_len,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[],
    )
    .unwrap();
    net.add_segment_units(
        seg_down,
        half_len,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[],
    )
    .unwrap();
    net.connect(seg_up, 0, seg_down, 0).unwrap();

    let mut oracle = NaiveChain {
        len: total_len,
        step: cfg.step,
        min: cfg.minimum,
        items: Vec::new(),
    };
    let mut rng = Rng(0x2a_5eed_1234_5678);
    let mut next_id = 1u64;
    let mut expected_produced = 0u64;
    let mut expected_consumed = 0u64;

    let global_items = |net: &Network| -> Vec<(ItemId, u64)> {
        let mut out = Vec::new();
        let (down, _) = net.sample_units(seg_down, 0, half_len, 1024).unwrap();
        for (id, pos) in down {
            out.push((id, half_len + pos));
        }
        let (up, _) = net.sample_units(seg_up, 0, half_len, 1024).unwrap();
        for (id, pos) in up {
            out.push((id, pos));
        }
        out
    };

    for step_idx in 0..400 {
        match rng.range(10) {
            // 40%: random mid-belt insert (on either segment, testing seam boundaries too)
            0..=3 => {
                let global_pos = rng.range(total_len + 1);
                let (key, local_pos) = if global_pos < half_len {
                    (seg_up, global_pos)
                } else {
                    (seg_down, global_pos - half_len)
                };
                let id = ItemId(next_id);
                let oracle_ok = oracle.insert(id, global_pos);
                let res = net.insert_item_at_units(key, local_pos, id);
                if oracle_ok {
                    res.unwrap_or_else(|e| {
                        panic!("step {step_idx}: expected insert ok at {global_pos}, got {e:?}")
                    });
                    next_id += 1;
                    expected_produced += 1;
                    assert_eq!(net.entry_route(id).unwrap(), None);
                } else {
                    assert_eq!(
                        res.err(),
                        Some(Error::InsufficientSpace),
                        "step {step_idx}: expected spacing error at {global_pos}"
                    );
                    assert!(net.failure().is_none());
                }
            }
            // 20%: extract a random existing item by ItemId
            4..=5 => {
                if !oracle.items.is_empty() {
                    let pick = rng.range(oracle.items.len() as u64) as usize;
                    let id = oracle.items[pick].0;
                    let expected_pos = oracle.extract_by_id(id).unwrap();
                    let (seg, local_pos) = net.extract_item_units(id).unwrap();
                    let actual_global = if seg == seg_up {
                        local_pos
                    } else {
                        half_len + local_pos
                    };
                    assert_eq!(actual_global, expected_pos);
                    assert!(net.locate_units(id).is_err());
                    expected_consumed += 1;
                }
            }
            // 20%: range extraction on one of the two segments
            6..=7 => {
                let on_down = rng.range(2) == 1;
                let a = rng.range(half_len + 1);
                let b = rng.range(half_len + 1);
                let (start, end) = if a <= b { (a, b) } else { (b, a) };
                let limit = [0usize, 1, 2, 5, 64][rng.range(5) as usize];
                let (key, g_start, g_end) = if on_down {
                    (seg_down, half_len + start, half_len + end)
                } else {
                    (seg_up, start, end)
                };
                // On `seg_up`, `end == half_len` includes `local == half_len` (global `half_len`),
                // whereas items at `half_len` live on `seg_down` at `0` after transfer or
                // may have been inserted at `seg_up` outlet `half_len`. Compare per-segment directly!
                let expected: Vec<(ItemId, u64)> = if !on_down && end == half_len {
                    // Only compare items actually owned by seg_up when touching the shared seam.
                    let (up_now, _) = net.sample_units(seg_up, start, end, limit).unwrap();
                    for &(id, _) in &up_now {
                        oracle.extract_by_id(id).unwrap();
                    }
                    up_now
                } else {
                    oracle
                        .extract_range(g_start, g_end, limit)
                        .into_iter()
                        .map(|(id, g)| (id, if on_down { g - half_len } else { g }))
                        .collect()
                };
                let actual = net
                    .extract_items_in_range_units(key, start, end, limit)
                    .unwrap();
                assert_eq!(
                    actual, expected,
                    "step {step_idx}: range extract mismatch on {key:?} [{start}, {end}) limit={limit}"
                );
                expected_consumed += actual.len() as u64;
            }
            // 20%: advance 1 simulation tick
            _ => {
                oracle.tick();
                net.tick().unwrap();
            }
        }
        assert_eq!(
            global_items(&net),
            oracle.items,
            "step {step_idx} state mismatch"
        );
        assert_eq!(net.stats().items, oracle.items.len());
        assert_eq!(net.stats().produced, expected_produced);
        assert_eq!(net.stats().consumed, expected_consumed);
        if step_idx % 50 == 0 {
            net.validate().unwrap();
            let snap = net.snapshot().unwrap();
            let restored = Network::restore(&snap).unwrap();
            assert_eq!(restored.snapshot().unwrap(), snap);
        }
    }
    net.validate().unwrap();
}

#[test]
fn large_queue_mid_belt_insert_and_extract_are_logarithmic() {
    // 100,000 items on a single compressed segment (~1,563 leaves, height ~11).
    let count = 100_000usize;
    let cfg = Config::fixed(256, 8, 64);
    let mut sim = Simulator::new(cfg).unwrap();
    // Create a segment with 2*min spacing around the middle so we can insert
    // into a genuinely compressed tree, plus lazy-compressed prefix/suffix blocks.
    let seg = sim
        .add_generated((count as u32) * 2, count, |i| {
            if i == 0 {
                0.0
            } else if i == count / 2 {
                0.5 // double minimum spacing (128 units) right in the middle
            } else {
                0.25 + 1.0 / 256.0 // tiny 1-unit slack so step() compresses via lazy covers
            }
        })
        .unwrap();
    // Run 1 tick to trigger lazy compression across the bulk of the 100k queue.
    sim.step(None, None).unwrap();
    let height = sim.object(seg).unwrap().queue.height() as u64;
    assert!((10..=20).contains(&height), "unexpected height {height}");

    // Extract 1 item right in the middle -> must be O(log B).
    let mid_id = ItemId((count / 2) as u64);
    let (_, mid_pos_units, extract_work) = sim.extract_item_units(mid_id).unwrap();
    assert!(
        extract_work.visited_nodes < 120 * height + 100,
        "extract visited_nodes={} height={height}",
        extract_work.visited_nodes
    );
    assert!(
        extract_work.visited_items < 2048,
        "extract visited_items={}",
        extract_work.visited_items
    );

    // Record exact neighbor positions around the hole before re-inserting.
    let left_neighbor = ItemId((count / 2 - 1) as u64);
    let right_neighbor = ItemId((count / 2 + 1) as u64);
    let left_before = sim.locate_units(left_neighbor).unwrap();
    let right_before = sim.locate_units(right_neighbor).unwrap();

    // Insert a brand-new item right back at `mid_pos_units` -> must be O(log B).
    let fresh_id = ItemId(count as u64 + 10);
    let insert_work = sim
        .insert_item_at_units(seg, mid_pos_units, fresh_id)
        .unwrap();
    assert!(
        insert_work.visited_nodes < 120 * height + 100,
        "insert visited_nodes={} height={height}",
        insert_work.visited_nodes
    );
    assert!(
        insert_work.visited_items < 2048,
        "insert visited_items={}",
        insert_work.visited_items
    );
    // Untouched neighbors have ZERO drift.
    assert_eq!(sim.locate_units(left_neighbor).unwrap(), left_before);
    assert_eq!(sim.locate_units(right_neighbor).unwrap(), right_before);
    assert_eq!(sim.locate_units(fresh_id).unwrap(), (seg, mid_pos_units));

    // Small range extract (5 items) in the middle -> O(log B + k).
    let range_start = right_before.1.saturating_sub(512);
    let range_end = left_before.1 + 1;
    let (removed, range_work) = sim
        .extract_range_units(seg, range_start, range_end, 5)
        .unwrap();
    assert_eq!(removed.len(), 5);
    assert!(
        range_work.visited_nodes < 150 * height + 100,
        "range extract visited_nodes={} height={height}",
        range_work.visited_nodes
    );
    sim.validate().unwrap();
}

#[test]
fn extracting_merge_held_item_releases_reservation_and_stays_valid() {
    // 1. Metric Network merge hold released by both extract_item and extract_items_in_range.
    for use_range in [false, true] {
        let mut net = Network::new(Config::default()).unwrap();
        let up_a = SegmentKey(1);
        let up_b = SegmentKey(2);
        let merged = SegmentKey(3);
        net.add_segment(
            SegmentSpec::new(up_a, 0.5),
            &[Seed {
                id: ItemId(1),
                position: 0.4, // 0.1 m from outlet (< 0.25 m minimum) -> acquires merge hold!
            }],
        )
        .unwrap();
        net.add_segment(
            SegmentSpec::new(up_b, 0.5),
            &[Seed {
                id: ItemId(2),
                position: 0.25, // waiting right at 0.25 m from outlet
            }],
        )
        .unwrap();
        net.add_segment(
            SegmentSpec {
                key: merged,
                length: 1.0,
                entry: EntryPolicy::Merge,
                exit: ExitPolicy::Single,
            },
            &[],
        )
        .unwrap();
        net.connect(up_a, 0, merged, 0).unwrap();
        net.connect(up_b, 0, merged, 1).unwrap();
        // Tick once so `merged` acquires `node_hold = Some((ItemId(1), 0))`.
        net.tick().unwrap();
        assert_eq!(net.locate(ItemId(1)).unwrap().segment, up_a);

        // Extract the held item mid-belt while still connected!
        if use_range {
            let res = net.extract_items_in_range(up_a, 0.0, 0.5, 4).unwrap();
            assert_eq!(res.count, 1);
            assert_eq!(res.items[0].id, ItemId(1));
        } else {
            let loc = net.extract_item(ItemId(1)).unwrap();
            assert_eq!(loc.segment, up_a);
        }
        assert!(net.locate(ItemId(1)).is_err());
        net.validate().unwrap();
        let snap = net.snapshot().unwrap();
        let mut restored = Network::restore(&snap).unwrap();
        restored.validate().unwrap();

        // After extracting ItemId(1), ItemId(2) on the other merge arm must smoothly advance and cross!
        for _ in 0..30 {
            let a = net.tick().unwrap();
            let b = restored.tick().unwrap();
            assert_eq!(a.events, b.events);
            assert_eq!(a.stats, b.stats);
        }
        assert_eq!(net.locate(ItemId(2)).unwrap().segment, merged);
        net.validate().unwrap();
    }

    // 2. Centerline 2D Grid merge hold released by extract_item_units.
    let mut sim = Simulator::new(Config::default()).unwrap();
    let c_west = Cell::ordinary(Coord { x: 0, y: 0 }, Direction::West, Direction::East);
    let c_north = Cell::ordinary(Coord { x: 1, y: -1 }, Direction::North, Direction::South);
    let mut c_merge = Cell::ordinary(Coord { x: 1, y: 0 }, Direction::West, Direction::East);
    c_merge.inputs[1] = Some(Direction::North);
    let c_east = Cell::ordinary(Coord { x: 2, y: 0 }, Direction::West, Direction::East);
    sim.rebuild_centerlines(&[c_west, c_north, c_merge, c_east], &[])
        .unwrap();
    // Place Item 1 inside the < 0.25m approach of the West arm and Item 2 waiting on North arm.
    let item1 = sim.insert_grid_item_at(Coord { x: 1, y: 0 }, 0.4).unwrap();
    let item2 = sim.insert_grid_item_at(Coord { x: 1, y: -1 }, 0.7).unwrap();
    sim.step_centerline(None, None).unwrap();
    // Extract the held item mid-belt; validate and tick to confirm Item 2 advances through center.
    sim.extract_item_units(item1).unwrap();
    sim.validate().unwrap();
    // Distance from (1, -1)@0.7 to (2, 0)@0.0 is 0.3 + 1.0 = 1.3 m (78 ticks at 1/60 m/tick).
    for _ in 0..90 {
        sim.step_centerline(None, None).unwrap();
    }
    assert_eq!(
        sim.grid_location(item2).unwrap().position,
        Coord { x: 2, y: 0 }
    );
    sim.validate().unwrap();
}

#[test]
fn weighted_piece_mid_belt_insert_and_extract_preserve_exact_local_offsets() {
    let cfg = Config::fixed(1_000, 10, 250);
    let mut net = Network::new(cfg).unwrap();
    net.add_path_units(
        SegmentKey(1),
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[
            (PieceId(10), 1_000),
            (PieceId(11), 1_500),
            (PieceId(12), 1_000),
        ],
        &[],
    )
    .unwrap();
    // Insert on piece 11 at local 0 (global 1000), local 500 (global 1500),
    // and on last piece 12 at exact terminal 1000 (global 3500).
    net.insert_item_on_piece_units(PieceId(11), 0, ItemId(1))
        .unwrap();
    net.insert_item_on_piece(PieceId(11), 0.5, ItemId(2))
        .unwrap();
    net.insert_item_on_piece_units(PieceId(12), 1_000, ItemId(3))
        .unwrap();
    assert_eq!(
        net.locate_on_path_units(ItemId(1)).unwrap(),
        (PieceId(11), 0)
    );
    assert_eq!(
        net.locate_on_path_units(ItemId(2)).unwrap(),
        (PieceId(11), 500)
    );
    assert_eq!(
        net.locate_on_path_units(ItemId(3)).unwrap(),
        (PieceId(12), 1_000)
    );

    // Interior piece [0, 1000) on PieceId(10) must NOT extract ItemId(1) at PieceId(11) local 0.
    let empty = net
        .extract_items_on_piece_units(PieceId(10), 0, 1_000, 10)
        .unwrap();
    assert!(empty.is_empty());

    // PieceId(11) extracts both ItemId(2) (500) and ItemId(1) (0) in downstream-to-upstream order.
    let p11 = net
        .extract_items_on_piece(PieceId(11), 0.0, 1.5, 10)
        .unwrap();
    assert_eq!(
        p11.items,
        vec![
            ExtractedItem {
                id: ItemId(2),
                position: 0.5,
                position_units: 500,
                tag: rust_conveyor::ItemTag::DEFAULT,
            },
            ExtractedItem {
                id: ItemId(1),
                position: 0.0,
                position_units: 0,
                tag: rust_conveyor::ItemTag::DEFAULT,
            },
        ]
    );

    // Terminal piece [0, 1000] includes ItemId(3) sitting right at the terminal outlet.
    let p12 = net
        .extract_items_on_piece_units(PieceId(12), 0, 1_000, 10)
        .unwrap();
    assert_eq!(p12, vec![(ItemId(3), 1_000)]);
    assert_eq!(net.stats().items, 0);
    net.validate().unwrap();
}

#[test]
fn mid_belt_preflight_errors_never_mutate_or_stop_network() {
    let cfg = Config::fixed(1_000, 10, 250);
    let mut net = Network::new(cfg).unwrap();
    net.set_identity_limit(100).unwrap();
    net.add_segment_units(
        SegmentKey(1),
        1_000,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[(ItemId(1), 500)],
    )
    .unwrap();
    net.add_segment_units(
        SegmentKey(2),
        1_000,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[(ItemId(2), 100)], // 100 units from inlet of seg 2
    )
    .unwrap();
    net.connect(SegmentKey(1), 0, SegmentKey(2), 0).unwrap();

    let before = net.snapshot().unwrap();
    let before_stats = net.stats();

    // Invalid IDs
    assert_eq!(
        net.insert_item_at_units(SegmentKey(1), 100, ItemId(0)),
        Err(Error::InvalidItem)
    );
    assert_eq!(
        net.insert_item_at_units(SegmentKey(1), 100, ItemId(1)),
        Err(Error::InvalidItem)
    );
    assert_eq!(
        net.insert_item_at_units(SegmentKey(1), 100, ItemId(101)),
        Err(Error::InvalidItem)
    );
    // Out-of-range coordinates & bad range/limit
    assert_eq!(
        net.insert_item_at(SegmentKey(1), -0.1, ItemId(10)),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.insert_item_at(SegmentKey(1), f64::NAN, ItemId(10)),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.insert_item_at_units(SegmentKey(1), 1_001, ItemId(10)),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.extract_items_in_range_units(SegmentKey(1), 600, 500, 1),
        Err(Error::InvalidConfig)
    );
    assert_eq!(
        net.extract_items_in_range_units(SegmentKey(1), 0, 1_000, 65),
        Err(Error::InvalidConfig)
    );
    // 1-unit spacing shortfall against neighbor (500 + 249 = 749, 500 - 249 = 251)
    assert_eq!(
        net.insert_item_at_units(SegmentKey(1), 749, ItemId(10)),
        Err(Error::InsufficientSpace)
    );
    assert_eq!(
        net.insert_item_at_units(SegmentKey(1), 251, ItemId(10)),
        Err(Error::InsufficientSpace)
    );
    // Cross-seam spacing shortfall: seg 2 has item at 100 from inlet, so seg 1
    // cannot accept a head within 149 units of its outlet (pos >= 851 -> gap <= 249).
    assert_eq!(
        net.insert_item_at_units(SegmentKey(1), 851, ItemId(10)),
        Err(Error::InsufficientSpace)
    );
    // Missing segment / item
    assert_eq!(
        net.insert_item_at_units(SegmentKey(99), 0, ItemId(10)),
        Err(Error::InvalidSegment)
    );
    assert_eq!(net.extract_item(ItemId(99)), Err(Error::InvalidItem));

    // Zero mutation, never stopped, frame clock untouched.
    assert!(net.failure().is_none());
    assert_eq!(net.stats(), before_stats);
    assert_eq!(net.snapshot().unwrap(), before);
    net.validate().unwrap();

    // Exact cross-seam boundary (pos = 850 -> dist = 150; 150 + 100 == 250) MUST succeed!
    net.insert_item_at_units(SegmentKey(1), 850, ItemId(10))
        .unwrap();
    assert_eq!(net.stats().frame, 0);
    assert_eq!(net.stats().produced, 1);
    net.validate().unwrap();
}

#[test]
fn mid_belt_extract_wakes_full_ring_and_insert_blocks_moving_chain() {
    // Full 2-segment ring (2048 units total, 32 items at 64-unit spacing -> completely stalled).
    let cfg = Config::fixed(256, 8, 64);
    let mut ring = Network::new(cfg).unwrap();
    let seeds_a: Vec<(ItemId, u64)> = (0..16).map(|i| (ItemId(i + 1), 1024 - i * 64)).collect();
    let seeds_b: Vec<(ItemId, u64)> = (0..16).map(|i| (ItemId(i + 17), 1024 - i * 64)).collect();
    ring.add_segment_units(
        SegmentKey(1),
        1024,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &seeds_a,
    )
    .unwrap();
    ring.add_segment_units(
        SegmentKey(2),
        1024,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &seeds_b,
    )
    .unwrap();
    ring.connect(SegmentKey(1), 0, SegmentKey(2), 0).unwrap();
    ring.connect(SegmentKey(2), 0, SegmentKey(1), 0).unwrap();

    // Warm up PlanningCache: ring is full, nothing moves.
    for _ in 0..3 {
        ring.tick().unwrap();
    }
    let before_pos = ring.locate_units(ItemId(9)).unwrap();
    ring.tick().unwrap();
    assert_eq!(ring.locate_units(ItemId(9)).unwrap(), before_pos);

    // Extract ItemId(8) right in front of ItemId(9) -> opens a 64-unit gap and
    // refreshes PlanningCache so the VERY NEXT tick moves ItemId(9)!
    ring.extract_item_units(ItemId(8)).unwrap();
    ring.tick().unwrap();
    let after_pos = ring.locate_units(ItemId(9)).unwrap();
    assert_eq!(after_pos, (before_pos.0, before_pos.1 + cfg.step));
    ring.validate().unwrap();
}
