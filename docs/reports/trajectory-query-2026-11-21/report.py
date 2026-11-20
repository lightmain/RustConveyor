from pathlib import Path
import difflib
import json

root = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
base = Path("/tmp/rust-conveyor-query-opt-20261121")
evidence = root / "docs/reports/trajectory-query-2026-11-21"
r = json.loads((evidence / "summary.json").read_text())
labels = {
    "long_ring": "长环", "segments_stable": "百万件稳定段", "segments_empty": "百万格空段",
    "empty_ring": "空环", "long_chain": "长链", "topology": "拓扑编辑",
    "cohort": "竞争后提交失败并撤销", "long_ring_reverse": "长环反向顺序复测",
}

def ms(x):
    return f'{x:.3f}'

def mean(scene, variant, stage):
    return r[scene]["all"][variant][stage]["mean_ms"]

def pct(old, new):
    return f'{(new / old - 1) * 100:+.2f}%'

def query_summary(scene, variant):
    counts = {int(k): v for k, v in r[scene]["K0_trajectory_query_counts"][variant].items()}
    if not counts:
        return "无 K=0 帧"
    avg = sum(k*v for k,v in counts.items()) / sum(counts.values())
    return f'均值 {avg:.3f}；范围 {min(counts)}–{max(counts)}；1 次的帧数 {counts.get(1, 0)}'

scene_rows = []
for scene in labels:
    d = r[scene]
    old, new = d["all"]["before"], d["all"]["after"]
    scene_rows.append(
        f'| {labels[scene]} | {d["rows_per_variant"]} | {ms(old["boundary_plan_ns"]["mean_ms"])} → {ms(new["boundary_plan_ns"]["mean_ms"])} | '
        f'{pct(old["boundary_plan_ns"]["mean_ms"], new["boundary_plan_ns"]["mean_ms"])} | '
        f'{ms(old["frame_total_ns"]["mean_ms"])} → {ms(new["frame_total_ns"]["mean_ms"])} | '
        f'{pct(old["frame_total_ns"]["mean_ms"], new["frame_total_ns"]["mean_ms"])} | '
        f'{old["frame_total_ns"]["over_10ms"]} → {new["frame_total_ns"]["over_10ms"]} |'
    )

ring_rows = []
for scene in ["long_ring", "long_ring_reverse"]:
    for group, group_label in [("all", "全部帧"), ("K0", "K=0"), ("own_over_10ms_frames", "各自整帧 >10ms 集合")]:
        for stage, stage_label in [("boundary_plan_ns", "规划"), ("motion_ns", "运动"), ("frame_total_ns", "整帧")]:
            old, new = r[scene][group]["before"][stage], r[scene][group]["after"][stage]
            ring_rows.append(
                f'| {labels[scene]} / {group_label} / {stage_label} | {old["n"]} → {new["n"]} | '
                + " | ".join(f'{ms(old[k])} → {ms(new[k])}' for k in ["mean_ms", "p50_ms", "p90_ms", "p99_ms", "max_ms"]) + ' |'
            )

query_rows = []
for scene in labels:
    w = r[scene]["work"]["trajectory_queries"]
    n = r[scene]["rows_per_variant"]
    query_rows.append(
        f'| {labels[scene]} | {w["before_total"] / n:.3f} → {w["after_total"] / n:.3f} | '
        f'{query_summary(scene, "before")} → {query_summary(scene, "after")} |'
    )

delta_rows = []
for scene in labels:
    for column in ["read_nodes", "read_blocks", "read_items"]:
        d = r[scene]["work"][column]
        n = r[scene]["rows_per_variant"]
        delta_rows.append(f'| {labels[scene]} | `{column}` | {d["before_total"]/n:.3f} → {d["after_total"]/n:.3f} | {d["different_rows"]} |')

long_ring = r["long_ring"]["all"]
reverse = r["long_ring_reverse"]["all"]
plan_old = mean("long_ring", "before", "boundary_plan_ns")
plan_new = mean("long_ring", "after", "boundary_plan_ns")
frame_old = mean("long_ring", "before", "frame_total_ns")
frame_new = mean("long_ring", "after", "frame_total_ns")
count = sum(r[s]["rows_per_variant"] for s in labels)
check_names = ["long_ring", "gate", "cohort"]
manifest = json.loads((evidence / "manifest.json").read_text())
for scene in check_names:
    assert manifest["checks"][f"check-{scene}-before.states"] == manifest["checks"][f"check-{scene}-after.states"]
