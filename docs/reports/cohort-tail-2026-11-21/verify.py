from pathlib import Path
import csv
import gzip
import hashlib
import json
import re

D=Path(__file__).resolve().parent
ROOT=D.parents[2]
m=json.loads((D/"manifest.json").read_text())
for name,info in m["files"].items():
    assert hashlib.sha256((D/name).read_bytes()).hexdigest()==info["sha256"],name
for name,info in m["compressed"].items():
    raw=gzip.open(D/name,"rb").read()
    assert len(raw)==info["raw_bytes"],name
    assert hashlib.sha256(raw).hexdigest()==info["raw_sha256"],name
for name,h in m["external"].items():
    assert hashlib.sha256((ROOT/name).read_bytes()).hexdigest()==h,name
sources=json.loads((D/"source-hashes.json").read_text())
assert len(sources)==m["source_files_verified"]==59
for name,h in sources.items():
    assert hashlib.sha256((ROOT/name).read_bytes()).hexdigest()==h,name
def work(path):
    return [{k:int(v) for k,v in re.findall(r"(\w+): (\d+)",l)}
            for l in gzip.open(path,"rt")]
baseline=work(D/"time-clean-r1.csv.work.gz")
assert len(baseline)==1000
for label in ["clean","probe"]:
    for repeat in [1,2]:
        rows=work(D/f"time-{label}-r{repeat}.csv.work.gz")
        assert len(rows)==1000
        assert all(all(a[k]==b[k] for k in a) for a,b in zip(baseline,rows))
        with gzip.open(D/f"time-{label}-r{repeat}.csv.gz","rt") as f:
            data=list(csv.DictReader(l for l in f if not l.startswith("#")))
        assert len(data)==1000 and all(r["success"]=="true" for r in data)
allocation=work(D/"alloc-refined.csv.work.gz")
assert len(allocation)==400
assert all(all(a[k]==b[k] for k in a) for a,b in zip(baseline,allocation))
state=[gzip.open(D/f"check-{label}.states.gz","rt").read().splitlines()[1:]
       for label in ["clean","probe"]]
assert len(state[0])==len(state[1])==1000
assert all(a.split(",")[:2]==b.split(",")[:2] for a,b in zip(*state))
with (D/"public-phases.csv").open() as f:
    phases=list(csv.DictReader(f))
assert len(phases)==70
assert all(r["count"]=="4096" for r in phases)
print("PASS: archive hashes, 59 input files, 4000 timing rows, "
      "400 allocator rows, 1000 public state pairs, 35 synchronized observations.")
