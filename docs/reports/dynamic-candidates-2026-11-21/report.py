from pathlib import Path
import json

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = ROOT / "docs/reports/dynamic-candidates-2026-11-21"
summary = json.loads((OUT / "summary.json").read_text())
verification = json.loads((OUT / "verification.json").read_text())
names = {
    "long_ring": "8192 段长环，先旧后新",
    "long_ring_reverse": "8192 段长环，先新后旧",
    "segments_stable": "4096 段、百万件、百万格",
    "segments_empty": "4096 段、百万格、无物品",
    "empty_ring": "8192 段空环",
    "long_chain": "8192 段长链",
    "topology": "3100 次拓扑编辑及后续帧",
    "cohort": "4096 个竞争来源，持续生产消费",
    "candidate_changes": "三个独立环、四个末端、消费与连接变化",
    "zero_speed": "相同混合拓扑，零速度",
    "multi_gaps": "8192 段、多间隙环",
}

def timing(scene, variant, group="all", stage="frame_total_ns"):
    return summary[scene]["timing"][variant][group][stage]

def ms(v):
    return f"{v:.3f}"

def pct(a, b):
    return (1 - b / a) * 100

lines = [
    "# 动态维护候选、取消错误恢复：实现与性能实测",
    "",
    "日期：2026-11-21。用户已授权方案制定、直接实施和性能对照。",
    "基线为本次改动前的工作区（已含此前轨迹查询优化），没有回退到历史提交，也没有提交代码。",
    "",
    "动态候选与取消错误恢复均已完成。"
    f"长环两次对照的整帧均值降低 "
    f"{pct(timing('long_ring', 'before')['mean_ms'], timing('long_ring', 'after')['mean_ms']):.1f}%、"
    f"{pct(timing('long_ring_reverse', 'before')['mean_ms'], timing('long_ring_reverse', 'after')['mean_ms']):.1f}%；"
    "首轮完整预测从 8192 次/帧降到 1 次/帧，正常结果核对无差异。",
    "",
    "## 实现结果",
    "",
    "- 普通拓扑缓存逻辑段编号、上下游关系及全部末端。DAG 从末端推进；剩余环按逻辑键选择有效候选。",
    "- 队列运动、交接和生产更新本段及必要上游的候选边界。只有实际采用的起点才构造完整预测；每帧运动轨迹仍重新计算。",
    "- 分流、合流缓存竞争分组及依赖图，保留帧内请求、预约及运动计算。",
    "- 删除节点旧内容、段对象旧副本、索引旧值和网格旧值的恢复记录。仍保留删除清理、真实修改统计及编辑前的摘要统计。",
    "- 修改后发生错误返回原错误，实例进入停止状态，后续运行、编辑和修改规则返回 `Stopped`。修改前拒绝的非法输入可修正后重试。",
    "- `undo_entries`、`undo_restored`、`rollback_ns` 保留为兼容统计字段，恒为零。初始化使用尚未发布的新世界暂存，失败时清理新对象。",
    "",
    "## 验证和测量方法",
    "",
    "Apple M4 Pro（Mac16,7）、48 GiB 内存、14 逻辑核；macOS 26.5.1 arm64；rustc/cargo 1.98.1，release 优化构建。",
    "170 项全工作区 release 测试通过（核心 150、查看器 20），`cargo clippy --workspace --all-targets -- -D warnings` 和格式检查通过。",
    "候选条件与完整静止预测核对，覆盖补偿距离、极小间隙、空下邻居和零速度；增量候选与每帧强制重建对照 1500 帧，包含多个环及连接变化。",
    "",
    "所有正式计时按新旧版本串行执行，与编译、状态导出和数据分析分开。两版使用同一份驱动和相同输入。",
    "静态场景先在独立世界预热 32 帧，再重建世界测量 10000 帧；竞争场景在持续运行的世界先预热 32 帧，再记录 256 帧。",
    "拓扑场景每次编辑记录编辑帧及 120 个后续帧；候选变化场景记录 1500 帧。长环交换执行顺序复测。",
    "旧竞争驱动依赖反复失败后回滚，已改为正常成功提交、持续生产消费；新旧两版均按新驱动测试，不能直接与历史回滚场景比较。",
    "",
    f"逐帧核对 {verification['paired_timing_rows']:,} 对正式计时记录，共 {verification['paired_timing_rows']*2:,} 帧；",
    "核对帧号、成功/错误、物品数、段数、存储、生产/消费/交接、边界操作数、树高及预约数，差异为零。",
    f"{len(verification['checkpoints'])} 个场景的独立检查点文件逐字节一致，包含逐帧完整统计及检查点位置浮点位模式、归属、预约和诊断。",
    "预期故障注入另行执行，不计入正式成功帧的错误率。正式计时中实际内部错误、停止次数均为零。",
    "",
    "## 整帧耗时",
    "",
    "单位为 ms；超限指严格大于 10 ms。整帧包括核心阶段、局部清理和记录开销；CSV 批量输出另计在 `loop_total_ns`。",
    "",
    "| 场景 | 每版帧数 | 均值：旧 → 新 | 均值降低 | p99：旧 → 新 | >10ms：旧 → 新 |",
    "|---|---:|---:|---:|---:|---:|",
]
for scene, r in summary.items():
    a, b = timing(scene, "before"), timing(scene, "after")
    lines.append(f"| {names[scene]} | {r['rows_per_variant']:,} | {ms(a['mean_ms'])} → {ms(b['mean_ms'])} | "
                 f"{pct(a['mean_ms'], b['mean_ms']):.1f}% | {ms(a['p99_ms'])} → {ms(b['p99_ms'])} | "
                 f"{a['over_10ms']:,} → {b['over_10ms']:,} |")
