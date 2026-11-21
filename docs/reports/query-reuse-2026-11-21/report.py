from pathlib import Path
import json
import re

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
BASE = Path("/tmp/rust-conveyor-query-reuse")
data = json.loads((BASE / "analysis.json").read_text())
labels = {
    "long_ring": "历史普通长环：8192 段 / 32768 物品",
    "centerline_long_ring": "产品中心线长环：8192 格 / 2 段 / 32768 物品",
    "centerline_merges": "产品中心线汇合：4096 格 / 3072 段 / 1024 汇合点",
    "cohort": "抽象分流再汇合：4096 来源 + 4096 目标",
    "segments_stable": "静止满载：100万格 / 4096 段 / 100万物品",
    "segments_empty": "空段：100万格 / 4096 段",
}
agg = data["aggregate"]
ring = agg["long_ring"]
old = ring["before"]["timing"]["all"]
new = ring["after"]["timing"]["all"]
drop = (1 - new["wall_ns"]["mean_ms"] / old["wall_ns"]["mean_ms"]) * 100
report = f"""# 消除重复查询后的复测（2026-11-21）

先按用户要求提交既有分析与证据：`27bc78cc8a119547c7336797d4ef04afe0083fb1`，未 push。随后修改生产代码并复测。本次优化源码保留为未提交修改。

历史普通长环在正反序各 10000 帧的合计中，整帧墙钟均值从 **{old['wall_ns']['mean_ms']:.3f} ms 降至 {new['wall_ns']['mean_ms']:.3f} ms（减少 {drop:.1f}%）**。规划均值从 {old['boundary_plan_ns']['mean_ms']:.3f} ms 降至 {new['boundary_plan_ns']['mean_ms']:.3f} ms。已合段产品中心线另测，结果见表；不能把普通长环的绝对耗时当作产品中心线耗时。

## 具体改动

1. `planning_cache::Cache::prepare` 每帧按逻辑 ID 顺序生成一次只读 `SegmentView` 数组，候选检查和两种规划器共用。稳态每个对象只查询一次；拓扑重建帧仍额外读取一次以校验并构建端口映射。视图在编辑、`prepare_center_holds` 之后建立，并在应用 motion 之前释放；队列引用和本帧 hold/priority 不跨帧缓存。
2. `Topology::ports` 在拓扑重建时保存每个输入和输出端口对应的 slot，空端口、producer 端口保留 `None`。普通规划的许可、预测、仲裁、finalize、通知，分支规划的候选、替换、handoff、发布均直接读这些 slot。
3. `PlannedObject::slot` 让 motion 阶段调用 `Cache::changed_slot`，省去已知本段 slot 的重复 ID 查询。传输/生产阶段只拿到 ID 时继续使用 `changed(id)`。
4. 分支图第一次构建直接使用本帧视图和当前拓扑，避免再次 prepare 和重复读取所有对象。汇合允许条件读取本帧 hold，保留必要的物品归属查询。

拓扑变化、端口/策略编辑仍沿用原有 invalidate 流程。候选条件、预测次数、区间曲线、预留/仲裁规则、owner 维护和统计扫描未改变。本次没有引入 unsafe；计数探针只存在于 `/tmp` 的独立副本，不进入生产源码或计时二进制。

## 复测方法与环境

- Apple M4 Pro，14 核，48 GiB RAM，macOS 26.5.1（25F80），rustc 1.98.1，release + debuginfo=1；模拟器逐帧运行在单线程。
- baseline 为上述 commit 的完整源码副本；after 为本次源码。两者使用相同临时公共 API 驱动，每次先用独立实例预热 120 帧，再重建同一初态。r1 顺序 before → after，r2 顺序 after → before，进程串行；计时期间没有并行编译、状态导出或计数探针。
- 墙钟和线程 CPU 使用 macOS `clock_gettime_nsec_np(6/16)` 在公开 step 调用外测量；原有阶段计时同步记录。CSV/时钟数据缓冲后输出，导出和 validate 在计时区间之外。
- 全表含首帧的缓存重建与初始化开销。长环、中心线长环和汇合场景每方向 10000 帧；其他样本量在表中。短测 smoke 另存，不合入主表。
- 正反序是对进程先后顺序的反转，不是传送方向变化；这是同机测量，未固定 CPU 核/频率，不保证尾部波动完全可重复。

## 正反序主表

单位 ms；P99 为线性分位数；`>10ms` 使用整帧墙钟。同一行 before/after 样本量相同。

| 场景 | 每版本帧数 | 墙钟均值 前→后 | 均值减少 | 墙钟 P99 前→后 | >10ms 前→后 | 线程 CPU 均值 前→后 | 规划均值 前→后 |
|---|---:|---:|---:|---:|---:|---:|---:|
"""
for name, r in agg.items():
    a = r["before"]["timing"]["all"]
    b = r["after"]["timing"]["all"]
    wall_a, wall_b = a["wall_ns"], b["wall_ns"]
    reduction = (1 - wall_b["mean_ms"] / wall_a["mean_ms"]) * 100
    report += f"| {labels[name]} | {wall_a['n']} | {wall_a['mean_ms']:.6f}→{wall_b['mean_ms']:.6f} | {reduction:.1f}% | {wall_a['p99_ms']:.6f}→{wall_b['p99_ms']:.6f} | {wall_a['over_10ms']}→{wall_b['over_10ms']} | {a['cpu_ns']['mean_ms']:.6f}→{b['cpu_ns']['mean_ms']:.6f} | {a['boundary_plan_ns']['mean_ms']:.6f}→{b['boundary_plan_ns']['mean_ms']:.6f} |\n"

