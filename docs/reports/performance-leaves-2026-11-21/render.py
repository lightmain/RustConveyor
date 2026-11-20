"""Render a standalone report from verified measurements, with no guessed rows."""
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPORT = HERE.parent / "2026-11-21-trajectory-leaf-census.md"
NAMES = {
    "segments_stable": "百万件／4,096段",
    "segments_empty": "百万格／4,096空段",
    "alpha11_empty_ring": "8,192段空环",
    "alpha11_long_ring": "8,192段／32,768件微间隙环",
    "alpha11_long_chain": "8,192段／32,768件长链",
    "cohort_rollback": "4,096来源＋4,096目标提交后失败",
}
for state, name in [("link", "闭环"), ("cut", "切段"), ("connect", "连接"), ("unlink", "断链")]:
    for phase, text in [("edit", "编辑帧"), ("followup", "后续帧")]:
        NAMES[f"topology_{state}_{phase}"] = f"128段空拓扑：{name}{text}"


def pct(value):
    return "—" if value is None else f"{value:.6f}%"


def table(groups, category, include_zero=False):
    lines = ["| 场景 | 超限帧数 | 1叶 | 2叶 | >2叶 | 最大叶数 |",
             "| --- | ---: | ---: | ---: | ---: | ---: |"]
    names = list(groups)
    if include_zero:
        names = list(NAMES)
    for name in names:
        a = groups.get(name)
        if a is None:
            if include_zero:
                lines.append(f"| {NAMES[name]} | 0 | — | — | — | — |")
            continue
        h = a[category]
        lines.append(f"| {NAMES.get(name, name)} | {a['frames']:,} | "
                     f"{pct(h['percent']['one'])} | {pct(h['percent']['two'])} | "
                     f"{pct(h['percent']['many'])} | {h['max_leaves'] or '—'} |")
    return "\n".join(lines)


