use rust_conveyor::api::{
    Config, DEFAULT_UNITS_PER_METER, EntryPolicy, Error, ExitPolicy, ItemId, MAX_UNITS, Network,
    PieceId, SegmentKey,
};

fn push_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn push_f64(buf: &mut Vec<u8>, v: f64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn push_port(buf: &mut Vec<u8>, kind: u64, key: u64, slot: u64) {
    push_u64(buf, kind);
    push_u64(buf, key);
    push_u64(buf, slot);
}

#[test]
fn config_validation_and_custom_scales_work() {
    assert_eq!(Config::default().units_per_meter, DEFAULT_UNITS_PER_METER);
    assert_eq!(Config::default().step, 64_000);
    assert_eq!(Config::default().minimum, 960_000);
    assert_eq!(Network::capabilities().snapshot_version, 3);

    // Invalid configs must fail cleanly.
    for bad in [
        Config::fixed(0, 1, 1),
        Config::fixed(MAX_UNITS + 1, 1, 1),
        Config::fixed(256, 8, 0),
        Config::fixed(256, 65, 64),
        Config::fixed(256, 8, MAX_UNITS + 1),
    ] {
        assert_eq!(Network::new(bad).err(), Some(Error::InvalidConfig));
    }

    // Factorio-like 256 units/tile with three belt tiers (8, 16, 24 units/tick)
    // plus a paused (step = 0) belt and a high-precision 1_000_000 scale.
    for cfg in [
        Config::fixed(256, 0, 64),
        Config::fixed(256, 8, 64),
        Config::fixed(256, 16, 64),
        Config::fixed(256, 24, 64),
        Config::fixed(1_000_000, 10_000, 250_000),
    ] {
        let mut net = Network::new(cfg).unwrap();
        assert_eq!(net.config(), cfg);
        let len = cfg.units_per_meter * 2;
        net.add_segment_units(
            SegmentKey(1),
            len,
            EntryPolicy::Single,
            ExitPolicy::Single,
            &[(ItemId(1), 0)],
        )
        .unwrap();
        assert_eq!(net.segment_length_units(SegmentKey(1)).unwrap(), len);
        for tick in 1..=5 {
            net.tick().unwrap();
            let expected = (cfg.step * tick).min(len);
            assert_eq!(
                net.locate_units(ItemId(1)).unwrap(),
                (SegmentKey(1), expected)
            );
        }
        net.validate().unwrap();
    }
}

#[test]
fn fixed_point_has_zero_drift_over_ten_thousand_ticks_and_exact_discrete_stops() {
    // Factorio-style 256 units/tile, 8 units/tick, 64 units spacing.
    // Closed ring of two 1024-unit (4-tile) segments = 2048 units total.
    // 2048 / 8 = 256 ticks per full revolution.
    let cfg = Config::fixed(256, 8, 64);
    let mut ring = Network::new(cfg).unwrap();
    ring.add_segment_units(
        SegmentKey(1),
        1024,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[(ItemId(1), 512), (ItemId(2), 128)],
    )
    .unwrap();
    ring.add_segment_units(
        SegmentKey(2),
        1024,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[],
    )
    .unwrap();
    ring.connect(SegmentKey(1), 0, SegmentKey(2), 0).unwrap();
    ring.connect(SegmentKey(2), 0, SegmentKey(1), 0).unwrap();

    // Run 40 exact revolutions (10,240 ticks): items must return to exact starting units.
    for _ in 0..(256 * 40) {
        ring.tick().unwrap();
    }
    assert_eq!(ring.locate_units(ItemId(1)).unwrap(), (SegmentKey(1), 512));
    assert_eq!(ring.locate_units(ItemId(2)).unwrap(), (SegmentKey(1), 128));
    ring.validate().unwrap();

    // Blocked belt queue: items must pack at exact discrete multiples of `minimum` from outlet.
    let mut packed = Network::new(cfg).unwrap();
    packed
        .add_segment_units(
            SegmentKey(1),
            512,
            EntryPolicy::Single,
            ExitPolicy::Single,
            &[],
        )
        .unwrap();
    packed.set_producer(SegmentKey(1), 0, true, 1).unwrap();
    for _ in 0..200 {
        packed.tick().unwrap();
    }
    let (samples, total) = packed.sample_units(SegmentKey(1), 0, 512, 16).unwrap();
    // 512 / 64 + 1 = 9 exact discrete slots: 512, 448, 384, ..., 0.
    assert_eq!(total, 9);
    assert_eq!(samples.len(), 9);
    for (idx, &(_, pos)) in samples.iter().enumerate() {
        assert_eq!(pos, 512 - (idx as u64) * 64);
    }
    packed.validate().unwrap();
}

#[test]
fn pure_integer_unit_apis_round_trip_without_float_quantization() {
    // Choose a scale that is not a power of 2 or 10 (e.g. 300 units/m, step 7, min 75).
    let cfg = Config::fixed(300, 7, 75);
    let mut net = Network::new(cfg).unwrap();
    net.add_path_units(
        SegmentKey(1),
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[(PieceId(1), 100), (PieceId(2), 137), (PieceId(3), 163)],
        &[(ItemId(1), 350), (ItemId(2), 200), (ItemId(3), 50)],
    )
    .unwrap();
    assert_eq!(net.segment_length_units(SegmentKey(1)).unwrap(), 400);
    assert_eq!(
        net.piece_location_units(PieceId(2)).unwrap(),
        (SegmentKey(1), 1, 100, 137)
    );
    assert_eq!(
        net.locate_on_path_units(ItemId(2)).unwrap(),
        (PieceId(2), 100)
    );
    assert_eq!(
        net.sample_units(SegmentKey(1), 100, 360, 10).unwrap(),
        (vec![(ItemId(1), 350), (ItemId(2), 200)], 2)
    );

    // Split on exact integer piece boundary 237 (= 100 + 137).
    net.split_units(SegmentKey(1), 237, SegmentKey(2), SegmentKey(3))
        .unwrap();
    assert_eq!(net.segment_length_units(SegmentKey(2)).unwrap(), 237);
    assert_eq!(net.segment_length_units(SegmentKey(3)).unwrap(), 163);
    assert_eq!(
        net.locate_units(ItemId(1)).unwrap(),
        (SegmentKey(3), 350 - 237)
    );
    assert_eq!(net.locate_units(ItemId(2)).unwrap(), (SegmentKey(2), 200));
    assert_eq!(
        net.locate_on_path_units(ItemId(1)).unwrap(),
        (PieceId(3), 350 - 237)
    );

    // Gap-unit direct import on a standalone segment.
    net.add_segment_gap_units(
        SegmentKey(10),
        300,
        EntryPolicy::Single,
        ExitPolicy::Single,
        &[(ItemId(10), 25), (ItemId(11), 75), (ItemId(12), 100)],
    )
    .unwrap();
    assert_eq!(net.locate_units(ItemId(10)).unwrap(), (SegmentKey(10), 275));
    assert_eq!(net.locate_units(ItemId(11)).unwrap(), (SegmentKey(10), 200));
    assert_eq!(net.locate_units(ItemId(12)).unwrap(), (SegmentKey(10), 100));

    // RCNV v3 snapshot preserves custom Config and exact units bit-for-bit.
    let bytes = net.snapshot().unwrap();
    assert_eq!(&bytes[..8], b"RCNV\x03\0\0\0");
    let mut restored = Network::restore(&bytes).unwrap();
    assert_eq!(restored.config(), cfg);
    assert_eq!(restored.snapshot().unwrap(), bytes);
    for _ in 0..25 {
        let a = net.tick().unwrap();
        let b = restored.tick().unwrap();
        assert_eq!(a.events, b.events);
        assert_eq!(a.stats, b.stats);
    }
    assert_eq!(
        net.locate_units(ItemId(10)).unwrap(),
        restored.locate_units(ItemId(10)).unwrap()
    );
    restored.validate().unwrap();
}

#[test]
fn snapshot_restores_legacy_rcnv_v1_and_v2_and_rejects_unknown_v4() {
    // Build a synthetic legacy RCNV v1 snapshot:
    // 1 segment (key=1, length=1.0m, single->single) with 2 items at gaps (0.25m, 0.25m)
    // => positions 0.75m and 0.50m.
    let build_legacy = |version: u8, with_v2_tail: bool| -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&[b'R', b'C', b'N', b'V', version, 0, 0, 0]);
        // Config: speed=1.0 m/s, dt=1/60 s, minimum=0.25 m
        push_f64(&mut buf, 1.0);
        push_f64(&mut buf, 1.0 / 60.0);
        push_f64(&mut buf, 0.25);
        // Header stats: frame, initial, produced, consumed, transferred, removed,
        // item_limit, last_item, last_segment, object_count
        for v in [5u64, 2, 0, 0, 0, 0, u64::MAX, 2, 1, 1] {
            push_u64(&mut buf, v);
        }
        // Segment 1
        push_u64(&mut buf, 1); // key
        push_f64(&mut buf, 1.0); // length in meters
        push_u64(&mut buf, 1); // EntryPolicy::Single
        push_u64(&mut buf, 1); // ExitPolicy::Single
        push_u64(&mut buf, 0); // priority cursor
        push_u64(&mut buf, 0); // output_priority cursor
        push_u64(&mut buf, 0); // node_hold item
        push_u64(&mut buf, 0); // node_hold slot
        push_u64(&mut buf, 0); // merge_levels len
        for _ in 0..3 {
            push_port(&mut buf, 0, 0, 0); // 3 free inputs
        }
        for _ in 0..3 {
            push_port(&mut buf, 0, 0, 0); // 3 free outputs
        }
        // 2 items: (id, main_f64, correction_f64)
        push_u64(&mut buf, 2);
        push_u64(&mut buf, 1);
        push_f64(&mut buf, 0.25);
        push_f64(&mut buf, 0.0);
        push_u64(&mut buf, 2);
        push_f64(&mut buf, 0.25);
        push_f64(&mut buf, 0.0);

        if with_v2_tail {
            // routes count = 1: item 1 entered segment 1 slot 0
            push_u64(&mut buf, 1);
            push_u64(&mut buf, 1);
            push_u64(&mut buf, 1);
            push_u64(&mut buf, 0);
            // paths count = 1: segment 1 has 2 pieces of 0.5m each
            push_u64(&mut buf, 1);
            push_u64(&mut buf, 1);
            push_u64(&mut buf, 2);
            push_u64(&mut buf, 10);
            push_f64(&mut buf, 0.5);
            push_u64(&mut buf, 11);
            push_f64(&mut buf, 0.5);
        }
        buf
    };

    let v1_bytes = build_legacy(1, false);
    let mut v1 = Network::restore(&v1_bytes).unwrap();
    assert_eq!(v1.config(), Config::default());
    assert_eq!(v1.stats().frame, 5);
    assert_eq!(
        v1.locate_units(ItemId(1)).unwrap(),
        (SegmentKey(1), DEFAULT_UNITS_PER_METER * 3 / 4)
    );
    assert_eq!(
        v1.locate_units(ItemId(2)).unwrap(),
        (SegmentKey(1), DEFAULT_UNITS_PER_METER / 2)
    );
    // Re-snapshotting upgrades seamlessly to RCNV v3.
    let upgraded = v1.snapshot().unwrap();
    assert_eq!(&upgraded[..8], b"RCNV\x03\0\0\0");
    v1.tick().unwrap();
    v1.validate().unwrap();

    let v2_bytes = build_legacy(2, true);
    let mut v2 = Network::restore(&v2_bytes).unwrap();
    assert_eq!(v2.config(), Config::default());
    assert_eq!(
        v2.locate_on_path_units(ItemId(1)).unwrap(),
        (PieceId(11), DEFAULT_UNITS_PER_METER / 4)
    );
    assert_eq!(
        v2.locate_on_path_units(ItemId(2)).unwrap(),
        (PieceId(11), 0)
    );
    v2.tick().unwrap();
    v2.validate().unwrap();

    // Unknown future version RCNV v4 must be rejected.
    let mut v4_bytes = upgraded;
    v4_bytes[4] = 4;
    assert_eq!(
        Network::restore(&v4_bytes).err(),
        Some(Error::InvalidConfig)
    );
}