center = agg["centerline_long_ring"]
a = center["before"]["timing"]["all"]["wall_ns"]["mean_ms"] * 1000
b = center["after"]["timing"]["all"]["wall_ns"]["mean_ms"] * 1000
report += f"\n产品中心线长环只有两个逻辑段，其整帧已处于微秒级：{a:.3f}→{b:.3f} µs，绝对只节省 {a-b:.3f} µs。相对百分比容易放大对这项收益的印象，时钟粒度和运行时噪声也相应更显著。汇合负载有数千逻辑段，其结果更能说明重复查询减少后的实际价值。\n"

report += """
## 两个顺序分别看

| 场景 / 顺序 | 墙钟均值 前→后 | 规划均值 前→后 | 线程 CPU 均值 前→后 | 墙钟 P99 前→后 |
|---|---:|---:|---:|---:|
"""
for name, r in data["runs"].items():
    if "-r" not in name:
        continue
    a = r["before"]["timing"]["all"]
    b = r["after"]["timing"]["all"]
    report += f"| {name} | {a['wall_ns']['mean_ms']:.6f}→{b['wall_ns']['mean_ms']:.6f} | {a['boundary_plan_ns']['mean_ms']:.6f}→{b['boundary_plan_ns']['mean_ms']:.6f} | {a['cpu_ns']['mean_ms']:.6f}→{b['cpu_ns']['mean_ms']:.6f} | {a['wall_ns']['p99_ms']:.6f}→{b['wall_ns']['p99_ms']:.6f} |\n"

report += """
## 长环：无交接帧与大量交接帧

| 帧组 | 每版本帧数 | 墙钟均值 前→后 | CPU 均值 前→后 | 规划均值 前→后 | motion 均值 前→后 | commit 均值 前→后 |
|---|---:|---:|---:|---:|---:|---:|
"""
for group in ["K0", "highK"]:
    a = ring["before"]["timing"][group]
    b = ring["after"]["timing"][group]
    report += f"| {group} | {a['wall_ns']['n']} | {a['wall_ns']['mean_ms']:.6f}→{b['wall_ns']['mean_ms']:.6f} | {a['cpu_ns']['mean_ms']:.6f}→{b['cpu_ns']['mean_ms']:.6f} | {a['boundary_plan_ns']['mean_ms']:.6f}→{b['boundary_plan_ns']['mean_ms']:.6f} | {a['motion_ns']['mean_ms']:.6f}→{b['motion_ns']['mean_ms']:.6f} | {a['boundary_commit_ns']['mean_ms']:.6f}→{b['boundary_commit_ns']['mean_ms']:.6f} |\n"

report += """
`K` 是本帧 push+pop 次数；highK 指 `K>4096`。候选检查与物体预测仍按原条件进行；减少的是访问同一对象/拓扑映射的次数。其余扫描和交接成本仍存在，不能由此次均值改善推断已解决所有帧尖峰。

## 独立计数：实际查询次数

每个场景 1000 帧，无诊断捕获。表内为第 2～1000 帧每帧平均；首帧另记录在 JSON。`planner_id_to_slot` 包括普通/分支规划器及分支图中的 map 下标访问；`changed_id_to_slot` 是 `Cache::changed` 的 map 查询。拓扑构建时校验端口的 `.get` 只发生在重建，不计入 planner 列。

| 场景 | SegmentView 前→后 | 规划器 ID→slot 前→后 | changed ID→slot 前→后 |
|---|---:|---:|---:|
"""
for name, r in data["query_counts"].items():
    a = r["before"]["later_frames"]
    b = r["after"]["later_frames"]
    report += f"| {labels[name]} | {a['segment_view']:.3f}→{b['segment_view']:.3f} | {a['planner_id_to_slot']:.3f}→{b['planner_id_to_slot']:.3f} | {a['changed_id_to_slot']:.3f}→{b['changed_id_to_slot']:.3f} |\n"

