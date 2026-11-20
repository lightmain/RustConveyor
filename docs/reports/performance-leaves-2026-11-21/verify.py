"""Check counts, source identity, reported percentages, tests and local links."""
import hashlib
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    data = json.loads((HERE / "summary.json").read_text())
    runs = json.loads((HERE / "runs.json").read_text())
    assert len(runs["runs"]) == 14
    assert all(r["exit_code"] == 0 for r in runs["runs"])
    expected = 5 * 10000 + 3100 * 121 + 256
    assert data["paired_frames"] == expected
    assert sum(x["frames"] for x in data["clean_all"].values()) == expected
    for selection in ["clean_all", "clean_over10ms", "historical_over10ms"]:
        for scene, a in data[selection].items():
            assert 0 <= a["frames_with_many"] <= a["frames"]
            assert 0 <= a["frames_without_curves"] <= a["frames"]
            for category in ["outputs", "output_roots", "inputs", "final_references", "final_roots"]:
                h = a[category]
                assert h["nonempty"] == h["one"] + h["two"] + h["many"]
                for bucket in ["one", "two", "many"]:
                    value = h["percent"][bucket]
                    if h["nonempty"]:
                        assert abs(value - h[bucket] * 100 / h["nonempty"]) < 1e-10
                    else:
                        assert value is None
                if not h["many"]:
                    assert h["max_leaves"] <= 2
            if selection != "clean_all":
                assert a["max_frame_ns"] > 10000000
    # The old file's exact overrun membership must be reproduced, not sampled.
    old_expected = {
        "segments_stable": 449, "alpha11_empty_ring": 62,
        "alpha11_long_ring": 30483, "alpha11_long_chain": 281,
        "topology_connect_followup": 1, "topology_unlink_followup": 1,
        "cohort_rollback": 256,
    }
    assert {k: v["frames"] for k, v in data["historical_over10ms"].items()} == old_expected
    extremes = json.loads((HERE / "extremes.json").read_text())
    assert len(extremes["historical"]) == sum(old_expected.values())
    assert len(extremes["clean"]) == sum(x["frames"] for x in data["clean_over10ms"].values())
    for path, digest in runs["sources"].items():
        assert sha(ROOT / path) == digest, path
    symbols = {}
    for mode in ["clean", "trace"]:
        binary = Path("/tmp/rust-conveyor-leaves-20261121") / mode
        assert sha(binary) == runs["binaries"][mode]
        symbols[mode] = sum(
            "leaf_probe" in line for line in
            subprocess.check_output(["nm", str(binary)], text=True).splitlines())
    assert symbols["clean"] == 0 and symbols["trace"] > 0
    test_log = (HERE / "tests-release.log").read_text()
    results = re.findall(r"test result: ok\. (\d+) passed; 0 failed", test_log)
    assert sum(map(int, results)) == 39
    control = json.loads((HERE / "gate-control.json").read_text())
    assert sha(ROOT / control["source"]) == control["source_sha256"]
    assert control["histograms"]["final_roots"]["many"] == 1
    assert control["histograms"]["final_roots"]["max_leaves"] == 3
    report = HERE.parent / "2026-11-21-trajectory-leaf-census.md"
    targets = re.findall(r"\]\(([^)]+)\)", report.read_text())
    for target in targets:
        if target != "performance-leaves-2026-11-21/verification.json":
            assert (report.parent / target.split("#")[0]).exists(), target
    evidence = {
        "paired_frames": expected, "runs": 14, "release_tests_passed": 39,
        "historical_overrun_membership": old_expected,
        "percentages": "verified from integer counts",
        "source_identity": "matches captured hashes",
        "binary_probe_symbols": symbols,
        "separate_legal_control_max_leaves": 3,
        "local_report_links": len(targets),
        "probe_max_leaf_classification": "actual leaf recursion asserts against height on every new root",
        "report_sha256": sha(report),
        "scripts": {p.name: sha(p) for p in HERE.glob("*.py")},
    }
    (HERE / "verification.json").write_text(json.dumps(evidence, ensure_ascii=False, indent=2) + "\n")
    assert all((report.parent / target.split("#")[0]).exists() for target in targets)
    print(json.dumps(evidence, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
