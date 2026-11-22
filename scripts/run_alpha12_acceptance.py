#!/usr/bin/env python3
"""Run release frontends serially and retain complete logs and evidence."""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EVIDENCE = ROOT / "docs/reports/alpha-1.2"


def run(name, binary, args, marker, timed=False):
    command = [str(ROOT / "target/release" / binary), *map(str, args)]
    if timed:
        command = ["/usr/bin/time", "-l", *command]
    log = EVIDENCE / f"{name}.log"
    with log.open("w") as output:
        result = subprocess.run(command, cwd=ROOT, stdout=output, stderr=subprocess.STDOUT, timeout=240)
    text = log.read_text()
    if result.returncode or marker not in text or "panicked at" in text:
        raise RuntimeError(f"{name} failed; see {log}")
    print(f"PASS {name}", flush=True)


def main():
    if "--profiles-only" in sys.argv:
        profiles()
        return
    for size, suffix in [("1280x820", "final"), ("850x600", "min"), ("1600x1000", "large")]:
        for host, binary in [("eframe", "conveyor_viewer"), ("native", "conveyor_viewer_bevy")]:
            name = f"{host}-{suffix}"
            path = EVIDENCE / name
            path.mkdir(parents=True, exist_ok=True)
            run(name, binary, ["--size", size, "--verify-ui", path], "PASS native grid UI")
            assert len(list(path.glob("*.png.json"))) == 26
    path = EVIDENCE / "painter-final"
    path.mkdir(parents=True, exist_ok=True)
    run("painter-final", "conveyor_viewer_bevy", ["--painter", "--verify-ui", path], "PASS native grid UI")
    for host, binary in [("eframe", "conveyor_viewer"), ("native", "conveyor_viewer_bevy")]:
        path = EVIDENCE / f"resize-{host}"
        path.mkdir(parents=True, exist_ok=True)
        run(path.name, binary, ["--verify-resize", path], "PASS native grid UI")
        assert len(list(path.glob("*.png.json"))) == 3
    for source, target, binary in [
        ("eframe", "native", "conveyor_viewer_bevy"),
        ("native", "eframe", "conveyor_viewer"),
    ]:
        original = max((EVIDENCE / f"{source}-final").glob("snapshot-*.json"), key=lambda p: p.stat().st_mtime_ns)
        path = EVIDENCE / f"load-{source}-to-{target}"
        path.mkdir(parents=True, exist_ok=True)
        run(path.name, binary, ["--load-snapshot", original, "--verify-loaded", path], "PASS native grid UI")
        loaded = json.loads((path / "loaded-start.png.json").read_text())["state"]["state"]
        assert loaded == json.loads(original.read_text())["state"]
        exported = max(path.glob("snapshot-*.json"), key=lambda p: p.stat().st_mtime_ns)
        for replay_binary in ["conveyor_viewer", "conveyor_viewer_bevy"]:
            run(f"{path.name}-{replay_binary}", replay_binary, ["--replay", exported], "PASS replay")
    profiles()
    print("PASS all real-window acceptance, reciprocal snapshots and paired profile states", flush=True)


def profiles():
    for host, binary, extra in [
        ("eframe", "conveyor_viewer", []),
        ("native", "conveyor_viewer_bevy", []),
        ("painter", "conveyor_viewer_bevy", ["--painter"]),
    ]:
        path = EVIDENCE / f"profile-{host}"
        path.mkdir(parents=True, exist_ok=True)
        run(f"profile-{host}", binary, [*extra, "--profile-ui", path], "PASS paired UI profile", timed=True)
        idle_path = EVIDENCE / f"idle-{host}"
        idle_path.mkdir(parents=True, exist_ok=True)
        run(f"idle-{host}", binary, [*extra, "--scene", "9", "--profile-idle", idle_path], "PASS natural idle probe", timed=True)
    a = json.loads((EVIDENCE / "profile-eframe/cases.json").read_text())
    b = json.loads((EVIDENCE / "profile-native/cases.json").read_text())
    assert a == b, "paired profile worlds or viewports differ"
    c = json.loads((EVIDENCE / "profile-painter/cases.json").read_text())
    assert a == c, "Painter profile worlds or viewports differ"
    print("PASS paired profile states and natural idle probes", flush=True)


if __name__ == "__main__":
    main()
