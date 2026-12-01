use conveyor_bench::scenarios::{self, Scenario};
use rust_conveyor::metrics::{BUFFER_CAPACITY, Recorder};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufWriter;

fn main() {
    if let Err(error) = execute() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
fn execute() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "help".into());
    if command == "help" || command == "--help" {
        println!(
            "rust_conveyor simulate --blocks N --items I --segments M --frames F --csv PATH\nrust_conveyor bench --suite scaling|edits|mixed|junction|rollback|diagnostics|alpha11|alpha11-edits --repeats 5 --frames 10000 --operations 10000 --followup-frames 120 --csv PATH"
        );
        return Ok(());
    }
    let mut options = BTreeMap::new();
    while let Some(key) = args.next() {
        let value = args.next().ok_or("missing option value")?;
        if ![
            "--blocks",
            "--items",
            "--segments",
            "--frames",
            "--csv",
            "--suite",
            "--repeats",
            "--operations",
            "--followup-frames",
        ]
        .contains(&key.as_str())
        {
            return Err(format!("unknown option {key}").into());
        }
        if options.insert(key, value).is_some() {
            return Err("duplicate option".into());
        }
    }
    let number = |key: &str, default: usize| -> Result<usize, Box<dyn std::error::Error>> {
        options.get(key).map_or(Ok(default), |s| Ok(s.parse()?))
    };
    let path = options
        .get("--csv")
        .map(String::as_str)
        .unwrap_or("results/simulate.csv");
    let frames = number("--frames", 10000)?;
    if frames == 0 || number("--repeats", 5)? == 0 {
        return Err("frames and repeats must be positive".into());
    }
    if command != "simulate" && command != "bench" {
        return Err("unknown command".into());
    }
    let file = File::create(path)?;
    let mut recorder = Recorder::new(BufWriter::with_capacity(256 * 1024, file), BUFFER_CAPACITY)?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        match command.as_str() {
            "simulate" => scenarios::run(
                Scenario {
                    name: "simulate",
                    blocks: number("--blocks", 1_000_000)?,
                    items: number("--items", 1_000_000)?,
                    segments: number("--segments", 1)?,
                    tight: false,
                    tiny: false,
                    flowing: false,
                },
                frames,
                0,
                &mut recorder,
            )?,
            "bench" => match options
                .get("--suite")
                .map(String::as_str)
                .unwrap_or("scaling")
            {
                "scaling" => {
                    let repeats = number("--repeats", 5)?;
                    if repeats == 0 {
                        return Err("repeats must be positive".into());
                    }
                    for scenario in scenarios::scaling() {
                        for repeat in 0..repeats {
                            scenarios::run(scenario, frames, repeat, &mut recorder)?;
                        }
                    }
                }
                "alpha11" => conveyor_bench::alpha_bench::run(
                    frames,
                    number("--repeats", 5)?,
                    &mut recorder,
                )?,
                "alpha11-edits" => conveyor_bench::alpha_bench::edits(
                    number("--operations", 10000)?,
                    number("--followup-frames", 120)?,
                    number("--repeats", 5)?,
                    &mut recorder,
                )?,
                "edits" => scenarios::edits(
                    number("--operations", 10000)?,
                    number("--followup-frames", 120)?,
                    number("--repeats", 5)?,
                    &mut recorder,
                )?,
                "mixed" => scenarios::mixed(
                    number("--frames", 100000)?,
                    number("--repeats", 5)?,
                    &mut recorder,
                )?,
                "junction" => scenarios::junctions(frames, number("--repeats", 5)?, &mut recorder)?,
                "rollback" => scenarios::rollback(frames, number("--repeats", 5)?, &mut recorder)?,
                "diagnostics" => {
                    let mut allocations =
                        BufWriter::new(File::create(format!("{path}.alloc.csv"))?);
                    scenarios::diagnostics(
                        number("--operations", 10000)?,
                        &mut recorder,
                        &mut allocations,
                    )?;
                }
                _ => return Err("unknown suite".into()),
            },
            _ => return Err("unknown command".into()),
        }
        Ok(())
    })();
    let output_result = recorder.finish();
    result?;
    output_result?;
    Ok(())
}
