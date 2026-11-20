"""Separate untimed exact public state / reservation checkpoint comparison."""
import json
import subprocess
from run import ROOT, HERE, BUILD, sha

CASES = ["gate", "cohort", "segments_empty", "empty_ring", "segments_stable", "long_chain", "long_ring"]


def main():
    metadata = {
        "selection": [0, 7, 60, 127, 1023, 3119, 9999],
        "also_last": True,
        "timed": False,
        "comparison": "exact bytes: ordered public item/segment/position-f64-bits, reservations, diagnostics",
        "checkpoint_count": 0, "cases": [],
        "sources": {"examples/trajectory_direct_check.rs": sha(ROOT / "examples/trajectory_direct_check.rs")},
        "binaries": {}, "tree_sources": {},
    }
    for source in sorted((BUILD / "tree-reference/src").glob("*.rs")):
        metadata["tree_sources"][source.name] = sha(source)
    historical = json.loads((ROOT / "docs/reports/performance-leaves-2026-11-21/runs.json").read_text())
    for name, identity in metadata["tree_sources"].items():
        assert historical["sources"][f"src/{name}"] == identity, name
    metadata["tree_sources_match_pre_change_identity"] = True
    for case in CASES:
        paths = []
        for mode in ["tree", "direct"]:
            binary = BUILD / ("tree-target" if mode == "tree" else "target") / "release/examples/trajectory_direct_check"
            metadata["binaries"][mode] = sha(binary)
            path = BUILD / f"{case}-{mode}-checkpoints.bin"
            paths.append(path)
            print(f"CHECK {case} {mode}", flush=True)
            with (BUILD / f"{case}-{mode}-checkpoints.log").open("w") as stream:
                subprocess.run([str(binary), case, str(path)], cwd=ROOT,
                               stdout=stream, stderr=subprocess.STDOUT, check=True)
        hashes = list(map(sha, paths))
        equal = paths[0].stat().st_size == paths[1].stat().st_size and hashes[0] == hashes[1]
        # Verify bytes directly as well as their SHA.
        with paths[0].open("rb") as old, paths[1].open("rb") as new:
            while True:
                a, b = old.read(1024 * 1024), new.read(1024 * 1024)
                assert a == b, case
                if not a:
                    break
        assert equal, case
        count = 5 if case in ["gate", "cohort"] else 7
        metadata["checkpoint_count"] += count
        metadata["cases"].append({"case": case, "equal": equal, "checkpoints": count,
                                  "bytes": paths[0].stat().st_size, "sha256": hashes[0],
                                  "tree_file": str(paths[0]), "direct_file": str(paths[1])})
        (HERE / "checkpoints.json").write_text(json.dumps(metadata, ensure_ascii=False, indent=2) + "\n")
        print(f"EQUAL {case} bytes={paths[0].stat().st_size}", flush=True)


if __name__ == "__main__":
    main()
