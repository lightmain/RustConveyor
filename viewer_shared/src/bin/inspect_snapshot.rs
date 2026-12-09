use conveyor_viewer_shared::diagnostics::Snapshot;
use conveyor_viewer_shared::inspect::{InspectOptions, format_report};
use std::path::PathBuf;

fn usage() {
    eprintln!(
        "Usage: inspect_snapshot <snapshot.json> [--seg <id>]... [--ops] [--world] [--replay] [--trace <N>]"
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut path: Option<PathBuf> = None;
    let mut opts = InspectOptions::default();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                usage();
                return;
            }
            "--ops" => opts.show_ops = true,
            "--world" => opts.show_world = true,
            "--replay" => opts.replay = true,
            "--seg" => {
                let Some(val) = args.next() else {
                    eprintln!("error: --seg requires a segment id");
                    std::process::exit(2);
                };
                match val.parse::<u32>() {
                    Ok(id) => opts.segments.push(id),
                    Err(_) => {
                        eprintln!("error: invalid segment id '{val}'");
                        std::process::exit(2);
                    }
                }
            }
            "--trace" => {
                let Some(val) = args.next() else {
                    eprintln!("error: --trace requires a frame count");
                    std::process::exit(2);
                };
                match val.parse::<u64>() {
                    Ok(n) => opts.trace_frames = n,
                    Err(_) => {
                        eprintln!("error: invalid trace frame count '{val}'");
                        std::process::exit(2);
                    }
                }
            }
            other if other.starts_with('-') => {
                eprintln!("error: unknown option '{other}'");
                usage();
                std::process::exit(2);
            }
            other => {
                if path.is_some() {
                    eprintln!("error: unexpected extra path '{other}'");
                    usage();
                    std::process::exit(2);
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    let Some(path) = path else {
        usage();
        std::process::exit(2);
    };

    let snapshot = match Snapshot::read(&path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    };
    match format_report(&snapshot, &opts) {
        Ok(report) => print!("{report}"),
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}
