use rust_conveyor::metrics::{HEADER, Recorder};
use rust_conveyor::simulation::{Config, Simulator};
use std::time::Instant;

#[test]
fn rows_have_completed_timings_including_flush_rounds() {
    let mut r = Recorder::new(Vec::new(), 2).unwrap();
    let mut s = Simulator::new(Config::default()).unwrap();
    for i in 0..7 {
        let t = Instant::now();
        r.record("test", 0, i, s.step(None, None).unwrap(), t)
            .unwrap();
    }
    assert_eq!(r.flushes, 3);
    let data = String::from_utf8(r.finish().unwrap()).unwrap();
    let headers: Vec<_> = HEADER.split(',').collect();
    let index = |name| headers.iter().position(|&h| h == name).unwrap();
    let rows: Vec<_> = data
        .lines()
        .skip(1)
        .filter(|l| !l.starts_with('#'))
        .collect();
    assert_eq!(rows.len(), 7);
    for row in rows {
        let values: Vec<_> = row.split(',').collect();
        assert_eq!(values.len(), headers.len());
        let n = |name| values[index(name)].parse::<u64>().unwrap();
        assert!(n("loop_total_ns") >= n("frame_total_ns"));
        assert!(n("finalize_ns") > 0);
    }
}

#[test]
fn readonly_work_and_trajectory_cleanup_include_failed_attempts() {
    use rust_conveyor::simulation::Fault;
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.add_segment(2, &[0.125, 0.25, 0.25]).unwrap();
    assert!(sim.step(None, Some(Fault::AfterPlan)).is_err());
    let f = sim.last_attempt().unwrap();
    assert_eq!(f.planning.predictions, 1);
    assert!(f.work.read_nodes > 0);
    assert!(f.work.read_items > 0);
    assert_eq!(f.planning.trajectory_nodes, 0);
    assert_eq!(f.planning.trajectory_nodes, f.planning.trajectory_released);
    assert_eq!(f.planning.trajectory_bytes, 0);
    assert_eq!(f.planning.trajectory_buffers, 0);
    assert_eq!(f.planning.trajectory_buffers_released, 0);
    assert!(f.diagnostics.is_empty());
    assert_eq!(
        sim.step(None, None).unwrap_err(),
        rust_conveyor::Error::Stopped
    );
    let mut sim = Simulator::new(Config::default()).unwrap();
    sim.add_segment(2, &[0.125, 0.25, 0.25]).unwrap();
    sim.capture_diagnostics(true);
    assert!(!sim.step(None, None).unwrap().diagnostics.is_empty());
}
