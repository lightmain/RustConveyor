//! Same ring/chain B/I and physical seed positions, compressed production paths.
//! Compare dimensions explicitly: 8192 legacy objects become one/two centerlines.
use rust_conveyor::grid::{Cell, Coord, Direction as D};
use rust_conveyor::metrics::{BUFFER_CAPACITY, Recorder};
use rust_conveyor::simulation::{Config, Simulator};
use std::fs::File;
use std::io::BufWriter;
use std::time::Instant;

fn p(x: i32, y: i32) -> Coord {
    Coord { x, y }
}

fn build(case: &str) -> Simulator {
    let n = 8192;
    let chain = case == "centerline_long_chain";
    let empty = case == "centerline_empty_ring";
    let internal = case == "centerline_long_ring";
    let mut cells = Vec::with_capacity(n);
    if chain {
        for x in 0..n as i32 {
            cells.push(Cell::ordinary(p(x, 0), D::West, D::East));
        }
    } else {
        let side = n as i32 / 4;
        for x in 0..side {
            cells.push(Cell::ordinary(
                p(x, 0),
                if x == 0 { D::South } else { D::West },
                D::East,
            ));
        }
        for y in 0..side {
            cells.push(Cell::ordinary(
                p(side, y),
                if y == 0 { D::West } else { D::North },
                D::South,
            ));
        }
        for x in (1..=side).rev() {
            cells.push(Cell::ordinary(
                p(x, side),
                if x == side { D::North } else { D::East },
                D::West,
            ));
        }
        for y in (1..=side).rev() {
            cells.push(Cell::ordinary(
                p(0, y),
                if y == side { D::East } else { D::South },
                D::North,
            ));
        }
    }
    let scale = 60u64 * (1 << 22);
    let config = if internal {
        Config::fixed(scale, 1 << 22, scale / 4 - 60)
    } else {
        Config::fixed(scale, 1 << 22, scale / 4)
    };
    let unit = 60.0 / scale as f64;
    let minimum = config.minimum_meters();
    let slack = 4.0 * unit;
    let mut s = Simulator::new(config).unwrap();
    s.rebuild_centerlines(&cells, &[]).unwrap();
    if !empty {
        let mut seeds = Vec::with_capacity(n * 4);
        for (i, cell) in cells.iter().enumerate() {
            let mut distance = 0.125
                - if internal {
                    (n - 1 - i) as f64 * slack
                } else {
                    0.0
                };
            for j in 0..4 {
                if j > 0 {
                    distance += minimum
                        + if internal && i == 0 && j == 2 {
                            n as f64 * slack
                        } else {
                            0.0
                        };
                }
                seeds.push((cell.position, 1.0 - distance));
            }
        }
        s.seed_grid_items(&seeds).unwrap();
    }
    s.validate().unwrap();
    assert_eq!(s.stats().blocks, n as u64);
    assert_eq!(s.stats().items, if empty { 0 } else { n * 4 });
    s
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("missing CSV path")?;
    let mut recorder = Recorder::new(BufWriter::new(File::create(path)?), BUFFER_CAPACITY)?;
    for case in [
        "centerline_empty_ring",
        "centerline_long_ring",
        "centerline_long_chain",
    ] {
        for repeat in 0..5 {
            let mut warm = build(case);
            for _ in 0..32 {
                warm.step_centerline(None, None)?;
            }
            drop(warm);
            let mut s = build(case);
            let items = s.stats().items;
            for attempt in 0..10000 {
                let start = Instant::now();
                let f = s.step_centerline(None, None)?;
                assert_eq!(f.stats.items, items);
                recorder.record(case, repeat, attempt, f, start)?;
            }
            s.validate()?;
            eprintln!("DONE {case} repeat={repeat} m={}", s.stats().segments);
        }
    }
    recorder.finish()?;
    Ok(())
}
