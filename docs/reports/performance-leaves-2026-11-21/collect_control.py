"""Extract the completed legal junction control's actual probe output."""
import hashlib
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
log = (HERE / "gate-control.log").read_text()
data = {
    "scene": "existing safe-arrival junction fixture; approach, wait, move",
    "population": "separate legal positive control; excluded from extreme-frame percentages",
    "instrumented_frame_ns": int(re.search(r"frame_total_ns=(\d+)", log).group(1)),
    "histograms": {},
    "source": "examples/trajectory_leaf_gate_control.rs",
    "source_sha256": hashlib.sha256(
        (ROOT / "examples/trajectory_leaf_gate_control.rs").read_bytes()).hexdigest(),
    "binary_sha256": hashlib.sha256(
        (ROOT / "target/release/examples/trajectory_leaf_gate_control").read_bytes()).hexdigest(),
}
for category in ["output_roots", "inputs", "final_roots"]:
    match = re.search(rf"{category}=Histogram \{{ ([^}}]+) \}}", log)
    assert match, category
    data["histograms"][category] = {
        key: int(value) for key, value in re.findall(r"(\w+): (\d+)", match.group(1))}
    assert data["histograms"][category]["max_leaves"] == 3
    assert data["histograms"][category]["many"] > 0
(HERE / "gate-control.json").write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
print(json.dumps(data, ensure_ascii=False, indent=2))
