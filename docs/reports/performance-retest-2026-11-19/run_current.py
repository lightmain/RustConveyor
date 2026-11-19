"""Run supplemental timing serially, with bounded CPU competition and cleanup."""
import argparse
import datetime
import hashlib
import json
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def main():
    p = argparse.ArgumentParser()
    p.add_argument("output", type=Path)
    p.add_argument("binary", type=Path)
    p.add_argument("--pilot", action="store_true")
    args = p.parse_args()
    assert args.output.is_dir() and args.binary.is_file()
    runs = []
    if not args.pilot:
        (args.output / "current-metadata.json").write_text(json.dumps({
            "binary": str(args.binary),
            "binary_sha256": hashlib.sha256(args.binary.read_bytes()).hexdigest(),
            "harness_sha256": hashlib.sha256((Path(__file__).parent / "current_core.rs").read_bytes()).hexdigest(),
            "rustc_flags": ["--edition", "2024", "-C", "opt-level=3", "-C", "debuginfo=1"],
        }, indent=2) + "\n")

    def run(name, subcommand, frames, repeats, extra=(), competition=False):
        output = args.output / f"{name}.csv"
        assert not output.exists(), output
        command = [str(args.binary), subcommand, str(output), str(frames), str(repeats), *extra]
        burners = []
        log = args.output / f"{name}-runtime.log"
        try:
            if competition:
                burners = [subprocess.Popen([str(args.binary), "burn"],
                                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                           for _ in range(20)]
            started = datetime.datetime.now().astimezone().isoformat()
            start = time.monotonic()
            print("BEGIN", name, started, flush=True)
            with log.open("w") as stream:
                result = subprocess.run(["/usr/bin/time", "-l", *command], cwd=ROOT,
                                        stdout=stream, stderr=subprocess.STDOUT)
            runs.append(dict(suite=name, command=command, started=started, elapsed_seconds=time.monotonic()-start,
                             exit_code=result.returncode, csv=str(output), log=str(log),
                             competition_processes=len(burners)))
            (args.output / ("current-pilot-runs.json" if args.pilot else "current-runs.json")).write_text(
                json.dumps(runs, indent=2) + "\n")
            print("END", name, "rc=", result.returncode, flush=True)
            assert result.returncode == 0, runs[-1]
        finally:
            for proc in burners:
                if proc.poll() is None: proc.terminate()
            for proc in burners: proc.wait(timeout=10)

    if args.pilot:
        run("pilot-functional", "functional", 1, 1)
        run("pilot-c1", "c1", 64, 1)
        run("pilot-live-edits", "edits", 2, 1)
        run("pilot-tail", "tail", 64, 1, ("stable", "probe"))
        return
    run("c1-functional", "functional", 1, 1)
    run("c1", "c1", 10000, 5)
    run("live-edits", "edits", 128, 5)
    # Match prior 5 x 10k and 5 x 200k windows on the current unchanged core.
    for name, case, mode, frames, repeats, competition in [
        ("tail-plain-short", "stable", "plain", 10000, 5, False),
        ("tail-plain-extended", "stable", "plain", 200000, 5, False),
        ("tail-probe-short", "stable", "probe", 10000, 5, False),
        ("tail-probe-extended", "stable", "probe", 200000, 5, False),
        ("tail-c1-plain", "merge3_equal", "plain", 200000, 5, False),
        ("tail-c1-probe", "merge3_equal", "probe", 200000, 5, False),
        ("tail-contention", "stable", "probe", 10000, 5, True),
        ("tail-c1-contention", "merge3_equal", "probe", 10000, 5, True),
        ("tail-control", "stable", "control", 10000, 1, False),
        ("tail-post", "stable", "probe", 10000, 5, False),
        ("tail-c1-post", "merge3_equal", "probe", 10000, 5, False),
    ]:
        run(name, "tail", frames, repeats, (case, mode), competition)


if __name__ == "__main__":
    main()