lines += ["", "拓扑场景拆开编辑帧和后续帧：", "",
          "| 类型 | 每版帧数 | 均值：旧 → 新 | p99：旧 → 新 |",
          "|---|---:|---:|---:|"]
for group, label in [("edit", "编辑帧"), ("followup", "后续帧")]:
    a, b = timing("topology", "before", group), timing("topology", "after", group)
    lines.append(f"| {label} | {a['n']:,} | {a['mean_ms']:.4f} → {b['mean_ms']:.4f} | "
                 f"{a['p99_ms']:.4f} → {b['p99_ms']:.4f} |")
lines += ["", "## 长环阶段及首轮预测", "",
          "| 运行顺序 | 阶段 | 均值：旧 → 新 | p50：旧 → 新 | p95：旧 → 新 | p99：旧 → 新 | 最大值：旧 → 新 |",
          "|---|---|---:|---:|---:|---:|---:|"]
for scene in ["long_ring", "long_ring_reverse"]:
    for stage, label in [("boundary_plan_ns", "规划"), ("motion_ns", "运动"),
                         ("boundary_commit_ns", "提交"), ("stats_ns", "统计与清理"),
                         ("frame_total_ns", "整帧")]:
        a, b = timing(scene, "before", stage=stage), timing(scene, "after", stage=stage)
        lines.append(f"| {names[scene]} | {label} | " + " | ".join(
            f"{ms(a[c])} → {ms(b[c])}" for c in ["mean_ms", "p50_ms", "p95_ms", "p99_ms", "max_ms"]) + " |")
for scene in ["long_ring", "long_ring_reverse"]:
    r = summary[scene]
    a, b = r["work"]["before"], r["work"]["after"]
    lines += ["",
              f"{names[scene]}：平均首轮完整预测 {a['seed_predictions']['mean']:.3f} → {b['seed_predictions']['mean']:.3f} 次/帧；"
              f"全部完整预测 {a['predictions']['mean']:.3f} → {b['predictions']['mean']:.3f} 次/帧。",
              f"新版候选边界检查平均 {b['candidate_checks']['mean']:.3f} 次/帧，集合增删 {b['candidate_updates']['mean']:.3f} 次/帧，"
              f"结构重建总计 {b['cache_rebuilds']['total']} 次。边界检查仍可能涉及所有运动段，不能把它描述为整帧只做一次检查。"]