def main():
    data = json.loads((HERE / "summary.json").read_text())
    old = data["historical_over10ms"]
    clean = data["clean_over10ms"]
    all_frames = data["clean_all"]
    old_frames = sum(v["frames"] for v in old.values())
    new_frames = sum(v["frames"] for v in clean.values())
    max_leaves = max(v["output_roots"]["max_leaves"] for v in all_frames.values())
    many = sum(v["output_roots"]["many"] for v in all_frames.values())
    old_roots = sum(v["output_roots"]["nonempty"] for v in old.values())
    new_roots = sum(v["output_roots"]["nonempty"] for v in clean.values())
    if not many:
        finding = (
            f"在覆盖的 {data['paired_frames']:,} 个确定性帧输入中，"
            f"所有完整轨迹根最多 {max_leaves} 个叶子，未观察到 >2 叶轨迹。"
            f"原超限输入共 {old_frames:,} 帧，新计时超限共 {new_frames:,} 帧，"
            "两种选择方式都已与独立探针回放配对。"
        )
        recommendation = (
            "这些压力夹具没有展示通用 AVL 轨迹结构的必要性。"
            "可优先将 1／2 区间放入轨迹对象内部，直接计算累计移动和到达时间，"
            "再保留多区间后备表示。额外复现的合法路口用例确实需要 3 区间；"
            "不能把容量硬限制为 2。该结果支持为短轨迹提供直接表示，"
            "不支持仅凭这些性能夹具删除所有多区间支持。"
        )
    else:
        finding = f"本次完整轨迹根最大 {max_leaves} 叶，观察到 {many:,} 个 >2 叶根。"
        recommendation = (
            "是否采用小数组应按各场景分布决定。可让短轨迹直接存区间，"
            "多区间保留后备表示；最大叶数与出现比例同时用于选择容量。"
        )
    text = f"""# 2026-11-21 轨迹叶子数实测

{finding} [原始计数与比例](performance-leaves-2026-11-21/summary.json)

## 原来 >10ms 帧对应输入的回放

筛选依据是 2026-11-20 原始 `frame_total_ns > 10,000,000`，然后以相同确定性输入回放取得叶数。这里不是声称原运行当时启用了叶数探针。下表分母是这些帧内创建过的**非空完整 Curve 根**，同一帧按根身份去重；每帧重新计数，再按根数量合并。总计 {old_roots:,} 个根。空根不进入 1／2／>2 分母，分母为零显示“—”。[逐帧匹配](performance-leaves-2026-11-21/extremes.json)

{table(old, "output_roots", True)}

## 本次新计时的 >10ms 帧

下表先用关闭探针的 release 二进制筛选，再取另一二进制同一输入的叶数。不会使用探针回放自身耗时筛选超限。共 {new_frames:,} 帧、{new_roots:,} 个非空完整根。[计时与运行身份](performance-leaves-2026-11-21/runs.json)

{table(clean, "output_roots", True)}

## 最终计划与查询输入

“创建过的完整根”包括初始预测、最终预测、边界前沿和临时变换结果，不把 `run`／`branch` 新分配的子树逐个当成完整轨迹。统计分母也不是传送带数、物品数或帧数。原超限输入的最终计划根如下；anchor、tail、departure 共享同一根只计一次。

{table(old, "final_roots")}

共享会改变分母：本次长链第 0 帧的 8,192 个段共有 16,384 个最终轨迹引用，但全部共享一个单叶根；按身份去重后仅为 1 棵。下面再按最终引用计数给出比例，避免把共享与序列长度混为一谈。

{table(old, "final_references")}

原长环 88.503126ms 最大帧 repeat=3、attempt=3119 的对应输入，帧内完整根为 8,192 个单叶和 1 个两叶；最终 24,502 个轨迹引用全部共享同一个两叶根，轨迹查询计数为 204,128。这个峰值没有大树；查询次数大表示重复操作很多，不表示树的叶子很多。[峰值回放的完整逐帧数据](../../results/trajectory-leaves-2026-11-21/long_ring-trace.csv)

空环及空拓扑没有最终物品轨迹，但规划期间仍创建边界预测轨迹。只统计最终计划会漏掉这部分。完整 CSV 另列构造结果次数、按身份去重的构造结果、Curve 接口调用的完整输入根次数、最终计划引用次数以及最终计划根数五种口径。输入计数包括接口间调用，如 cap 调用 arrival；排除 Span 的递归子树访问和只读 duration／end。[五口径汇总](performance-leaves-2026-11-21/summary.csv)

## 测试规模与核验

五个固定规模场景各 1×10,000 帧，原夹具独立预热 32 帧后重建。保留 4,096／8,192 个独立段，没有用中心线压缩降低段数。拓扑为 1×3,100 次编辑，每次 120 个后续帧，总计 375,100 帧；覆盖原 repeat=1 的 attempt=373020 和 373113。失败撤销为 32 帧预热后 256 次 AfterCommit。两种构建合计 {2 * data['paired_frames']:,} 次正式采样，另有预热。

每个正式输入逐帧核对 {data['paired_checks'][0]['signature_columns']} 个非计时字段，共 {data['paired_frames']:,} 对，全部一致，包括交接、预测、轨迹查询、访问、撤销、分配／释放、物品数、段数等。与旧文件的 {data['old_work_matched_frames']:,} 个有完整字段的帧也一致；同一确定性 attempt 的探针结果可复用于旧的五次重复。旧失败撤销 CSV 字段较少，仅核对 read_nodes 和 undo_entries，并通过回放结束导出等于初态核验，不声称旧文件提供了全部字段。

探针用 `trajectory-leaf-probe` 编译开关，默认关闭；正常计时二进制中未出现 leaf_probe 符号，探针二进制有 12 个对应符号。探针不增加 Span 字段；通过 Weak 保留根地址身份，防止对象销毁后的地址复用造成漏计。第一次观测根时实际递归数 Run 叶子，同时校验叶数分类与高度 1／2／≥3 的分类一致。叶数按区间序列中的出现次数计，未把不同位置共享的子树叶子合并成一个物理节点。[探针源码](../../src/trajectory_leaf_probe.rs)

相关 release 单元／集成测试 39 项通过，涵盖共享根去重与临时三叶结构、随机分支参考轨迹、路口、多端口、复杂度与失败恢复。曾启动的完整 debug 测试在复杂度长链用例期间终止，其先前通过的结果不算整套通过；随后 release 下相关复杂度用例全部完成。[完整 release 日志](performance-leaves-2026-11-21/tests-release.log)

每次回放结束完整 validate；失败夹具额外导出核验。计时与原 Recorder 同口径，包含记录入缓冲，排除 CSV 批量写出；核心与各阶段时间均保留。测量进程串行，探针与正常计时分别运行，机器负载和频率未锁定。正式样本量不同于旧五次重复，不能用新超限比例估计原孤立尖峰发生概率。

## 对表示方式的判断

{recommendation}

额外复现现有 `safe_arrival_tie_is_round_robin_and_unselected_near_head_stays_isolated` 路口用例：帧长 1/64，旧物品使准入延迟到 0.0078125，来源头部距离 0.001／0.002。它产生真实的“先移动、等待、再移动”轨迹。7 个完整根中 4 个单叶、1 个两叶、2 个三叶；最终计划的 3 个不同根分别为 1／2／3 叶。该小用例作为合法性反例，单独列出，未混入 >10ms 统计，也不使用探针耗时作性能比较。[实际探针输出](performance-leaves-2026-11-21/gate-control.json)、[复现源码](../../examples/trajectory_leaf_gate_control.rs)

替换后的收益需要再测：内嵌区间会减少节点分配和引用计数，但也可能扩大 Curve 值及规划器数组，不能从叶数比例直接推算加速比。

这里统计的是帧内停／动区间轨迹，物品队列 AVL 是另一种结构，其元素数量和复杂度依据不同。此次仅加探针与性能回放，未替换轨迹表示，也未测量小数组替换后的加速比。

## 复现与证据

先建立默认和探针两份 release 二进制并分别保存为 `/tmp/rust-conveyor-leaves-20261121/clean` 和 `trace`。复跑前另存已有结果目录和 runs.json；脚本拒绝覆盖现有 CSV。实际命令：

```sh
mkdir -p /tmp/rust-conveyor-leaves-20261121
cargo build --release --example trajectory_leaf_retest
cp target/release/examples/trajectory_leaf_retest /tmp/rust-conveyor-leaves-20261121/clean
cargo build --release --features trajectory-leaf-probe --example trajectory_leaf_retest
cp target/release/examples/trajectory_leaf_retest /tmp/rust-conveyor-leaves-20261121/trace
cargo test --release --lib --test branch_reference --test branches --test junction --test three_ports --test complexity --features trajectory-leaf-probe > /tmp/rust-conveyor-leaves-20261121/tests-release.log 2>&1
python3 docs/reports/performance-leaves-2026-11-21/run.py cohort segments_empty topology segments_stable empty_ring long_chain long_ring
python3 docs/reports/performance-leaves-2026-11-21/analyze.py
cargo run --release --features trajectory-leaf-probe --example trajectory_leaf_gate_control > docs/reports/performance-leaves-2026-11-21/gate-control.log 2>&1
python3 docs/reports/performance-leaves-2026-11-21/collect_control.py
python3 docs/reports/performance-leaves-2026-11-21/render.py
python3 docs/reports/performance-leaves-2026-11-21/verify.py
```

- [回放夹具](../../examples/trajectory_leaf_retest.rs)、[串行运行脚本](performance-leaves-2026-11-21/run.py)、[逐帧配对与统计脚本](performance-leaves-2026-11-21/analyze.py)。
- [全部原始 CSV 与运行日志](../../results/trajectory-leaves-2026-11-21/)、[SHA-256 清单](performance-leaves-2026-11-21/manifest.json)。
- [旧超限报告](2026-11-20-tail-performance-retest.md)、[当前源码与二进制身份](performance-leaves-2026-11-21/runs.json)。
- [交付核验](performance-leaves-2026-11-21/verification.json)：计数、比例、源码／二进制身份、测试及本地链接。
"""
    REPORT.write_text(text)
    print(REPORT)


if __name__ == "__main__":
    main()
