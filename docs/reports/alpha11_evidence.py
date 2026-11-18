"""Capture source/binary identity and macOS time -l evidence after measurement."""
import hashlib
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(__file__).resolve().parent
SUITES = ("scaling", "edits", "mixed", "junction", "rollback", "diagnostics", "rings", "topology")


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while block := stream.read(1024 * 1024):
            digest.update(block)
    return digest.hexdigest()


def main():
    source_paths = [ROOT / name for name in ("Cargo.toml", "Cargo.lock", "viewer/Cargo.toml")]
    source_paths += sorted((ROOT / "src").rglob("*.rs"))
    source_paths += sorted((ROOT / "tests").rglob("*.rs"))
    source_paths += sorted((ROOT / "viewer/src").rglob("*.rs"))
    manifest = [f"{sha256(path)}  {path.relative_to(ROOT)}" for path in source_paths]
    (OUT / "alpha-1.1-source-sha256.txt").write_text("\n".join(manifest) + "\n")
    source_revision = subprocess.check_output(
        ["git", "log", "-1", "--format=%H", "--", "Cargo.toml", "Cargo.lock", "src", "tests", "viewer"],
        cwd=ROOT, text=True,
    ).strip()
    binary_hashes = {
        name: sha256(ROOT / "target/release" / name)
        for name in ("rust_conveyor", "conveyor_viewer")
    }
    runtimes = []
    rows = [
        "# alpha-1.1 进程运行证据", "",
        "macOS time -l：时间单位秒，maximum resident set size按字节转换为MiB。",
        "包含初始化、预热、校验、CSV输出及最终析构；不等于单帧热路径耗时。",
        "",
        "| Suite | real | user | sys | 最大RSS MiB | CSV MiB |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
    ]
    for suite in SUITES:
        path = OUT / f"alpha-1.1-{suite}-runtime.log"
        text = path.read_text()
        times = re.search(r"([\d.]+)\s+real\s+([\d.]+)\s+user\s+([\d.]+)\s+sys", text)
        rss = re.search(r"(\d+)\s+maximum resident set size", text)
        assert times and rss, f"incomplete time -l log: {path}"
        entry = {
            "suite": suite, "real_seconds": float(times[1]),
            "user_seconds": float(times[2]), "system_seconds": float(times[3]),
            "maximum_rss_bytes": int(rss[1]),
            "csv_bytes": (ROOT / "results" / f"alpha11-{suite}.csv").stat().st_size,
        }
        runtimes.append(entry)
        rows.append(
            f"| {suite} | {entry['real_seconds']:.2f} | {entry['user_seconds']:.2f} | "
            f"{entry['system_seconds']:.2f} | {entry['maximum_rss_bytes']/1048576:.2f} | "
            f"{entry['csv_bytes']/1048576:.2f} |"
        )
    metadata = {"source_revision": source_revision, "binary_sha256": binary_hashes,
                "runtimes": runtimes}
    (OUT / "alpha-1.1-runtime-summary.json").write_text(json.dumps(metadata, indent=2) + "\n")
    (OUT / "alpha-1.1-runtime-summary.md").write_text("\n".join(rows) + "\n")
    print(json.dumps(metadata, indent=2))


if __name__ == "__main__":
    main()
