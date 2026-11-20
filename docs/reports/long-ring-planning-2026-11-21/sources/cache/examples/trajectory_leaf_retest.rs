//! Fixed-size fixtures from tail_retest, with a single deterministic repeat.
//! Used for paired direct-interval and historical tree timing runs.
use rust_conveyor::LogicalKey;
use rust_conveyor::alpha_bench::{self, Case, Layout};
use rust_conveyor::metrics::{BUFFER_CAPACITY, Recorder};
use rust_conveyor::ports::{EntryPolicy, ExitPolicy};
use rust_conveyor::scenarios::Scenario;
use rust_conveyor::simulation::{Config, Fault, Simulator};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::time::Instant;

pub(crate) fn cohort() -> Result<Simulator, rust_conveyor::Error> {
    let n = 4096;
    let mut s = Simulator::new(Config::default())?;
    let mut sources = Vec::new();
    let mut targets = Vec::new();
    for i in 0..n {
        let id = s.add_segment_with_key(LogicalKey(i as u128 + 1), 1, &[0.0])?;
        s.set_policies(id, EntryPolicy::Single, ExitPolicy::Split)?;
        sources.push(id);
        let id = s.add_segment_with_key(LogicalKey(n as u128 + i as u128 + 1), 1, &[])?;
        s.set_policies(id, EntryPolicy::Merge, ExitPolicy::Single)?;
        targets.push(id);
    }
    for i in 0..n {
        s.link_ports(sources[i], 0, targets[i], 0)?;
        s.link_ports(sources[i], 1, targets[(i + 1) % n], 1)?;
    }
    Ok(s)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let name = args.get(1).ok_or("missing case")?.as_str();
    let path = args.get(2).ok_or("missing CSV path")?;
    let frames: usize = args.get(3).map(|s| s.parse()).transpose()?.unwrap_or(10000);
    let mut recorder = Recorder::new(BufWriter::new(File::create_new(path)?), BUFFER_CAPACITY)?;
    // #region debug-point B: exact exported state checkpoints outside frame timing
    let mut snapshots = args
        .get(4)
        .map(|path| File::create_new(path).map(BufWriter::new))
        .transpose()?;
    // #endregion
    if name == "topology" {
        // 3,100 edits cover historical attempts 373020 and 373113.
        alpha_bench::edits(frames, 120, 1, &mut recorder)?;
    } else if name == "cohort" {
        let mut s = cohort()?;
        let initial = s.export()?;
        for attempt in 0..frames + 32 {
            let start = Instant::now();
            assert!(matches!(
                s.step(None, Some(Fault::AfterCommit)),
                Err(rust_conveyor::Error::Injected)
            ));
            let f = s.last_attempt().unwrap().clone();
            assert_eq!(f.work.undo_entries, f.work.undo_restored);
            assert_eq!(f.geometry.undo_entries, f.geometry.undo_restored);
            if attempt >= 32 {
                recorder.record("cohort_rollback", 0, attempt - 32, f, start)?;
            }
        }
        s.validate()?;
        assert_eq!(s.export()?, initial);
    } else {
        let (label, mut sim) = match name {
            "segments_stable" | "segments_empty" => {
                let label = if name == "segments_stable" {
                    "segments_stable"
                } else {
                    "segments_empty"
                };
                let case = Scenario {
                    name: label,
                    blocks: 1000000,
                    items: if name == "segments_stable" {
                        1000000
                    } else {
                        0
                    },
                    segments: 4096,
                    tiny: false,
                    tight: name == "segments_stable",
                    flowing: false,
                };
                let mut warm = case.build()?;
                for _ in 0..32 {
                    warm.step(None, None)?;
                }
                drop(warm);
                (label, case.build()?)
            }
            "empty_ring" | "long_ring" | "long_chain" => {
                let (label, layout) = match name {
                    "empty_ring" => ("alpha11_empty_ring", Layout::Empty),
                    "long_ring" => ("alpha11_long_ring", Layout::Internal),
                    _ => ("alpha11_long_chain", Layout::Chain),
                };
                let case = Case {
                    name: label,
                    segments: 8192,
                    length: 1,
                    layout,
                };
                let mut warm = case.build()?;
                for _ in 0..32 {
                    warm.step(None, None)?;
                }
                drop(warm);
                (label, case.build()?)
            }
            _ => return Err("unknown case".into()),
        };
        for attempt in 0..frames {
            let start = Instant::now();
            let f = sim.step(None, None)?;
            assert_eq!(f.stats.items, f.before.items);
            recorder.record(label, 0, attempt, f, start)?;
            // #region debug-point B: exact f64 bits and ownership checkpoints
            if matches!(attempt, 0 | 1 | 59 | 999 | 3580 | 4933 | 5596 | 9299 | 9627 | 9631 | 9999) {
                if let Some(writer) = &mut snapshots {
                    for (item, segment, position) in sim.export()? {
                        writeln!(writer, "{attempt},{item:?},{segment:?},{:016x}", position.to_bits())?;
                    }
                }
            }
            // #endregion
        }
        sim.validate()?;
    }
    recorder.finish()?;
    eprintln!("DONE {name} frames={frames}");
    Ok(())
}
