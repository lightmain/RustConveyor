//! Reproducible new-core measurements. CSV I/O is outside frame timing.
use rust_conveyor::LogicalKey;
use rust_conveyor::grid::{Cell, Coord, Direction};
use rust_conveyor::ports::{EntryPolicy, ExitPolicy, Input, Output};
use rust_conveyor::simulation::{Config, Fault, Frame, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use std::io::{BufWriter, Write};

fn row(
    out: &mut impl Write,
    case: &str,
    n: usize,
    sample: usize,
    f: &Frame,
) -> std::io::Result<()> {
    assert!(f.planning.requests <= f.planning.candidates);
    assert_eq!(
        f.work.undo_entries,
        if f.success {
            f.work.undo_released
        } else {
            f.work.undo_restored
        }
    );
    assert_eq!(
        f.geometry.undo_entries,
        if f.success {
            f.geometry.undo_released
        } else {
            f.geometry.undo_restored
        }
    );
    write!(
        out,
        "{case},{n},{sample},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        f.success,
        f.stats.objects,
        f.stats.items,
        f.frame_total_ns,
        f.edit_ns,
        f.boundary_plan_ns,
        f.motion_ns,
        f.boundary_commit_ns,
        f.rollback_ns,
        f.work.read_nodes,
        f.work.visited_nodes,
        f.work.visited_items,
        f.work.undo_entries,
        f.geometry.read_nodes,
        f.geometry.visited_nodes,
        f.geometry.moved_items,
        f.planning.outlet_probes,
        f.planning.candidates,
        f.planning.requests,
        f.planning.tentative_replacements,
        f.planning.reservations,
        f.planning.graph_visits,
        f.planning.trajectory_queries,
        f.planning.scratch_bytes,
        f.planning.finalizations
    )?;
    writeln!(
        out,
        ",{},{},{},{}",
        f.work.undo_released,
        f.work.undo_restored,
        f.geometry.undo_released,
        f.geometry.undo_restored
    )
}

fn run(out: &mut impl Write, frames: usize) -> Result<(), Box<dyn std::error::Error>> {
    writeln!(
        out,
        "case,n,sample,success,objects,items,total_ns,edit_ns,plan_ns,motion_ns,commit_ns,rollback_ns,item_reads,item_visits,item_records,undo_entries,geometry_reads,geometry_visits,geometry_moves,probes,candidates,requests,replacements,confirmed,graph_visits,trajectory_queries,scratch_bytes,finalizations,undo_released,undo_restored,geometry_undo_released,geometry_undo_restored"
    )?;
    for n in [1024, 16384, 1_000_000] {
        let mut s = Simulator::new(Config::default())?;
        let cells: Vec<_> = (0..n)
            .map(|x| {
                Cell::ordinary(
                    Coord { x: x as i32, y: 0 },
                    Direction::West,
                    Direction::East,
                )
            })
            .collect();
        let mut id = s.add_grid_path(LogicalKey(1), &cells)?;
        drop(cells);
        // A disjoint splitter activates the new planner for the whole world.
        let split = s.add_segment_with_key(LogicalKey(2), 1, &[])?;
        s.set_policies(split, EntryPolicy::Single, ExitPolicy::Split)?;
        for sample in 0..32 + frames {
            let f = s.step(None, None)?;
            if sample >= 32 {
                row(out, "grid_idle", n, sample - 32, &f)?;
            }
        }
        for sample in 0..128 {
            let f = s.step(
                Some(Edit::Cut {
                    segment: id,
                    at: (n / 2 + sample % 31) as f64,
                }),
                None,
            )?;
            row(out, "grid_cut", n, sample, &f)?;
            let EditResult::Cut {
                upstream,
                downstream,
            } = f.edit.unwrap()
            else {
                unreachable!()
            };
            let f = s.step(
                Some(Edit::Connect {
                    upstream,
                    downstream,
                }),
                None,
            )?;
            let EditResult::Connected(next) = f.edit.unwrap() else {
                unreachable!()
            };
            id = next;
            row(out, "grid_join", n, sample, &f)?;
        }
        s.validate()?;
        eprintln!("grid {n}: {} samples and 128 cut/join pairs", frames);
    }
    for n in [1024, 16384, 1_000_000] {
        let mut s = Simulator::new(Config::default())?;
        let id = s.add_generated(n, n as usize, |i| if i == 0 { 0.0 } else { 0.25 })?;
        s.set_policies(id, EntryPolicy::Single, ExitPolicy::Split)?;
        for slot in 0..2 {
            s.set_port_output(
                id,
                slot,
                Output::Consumer {
                    enabled: true,
                    quota: 1,
                },
            )?;
        }
        for sample in 0..32 + frames {
            let f = s.step(None, None)?;
            if sample >= 32 {
                row(out, "split_items", n as usize, sample - 32, &f)?;
            }
        }
        s.validate()?;
        assert!(s.step(None, Some(Fault::AfterCommit)).is_err());
        row(
            out,
            "split_failure_stop",
            n as usize,
            0,
            s.last_attempt().unwrap(),
        )?;
        assert!(matches!(
            s.step(None, None),
            Err(rust_conveyor::Error::Stopped)
        ));
        eprintln!("split {n} items: {frames} samples, one failure stop");
    }
    // A ring of competition links creates one large source cohort, while
    // all target motions are acyclic sinks. Fixed degree; two candidates/head.
    for n in [16, 256, 4096] {
        for occupied in [false, true] {
            let mut s = Simulator::new(Config::default())?;
            let mut sources = Vec::new();
            let mut targets = Vec::new();
            for i in 0..n {
                let id = s.add_segment_with_key(
                    LogicalKey(i as u128 + 1),
                    1,
                    if occupied { &[0.0] } else { &[] },
                )?;
                s.set_policies(id, EntryPolicy::Single, ExitPolicy::Split)?;
                if occupied {
                    s.set_input(
                        id,
                        0,
                        Input::Producer {
                            enabled: true,
                            quota: 1,
                        },
                    )?;
                }
                sources.push(id);
                let id = s.add_segment_with_key(LogicalKey(n as u128 + i as u128 + 1), 1, &[])?;
                s.set_policies(id, EntryPolicy::Merge, ExitPolicy::Single)?;
                if occupied {
                    s.set_output(
                        id,
                        Output::Consumer {
                            enabled: true,
                            quota: 1,
                        },
                    )?;
                }
                targets.push(id);
            }
            for i in 0..n {
                s.link_ports(sources[i], 0, targets[i], 0)?;
                s.link_ports(sources[i], 1, targets[(i + 1) % n], 1)?;
            }
            // Occupied sources continuously produce into consuming targets.
            for sample in 0..32 + frames {
                s.step(None, None)?;
                let f = s.last_attempt().unwrap();
                if sample >= 32 {
                    row(
                        out,
                        if occupied {
                            "cohort_success"
                        } else {
                            "empty_branches"
                        },
                        n,
                        sample - 32,
                        f,
                    )?;
                }
            }
            s.validate()?;
            eprintln!("cohort {n}, occupied={occupied}: {frames} samples");
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .unwrap_or_else(|| "results/grid-core.csv".into());
    let frames: usize = args.next().map_or(Ok(256), |s| s.parse())?;
    if frames == 0 || args.next().is_some() {
        return Err("usage: grid_bench [CSV] [positive frames]".into());
    }
    let mut out = BufWriter::new(std::fs::File::create(path)?);
    run(&mut out, frames)?;
    out.flush()?;
    Ok(())
}
