//! Same alpha11 cases and recorder; adapt only the obsolete device fixture key count.
use rust_conveyor::alpha_bench::{Case, Layout};
use rust_conveyor::metrics::{BUFFER_CAPACITY, Recorder};
use rust_conveyor::ports::Input;
use rust_conveyor::simulation::{Config, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{Error, LogicalKey};
use std::io::BufWriter;
use std::time::Instant;

fn build(case: Case) -> Result<Simulator, Error> {
    if !matches!(case.layout, Layout::Device) { return case.build(); }
    let mut sim = Simulator::new(Config::default())?;
    let per = case.length as usize * 4;
    let mut ids = Vec::new();
    for i in 0..case.segments {
        ids.push(sim.add_generated_with_key(LogicalKey(i as u128 + 1), case.length, per,
            |j| if j == 0 { 0.125 } else { 0.25 })?);
    }
    for pair in ids.windows(2) { sim.link(pair[0], pair[1], 0)?; }
    sim.link(*ids.last().unwrap(), ids[0], 0)?;
    let frame = sim.step_with_keys(Some(Edit::Junction {
        segment: ids[0], at: 0.0, side: None,
    }), &[LogicalKey(100_000_001)], None)?;
    let EditResult::Junction { node, .. } = frame.edit.unwrap() else { unreachable!() };
    sim.set_input(node, 1, Input::Producer { enabled: true, quota: 1 })?;
    sim.validate()?;
    Ok(sim)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<_> = std::env::args().collect();
    let device = rust_conveyor::alpha_bench::cases().into_iter()
        .find(|c| matches!(c.layout, Layout::Device)).unwrap();
    assert!(matches!(device.build(), Err(Error::InvalidConfig)));
    let mut repaired = build(device)?;
    for _ in 0..32 { repaired.step(None, None)?; }
    repaired.validate()?;
    eprintln!("fixture preflight: original=InvalidConfig; one supplied key=valid");
    if a[1] == "preflight" { return Ok(()); }
    let writer = BufWriter::new(std::fs::File::create(&a[1])?);
    let mut recorder = Recorder::new(writer, BUFFER_CAPACITY)?;
    for case in rust_conveyor::alpha_bench::cases() {
        for repeat in 0..5 {
            let mut warm = build(case)?;
            for _ in 0..32 { warm.step(None, None)?; }
            drop(warm);
            let mut sim = build(case)?;
            eprintln!("{} repeat={} I={} M={}", case.name, repeat, sim.stats().items, sim.stats().objects);
            for attempt in 0..10000 {
                let start = Instant::now();
                let frame = sim.step(None, None)?;
                recorder.record(case.name, repeat, attempt, frame, start)?;
            }
            sim.validate()?;
        }
    }
    recorder.finish()?;
    Ok(())
}