report += """
## 内存代价

`SegmentView` 数组占每段 192 B，端口 slot 数组占每段 96 B。8192 段的两项合计新增 2.25 MiB；分支 Candidate 也增加一个目标 slot。以下 scratch/cache 是项目原有载荷/容量口径，并非完整堆占用；RSS 是进程级峰值，包含实例构造、预热、缓冲、allocator 和 validate。

| 场景 / r1 | scratch MiB 前→后 | cache MiB 前→后 | 峰值 RSS MiB 前→后 |
|---|---:|---:|---:|
"""
for name in labels:
    key = name + "-r1"
    if key not in data["runs"]:
        continue
    r = data["runs"][key]
    a, b = r["memory_fields"]["before"], r["memory_fields"]["after"]
    rss_a = r["before"]["peak_rss_bytes"][0]
    rss_b = r["after"]["peak_rss_bytes"][0]
    report += f"| {labels[name]} | {a['scratch_bytes']/2**20:.4f}→{b['scratch_bytes']/2**20:.4f} | {a['cache_bytes']/2**20:.4f}→{b['cache_bytes']/2**20:.4f} | {rss_a/2**20:.3f}→{rss_b/2**20:.3f} |\n"

test_log = (BASE / "tests-final.log").read_text()
tests = sum(map(int, re.findall(r"test result: ok\. (\d+) passed", test_log)))
timed = sum(r["before"]["timing"]["all"]["wall_ns"]["n"] for r in data["runs"].values())
report += f"""
## 行为一致性与必要验证

- release workspace 测试 **{tests} passed**；workspace/all-targets release Clippy `-D warnings` 和 fmt check 通过。原有随机逐物品 reference、候选缓存与完全重建对照、汇合 hold/优先级、编辑失效与失败停止测试均在本次完整执行。
- {timed} 对计时帧（含 smoke）的全部 {len(next(iter(data['runs'].values()))['semantic_columns'])} 个非计时/非内存 CSV 字段一致，包括 B/I/M/J/Q/K、物品累计计数、queue 工作量、预测/候选/通知/预留和轨迹工作量。
- 另有下表的每帧完整公共状态指纹对照：逐物品 gap/owner/position 的 f64 bits、centerline grid point bits、拓扑端口、keys、priorities、holds、quota、reservations 与 diagnostics；每帧 validate。不是只采样物品。指纹为同编译器的 64-bit DefaultHasher，仍有理论哈希碰撞可能；未声明已比较所有内部私有浮点补偿位。

| 独立对照 | 帧数/故障数 | 结果 |
|---|---:|---|
"""
for name, r in data["verification"].items():
    report += f"| {name} | {r.get('frames', r.get('faults'))} | 完全一致 |\n"
report += """

中心线动态对照覆盖运动后优先级修改、入口方向重排、consumer 臂删除/恢复、producer 源关闭/恢复。候选动态对照覆盖终端开关、环断开/重连和零速。故障对照确保 AfterEdit/Seed/Request/Reservation/Plan/Motion/Commit/FinalCheck 条件实际触发，验证原错误及停止行为；既有测试另覆盖编辑与故障的组合。

一次最初的临时 failure 驱动错误地要求无环、当前无 request/reservation 的第 300 帧触发所有条件型故障，baseline 就返回成功帧，因而驱动断言失败。这是夹具前提错误。改成包含实际环和汇合、逐帧等待所选故障条件后，两版 8 项全部一致；首个失败的完整日志保留。

## 证据与复现

目录：[query-reuse-2026-11-21](query-reuse-2026-11-21/)。

- `analysis.json`：所有主测/短测的均值、P99、最大值、超 10ms、线程 CPU、查询计数、内存和状态指纹。
- `time-*.csv.gz` / `.clocks.gz`：干净计时原始逐帧数据；`count-*.csv.gz`：独立探针计数，整理为含 tick 与四项计数的标准 CSV，原始数组记录另存为 `.counts.gz`；`check-*.states.gz`：每帧公共状态指纹和 Debug 状态行；`failure-*-repaired-*.states.gz`：实际触发的故障对照。临时驱动输出的检查文件原名为 `.csv`，归档改名为 `.states`，映射记录在 manifest。
- `runs-*.json` 和完整 `.log`：命令、版本顺序、时间、退出码、RSS；`optimization.patch` 与 `sources/before|after`：改动及两版相关源码。
- `prepare.py`、`build.py`、`query_retest.rs`、`run.py`、`count_queries.py`、`analyze.py`：可审阅的生成与分析过程。临时基线取自已提交版本，原有 fixture 不改物理参数。
- `manifest.json`：源码/驱动/二进制/原始和压缩证据 SHA-256；`verify_archive.py` 校验归档哈希与对照结果。

改动后的源码不含查询探针，未继续改动候选算法、物品队列、中心线合段或单线程调度。本次结果不用于重新排名其他游戏的单线程性能。
"""
(ROOT / "docs/reports/2026-11-21-query-reuse-retest.md").write_text(report)
print("Wrote query reuse retest report.")
