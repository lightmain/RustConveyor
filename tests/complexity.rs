use rust_conveyor::simulation::{Config, Fault, Simulator};
use rust_conveyor::topology::{Edit, EditResult};

#[test]
fn tiny_gaps_cover_in_logarithmic_work_and_rollback() {
    for count in [1000, 10000, 100000, 1000000] {
        let mut s = Simulator::new(Config::default()).unwrap();
        let id = s
            .add_generated(count, count as usize, |i| {
                if i == 0 { 0.0 } else { 0.25 + 2f64.powi(-40) }
            })
            .unwrap();
        let height = s.object(id).unwrap().queue.height() as u64;
        let initial = s.object(id).unwrap().queue.excess();
        assert!(initial > 0.0);
        assert!(s.step(None, Some(Fault::FinalCheck)).is_err());
        let work = s.last_attempt().unwrap().work;
        assert!(work.visited_nodes < 100 * height + 100);
        assert!(work.visited_items < 1024);
        assert_eq!(s.object(id).unwrap().queue.excess(), initial);
        let f = s.step(None, None).unwrap();
        assert!(f.work.visited_items < 1024);
        assert_eq!(s.object(id).unwrap().queue.excess(), 0.0);
        s.validate().unwrap();
    }
}

#[test]
fn history_does_not_expand_active_registry_or_storage() {
    let mut s = Simulator::new(Config {
        speed: 0.0,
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