check_rows = [f'| {labels.get(scene, "延迟闸门")} | `{manifest["checks"][f"check-{scene}-before.states"]}` |' for scene in check_names]
over_rows = []
for scene in labels:
    d = r[scene]["overrun_details"]["after"]
    over_rows.append(f'| {labels[scene]} | {json.dumps(d["dominant_stage"], ensure_ascii=False)} | {json.dumps(d["K"], ensure_ascii=False)} | {json.dumps(d["planning_ms"], ensure_ascii=False)} |')

text = f'''# 减少轨迹查询：实施与对照复测（2026-11-21）

已完成减少轨迹查询的修改，长环平均查询计数从 **{r["long_ring"]["work"]["trajectory_queries"]["before_total"] / r["long_ring"]["rows_per_variant"]:.3f} 次/帧降至 {r["long_ring"]["work"]["trajectory_queries"]["after_total"] / r["long_ring"]["rows_per_variant"]:.3f} 次/帧（减少 {(1 - r["long_ring"]["work"]["trajectory_queries"]["after_total"] / r["long_ring"]["work"]["trajectory_queries"]["before_total"]) * 100:.2f}%）**。但两次长环对照没有显示一致的平均耗时改善，**本次尚未测到稳定的长环加速**。

长环本轮规划均值从 **{ms(plan_old)}ms 变为 {ms(plan_new)}ms（{pct(plan_old, plan_new)}）**，整帧均值从 **{ms(frame_old)}ms 变为 {ms(frame_new)}ms（{pct(frame_old, frame_new)}）**。K=0 的每帧轨迹查询计数：优化前 {query_summary("long_ring", "before")}，优化后 {query_summary("long_ring", "after")}。交换先后顺序后，长环规划均值变化为 {pct(mean("long_ring_reverse", "before", "boundary_plan_ns"), mean("long_ring_reverse", "after", "boundary_plan_ns"))}，整帧均值变化为 {pct(mean("long_ring_reverse", "before", "frame_total_ns"), mean("long_ring_reverse", "after", "frame_total_ns"))}。

## 实际修改

1. `segment::predict` 在循环前确定队列件数、允许离开的件数和停止位置。第一次读取首件距离后保存在局部变量里，计算尾件与前件的间隙时直接复用，省去一次队列前缀读取。
2. 物品到出口的距离大于本帧最大位移 `speed * dt` 时，不再向轨迹查询离开时间。仍照常计算这件物品及尾件的轨迹，因为它们可能在段内移动。距离等于最大位移时继续查询，保留帧末离开事件。
3. 初始预测需要尾件开始移动的时间。复制零间隙轨迹时，在同一次表示匹配中复制字段并返回时间；构造新轨迹时，在追加第一个有效移动区间时记录当前累计时长。调用方直接接收这个结果，省去完成预测后单独的 `movement_start` 查询。`Curve` 和 `Motion` 没有新增常驻缓存字段，`Curve` 仍为 40 字节。
4. `cap` 检查总移动量后，直接执行已知容量足够的反查，省去反查中的第二次总移动量读取与比较；截断量为零时直接使用时间零。一、两个区间的 `follow/cap` 在同一次表示匹配中计算容量、切点并追加区间，保留原来的补偿裁剪算术顺序；空队列提前返回，省去无用的许可计算。多区间的 `follow` 一次读取总时长，反查同时返回端点数组中的位置；复制后续区间复用这个位置，省去按时间再次二分查找。切点恰好等于端点时移到下一区间，并对补偿算术造成的相邻端点偏差作局部校正。
5. `apply_motion` 在前一个事件时间为零时直接使用零位移，省去 `curve.at(0)`。原来的补偿减法运算顺序保留。

实现仅修改 `src/trajectory.rs`、`src/segment.rs`、`src/motion_plan.rs`。长环仍有 8192 个独立段；起点选择、初始全段预测和随后上游传播的规则保留。每帧预测次数仍为 16383。本次没有加入此前隔离实验中的段视图缓存。

## 为什么大多数长环 K=0 帧只剩一次查询

旧版每帧 32768 次计数对应：16383 次离开时间反查、8192 次初始预测后的开始移动时间查询、8192 次运动应用中的时间零查询，以及 1 次非零间隙的跟随反查。

在 {r["long_ring"]["K0_trajectory_query_counts"]["after"].get("1", 0)} 个 K=0 帧中，新版复用距离判断跳过全部 16383 次无法离开的反查，在构造中取得开始移动时间，并省去时间零查询，剩下 1 次跟随反查。其余 K=0 帧中有物品距出口不超过最大位移，却因前方受限而没有离开，仍需要轨迹反查，不能只凭距离断定。因此不是所有 K=0 帧都只有一次查询。

`trajectory_queries` 统计轨迹查询函数的进入次数，并不等于二分查找次数或内存读取次数。长环最多只有两个区间，原本这 32768 次也没有在长数组中执行二分查找。因此查询计数下降的比例不能当成耗时下降的比例。

## 同轮性能结果

时间单位 ms，箭头为优化前 → 优化后。每个场景独立使用相同确定性输入；静态场景单独预热 32 帧后重建夹具。竞争撤销场景先运行 32 帧不记录。拓扑编辑使用原有驱动的规则。

| 场景 | 每版记录帧数 | 规划均值 ms | 规划变化 | 整帧均值 ms | 整帧变化 | 整帧 >10ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
{chr(10).join(scene_rows)}

前七个场景均按旧版再新版运行；另做一次长环按新版再旧版运行的复测。所有计时运行串行执行，没有同时编译、运行回归测试、执行状态对照或扫描大数据。编译使用相同 release 配置；旧版来自本次编辑开始前保存的当前工作区源码，驱动文件相同。

百万格/百万件场景为 4096 段；环和链场景为 8192 段；长环为 32768 件、内部微间隙。拓扑场景为 3100 组编辑、每组 121 帧，共 375100 帧；竞争撤销为 4096 个分流源及 4096 个合流目标、256 次提交后失败。

整帧使用 `frame_total_ns`，包含 Recorder 插入耗时，排除 CSV 刷盘；`loop_total_ns` 含刷盘，本报告未将它当成模拟整帧耗时。阈值为严格 `>10_000_000ns`。分位数采用线性插值。

## 长环的规划、运动和整帧分布

每次运行都重新选择其自身超过 10ms 的整帧，不沿用历史 1192 帧作为新超限集合。下面“各自整帧 >10ms 集合”的前后样本数可能不同，它描述各自剩余超限帧，不能当成相同输入集合的配对改善幅度。全部帧和 K=0 集合才是相同输入范围的比较。

| 范围 / 阶段 | 样本数 | 均值 ms | P50 ms | P90 ms | P99 ms | 最大 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
{chr(10).join(ring_rows)}

第一组长环规划自身 >10ms：{long_ring["before"]["boundary_plan_ns"]["over_10ms"]} → {long_ring["after"]["boundary_plan_ns"]["over_10ms"]} 帧；交换顺序复测：{reverse["before"]["boundary_plan_ns"]["over_10ms"]} → {reverse["after"]["boundary_plan_ns"]["over_10ms"]} 帧。改动减少了上述重复操作，计时结果仍有波动；本轮没有采集线程 CPU 时间，不能给新峰值指定调度原因，也不能保证所有帧低于 10ms。

新版剩余超限帧的阶段与交接量如下。“最大阶段”取编辑、规划、运动、提交、统计、撤销中耗时最多者；K 是队列 push 和 pop 之和。分桶中的数字为帧数。阶段名称采用 CSV 原字段，`boundary_plan_ns` 为规划，`motion_ns` 为运动，`boundary_commit_ns` 为提交。

| 场景 | 最大阶段：帧数 | K 分组：帧数 | 规划耗时分桶 ms：帧数 |
| --- | --- | --- | --- |
{chr(10).join(over_rows)}

第一组新版长环的 {long_ring["after"]["frame_total_ns"]["over_10ms"]} 个整帧超限中，{r["long_ring"]["overrun_details"]["after"]["dominant_stage"].get("boundary_plan_ns", 0)} 个以规划为耗时最大的阶段，但仅 {long_ring["after"]["boundary_plan_ns"]["over_10ms"]} 个规划自身超过 10ms。其余帧是多个阶段耗时相加后超限。两组新版均有 {r["long_ring"]["overrun_details"]["after"]["K"].get(">4096", 0)} 个 K>4096 的超限帧；本次减少查询没有消除这些大量交接帧的超限。长环每帧 16383 次预测及逐段处理仍然存在，最多两个区间的短轨迹查询并未被本轮结果证实为能显著降低总耗时的主要成本。

## 工作计数与正确性

| 场景 | 平均轨迹查询 / 帧 | K=0 帧的查询取值 |
| --- | ---: | --- |
{chr(10).join(query_rows)}

队列只读计数变化来自复用已经读取的首件距离，按真实读取量计数。以下为每帧平均值与发生变化的行数；`boundary_queries` 是规划的边界读取计数，本次未改变其计数位置，实际队列读取变化体现在下表。

| 场景 | 只读计数 | 每帧均值：前 → 后 | 变化行数 |
| --- | --- | ---: | ---: |
{chr(10).join(delta_rows)}

八组运行合计每版 {count} 行，前后共 {2*count} 行。对每个相同输入逐行比较全部 48 个应保持一致的非计时列，零差异，包含物品数、物品生产/消费/交接数、K、队列写入/撤销、预测与起点选择、预留、轨迹区间数及分配计数。另四个非计时列为上表说明的轨迹查询和三个队列读取计数，单独统计，没有将其差异忽略为“结果一致”。每个性能运行结束都执行 `sim.validate()`，竞争失败场景还检查撤销数量以及最终导出恢复初始状态。

另用未计时驱动对长环 10000 帧、延迟闸门 256 帧、竞争撤销 256 帧作新旧精确状态对照。检查点为 attempt=0、7、60、127、1023、3119、9999 中在范围内的点及末帧。导出包含物品 ID、归属段、位置 f64 位模式，以及预留身份、时间、路线、结果和诊断输出。三个场景的前后完整文件 SHA256 分别相同：

| 场景 | 前后相同的导出 SHA256 |
| --- | --- |
{chr(10).join(check_rows)}

底层轨迹另用同一独立 Rust 驱动分别编译旧源码和新源码，测试 0/1/2/3/4/8/64/1024 个区间、12 种时长序列、正负及零间隙、恰好等于端点与相邻微量、容量不足、截断和闸门。比较累计时长、移动量、采样位置、移动/停止容量反查的主浮点数及补偿部分位模式：15,030,880 字节完全一致。它覆盖内部补偿位，但仍是有限输入测试，不是对所有浮点输入的形式证明。

145 项 release 回归测试通过，含新增的构造时返回开始移动时间的端点与补偿精度检查；严格 `cargo clippy --release --lib --tests --examples -- -D warnings` 及 `cargo fmt --all -- --check` 通过。

## 证据与复现

- [逐场景统计 JSON](trajectory-query-2026-11-21/summary.json)：规划、运动、提交、整帧的全部帧/K=0/各自超限集合统计，以及工作计数变化。
- [源码、二进制和原始数据 SHA256](trajectory-query-2026-11-21/manifest.json)。
- 原始每帧 CSV 压缩归档为 `trajectory-query-2026-11-21/<场景>-before.csv.gz` / `-after.csv.gz`；重新筛选的全部超限帧为 `<场景>-overruns.csv`，包括整行阶段和工作计数。
- 精确检查点导出为 `check-<场景>-before.states.gz` / `-after.states.gz`。
- [本次源码补丁](trajectory-query-2026-11-21/optimization.patch)、[运行脚本](trajectory-query-2026-11-21/run-pairs.py)、[分析脚本](trajectory-query-2026-11-21/analyze.py)、[数值对照脚本](trajectory-query-2026-11-21/make-differential.py)以及完整 build/test/lint 日志。

运行示例：`python3 run-pairs.py long_ring segments_stable segments_empty empty_ring long_chain topology cohort long_ring_reverse`。分析归档：`python3 analyze.py --archive long_ring segments_stable segments_empty empty_ring long_chain topology cohort long_ring_reverse`；生成报告：`python3 report.py`。驱动对新 CSV 使用 `create_new`，再次运行应使用新的临时目录。脚本中 `/tmp/rust-conveyor-query-opt-20261121` 保存本轮二进制、原始 CSV 和中间证据。归档脚本保留了本机绝对路径，迁移复现时需替换工作区及临时目录。源文件补丁基于本次开始时的工作区版本，不代表一次 Git 提交。
'''
(root / "docs/reports/2026-11-21-trajectory-query-optimization.md").write_text(text)
patch = ""
for name in ["trajectory.rs", "segment.rs", "motion_plan.rs"]:
    patch += "".join(difflib.unified_diff(
        (base / "baseline/src" / name).read_text().splitlines(True),
        (root / "src" / name).read_text().splitlines(True),
        fromfile=f"a/src/{name}", tofile=f"b/src/{name}"))
(evidence / "optimization.patch").write_text(patch)
print(root / "docs/reports/2026-11-21-trajectory-query-optimization.md")
