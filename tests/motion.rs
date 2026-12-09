use rust_conveyor::ItemId;
use rust_conveyor::item_queue::{Index, ItemQueue, Journal};
use rust_conveyor::segment::advance;

const SCALE: i64 = 3_840_000;
const MIN: i64 = 960_000;
const STEP: i64 = 64_000;

#[test]
fn remaining_movement_after_output_and_blocked_compression() {
    let index = Index::default();
    let mut q = ItemQueue::new(MIN);
    let mut tx = Journal::new(index.clone());
    q.push(ItemId(1), 19_200, &mut tx).unwrap();
    q.push(ItemId(2), 2 * MIN, &mut tx).unwrap();
    tx.commit();
    let mut tx = Journal::new(index);
    let departed = advance(&mut q, STEP, 1, &mut tx).unwrap();
    assert_eq!(departed, vec![ItemId(1)]);
    assert_eq!(q.head_distance().unwrap(), 2 * MIN - (STEP - 19_200));
    tx.commit();
}

#[test]
fn already_at_head_can_leave_with_zero_movement() {
    let index = Index::default();
    let mut q = ItemQueue::new(MIN);
    let mut tx = Journal::new(index.clone());
    q.push(ItemId(1), 0, &mut tx).unwrap();
    tx.commit();
    let mut tx = Journal::new(index);
    assert_eq!(advance(&mut q, 0, 1, &mut tx).unwrap(), vec![ItemId(1)]);
    tx.commit();
}

#[test]
fn randomized_motion_matches_individual_reference() {
    let mut seed = 129u64;
    for case in 0..80 {
        let index = Index::default();
        let mut q = ItemQueue::new(MIN);
        let mut tx = Journal::new(index.clone());
        let mut distances = vec![];
        for i in 0..100 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let distance = if i == 0 {
                0
            } else {
                MIN + ((seed >> 32) % 192_000) as i64
            };
            q.push(ItemId(i + 1), distance, &mut tx).unwrap();
            distances.push((ItemId(i + 1), distance));
        }
        tx.commit();
        for frame in 0..500 {
            let quota = usize::from((frame + case) % 11 < 5);
            let delta = STEP;
            let mut remaining = delta;
            let mut expected_departed = vec![];
            while !distances.is_empty() {
                if distances[0].1 > remaining {
                    distances[0].1 -= remaining;
                    break;
                }
                remaining -= distances[0].1;
                distances[0].1 = 0;
                if expected_departed.len() < quota {
                    expected_departed.push(distances.remove(0).0);
                } else {
                    for item in distances.iter_mut().skip(1) {
                        let gap = item.1 - MIN;
                        if gap <= remaining {
                            item.1 = MIN;
                            remaining -= gap;
                        } else {
                            item.1 -= remaining;
                            break;
                        }
                    }
                    break;
                }
            }
            let mut tx = Journal::new(index.clone());
            assert_eq!(
                advance(&mut q, delta, quota, &mut tx).unwrap(),
                expected_departed
            );
            tx.commit();
            assert_eq!(q.len(), distances.len(), "case {case} frame {frame}");
            for (i, &(id, distance)) in distances.iter().enumerate() {
                let actual = q.at(i).unwrap();
                assert_eq!(actual.0, id);
                assert_eq!(
                    actual.1, distance,
                    "seed {seed}, case {case}, frame {frame}, item {i}"
                );
            }
            q.validate().unwrap();
        }
    }
}

#[test]
fn millions_of_head_updates_keep_exact_fixed_point_progress() {
    let index = Index::default();
    let mut q = ItemQueue::new(MIN);
    let mut tx = Journal::new(index.clone());
    let initial = (1i64 << 30) * SCALE;
    q.push(ItemId(1), initial, &mut tx).unwrap();
    tx.commit();
    for _ in 0..1_000_000 {
        let mut tx = Journal::new(index.clone());
        advance(&mut q, STEP, 0, &mut tx).unwrap();
        tx.commit();
    }
    assert_eq!(q.head_distance().unwrap(), initial - 1_000_000 * STEP);
}
