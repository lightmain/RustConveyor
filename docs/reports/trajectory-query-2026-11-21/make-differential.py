from pathlib import Path
import subprocess

base = Path("/tmp/rust-conveyor-query-opt-20261121")
root = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
extension = r'''
pub(crate) fn differential(out: &mut impl std::io::Write) -> std::io::Result<()> {
    fn distance(out: &mut impl std::io::Write, d: Distance) -> std::io::Result<()> {
        out.write_all(&d.main.to_bits().to_le_bytes())?;
        out.write_all(&d.correction.to_bits().to_le_bytes())
    }
    fn sample(c: &Curve, out: &mut impl std::io::Write, w: &mut PlanningWork) -> std::io::Result<()> {
        out.write_all(&(c.interval_count() as u64).to_le_bytes())?;
        distance(out, c.duration())?;
        distance(out, c.end())?;
        let mut times = vec![zero(), Distance::new(-1.0), c.duration(), c.duration().combine(Distance::new(1.0))];
        let small = Distance::new(2f64.powi(-60));
        match &c.0 {
            Repr::Two {cut, ..} => {
                times.extend([cut.minus(small), *cut, cut.combine(small)]);
            }
            Repr::Many {knots, ..} => {
                for k in knots.0.iter().step_by((knots.0.len() / 32).max(1)) {
                    times.extend([k.time.minus(small), k.time, k.time.combine(small)]);
                }
            }
            _ => {}
        }
        out.write_all(&(times.len() as u64).to_le_bytes())?;
        for t in times {
            distance(out, t)?;
            let moved = c.at(t, w);
            distance(out, moved)?;
            for amount in [moved.minus(small), moved, moved.combine(small)] {
                for moving in [false, true] {
                    let arrival = c.inverse(amount, moving, w);
                    out.write_all(&[u8::from(arrival.is_some())])?;
                    if let Some(a) = arrival { distance(out, a)?; }
                }
            }
        }
        Ok(())
    }
    let mut w = PlanningWork::default();
    let small = Distance::new(2f64.powi(-60));
    for n in [0, 1, 2, 3, 4, 8, 64, 1024] {
        for seed in 0..12 {
            let mut c = Curve::default();
            for i in 0..n {
                let d = match (i + seed) % 6 {
                    0 => small,
                    1 => Distance::new(0.25),
                    2 => Distance::new(0.1),
                    3 => Distance::new(1.0).combine(small),
                    4 => Distance::new(0.01),
                    _ => Distance::new(1.0 / 1024.0),
                };
                c.append(d, (i + seed) % 2 == 0, &mut w);
            }
            sample(&c, out, &mut w)?;
            let stops = c.duration().minus(c.end());
            for gap in [zero(), small, zero().minus(small), Distance::new(0.25),
                Distance::new(-0.25), stops, stops.combine(small),
                zero().minus(c.end()), zero().minus(c.end().combine(small))] {
                let f = c.follow(gap, &mut w);
                sample(&f, out, &mut w)?;
                for maximum in [Distance::new(-1.0), zero(), small, Distance::new(0.25),
                    f.end().minus(small), f.end(), f.end().combine(small)] {
                    sample(&f.cap(maximum, &mut w), out, &mut w)?;
                }
            }
            for admission in [zero(), small, Distance::new(0.25), c.duration()] {
                let leader = Position { start: Distance::new(0.25), curve: c.clone() };
                let gate = Curve::gated(&leader, Distance::new(-0.125),
                    Distance::new(0.125), admission, Distance::new(0.25), &mut w);
                sample(&gate, out, &mut w)?;
            }
        }
    }
    Ok(())
}
'''
wrapper = '''
#![allow(dead_code)]
#[path = "{distance}"] mod distance;
mod item_queue {{ pub(crate) use crate::distance::Distance; }}
mod allocation {{
    pub fn trajectory_created(_: usize) {{}}
    pub fn trajectory_released() {{}}
}}
mod motion_plan {{
    use crate::distance::Distance;
    use crate::trajectory::Curve;
    #[derive(Default)]
    pub struct PlanningWork {{
        pub max_trajectory_intervals: usize, pub trajectory_queries: u64,
        pub trajectory_nodes: u64, pub query_depth: usize,
    }}
    pub struct Position {{ pub start: Distance, pub curve: Curve }}
    impl Position {{
        pub fn at(&self, t: Distance, w: &mut PlanningWork) -> Distance {{
            self.start.combine(self.curve.at(t, w))
        }}
    }}
}}
#[path = "{trajectory}"] mod trajectory;
fn main() {{
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    trajectory::differential(&mut out).unwrap();
}}
'''
for label, src in [("old", base / "baseline/src"), ("new", root / "src")]:
    trajectory = base / f"trajectory-{label}.rs"
    trajectory.write_text((src / "trajectory.rs").read_text() + extension)
    harness = base / f"differential-{label}.rs"
    harness.write_text(wrapper.format(distance=src / "distance.rs", trajectory=trajectory))
    subprocess.run(["rustc", "--edition=2024", "-O", str(harness), "-o", str(base / f"differential-{label}")], check=True)
    with (base / f"differential-{label}.bin").open("wb") as out:
        subprocess.run([str(base / f"differential-{label}")], stdout=out, check=True)
old = (base / "differential-old.bin").read_bytes()
new = (base / "differential-new.bin").read_bytes()
assert old == new, f"Mismatch: size {len(old)}/{len(new)}, first difference {next((i for i, (a,b) in enumerate(zip(old,new)) if a != b), None)}"
print(f"PASS: {len(old)} bytes exactly match across old/new trajectory operations")
