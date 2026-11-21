from pathlib import Path
import gzip
import hashlib
import json
import shutil
import subprocess

ROOT=Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT=Path("/tmp/rust-conveyor-cohort-tail")
DEST=ROOT/"docs/reports/cohort-tail-2026-11-21"
DEST.mkdir(exist_ok=False)
hashes=json.loads((OUT/"source-hashes.json").read_text())
assert all(hashlib.sha256((ROOT/p).read_bytes()).hexdigest()==h for p,h in hashes.items())
copies=["analyze_old.py","prepare.py","run.py","analyze_new.py","prepare_extra.py",
        "run_extra.py","refine_alloc.py","analyze_extra.py","archive.py",
        "old-analysis.json","new-analysis.json","extra-analysis.json","source-hashes.json",
        "fields.json","runs.json","alloc-run.json","public-phases.csv",
        "analysis-new.log","analysis-old.log","analysis-extra.log","analysis-extra-refined.log"]
for p in copies:
    shutil.copy2(OUT/p,DEST/p)
for path in sorted(OUT.glob("*.log")):
    if path.name.startswith(("build-","time-","check-","alloc-","public-")):
        shutil.copy2(path,DEST/path.name)
shutil.copy2(OUT/"clean/examples/query_retest.rs",DEST/"query_retest.rs")
shutil.copy2(OUT/"clean/examples/cohort_phases.rs",DEST/"cohort_phases.rs")
for label in ["clean","probe","alloc"]:
    paths=[OUT/label/"src"/f for f in ["branch_plan.rs","motion_plan.rs","simulation.rs","metrics.rs"]]
    paths += [OUT/label/"examples/query_retest.rs"]
    data={str(p.relative_to(OUT/label)):hashlib.sha256(p.read_bytes()).hexdigest() for p in paths}
    (DEST/f"{label}-sources.json").write_text(json.dumps(data,indent=2))
for name,left,right,paths in [
    ("instrumentation.patch","clean","probe",["src/branch_plan.rs","src/motion_plan.rs","src/simulation.rs"]),
    ("allocation-instrumentation.patch","probe","alloc",["src/branch_plan.rs","src/motion_plan.rs",
                                                       "src/metrics.rs","examples/query_retest.rs"])]:
    text=[]
    for path in paths:
        diff=subprocess.run(["diff","-u",str(OUT/left/path),str(OUT/right/path)],
                            capture_output=True,text=True)
        assert diff.returncode in [0,1]
        text.append(diff.stdout.replace(str(OUT/left)+"/","a/")
                               .replace(str(OUT/right)+"/","b/"))
    (DEST/name).write_text("".join(text))
mapping={}
raw=[]
for prefix in ["time-","alloc-observation.csv","alloc-refined.csv","check-"]:
    for path in OUT.iterdir():
        if path.is_file() and path.name.startswith(prefix) and (
            ".csv" in path.name or path.suffix==".states"):
            raw.append(path)
for path in sorted(set(raw)):
    target=DEST/(path.name+".gz")
    with path.open("rb") as inp,target.open("wb") as raw_out:
        with gzip.GzipFile(fileobj=raw_out,mode="wb",mtime=0) as zipped:
            shutil.copyfileobj(inp,zipped)
    assert gzip.open(target,"rb").read()==path.read_bytes()
    mapping[target.name]=dict(raw_sha256=hashlib.sha256(path.read_bytes()).hexdigest(),
                             raw_bytes=path.stat().st_size)
external={}
for repeat in [1,2]:
    for suffix in [".csv.gz",".csv.clocks.gz"]:
        path=ROOT/f"docs/reports/query-reuse-2026-11-21/time-cohort-r{repeat}-after{suffix}"
        external[str(path.relative_to(ROOT))]=hashlib.sha256(path.read_bytes()).hexdigest()
(DEST/"README.md").write_text("""# 分流再汇合尾部实验的复现

结论见父目录的2026-11-21-cohort-tail.md。

源码起点是commit 27bc78cc8a119547c7336797d4ef04afe0083fb1加上一份报告目录
query-reuse-2026-11-21/optimization.patch。source-hashes.json记录59个输入文件，
其中5个after源码快照已在上一份归档的sources/after中保存。

生成脚本显式使用/Users/bytedance/home/Develop/PlayGround/RustConveyor作为源码根目录，
使用/tmp/rust-conveyor-cohort-tail作为临时实验目录。其他机器需修改这两个路径。
prepare.py会校验源码哈希，建立clean/probe副本、加入同一缓冲驱动并编译；
run.py串行执行四次1000帧计时和两次1000帧状态检查。
prepare_extra.py、run_extra.py、refine_alloc.py分别构造并细分独立allocator观察。
analyze_old.py、analyze_new.py、analyze_extra.py执行分组和等价性检查。

分析脚本的HTTP POST仅发生在数据计算结束后，用于当次临时证据采集，不在计时区间。
离线复核可删去分析脚本末尾POST部分；统计JSON生成和断言在POST之前完成。

instrumentation.patch针对干净源码；allocation-instrumentation.patch针对probe源码。
query_retest.rs和cohort_phases.rs保留实际使用的公共API驱动。
所有阶段时间属于计时探针；allocator观察CSV的时间不得用来报告干净性能。
public-phases.csv的数据来自35个step开始前的时刻，每类4096队列均按头部bits精确分组。
一次输出的CSV表头因父进程缓冲出现在末尾，归档时移动到第一行；
run_extra.py已加入flush保证复现时表头在前。其余数据未改变。

manifest.json记录每个正式证据文件的SHA-256、压缩前SHA-256和外部旧数据SHA-256。
源码副本、二进制、collector、环境文件和临时调试日志在完成后清理。
""")
files={str(p.relative_to(DEST)):dict(sha256=hashlib.sha256(p.read_bytes()).hexdigest(),
                                     bytes=p.stat().st_size) for p in DEST.rglob("*") if p.is_file()}
manifest=dict(head=subprocess.check_output(["git","rev-parse","HEAD"],cwd=ROOT,text=True).strip(),
              source_files_verified=len(hashes),files=files,compressed=mapping,external=external,
              scope="analysis only; production source unchanged",
              clean_timed_frames=2000,probe_timed_frames=2000,
              checked_public_state_frames=1000,allocator_observation_frames=400)
(DEST/"manifest.json").write_text(json.dumps(manifest,indent=2))
for name,info in files.items():
    assert hashlib.sha256((DEST/name).read_bytes()).hexdigest()==info["sha256"]
assert all(hashlib.sha256((ROOT/p).read_bytes()).hexdigest()==h for p,h in hashes.items())
print(json.dumps(dict(files=len(files),source_files_verified=len(hashes),
                      compressed_files=len(mapping),archive=str(DEST)),indent=2))
