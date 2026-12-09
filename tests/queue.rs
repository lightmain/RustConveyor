use rust_conveyor::item_queue::{Index, ItemQueue, Journal};
use rust_conveyor::{ItemId, SegmentId};

const MIN: i64 = 960_000;

fn populated(count: usize, gap: i64) -> (Index, ItemQueue) {
    let index = Index::default();
    let mut queue = ItemQueue::new(MIN);
    let mut journal = Journal::new(index.clone());
    for i in 0..count {
        queue
            .push(
                ItemId(i as u64 + 1),
                if i == 0 { 0 } else { gap },
                &mut journal,
            )
            .unwrap();
    }
    queue.set_owner(SegmentId(1), &mut journal);
    journal.commit();
    (index, queue)
}

#[test]
fn push_pop_prefix_and_index() {
    let half = 2 * MIN;
    for count in [0, 1, 10, 63, 64, 65, 1024] {
        let (index, mut queue) = populated(count, half);
        queue.validate().unwrap();
        assert_eq!(queue.len(), count);
        for i in 0..count {
            let (owner, distance) = index.locate(ItemId(i as u64 + 1)).unwrap();
            assert_eq!(owner, SegmentId(1));
            assert_eq!(distance, i as i64 * half);
        }
        let mut journal = Journal::new(index.clone());
        for i in 0..count {
            queue.set_head_distance(0, &mut journal).unwrap();
            assert_eq!(
                queue.pop(&mut journal).unwrap().unwrap(),
                ItemId(i as u64 + 1)
            );
        }
        journal.commit();
        assert!(queue.is_empty());
        assert_eq!(index.len(), 0);
    }
}

#[test]
fn cover_split_join_and_bounded_seam() {
    let (index, mut queue) = populated(4096, MIN + 7);
    let mut journal = Journal::new(index.clone());
    queue.compress(4 * MIN, &mut journal).unwrap();
    assert_eq!(queue.excess(), 0);
    assert_eq!(queue.distance_sum(), 4095 * MIN);
    let (mut downstream, mut upstream) = queue.split_at(2049, &mut journal).unwrap();
    downstream.set_owner(SegmentId(2), &mut journal);
    upstream.set_owner(SegmentId(3), &mut journal);
    // Head identity excludes the upstream first gap.
    assert_eq!(upstream.excess(), 0);
    upstream.set_head_distance(MIN, &mut journal).unwrap();
    let mut joined = ItemQueue::join(downstream, upstream, &mut journal).unwrap();
    joined.set_owner(SegmentId(4), &mut journal);
    joined.validate().unwrap();
    assert!(journal.work().moved_items <= 320); // one split leaf + four seam leaves
    journal.commit();
    assert_eq!(
        index.locate(ItemId(4096)).unwrap(),
        (SegmentId(4), 4095 * MIN)
    );
}

#[test]
fn arbitrary_splits_do_not_accumulate_fragmentation() {
    let (index, mut queue) = populated(10000, MIN);
    for n in 0..1000 {
        let mut journal = Journal::new(index.clone());
        let cut = 1 + n * 7919 % 9999;
        let (front, mut back) = queue.split_at(cut, &mut journal).unwrap();
        back.set_head_distance(MIN, &mut journal).unwrap();
        queue = ItemQueue::join(front, back, &mut journal).unwrap();
        queue.set_owner(SegmentId(1), &mut journal);
        assert!(journal.work().moved_items <= 320);
        journal.commit();
        queue.validate().unwrap();
        assert!(queue.blocks() <= 314);
    }
}

#[test]
fn tiny_positive_gaps_and_partial_compression() {
    let (_, mut queue) = populated(10000, MIN + 2);
    let mut journal = Journal::new(Index::default());
    let old = queue.excess();
    assert!(old > 0);
    queue.compress(old / 2, &mut journal).unwrap();
    assert_eq!(queue.excess(), old - old / 2);
    // Two boundary leaves, counting both mutations and cache recomputation.
    assert!(journal.work().visited_items <= 4 * 64);
    assert!(journal.work().visited_nodes < 200);
    journal.commit();
    queue.validate().unwrap();
}
