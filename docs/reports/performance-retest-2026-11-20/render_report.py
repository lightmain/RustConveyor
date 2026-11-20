"""Render verified measurements without substituting or inventing samples."""
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent

LABELS = {
    "tiny_excess": "10,000件／16段／微小额外间隙",
    "scaling_stable": "百万件／16段／紧密停止",
    "segments_stable": "百万件／4,096段／紧密停止",
    "segments_empty": "百万格／4,096空段",
    "alpha11_empty_ring": "8,192段空环",
    "alpha11_long_ring": "8,192段／32,768件长环",
    "alpha11_long_chain": "8,192段／32,768件长链",
    "alpha11_topology_followup_link": "128段空拓扑：闭环后",
    "alpha11_topology_followup_cut": "128段空拓扑：切段后",
    "alpha11_topology_followup_merge": "128段空拓扑：连接后",
    "alpha11_topology_followup_unlink": "128段空拓扑：断链后",
    "centerline_empty_ring": "当前中心线空环",
    "centerline_long_ring": "当前中心线微间隙长环",
    "centerline_long_chain": "当前中心线长链",
    "cohort_rollback": "4,096来源端口竞争／提交后失败撤销",
}


def ms(x):
    return f"{x / 1e6:.6f}".rstrip("0").rstrip(".")


def count(x, n):
    return f"{x:,} / {n:,}（{100 * x / n:.4f}%）"


def label(g):
    if g["suite"] == "live-edits":
        return f"16,384格／{'16,384件' if g['occupied'] else '空'}／{'增' if g['case'] == 'create' else '删'}"
    return LABELS.get(g["case"], g["case"])


def metric(g):
    return g["distributions"]["edit_wall_ns" if g["suite"] == "live-edits" else "frame_total_ns"]


