//! Repeats the historical running-edit workload through production Model.
#[path = "../src/diagnostics.rs"]
#[allow(dead_code)] // Snapshot UI helpers are shared but unused by this headless harness.
mod diagnostics;
#[path = "../src/model.rs"]
#[allow(dead_code)] // Compile the production model without its painting controls.
mod model;
use model::{Model, Tile};
use rust_conveyor::ItemId;
use rust_conveyor::grid::Direction;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("missing CSV path")?;
    let mut out = BufWriter::new(File::create(path)?);
    writeln!(
        out,
        "case,n,occupied,repeat,attempt,edit_wall_ns,prepare_ns,core_ns,publish_ns,followup_frame_ns,items,time_preserved,positions_preserved,derived_coords"
    )?;
    let n = 16384;
    for occupied in [false, true] {
        for repeat in 0..5 {
            let mut m = Model::new(9)?;
            let cells: Vec<_> = (0..n).map(|x| model::coord(x, 0)).collect();
            m.apply_patch(model::draw_patch(&m.world, &cells, Direction::East))?;
            if occupied {
                m.sim
                    .seed_grid_items(&cells.iter().map(|&p| (p, 0.5)).collect::<Vec<_>>())?;
            }
            for _ in 0..32 {
                m.step()?;
            }
            let p = model::coord(0, 2);
            let tile = Tile::Belt {
                facing: Direction::East,
                input: Direction::West,
                branches: vec![],
            };
            let mut rows = Vec::with_capacity(128);
            for attempt in 0..128 {
                m.step()?;
                let time = m.sim.time();
                let before = m.sim.stats();
                let points: Vec<_> = if occupied {
                    [ItemId(1), ItemId(n as u64 / 2), ItemId(n as u64)]
                        .into_iter()
                        .map(|id| (id, m.sim.grid_point(id).unwrap()))
                        .collect()
                } else {
                    Vec::new()
                };
                m.apply_patch([(p, (attempt % 2 == 0).then(|| tile.clone()))].into())?;
                let timing = m.edit_timing;
                let work = m.last_patch_work;
                assert_eq!(m.sim.time(), time);
                assert_eq!(m.sim.stats().items, before.items);
                assert_eq!(m.sim.stats().removed, before.removed);
                for (id, point) in points {
                    assert_eq!(m.sim.grid_point(id)?, point);
                }
                m.step()?;
                let followup = m.sim.last_attempt().unwrap().frame_total_ns;
                rows.push((attempt, timing, followup, m.sim.stats().items, work));
            }
            m.validate_layout()?;
            m.sim.validate()?;
            for (attempt, t, followup, items, work) in rows {
                writeln!(
                    out,
                    "{},{n},{occupied},{repeat},{attempt},{},{},{},{},{followup},{items},true,true,{work}",
                    if attempt % 2 == 0 { "create" } else { "delete" },
                    t.total_ns,
                    t.prepare_ns,
                    t.core_ns,
                    t.publish_ns
                )?;
            }
            eprintln!("DONE live-edits occupied={occupied} repeat={repeat}");
        }
    }
    out.flush()?;
    Ok(())
}