lines += ["",
          "空环在首帧检查 8192 个候选，后续 9999 帧无需刷新候选边界。混合变化场景在 1500 帧中重建结构 15 次、"
          "检查候选边界 28700 次、改变集合成员 169 次；零速度版本仅检查 287 次，集合成员不变。",
          "竞争场景的结构在 32 帧预热中建立，正式 256 帧结构重建为零。"]
lines += ["", "## 内存与恢复记录", "",
          "RSS 为 `/usr/bin/time -l` 的单次进程峰值，包含构造、独立预热世界、正式运行、验证及分配器保留内存。",
          "不是每帧净存活内存，也不是恢复快照的独立大小。此表每个场景仅一次观测；长环另有交换顺序的第二次观测。",
          "恢复记录列仅统计 AVL 节点旧内容（`undo_entries`），不包含旧版段对象、索引和网格等备份；新版这些备份也已删除。",
          "`cache_bytes` 是缓存向量容量及树载荷的估算，不含分配器和 BTree 节点开销，不能当作完整堆统计。",
          "",
          "| 场景 | 峰值 RSS MiB：旧 → 新 | 旧恢复记录总数 | 新恢复记录总数 | 新缓存最大估算 KiB |",
          "|---|---:|---:|---:|---:|"]
for scene, r in summary.items():
    a, b = r["memory"]["before"]["peak_rss_bytes"], r["memory"]["after"]["peak_rss_bytes"]
    aw, bw = r["work"]["before"], r["work"]["after"]
    lines.append(f"| {names[scene]} | {a/2**20:.2f} → {b/2**20:.2f} | {aw['undo_entries']['total']:,} | "
                 f"{bw['undo_entries']['total']:,} | {bw['cache_bytes']['max']/1024:.2f} |")
lines += ["",
          "内存改善随场景不同：长环峰值减少约 32 MiB，竞争场景减少约 51 MiB。拓扑编辑与零速度小世界的 "
          "RSS 分别略增约 0.27 MiB、0.09 MiB；新增持久缓存和进程分配行为也计入峰值。"]
lines += ["", "## 仍有的超限与边界", "",
          "下表按超限帧中耗时最大的核心阶段归类。它说明超限时间落在哪个阶段，不证明具体 CPU 或系统调度原因。",
          ""]
for scene, r in summary.items():
    a, b = timing(scene, "before"), timing(scene, "after")
    if a["over_10ms"] or b["over_10ms"]:
        details = "、".join(f"{k}：{v}" for k, v in r["overrun_dominant_stage"]["after"].items()) or "无"
        lines.append(f"- {names[scene]}：新版 {b['over_10ms']} 帧超限，最大 {b['max_ms']:.3f} ms；{details}。")
lines += ["",
          "两项改动合并对照，阶段耗时和工作计数可解释改善，但本轮没有分别开关两项改动，不能将全部提速归给其中一项。",
          "错误停止允许留下部分修改；错误后的世界不可继续运行，也不能假定读出的状态可作为完整可恢复存档。重新创建或加载先前存档承担恢复责任。",
          "",
          "## 完整数据",
          "",
          "- [逐阶段、分位数、前120帧/后续、编辑/后续帧、K=0 汇总](dynamic-candidates-2026-11-21/summary.json)",
          "- [逐帧与精确检查点核对](dynamic-candidates-2026-11-21/verification.json)",
          "- [源码、二进制、原始数据 SHA-256 身份](dynamic-candidates-2026-11-21/manifest.json)",
          "- [最终测试日志](dynamic-candidates-2026-11-21/tests-final.log)、[Clippy](dynamic-candidates-2026-11-21/clippy-final.log)、[格式检查](dynamic-candidates-2026-11-21/fmt-final.log)",
          "- 同目录归档每版原始 CSV.gz、检查点 states.gz、完整运行日志、对照脚本及本轮源码差异副本。",
          ""]
(ROOT / "docs/reports/2026-11-21-dynamic-candidates-no-recovery.md").write_text("\n".join(lines))
print("Wrote actual performance report.")
