use rust_conveyor::grid::{CellId, Coord, Direction, LineArm};
use rust_conveyor::line_path::{ArmId, ArmIndex, ArmRecord, CAPACITY, GeometryJournal, LinePath};
use rust_conveyor::{Error, SegmentId};

fn records(count: usize) -> Vec<ArmRecord> {
    (0..count)
        .map(|rank| ArmRecord {
            id: ArmId(rank as u64 + 1),
            cell: CellId(rank as u64 / 2 + 1),
            arm: LineArm {
                position: Coord {
                    x: rank as i32 / 2,
                    y: 0,
                },
                side: if rank % 2 == 0 {
                    Direction::West
                } else {
                    Direction::East
                },
                incoming: rank % 2 == 0,
            },
        })
        .collect()
}

fn check(path: &LinePath, oracle: &[ArmRecord], index: &ArmIndex, owner: SegmentId) {
    path.validate().unwrap();
    assert_eq!(path.len(), oracle.len());
    assert_eq!(path.metric_length(), oracle.len() as f64 * 0.5);
    assert_eq!(path.first(), oracle.first().copied());
    assert_eq!(path.last(), oracle.last().copied());
    assert_eq!(path.iter().collect::<Vec<_>>(), oracle);
    for (rank, r) in oracle.iter().enumerate() {
        assert_eq!(path.arm_at(rank).unwrap(), *r);
        let at = index.locate(r.id).unwrap();
        assert_eq!((at.segment, at.rank), (owner, rank));
    }
    assert_eq!(path.arm_at(oracle.len()), Err(Error::InvalidCell));
}

#[test]
fn randomized_split_join_matches_array_and_keeps_stable_identities() {
    let oracle = records(2049);
    let index = ArmIndex::default();
    let mut tx = GeometryJournal::new(index.clone());
    let mut path = LinePath::build(&oracle, &mut tx).unwrap();
    path.bind_owner(SegmentId(1), &mut tx);
    tx.commit();
    let mut state = 17u64;
    for step in 0..400u32 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let at = state as usize % (oracle.len() + 1);
        let mut tx = GeometryJournal::new(index.clone());
        let (mut a, mut b) = path.split_at(at, &mut tx).unwrap();
        a.bind_owner(SegmentId(2), &mut tx);
        b.bind_owner(SegmentId(3), &mut tx);
        check(&a, &oracle[..at], &index, SegmentId(2));
        check(&b, &oracle[at..], &index, SegmentId(3));
        path = LinePath::join(a, b, &mut tx).unwrap();
        path.bind_owner(SegmentId(step + 4), &mut tx);
        check(&path, &oracle, &index, SegmentId(step + 4));
        // A split leaf plus the four-leaf seam is the only moved payload.
        assert!(tx.work().moved_items <= 5 * CAPACITY as u64);
        tx.commit();
    }
}

#[test]
fn deletion_retires_only_removed_identities() {
    let oracle = records(1025);
    let index = ArmIndex::default();
    let mut tx = GeometryJournal::new(index.clone());
    let mut path = LinePath::build(&oracle, &mut tx).unwrap();
    path.bind_owner(SegmentId(1), &mut tx);
    tx.commit();
    let mut tx = GeometryJournal::new(index.clone());
    let (mut kept, removed) = path.split_at(517, &mut tx).unwrap();
    kept.bind_owner(SegmentId(9), &mut tx);
    removed.retire(&mut tx);
    tx.commit();
    check(&kept, &oracle[..517], &index, SegmentId(9));
    assert_eq!(index.len(), 517);
    for r in &oracle[517..] {
        assert_eq!(index.locate(r.id), Err(Error::InvalidCell));
    }
}

#[test]
fn boundary_inputs_empty_paths_and_discontinuous_join_are_checked() {
    let index = ArmIndex::default();
    let mut tx = GeometryJournal::new(index.clone());
    let mut duplicate = records(2);
    duplicate[1].id = duplicate[0].id;
    assert!(matches!(
        LinePath::build(&duplicate, &mut tx),
        Err(Error::InvalidCell)
    ));
    assert!(index.is_empty());
    assert_eq!(tx.work().undo_entries, 0);
    let mut path = LinePath::build(&records(2), &mut tx).unwrap();
    path.bind_owner(SegmentId(1), &mut tx);
    assert_eq!(path.arm_at(2), Err(Error::InvalidCell));
    assert!(matches!(path.split_at(3, &mut tx), Err(Error::InvalidCut)));
    tx.commit();
    assert_eq!(index.len(), 2);
    let mut tx = GeometryJournal::new(index.clone());
    let mut other = records(2);
    for r in &mut other {
        r.id.0 += 2;
    }
    let a = LinePath::build(&other, &mut tx).unwrap();
    let mut b = records(2);
    for r in &mut b {
        r.id.0 += 10;
        r.arm.position.x += 20;
    }
    let b = LinePath::build(&b, &mut tx).unwrap();
    assert!(matches!(
        LinePath::join(a, b, &mut tx),
        Err(Error::InvalidCell)
    ));
    tx.commit();
    let mut tx = GeometryJournal::new(index);
    let (a, b) = LinePath::default().split_at(0, &mut tx).unwrap();
    let empty = LinePath::join(a, b, &mut tx).unwrap();
    assert!(empty.is_empty());
    check(&empty, &[], &ArmIndex::default(), SegmentId(1));
    tx.commit();
}

#[test]
fn split_join_work_grows_with_height_and_has_constant_payload_window() {
    for count in [1_024, 16_384, 262_144] {
        let oracle = records(count);
        let index = ArmIndex::default();
        let mut tx = GeometryJournal::new(index.clone());
        let mut path = LinePath::build(&oracle, &mut tx).unwrap();
        path.bind_owner(SegmentId(1), &mut tx);
        tx.commit();
        let height = path.height() as u64;
        let mut tx = GeometryJournal::new(index);
        let (a, b) = path.split_at(count / 2 + 17, &mut tx).unwrap();
        let mut joined = LinePath::join(a, b, &mut tx).unwrap();
        joined.bind_owner(SegmentId(2), &mut tx);
        let work = tx.work();
        assert!(work.moved_items <= 5 * CAPACITY as u64, "{count}: {work:?}");
        assert!(
            work.visited_items <= 16 * CAPACITY as u64,
            "{count}: {work:?}"
        );
        assert!(work.visited_nodes <= 160 * height + 64, "{count}: {work:?}");
        assert!(work.undo_entries <= 160 * height + 512, "{count}: {work:?}");
        joined.validate().unwrap();
        assert_eq!(joined.iter().collect::<Vec<_>>(), oracle);
        tx.commit();
    }
}
