"""Rebuild archived inputs, check them, and optionally repeat serial measurements."""
from pathlib import Path
import argparse, tempfile, tarfile, hashlib, json, subprocess, os

parser=argparse.ArgumentParser()
parser.add_argument("--out", type=Path)
parser.add_argument("--measure", action="store_true")
args=parser.parse_args()
ARCHIVE=Path(__file__).resolve().parent
OUT=args.out.resolve() if args.out else Path(tempfile.mkdtemp(prefix="conveyor-buffer-reproduce-"))
OUT.mkdir(exist_ok=True)
driver=(ARCHIVE/"query_retest.rs").read_bytes()
for label in ["before","after"]:
    base=OUT/label
    base.mkdir(exist_ok=False)
    hashes=json.loads((ARCHIVE/f"{label}-sources.json").read_text())
    with tarfile.open(ARCHIVE/f"sources-{label}.tar.gz") as tar:
        for name,digest in hashes.items():
            data=tar.extractfile(name).read()
            assert hashlib.sha256(data).hexdigest()==digest
            path=base/name
            path.parent.mkdir(parents=True,exist_ok=True)
            path.write_bytes(data)
    manifest=base/"Cargo.toml"
    manifest.write_text(manifest.read_text().split("[workspace]")[0])
    (base/"examples/query_retest.rs").write_bytes(driver)
    (base/"examples/alloc_probe.rs").write_bytes((ARCHIVE/"alloc_probe.rs").read_bytes())
    fixture=(base/"examples/centerline_ring_retest.rs").read_text()
    (base/"examples/query_centerline_fixture.rs").write_text(
        fixture.replace("fn build(case: &str)","pub fn build(case: &str)"))
    for probe in [False,True]:
        kind=label+("-alloc" if probe else "")
        env=dict(os.environ,CARGO_TARGET_DIR=str(OUT/f"target-{kind}"))
        if probe:
            env["RUSTFLAGS"]="--cfg alloc_probe"
        else:
            env.pop("RUSTFLAGS",None)
        with (OUT/f"build-{kind}.log").open("w") as log:
            subprocess.run(["cargo","build","--release","--example","query_retest"],
                           cwd=base,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
for name in ["run_checks.py","run_measurements.py","analyze.py"]:
    script=(ARCHIVE/name).read_text().replace("/tmp/rust-conveyor-buffer-reuse",str(OUT))
    (OUT/name).write_text(script)
subprocess.run(["python3",str(OUT/"run_checks.py")],check=True)
if args.measure:
    subprocess.run(["python3",str(OUT/"run_measurements.py")],check=True)
    subprocess.run(["python3",str(OUT/"analyze.py")],check=True)
print(f"Reproduction complete: {OUT}")
