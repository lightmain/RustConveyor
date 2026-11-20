"""Check source/binary identity, complete tables and local evidence links."""
import collections
import json
import re
from run import ROOT, HERE, BUILD, sha
from analyze import rows, OUT, CASES, LIMIT


def main():
    runs = json.loads((HERE / "runs.json").read_text())
    verified = json.loads((HERE / "verification.json").read_text())
    summary = json.loads((HERE / "summary.json").read_text())
    assert sha(BUILD / "direct") == runs["binaries"]["direct"]
    for name, identity in runs["sources"].items():
        assert sha(ROOT / name) == identity, name
    for name, identity in verified["sha256"].items():
        assert sha(ROOT / name) == identity, name
    expected = collections.Counter()
    for case in CASES:
        for row in rows(OUT / f"{case}-direct.csv"):
            if int(row["frame_total_ns"]) > LIMIT:
                expected[(case, row["repeat"], row["attempt"])] += 1
    selected = collections.Counter((row["fixture"], row["repeat"], row["attempt"]) for row in rows(HERE / "over-10ms.csv"))
    assert selected == expected
    assert sum(selected.values()) == summary["totals"]["direct_over_10ms"]
    report = ROOT / "docs/reports/2026-11-21-direct-trajectory-performance.md"
    links = re.findall(r"\]\(([^)]+)\)", report.read_text())
    for link in links:
        if not link.startswith(("https://", "http://")):
            assert (report.parent / link.split("#")[0]).resolve().exists(), link
    gate = (BUILD / "gate-control.log").read_text()
    assert "max_trajectory_intervals=3" in gate
    symbols = (BUILD / "symbols.log").read_text()
    assert "rust_conveyor::trajectory::Curve" in symbols
    for old in ["motion_plan::Span", "motion_plan::Kind", "leaf_probe"]:
        assert old not in symbols, old
    verified.update({"sources_match_measured_binary": True,
                     "selected_over_10ms_complete": True,
                     "local_links_checked": len(links),
                     "gate_three_intervals_passed": True,
                     "no_trajectory_tree_symbols": True,
                     "test_log_sha256": sha(BUILD / "tests-release.log"),
                     "clippy_log_sha256": sha(BUILD / "clippy.log"),
                     "support_scripts_sha256": {p.name: sha(p) for p in sorted(HERE.glob("*.py"))}})
    (HERE / "verification.json").write_text(json.dumps(verified, indent=2) + "\n")
    print(json.dumps({key: value for key, value in verified.items() if key not in ["sha256", "support_scripts_sha256"]}, indent=2))


if __name__ == "__main__":
    main()
