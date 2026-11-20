"""Independent delivery checks on identities, counts and reported percentiles."""
import csv
import hashlib
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent


def main():
    runs = json.loads((HERE / "runs.json").read_text())
    manifest = json.loads((HERE / "manifest.json").read_text())
    groups = json.loads((HERE / "summary.json").read_text())
    assert manifest["counts"] == {
        "cohort": 256, "live-edits": 1280, "scaling": 200000,
        "rings": 150000, "topology": 6050000, "centerline-rings": 150000,
    }
    assert sum(g["samples"] for g in groups) == manifest["total_rows"] == 6551536
    selected = [g for g in groups if g.get("baseline")]
    assert len(selected) == 16
    assert all(g["samples"] == g["baseline"]["samples"] for g in selected)
    for path, expected in runs["sources"].items():
        assert hashlib.sha256((ROOT / path).read_bytes()).hexdigest() == expected, path
    for name, expected in runs["binaries"].items():
        path = ROOT / "target/release/examples" / name
        assert hashlib.sha256(path.read_bytes()).hexdigest() == expected, name
    for run in runs["runs"]:
        assert run["exit_code"] == 0
        log = ROOT / run["log"]
        text = log.read_text()
        assert "maximum resident set size" in text
        assert not re.search(r"panicked|Error:|FAILED", text), run["suite"]
    for g in groups:
        assert 0 <= g["over_frame"] <= g["samples"]
        for d in g["distributions"].values():
            assert 0 <= d["p50"] <= d["p95"] <= d["p99"] <= d["max"]
        if "repeat_distributions" in g:
            assert set(g["repeat_distributions"]) == {"0", "1", "2", "3", "4"}
            assert sum(g["over_repeat"].values()) == g["over_frame"]
    with (HERE / "summary.csv").open() as f:
        rows = list(csv.DictReader(f))
    assert len(rows) == len(groups) == 23
    for row, g in zip(rows, groups):
        assert row["case"] == g["case"]
        assert int(row["samples"]) == g["samples"]
        d = g["distributions"]["edit_wall_ns" if g["suite"] == "live-edits" else "frame_total_ns"]
        for name in ("p50", "p95", "p99", "max"):
            assert round(float(row[name + "_ms"]) * 1e6) == d[name]
    report = ROOT / "docs/reports/2026-11-20-tail-performance-retest.md"
    text = report.read_text()
    assert "6,551,536" in text
    assert not re.search(r"\bTODO\b|\bTBD\b|占位", text)
    for link in re.findall(r"\]\(([^)]+)\)", text):
        if not link.startswith(("https://", "http://", "#")):
            assert (report.parent / link.split("#")[0]).exists(), link
    result = {
        "verified": True, "rows": manifest["total_rows"],
        "groups": len(groups), "historical_selected_groups": len(selected),
        "sources_unchanged_since_timing": True,
        "binaries_match": True, "report_links_exist": True,
    }
    (HERE / "verification.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
