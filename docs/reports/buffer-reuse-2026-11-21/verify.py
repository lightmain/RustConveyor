from pathlib import Path
import hashlib, json, gzip, tarfile, csv, io, re, math, statistics, difflib

ROOT=Path(__file__).resolve().parent
sha=lambda b:hashlib.sha256(b).hexdigest()
manifest=json.loads((ROOT/"manifest.json").read_text())
for name,record in manifest["files"].items():
    raw=(ROOT/name).read_bytes()
    assert sha(raw)==record["sha256"],name
    if "raw_sha256" in record:
        assert sha(gzip.decompress(raw))==record["raw_sha256"],name
compiled=json.loads((ROOT/"compiled-manifests.json").read_text())
for inputs in compiled.values():
    for record in inputs.values():
        assert sha(record["content"].encode())==record["sha256"]
sources={}
for label in ["before","after"]:
    hashes=json.loads((ROOT/f"{label}-sources.json").read_text())
    sources[label]={}
    with tarfile.open(ROOT/f"sources-{label}.tar.gz") as tar:
        assert set(tar.getnames())==set(hashes)
        for name,digest in hashes.items():
            content=tar.extractfile(name).read()
            assert sha(content)==digest,(label,name)
            sources[label][name]=content.decode()
before,after=[sources[label] for label in ["before","after"]]
patch=[]
for name in sorted(set(before)|set(after)):
    if before.get(name)==after.get(name):
        continue
    patch.extend(difflib.unified_diff(before.get(name,"").splitlines(True),
                                    after.get(name,"").splitlines(True),
                  fromfile=f"a/{name}" if name in before else "/dev/null",
                  tofile=f"b/{name}" if name in after else "/dev/null"))
assert "".join(patch)==(ROOT/"implementation.patch").read_text()
def text(name):
    return gzip.decompress((ROOT/(name+".gz")).read_bytes()).decode()
checks=json.loads((ROOT/"checks.json").read_text())
for check in checks:
    if "case" not in check:
        continue
    a,b=[text(f'check-{label}-{check["case"]}.states').splitlines()[1:]
         for label in ["before","after"]]
    assert len(a)==len(b)==check["frames"]
    for left,right in zip(a,b):
        la,lw=left.split(",PlanningWork {",1)
        ra,rw=right.split(",PlanningWork {",1)
        assert la==ra
        def norm(s):
            return {k:v for k,v in re.findall(r"(\w+): (\d+)",s)
                    if k not in ["scratch_bytes","cache_bytes"]}
        assert norm(lw)==norm(rw)
assert text("failure-before.txt")==text("failure-after.txt")
analysis=json.loads((ROOT/"analysis.json").read_text())
def check_summary(values,stats):
    assert len(values)==stats["n"]
    assert abs(stats["mean_ms"]-statistics.mean(values)/1e6)<1e-12
    assert stats["max_ms"]==max(values)/1e6
    assert stats["p99_ms"]==sorted(values)[math.ceil(.99*len(values))-1]/1e6
fields=["wall_ns","cpu_ns","boundary_plan_ns","loop_total_ns"]
for case,versions in analysis["timing"].items():
    paired={}
    for label,result in versions.items():
        combined=[]
        for repeat in [1,2]:
            rows=list(csv.DictReader(line for line in
                      text(f"time-r{repeat}-{label}-{case}.csv").splitlines()
                      if not line.startswith("#")))
            clocks=list(csv.DictReader(io.StringIO(text(f"time-r{repeat}-{label}-{case}.csv.clocks"))))
            assert len(rows)==len(clocks)==2000
            paired[label,repeat]=rows
            for row,clock in zip(rows,clocks):
                row.update(clock)
                row["repeat"]=str(repeat)
            for field in fields:
                check_summary([int(row[field]) for row in rows],
                              result["repeats"][str(repeat)][field])
            combined.extend(rows)
        for field in fields:
            check_summary([int(row[field]) for row in combined],result["all"][field])
        largest=max(combined,key=lambda r:int(r["wall_ns"]))
        assert all(int(largest[k])==v for k,v in result["max_frame"].items())
        for k,stats in result["by_K"].items():
            for field in ["wall_ns","cpu_ns","boundary_plan_ns"]:
                check_summary([int(row[field]) for row in combined if row["K"]==k],stats[field])
    for repeat in [1,2]:
        before,after=[paired[label,repeat] for label in ["before","after"]]
        skip={key for key in before[0] if key.endswith("_ns")}|{"scratch_bytes","cache_bytes"}
        for left,right in zip(before,after):
            assert {k:v for k,v in left.items() if k not in skip}=={
                    k:v for k,v in right.items() if k not in skip},(case,repeat)
for case,versions in analysis["allocations"].items():
    for label,result in versions.items():
        rows=[]
        for line in text(f"alloc-{label}-{case}.txt").splitlines()[1:]:
            tick,counts,k,work=line.split("|",3)
            v=json.loads(counts)
            rows.append(dict(tick=int(tick),K=int(k),alloc_calls=v[0],alloc_bytes=v[1],
                             dealloc_calls=v[2],dealloc_bytes=v[3],realloc_calls=v[4],
                             total_alloc_calls=v[0]+v[4]))
        assert len(rows)==400
        assert sum(r["alloc_bytes"]-r["dealloc_bytes"] for r in rows)==result["counted_net_bytes_after_400"]
        for k,stats in result["by_K"].items():
            group=[r for r in rows[1:] if r["K"]==int(k)]
            for name,value in stats.items():
                assert abs(value-statistics.mean(r[name] for r in group))<1e-9
        for k,stats in result["late_by_K"].items():
            group=[r for r in rows if r["tick"]>=200 and r["K"]==int(k)]
            for name,value in stats.items():
                assert abs(value-statistics.mean(r[name] for r in group))<1e-9
print(f"Verified {len(manifest['files'])} archived file hashes, source snapshots, "
      f"{sum(c.get('frames',0) for c in checks)} exact replay frames, eight fault cases, "
      "all paired Recorder fields, timing summaries, and allocation groups.")
