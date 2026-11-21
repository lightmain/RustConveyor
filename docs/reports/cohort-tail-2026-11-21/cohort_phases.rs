
#[allow(dead_code)]
#[path = "trajectory_leaf_retest.rs"]
mod ordinary;
use std::collections::BTreeMap;
use rust_conveyor::ports::EntryPolicy;
fn main() {
    let mut s = ordinary::cohort().unwrap();
    for tick in 0..160 {
        if tick < 3 || tick % 15 < 3 || [59,60,61,119,120,121,135,136].contains(&tick) {
            let mut groups = BTreeMap::new();
            for id in s.active_ids() {
                let o = s.object(id).unwrap();
                let key = (o.entry == EntryPolicy::Merge, o.queue.len(),
                           o.queue.head_distance().map(f64::to_bits));
                *groups.entry(key).or_insert(0usize) += 1;
            }
            for ((merge,len,head),count) in groups {
                println!("{tick},{merge},{len},{},{count}",head.map(f64::from_bits).map(|v|format!("{v:.18}")).unwrap_or("empty".into()));
            }
        }
        s.step(None,None).unwrap();
    }
    s.validate().unwrap();
}
