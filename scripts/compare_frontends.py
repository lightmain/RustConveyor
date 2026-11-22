#!/usr/bin/env python3
"""Compare frozen real-window captures, excluding only documented dynamics."""
import argparse
import json
from pathlib import Path

import numpy as np
from PIL import Image


def normalized(value):
    if isinstance(value, dict):
        return {
            k: normalized(v)
            for k, v in value.items()
            if k not in {"timing_ns", "created_unix_ms"}
        }
    if isinstance(value, list):
        return [normalized(v) for v in value]
    if isinstance(value, str) and value.startswith("已导出"):
        return value.split("：")[0]
    return value


def differences(a, b, path=""):
    if type(a) is not type(b):
        return [path]
    if isinstance(a, dict):
        if a.keys() != b.keys():
            return [path + ".keys"]
        return sum((differences(a[k], b[k], f"{path}.{k}") for k in a), [])
    if isinstance(a, list):
        if len(a) != len(b):
            return [path + ".length"]
        return sum((differences(x, y, f"{path}[{i}]") for i, (x, y) in enumerate(zip(a, b))), [])
    return [] if a == b else [path]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    results = []
    for reference in sorted(args.reference.glob("*.png.json")):
        candidate = args.candidate / reference.name
        if not candidate.exists():
            raise ValueError(f"Missing {candidate}")
        a = json.loads(reference.read_text())
        b = json.loads(candidate.read_text())
        state_diff = differences(normalized(a), normalized(b))
        image_name = reference.name.removesuffix(".json")
        left = np.array(Image.open(args.reference / image_name).convert("RGB"))
        right = np.array(Image.open(args.candidate / image_name).convert("RGB"))
        if left.shape != right.shape:
            raise ValueError(f"{image_name}: image dimensions differ")
        delta = np.abs(left.astype(np.int16) - right.astype(np.int16))
        # The canvas has no dynamic timings or snapshot filenames.
        dpr = a["pixels_per_point"]
        x0, y0, x1, y1 = [round(x * dpr) for x in a["canvas"]]
        canvas = delta[y0:y1, x0:x1]
        # Check large uniform interiors independently from edge/font metrics.
        flat = np.ones((y1 - y0 - 2, x1 - x0 - 2), dtype=bool)
        lc = left[y0:y1, x0:x1]
        rc = right[y0:y1, x0:x1]
        for dy in range(3):
            for dx in range(3):
                flat &= np.all(lc[dy:dy+flat.shape[0], dx:dx+flat.shape[1]] == lc[1:-1, 1:-1], axis=2)
                flat &= np.all(rc[dy:dy+flat.shape[0], dx:dx+flat.shape[1]] == rc[1:-1, 1:-1], axis=2)
        interior = canvas[1:-1, 1:-1][flat]
        Image.fromarray(np.clip(delta * 8, 0, 255).astype(np.uint8)).save(args.output / image_name)
        results.append({
            "image": image_name,
            "state_differences": state_diff,
            "canvas_exact_fraction": float(np.all(canvas == 0, axis=2).mean()),
            "canvas_max_channel_delta": int(canvas.max()),
            "canvas_mean_channel_delta": float(canvas.mean()),
            "canvas_pixels_delta_over_16": int(np.any(canvas > 16, axis=2).sum()),
            "uniform_interior_max_channel_delta": int(interior.max()) if interior.size else None,
            "uniform_interior_pixels": int(flat.sum()),
        })
    (args.output / "comparison.json").write_text(json.dumps(results, indent=2))
    print(json.dumps(results, indent=2))
    if any(r["state_differences"] for r in results):
        raise SystemExit(1)
    if any((r["uniform_interior_max_channel_delta"] or 0) > 2 for r in results):
        raise SystemExit("Uniform interior color mismatch")


if __name__ == "__main__":
    main()
