#!/usr/bin/env python3
"""Audit stable baseline pixels and native geometric color masks."""
import json
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
EVIDENCE = ROOT / "docs/reports/alpha-1.2"
COLORS = {
    "belt": [38, 48, 55],
    "source": [57, 46, 79],
    "item": [88, 174, 255],
    "entrance": [255, 170, 67],
    "exit": [110, 234, 142],
    "selection": [96, 220, 193],
}


def rgb(path):
    return np.asarray(Image.open(path).convert("RGB")).astype(np.int16)


def expanded(mask, radius):
    padded = np.pad(mask, radius)
    result = np.zeros_like(mask)
    height, width = mask.shape
    for dy in range(2 * radius + 1):
        for dx in range(2 * radius + 1):
            result |= padded[dy:dy + height, dx:dx + width]
    return result


def interiors(mask):
    padded = np.pad(mask, 1)
    result = np.ones_like(mask)
    height, width = mask.shape
    for dy in range(3):
        for dx in range(3):
            result &= padded[dy:dy + height, dx:dx + width]
    return result


def geometry(reference, candidate):
    result = []
    for metadata_path in sorted((EVIDENCE / reference).glob("*.png.json")):
        name = metadata_path.name.removesuffix(".json")
        metadata = json.loads(metadata_path.read_text())
        dpr = metadata["pixels_per_point"]
        x0, y0, x1, y1 = [round(p * dpr) for p in metadata["canvas"]]
        a = rgb(EVIDENCE / reference / name)[y0:y1, x0:x1]
        b = rgb(EVIDENCE / candidate / name)[y0:y1, x0:x1]
        assert a.shape == b.shape
        masks = {}
        for color_name, color in COLORS.items():
            ma = np.max(np.abs(a - color), axis=2) <= 1
            mb = np.max(np.abs(b - color), axis=2) <= 1
            ia, ib = interiors(ma), interiors(mb)
            masks[color_name] = {
                "reference_pixels": int(ma.sum()),
                "candidate_pixels": int(mb.sum()),
                "reference_interior_pixels": int(ia.sum()),
                "candidate_interior_pixels": int(ib.sum()),
                "unmatched_reference": int((ia & ~expanded(mb, round(dpr))).sum()),
                "unmatched_candidate": int((ib & ~expanded(ma, round(dpr))).sum()),
            }
        result.append({"image": name, "masks": masks, "tolerance_logical_pixels": 1})
    return result


def main():
    # These captures precede real-time waits in the frozen baseline. Later
    # running captures have different clocks and are not pixel equivalents.
    baseline = []
    for name in [f"scene-{i}.png" for i in range(10)] + [
        "merge-selection.png", "merge-priorities.png"
    ]:
        a = rgb(EVIDENCE / "baseline-ui" / name)
        b = rgb(EVIDENCE / "eframe-final" / name)
        metadata = json.loads((EVIDENCE / "eframe-final" / f"{name}.json").read_text())
        x0 = round(metadata["canvas"][0] * metadata["pixels_per_point"])
        # Inspect the upper panel through the construction controls; the
        # statistics/timing section moves with selected queue content.
        panel_end = round(580 * metadata["pixels_per_point"])
        delta = np.abs(a - b)
        panel = delta[:panel_end, :x0]
        yy, xx = np.where(np.any(panel > 0, axis=2))
        bounds = [int(xx.min()), int(yy.min()), int(xx.max()), int(yy.max())] if xx.size else None
        baseline.append({
            "image": name,
            "canvas_max_channel_delta": int(delta[:, x0:].max()),
            "panel_top_height_logical_pixels": 580,
            "panel_top_max_channel_delta": int(panel.max()),
            "panel_top_difference_bounds_physical_pixels": bounds,
        })
    geometries = {
        suffix: geometry(f"eframe-{suffix}", f"native-{suffix}")
        for suffix in ["final", "min", "large"]
    }
    audit = {"baseline_static": baseline, "geometric_color_masks": geometries}
    (EVIDENCE / "visual-audit.json").write_text(json.dumps(audit, indent=2))

    name = "merge-selection.png"
    metadata = json.loads((EVIDENCE / "native-final" / f"{name}.json").read_text())
    origin = np.array(metadata["origin"])
    cell = metadata["cell_size"]
    center = origin + cell * .5
    dpr = metadata["pixels_per_point"]
    crop = tuple(round(p * dpr) for p in [
        center[0] - .55 * cell, center[1] - .55 * cell,
        center[0] + 1.55 * cell, center[1] + .55 * cell,
    ])
    panels = []
    for directory in ["eframe-final", "native-final", "final-diff"]:
        panels.append(Image.open(EVIDENCE / directory / name).convert("RGB")
                      .crop(crop).resize((840, 440), Image.Resampling.NEAREST))
    montage = Image.new("RGB", (840, 3 * 480), "#11171d")
    draw = ImageDraw.Draw(montage)
    for i, (label, panel) in enumerate(zip(
        ["eframe: selected merge / split",
         "Bevy Mesh2d: same markers above items",
         "absolute pixel difference x8"], panels
    )):
        draw.text((15, i * 480 + 10), label, fill="white")
        montage.paste(panel, (0, i * 480 + 40))
    montage.save(EVIDENCE / "marker-detail.png")
    assert all(row["canvas_max_channel_delta"] == 0 for row in baseline)
    # The only upper-panel baseline difference is the scrollbar's hover fade.
    assert all(row["panel_top_max_channel_delta"] == 0 or (
        row["image"] == "merge-priorities.png"
        and row["panel_top_max_channel_delta"] <= 10
        and row["panel_top_difference_bounds_physical_pixels"][::2] == [500, 503]
    ) for row in baseline)
    assert all(mask["unmatched_reference"] == mask["unmatched_candidate"] == 0
               for rows in geometries.values() for row in rows for mask in row["masks"].values())
    print("PASS frozen baseline and geometric masks at 1 logical pixel tolerance")


if __name__ == "__main__":
    main()
