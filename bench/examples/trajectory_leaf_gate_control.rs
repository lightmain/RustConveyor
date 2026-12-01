//! Positive control using the existing safe-admission junction test fixture.
//! This is a legal small scene, separate from the >10ms stress populations.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use rust_conveyor::simulation::{Config, Simulator};
    use rust_conveyor::topology::{Edit, EditResult};

    let mut sim = Simulator::new(Config {
        dt: 1.0 / 64.0,
        ..Config::default()
    })?;
    let old = sim.add_segment(1, &[0.7734375])?;
    let edit = sim.step(
        Some(Edit::Junction {
            segment: old,
            at: 0.0,
            side: None,
        }),
        None,
    )?;
    let EditResult::Junction { node, .. } = edit.edit.unwrap() else {
        panic!("expected junction");
    };
    let a = sim.add_segment(1, &[0.001, 0.25])?;
    let b = sim.add_segment(1, &[0.002, 0.25])?;
    sim.link(a, node, 0)?;
    sim.link(b, node, 1)?;
    let frame = sim.step(None, None)?;
    assert_eq!(frame.stats.transferred, 1);
    sim.validate()?;
    println!("frame_total_ns={}", frame.frame_total_ns);
    assert_eq!(frame.planning.max_trajectory_intervals, 3);
    assert_eq!(frame.planning.trajectory_nodes, 0);
    assert_eq!(
        frame.planning.trajectory_buffers,
        frame.planning.trajectory_buffers_released
    );
    println!(
        "max_trajectory_intervals={}",
        frame.planning.max_trajectory_intervals
    );
    println!("trajectory_buffers={}", frame.planning.trajectory_buffers);
    Ok(())
}
