use rust_conveyor::ItemId;
use rust_conveyor::item_queue::{Index, ItemQueue, Journal};
use rust_conveyor::segment::advance;

#[test]
fn remaining_movement_after_output_and_blocked_compression() {
    let index = Index::default();
    let mut q = ItemQueue::new(0.25);
    let mut tx = Journal::new(index.clone());
    q.push(ItemId(1), 0.005, &mut tx).unwrap();
    q.push(ItemId(2), 0.5, &mut tx).unwrap();
    tx.commit();
    let mut tx = Journal::new(index);
    let departed = advance(&mut q, 1.0 / 60.0, 1, &mut tx).unwrap();
    assert_eq!(departed, vec![ItemId(1)]);
    assert!((q.head_distance().unwrap() - (0.5 - (1.0 / 60.0 - 0.005))).abs() < 1e-14);
    tx.commit();
}

#[test]
fn already_at_head_can_leave_with_zero_movement() {
    let index = Index::default();
    let mut q = ItemQueue::new(0.25);
    let mut tx = Journal::new(index.clone());
    q.push(ItemId(1), 0.0, &mut tx).unwrap();
    tx.commit();
    let mut tx = Journal::new(index);
    assert_eq!(advance(&mut q, 0.0, 1, &mut tx).unwrap(), vec![ItemId(1)]);
    tx.commit();
}

#[test]
fn randomized_motion_matches_individual_reference() {
    let mut seed = 129u64;
    for case in 0..80 {
        let index = Index::default();
        let mut q = ItemQueue::new(0.25);
        let mut tx = Journal::new(index.clone());
        let mut distances = vec![];
        for i in 0..100 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let distance = if i == 0 {
                0.0
            } else {
                0.25 + (seed >> 32) as f64 / u32::MAX as f64 * 0.05
            };
            q.push(ItemId(i + 1), distance, &mut tx).unwrap();
            distances.push((ItemId(i + 1), distance));
        }
        tx.commit();
        for frame in 0..500 {
            let quota = usize::from((frame + case) % 11 < 5);
            let delta = 1.0 / 60.0;
            let mut remaining = delta;
            let mut expected_departed = vec![];
            while !distances.is_empty() {
                if distances[0].1 > remaining {
                    distances[0].1 -= remaining;
                    break;
                }
                remaining -= distances[0].1;
                distances[0].1 = 0.0;
                if expected_departed.len() < quota {
                    expected_departed.push(distances.remove(0).0);
                } else {
                    for item in distances.iter_mut().skip(1) {
                        let gap = item.1 - 0.25;
                        if gap <= remaining {
                            item.1 = 0.25;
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
                assert!(
                    (actual.1 - distance).abs() < 1e-10,
                    "seed {seed}, case {case}, frame {frame}, item {i}"
                );
            }
            q.validate().unwrap();
        }
    }
}

#[test]
fn millions_of_head_updates_keep_compensated_progress() {
    let index = Index::default();
    let mut q = ItemQueue::new(0.25);
    let mut tx = Journal::new(index.clone());
    q.push(ItemId(1), (1u64 << 30) as f64, &mut tx).unwrap();
    tx.commit();
    for _ in 0..1000000 {
        let mut tx = Journal::new(index.clone());
        advance(&mut q, 1.0 / 60.0, 0, &mut tx).unwrap();
        tx.commit();
    }
    assert!((q.head_distance().unwrap() - ((1u64 << 30) as f64 - 1000000.0 / 60.0)).abs() < 1e-7);
}
