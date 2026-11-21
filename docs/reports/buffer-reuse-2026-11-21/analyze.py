from pathlib import Path
import csv, math, statistics as st, json, re

OUT=Path("/tmp/rust-conveyor-buffer-reuse")
DATA=OUT/"data"
CASES=["cohort","centerline_merges","long_ring","centerline_long_ring","segments_empty","segments_stable"]

def summary(values):
    ordered=sorted(values)
    return dict(n=len(values),mean_ms=st.mean(values)/1e6,
                p99_ms=ordered[math.ceil(.99*len(values))-1]/1e6,max_ms=max(values)/1e6)
results={}
for case in CASES:
    versions={}
    for label in ["before","after"]:
        combined=[]
        repeats={}
        for repeat in [1,2]:
            path=DATA/f"time-r{repeat}-{label}-{case}.csv"
            with path.open() as f:
                rows=list(csv.DictReader(line for line in f if not line.startswith("#")))
            with Path(str(path)+".clocks").open() as f:
                clocks=list(csv.DictReader(f))
            assert len(rows)==len(clocks)==2000
            for row,clock in zip(rows,clocks):
                for k,v in clock.items():
                    row[k]=v
                row["repeat"]=repeat
            repeats[str(repeat)]={field:summary([int(row[field]) for row in rows])
                for field in ["wall_ns","cpu_ns","boundary_plan_ns","loop_total_ns"]}
            combined.extend(rows)
        versions[label]=dict(repeats=repeats,all={field:summary([int(row[field]) for row in combined])
                for field in ["wall_ns","cpu_ns","boundary_plan_ns","loop_total_ns"]},
            by_K={str(k):{field:summary([int(r[field]) for r in combined if int(r["K"])==k])
                  for field in ["wall_ns","cpu_ns","boundary_plan_ns"]}
                  for k in sorted({int(r["K"]) for r in combined})},
            dimensions={k:sorted({int(r[k]) for r in combined}) for k in ["B","I","M","J","Q","K"]},
            scratch_bytes=dict(mean=st.mean(int(r["scratch_bytes"]) for r in combined),
                               max=max(int(r["scratch_bytes"]) for r in combined)),
            max_frame={name:int(max(combined,key=lambda r:int(r["wall_ns"]))[name])
                       for name in ["repeat","attempt","K","wall_ns","cpu_ns"]},
            cache_bytes=sorted({int(r["cache_bytes"]) for r in combined}))
    # Public work and counters remain identical at every corresponding tick.
    for repeat in [1,2]:
        def load(label):
            with (DATA/f"time-r{repeat}-{label}-{case}.csv").open() as f:
                return list(csv.DictReader(line for line in f if not line.startswith("#")))
        a,b=load("before"),load("after")
        skip={k for k in a[0] if k.endswith("_ns")}|{"scratch_bytes","cache_bytes"}
        for tick,(x,y) in enumerate(zip(a,b)):
            assert {k:v for k,v in x.items() if k not in skip}=={k:v for k,v in y.items() if k not in skip}, (case,repeat,tick)
    results[case]=versions

alloc={}
for case in CASES:
    versions={}
    for label in ["before","after"]:
        rows=[]
        for line in (DATA/f"alloc-{label}-{case}.txt").read_text().splitlines()[1:]:
            tick,counts,k,work=line.split("|",3)
            values=json.loads(counts)
            rows.append(dict(tick=int(tick),K=int(k),alloc_calls=values[0],alloc_bytes=values[1],
                             dealloc_calls=values[2],dealloc_bytes=values[3],realloc_calls=values[4],
                             total_alloc_calls=values[0]+values[4],
                             work=dict(re.findall(r"(\w+): (\d+)",work))))
        assert len(rows)==400
        versions[label]=dict(cold=rows[0],
            counted_net_bytes_after_400=sum(r["alloc_bytes"]-r["dealloc_bytes"] for r in rows),
            by_K={str(k):{name:st.mean([r[name] for r in rows[1:] if r["K"]==k])
            for name in ["alloc_calls","alloc_bytes","dealloc_calls","dealloc_bytes","realloc_calls","total_alloc_calls"]}
            for k in sorted({r["K"] for r in rows[1:]})},
            late_by_K={str(k):{name:st.mean([r[name] for r in rows if r["tick"]>=200 and r["K"]==k])
            for name in ["alloc_calls","realloc_calls"]}
            for k in sorted({r["K"] for r in rows if r["tick"]>=200})})
    alloc[case]=versions
(OUT/"analysis.json").write_text(json.dumps(dict(timing=results,allocations=alloc,
    checks=json.loads((OUT/"checks.json").read_text())),indent=2))
for case in CASES:
    a,b=[results[case][v]["all"]["wall_ns"] for v in ["before","after"]]
    print(case, "wall (mean/P99/max ms):",
          "/".join(f'{a[k]:.4f}' for k in ["mean_ms","p99_ms","max_ms"]), "->",
          "/".join(f'{b[k]:.4f}' for k in ["mean_ms","p99_ms","max_ms"]),
          f'mean change {(b["mean_ms"]/a["mean_ms"]-1)*100:+.1f}%')
    print("allocator by K:",json.dumps({v:alloc[case][v]["by_K"] for v in ["before","after"]}))
print("Cohort per-K timing:",json.dumps({v:results["cohort"][v]["by_K"] for v in ["before","after"]}))
