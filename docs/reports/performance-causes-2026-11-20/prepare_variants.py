import pathlib
import shutil
import subprocess

root = pathlib.Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
tmp = pathlib.Path(__file__).parent
source = (root / "src/simulation.rs").read_text()
summary = """        self.original
            .entry(id)
            .or_insert_with(|| object.active.then(|| ObjectSummary::of(object)));
"""
sync = """        for &id in &plan.objects.iter().map(|p| p.id).collect::<Vec<_>>() {
            self.sync_junction(id, Some(tx))?;
        }
"""
height = """            *self.heights.entry(object.queue.height()).or_default() += 1;
"""
assert source.count(summary) == source.count(sync) == source.count(height) == 1
for name in ("nosummary", "noheight", "nosync", "all"):
    path = tmp / name
    path.mkdir()
    shutil.copytree(root / "src", path / "src")
    # Core has no dependencies; remove viewer workspace membership only.
    (path / "Cargo.toml").write_text((root / "Cargo.toml").read_text().split("[workspace]")[0])
    shutil.copy2(root / "Cargo.lock", path / "Cargo.lock")
    text = source
    if name in ("nosummary", "all"):
        text = text.replace(summary, "")
    if name in ("noheight", "all"):
        text = text.replace(height, "")
        text = text.replace("        self.heights.clear();\n", "")
        text = text.replace("let heights_before = self.heights.clone();", "let heights_before = BTreeMap::new();")
    if name in ("nosync", "all"):
        text = text.replace(sync, "")
    (path / "src/simulation.rs").write_text(text)
    with (tmp / f"{name}-build.log").open("w") as log:
        subprocess.run(["cargo", "build", "--release", "--lib", "--offline",
                        "--manifest-path", str(path / "Cargo.toml"),
                        "--target-dir", str(tmp / f"{name}-target")],
                       stdout=log, stderr=subprocess.STDOUT, check=True)
    print(f"built {name}", flush=True)
libraries = {
    "baseline": tmp / "baseline-target/release/librust_conveyor.rlib",
    "current": root / "target/release/librust_conveyor.rlib",
    **{name: tmp / f"{name}-target/release/librust_conveyor.rlib"
       for name in ("nosummary", "noheight", "nosync", "all")},
}
for name, library in libraries.items():
    assert library.is_file(), library
    with (tmp / f"{name}-probe-build.log").open("w") as log:
        subprocess.run(["rustc", "--edition=2024", "-C", "opt-level=3",
                        "-C", "debuginfo=1", "--extern", f"rust_conveyor={library}",
                        "-L", f"dependency={library.parent / 'deps'}",
                        str(tmp / "cpu_probe.rs"), "-o", str(tmp / f"probe-{name}")],
                       stdout=log, stderr=subprocess.STDOUT, check=True)
    print(f"linked probe {name}", flush=True)
