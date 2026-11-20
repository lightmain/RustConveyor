import datetime
import hashlib
import json
import pathlib
import subprocess

tmp = pathlib.Path(__file__).parent
root = pathlib.Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
versions = ["baseline", "current", "nosummary", "noheight", "nosync", "all"]
runs = []
def run(version, case, frames, repeat):
    stem = f"cpu-{version}-{case}-{repeat}"
    binary = tmp / f"probe-{version}"
    command = [str(binary), case, str(frames)]
    started = datetime.datetime.now().astimezone().isoformat()
    with (tmp / f"{stem}.csv").open("w") as out, (tmp / f"{stem}.log").open("w") as err:
        result = subprocess.run(command, stdout=out, stderr=err)
    runs.append(dict(version=version, case=case, frames=frames, repeat=repeat,
                     command=command, started=started, returncode=result.returncode,
                     binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                     csv=f"{stem}.csv", log=f"{stem}.log"))
    (tmp / "cpu-runs.json").write_text(json.dumps(runs, indent=2))
    assert result.returncode == 0, (stem, result.returncode)
    print(f"DONE {stem} frames={frames}", flush=True)
run("current", "ring", 3200, "deep")
for repeat in range(2):
    for case in ("ring", "chain", "empty_ring", "stable", "empty"):
        # Reverse order in round 2; never run measured processes concurrently.
        for version in (versions if repeat == 0 else list(reversed(versions))):
            run(version, case, 512 if case == "ring" else 256, repeat)
source_files = ["src/simulation.rs", "src/item_queue.rs", "src/avl_rope.rs",
                "src/centerline_edit.rs", "src/motion_plan.rs", "src/alpha_bench.rs",
                "src/scenarios.rs", "Cargo.toml", "Cargo.lock"]
identity = {}
for version in versions:
    base = root if version == "current" else tmp / version
    identity[version] = {p: hashlib.sha256((base / p).read_bytes()).hexdigest()
                         for p in source_files if (base / p).is_file()}
(tmp / "cpu-sources.json").write_text(json.dumps(identity, indent=2))
print("ALL PROBES COMPLETE", flush=True)
