#!/usr/bin/env python3
"""Collect completed screenshot comparisons and explicit environment gaps."""
import json
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
EVIDENCE = ROOT / "docs/reports/alpha-1.2"


def main():
    result = {
        "baseline_commit": "c54f0c3070ffc2b3370905d790ad4fbe6c7fd7c3",
        "platform": "macOS 26.5.1 / Apple M4 Pro / Metal / Rust 1.98.1",
        "tests": {"baseline": 170, "debug": 174, "release": 174},
        "sizes": {},
        "unverified": [
            "OS-native mouse, keyboard, focus loss/restoration and window-manager exit",
            "OS-native border resize (programmatic resize was captured)",
            "actual DPR 1",
            "non-macOS platforms",
            "GPU timings and isolated synchronization waiting",
        ],
    }
    for suffix, expected in [("final", [1280, 820]), ("min", [850, 600]),
                             ("large", [1600, 1000]), ("resize", None)]:
        reference = f"eframe-{suffix}" if suffix != "resize" else "resize-eframe"
        candidate = f"native-{suffix}" if suffix != "resize" else "resize-native"
        rows = json.loads((EVIDENCE / f"{suffix}-diff/comparison.json").read_text())
        assert len(rows) == (3 if suffix == "resize" else 26)
        assert all(not row["state_differences"] for row in rows)
        sizes = {}
        for host, directory in [("eframe", reference), ("native", candidate)]:
            sizes[host] = {}
            for metadata_path in sorted((EVIDENCE / directory).glob("*.png.json")):
                metadata = json.loads(metadata_path.read_text())
                image_name = metadata_path.name.removesuffix(".json")
                pixels = Image.open(EVIDENCE / directory / image_name).size
                dpr = metadata["pixels_per_point"]
                sizes[host][image_name] = {
                    "physical": list(pixels),
                    "logical": [p / dpr for p in pixels],
                    "dpr": dpr,
                }
        assert sizes["eframe"] == sizes["native"]
        actual = sorted({tuple(s["logical"]) for s in sizes["native"].values()})
        result["sizes"][suffix] = {
            "captures_per_host": len(rows),
            "requested_logical": expected,
            "actual_logical": actual,
            "state_control_coordinate_differences": 0,
            "pure_interior_max_channel_delta": max(
                row["uniform_interior_max_channel_delta"] or 0 for row in rows),
            "font_edge_max_channel_delta": max(row["canvas_max_channel_delta"] for row in rows),
            "sizes": sizes,
        }
        if expected and list(actual[0]) != expected:
            result["unverified"].append(
                f"exact {expected[0]}x{expected[1]} content area: actual {actual[0]}")
    (EVIDENCE / "acceptance.json").write_text(json.dumps(result, indent=2))
    print(json.dumps({k: v for k, v in result.items() if k != "sizes"}, indent=2))
    print(json.dumps({k: {f: v[f] for f in [
        "captures_per_host", "requested_logical", "actual_logical",
        "pure_interior_max_channel_delta", "font_edge_max_channel_delta"]}
        for k, v in result["sizes"].items()}, indent=2))


if __name__ == "__main__":
    main()