def main():
    groups = json.loads((HERE / "summary.json").read_text())
    manifest = json.loads((HERE / "manifest.json").read_text())
    runs = json.loads((HERE / "runs.json").read_text())
    targeted = [g for g in groups if g.get("baseline")]
    assert len(targeted) == 16
    assert all(g["samples"] == g["baseline"]["samples"] for g in targeted)
    edits = [g for g in targeted if g["suite"] == "live-edits"]
    legacy = [g for g in targeted if g["suite"] in ("scaling", "rings", "topology")]
    companions = [g for g in groups if g["suite"] == "centerline-rings"]
    cohort = next(g for g in targeted if g["suite"] == "cohort")
    ring = next(g for g in legacy if g["case"] == "alpha11_long_ring")
    stable = next(g for g in legacy if g["case"] == "segments_stable")
    followups = [g for g in legacy if g["suite"] == "topology"]
    merge_followup = next(g for g in followups if g["case"].endswith("_merge"))
    unlink_followup = next(g for g in followups if g["case"].endswith("_unlink"))
    direct_edits = [g for g in groups if g["suite"] == "topology" and not g.get("baseline")]
    ring_old = ring["baseline"]
    stable_over_repeats = sum(d["p99"] > 10000000 for d in stable["repeat_distributions"].values())
    peak = ring["maximum_sample"]
    text = [
        "# 既有 10ms 超限案例复跑结果",
        "",
        "测试日期：2026-11-20。针对 2026-11-19 超限分析中的全部 **16 个核心／编辑超限分组**，"
        "逐组恢复原规模和原样本量；补充 3 组当前中心线环链对照。"
        f"共采集 **{manifest['total_rows']:,} 条新样本**，所有测试命令退出码为 0。"
        "本轮没有修改生产算法，也没有提交或移动版本标签。[旧超限筛选依据](2026-11-19-over-10ms-analysis.md)",
        "",
        "## 本轮观察",
        "",
        f"运行中局部增删 {sum(g['samples'] for g in edits):,} 次，>10ms 为 "
        f"{sum(g['over_frame'] for g in edits):,} 次；当前压缩中心线环链 "
        f"{sum(g['samples'] for g in companions):,} 帧，>10ms 为 "
        f"{sum(g['over_frame'] for g in companions):,} 次。"
        "后者把连续长链压成 1 段、普通环压成 2 段，实测结果应与仍保留 8,192 个段对象的历史压力夹具分开看。",
        "",
        f"历史 8,192 段长环本轮 p50 为 {ms(metric(ring)['p50'])}ms，"
        f"p99 旧→新为 {ms(ring_old['distribution']['p99'])}→{ms(metric(ring)['p99'])}ms，"
        f">10ms 比例旧→新为 {100*ring_old['over_frame']/ring_old['samples']:.3f}%→"
        f"{100*ring['over_frame']/ring['samples']:.3f}%。"
        f"百万件／4,096 段合并 p99 为 {ms(metric(stable)['p99'])}ms，"
        f"其 {stable_over_repeats}/5 次重复各自的 p99 超过 10ms。"
        "这些是本轮相同规模夹具的墙钟结果，系统负载和频率未锁定，尚无逐帧 CPU 证据分离算法与环境影响。",
        "",
        f"600 万编辑后跟踪帧有 {sum(g['over_frame'] for g in followups)} 次 >10ms；"
        f"连接后及断链后的最大值分别为 {ms(metric(merge_followup)['max'])}ms、"
        f"{ms(metric(unlink_followup)['max'])}ms。"
        f"四种直接编辑共 {sum(g['samples'] for g in direct_edits):,} 次，"
        f">10ms 为 {sum(g['over_frame'] for g in direct_edits)} 次。"
        f"4,096 来源提交后失败撤销为 {cohort['over_frame']}/{cohort['samples']} 超限，"
        f"p99 为 {ms(metric(cohort)['p99'])}ms。",
        "",
        "## 运行中局部增删",
        "",
        "原夹具为 16,384 格直带，在 `(0,2)` 交替增删一个独立建筑，"
        "每次编辑前后各运动一帧。空地图和 16,384 件地图各 5 次重复、"
        "每重复 128 次编辑，四个分组各 320 次。保留旧 32 帧预热方式。"
        "新调用为生产 `Model::apply_patch`，包括准备、核心事务、显示发布和正常录制；"
        "原调用为 `Simulator::rebuild_centerlines` 全图重建。"
        "工作量和位置保留核验一致，API 和计时范围改变，因此不列等条件算法加速比。"
        "[夹具源码](../../viewer/examples/live_edit_retest.rs)",
        "",
        "| 场景 | 旧 p99 ms | 新 p50 ms | 新 p99 ms | 新最大 ms | 旧→新 >10ms次数 |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
    ]
    for g in edits:
        d, old = metric(g), g["baseline"]
        text.append(
            f"| {label(g)} | {ms(old['distribution']['p99'])} | {ms(d['p50'])} | "
            f"{ms(d['p99'])} | {ms(d['max'])} | {old['over_frame']}→{g['over_frame']} / {g['samples']} |"
        )
    text += [
        "",
        "全部 1,280 次编辑均核验模拟时间未推进、物品数量和删除数保持，"
        "有料组核验第 1、8,192、16,384 件的位置完全相同。"
        "每个重复末执行完整布局与核心校验，初始化、校验、位置探查及 CSV 写出排除在编辑计时之外。"
        "完整 GUI 绘制、GPU 提交和呈现没有采样。",
        "",
        "| 场景 | 准备 p99 ms | 核心 p99 ms | 发布 p99 ms | 随后运动帧 p99 ms |",
        "| --- | ---: | ---: | ---: | ---: |",
    ]
    for g in edits:
        d = g["distributions"]
        text.append(
            f"| {label(g)} | " +
            " | ".join(ms(d[k]["p99"]) for k in ("prepare_ns", "core_ns", "publish_ns", "followup_frame_ns")) +
            " |"
        )
    text += [
        "",
        "分项分位数来自各自样本排序，不能相加得到总时间分位数。",
        "",
        "## 原规模核心帧与跟踪帧",
        "",
        "以下保留历史抽象段夹具及旧拓扑 API，运行当前共享内核；"
        "不是生产中心线布局。规模帧每组 5×10,000，独立实例预热 32 帧后重建被测实例。"
        "拓扑测试 5×10,000 次编辑，每次随后 120 帧，四个状态各 1,500,000 跟踪帧。"
        "CSV 使用原 `Recorder` 和 8,192 行缓冲，计时口径保持："
        "`frame_total_ns` 包括核心与记录入缓冲，排除 CSV 批量写出；"
        "`loop_total_ns` 包括当轮输出旧批次的开销。"
        "[选择性复跑源码](../../examples/tail_retest.rs)",
        "",
        "| 场景 | 旧 p99 ms | 新 p50 ms | 新 p99 ms | 新最大 ms | 旧→新 >10ms次数 |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
    ]
    for g in legacy:
        d, old = metric(g), g["baseline"]
        text.append(
            f"| {label(g)} | {ms(old['distribution']['p99'])} | {ms(d['p50'])} | "
            f"{ms(d['p99'])} | {ms(d['max'])} | "
            f"{old['over_frame']:,}→{g['over_frame']:,} / {g['samples']:,} |"
        )
    text += [
        "",
        "旧、新数据都合并全部尝试，含各重复前 120 次，匹配旧 10ms 专项分析；"
        "不混用旧主报告只列后续窗口的分位。"
        "每重复的 p50/p95/p99/max、前 120 次与后续窗口分位、实际段数范围见"
        " [summary.json](performance-retest-2026-11-20/summary.json)。",
        "",
        "## 当前中心线环链对照",
        "",
        "以同样 8,192 格、0／32,768 件、段速与每格沿路径的初始位置构造生产中心线；"
        "微间隙环按旧 `Case::build` 使用相同 minimum、slack 和每格四件位置。"
        "历史抽象夹具没有二维地图，本对照为空环和微间隙环指定矩形环、为长链指定连续直带。"
        "每组同样 5×10,000 帧、独立预热后重建，调用 `step_centerline(None,None)`。"
        "连续普通格被压缩，所以 m 明确降低；这是路线对照，不能声称固定 m 的加速。"
        "每组核验物品数量保持和末尾全量有效性；这里未采集新旧逐帧轨迹等价证据。"
        "[对照夹具源码](../../examples/centerline_ring_retest.rs)",
        "",
        "| 场景 | B / I / m | p50 ms | p99 ms | 最大 ms | >10ms次数 / 样本 |",
        "| --- | --- | ---: | ---: | ---: | ---: |",
    ]
    for g in companions:
        d = metric(g)
        text.append(
            f"| {label(g)} | {g['B']:,} / {g['I']:,} / {g['M']} | "
            f"{ms(d['p50'])} | {ms(d['p99'])} | {ms(d['max'])} | {count(g['over_frame'], g['samples'])} |"
        )
    d = metric(cohort)
    old = cohort["baseline"]
    text += [
        "",
        "## 大规模提交后失败撤销",
        "",
        "恢复原固定度数夹具：4,096 来源、4,096 目标、两候选出口共享相邻目标，"
        "来源各有一件在出口，目标初始为空；每次在 `AfterCommit` 注入失败，"
        "32 次预热后采样 256 次。所有尝试均确认 `Injected`，"
        "物品／几何撤销记录全部恢复，末尾完整校验和导出与初态相等。"
        "该夹具使用历史抽象多端口对象，不是成功生产帧。",
        "",
        "| 指标 | 旧 ms／次数 | 新 ms／次数 |",
        "| --- | ---: | ---: |",
        *[
            f"| {k} | {ms(old['distribution'][k])} | {ms(d[k])} |"
            for k in ("p50", "p95", "p99", "max")
        ],
        f"| >10ms | {old['over_frame']} / 256 | {cohort['over_frame']} / 256 |",
        "",
        f"新规划／运动／提交／撤销 p50 分别为 "
        + "／".join(ms(cohort["distributions"][k]["p50"]) for k in (
            "boundary_plan_ns", "motion_ns", "boundary_commit_ns", "rollback_ns"
        )) + " ms。完整失败尝试包含全部阶段。",
        "",
        "## 长尾与测试循环",
        "",
        "| 场景 | 核心 >10ms | 循环 >10ms | 仅循环超限且在CSV边界 | 仅循环超限且非CSV边界 |",
        "| --- | ---: | ---: | ---: | ---: |",
    ]
    for g in groups:
        if "over_loop" in g:
            text.append(
                f"| {label(g)} | {g['over_frame']:,} | {g['over_loop']:,} | "
                f"{g['flush_only']:,} | {g['other_outer_only']:,} |"
            )
    text += [
        "",
        "CSV 边界按整份新文件行下标识别。选择性复跑改变了历史完整矩阵的场景顺序和输出边界，"
        "循环越线次数不能作为等条件算法性能对比。"
        "初始化、最终排空、验证、编译和摘要分析均不算某个模拟帧；最终排空见原 CSV 尾注。",
        "",
        f"8,192 段长环的最大样本为 repeat={peak['repeat']}、"
        f"attempt={int(peak['attempt']):,}，{ms(int(peak['frame_total_ns']))}ms；"
        f"CSV 写出边界：{'是' if peak['csv_flush'] else '否'}。"
        "工作计数与紧前一帧对比如下：",
        "",
        "| 计数 | 紧前一帧 | 最大帧 |",
        "| --- | ---: | ---: |",
    ]
    for name in ("trajectory_queries", "read_nodes", "visited_nodes", "visited_items", "undo_entries"):
        old_count = ring["previous_sample"][name]
        new_count = peak[name]
        text.append(f"| {name} | {int(old_count):,} | {int(new_count):,} |")
    text += [
        "",
        (
            "该峰值伴随已计工作量增长，不能只按环境抖动解释其全部耗时。"
            if ring["previous_work_differences"] else
            "该峰值的已核对工作计数未增长，具体额外耗时原因仍未确定。"
        ),
        "连接后及断链后的两个孤立超限样本都不在 CSV 边界，所核对的 17 项工作计数与紧前同组帧相同；"
        "前者主要落在运动桶、后者主要落在规划桶，具体额外耗时原因仍未确定。",
        "",
        "每组最大核心帧、前一同组样本、17 项工作计数差异已保存在 summary.json。"
        "这些阶段计时是墙钟；本轮没有逐帧 CPU 时间／上下文切换证据。"
        "即使工作计数相同，也不足以把孤立长帧归因为 CPU 抢占、缓存或某个算法步骤。"
        "系统负载和频率未锁定，没有人为 CPU 竞争、受控等待或 GUI；"
        "运行期间没有同时编译或运行统计分析。"
        "有限样本中不再出现超限，仅表示本轮未观察到，不是最坏延迟保证。"
        "10ms 是模拟更新筛查线，60FPS 整帧预算约 16.667ms，120FPS 约 8.333ms。",
        "",
        "## 复现与数据",
        "",
        f"机器：{runs['environment']['cpu']}，{runs['environment']['hardware']}，"
        f"{int(runs['environment']['memory_bytes']) / 1024**3:.0f} GiB，"
        f"{runs['environment']['logical_cpu']} 逻辑 CPU；"
        "macOS 和 rustc 完整版本见 runs.json。release 使用仓库 `debug=1` 配置，"
        "计时关闭分配诊断。被测工作区基于开始重构前提交 "
        f"`{runs['revision'][:7]}`，未提交 AVL 改动的实际内容以源文件和二进制 SHA-256 确定。",
        "",
        "```sh",
        "cargo build --workspace --release --example tail_retest --example live_edit_retest --example centerline_ring_retest",
        "mkdir -p results/tail-retest-2026-11-20",
        "# 以下输出路径必须尚不存在；使用其他空目录可避免覆盖旧数据",
        "target/release/examples/live_edit_retest results/tail-retest-2026-11-20/live-edits.csv",
        "target/release/examples/tail_retest cohort results/tail-retest-2026-11-20/cohort.csv",
        "python3 docs/reports/performance-retest-2026-11-20/run.py",
        "python3 docs/reports/performance-retest-2026-11-20/run_centerline.py",
        "python3 docs/reports/performance-retest-2026-11-20/analyze.py",
        "python3 docs/reports/performance-retest-2026-11-20/render_report.py",
        "python3 docs/reports/performance-retest-2026-11-20/verify.py",
        "```",
        "",
        "- [汇总 CSV](performance-retest-2026-11-20/summary.csv)：全部分组新旧分位与越线次数。",
        "- [分项／重复／峰值证据](performance-retest-2026-11-20/summary.json)。",
        "- [运行身份与命令](performance-retest-2026-11-20/runs.json)、[文件大小与 SHA-256](performance-retest-2026-11-20/manifest.json)。",
        "- [交付核验](performance-retest-2026-11-20/verification.json)：样本数、分位、源文件与二进制身份、报告链接均通过。",
        "- [本轮原始 CSV 与完整日志](../../results/tail-retest-2026-11-20/)；大文件按仓库既有规则留在本地。",
        "- [旧数据清单](performance-retest-2026-11-19/manifest.json)、[旧精确计数](2026-11-19-over-10ms-evidence.json)。",
        "",
    ]
    path = ROOT / "docs/reports/2026-11-20-tail-performance-retest.md"
    path.write_text("\n".join(text))
    print(path)


if __name__ == "__main__":
    main()
