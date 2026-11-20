"""Pair deterministic inputs, select fresh >10ms rows, render evidence."""
import collections
import csv
import json
import math
import re
import sys
from pathlib import Path
from run import ROOT, HERE, OUT, BUILD, CASES, sha

LIMIT = 10_000_000
PHASES = ["edit_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns", "stats_ns", "rollback_ns"]
EXCLUDE = {"trajectory_nodes", "trajectory_queries", "query_depth",
           "trajectory_released", "trajectory_bytes", "scratch_bytes"}
LABELS = {
    "segments_stable": "百万件／4096 段",
    "segments_empty": "百万格／4096 空段",
    "alpha11_empty_ring": "8192 段空环",
    "alpha11_long_ring": "8192 段／32768 件微间隙环",
    "alpha11_long_chain": "8192 段／32768 件长链",
    "cohort_rollback": "4096 来源＋4096 目标：提交后失败",
}
for operation, name in [("link", "闭环"), ("cut", "切段"), ("connect", "连接"), ("unlink", "断链")]:
    for phase, phase_name in [("edit", "编辑帧"), ("followup", "后续帧")]:
        LABELS[f"topology_{operation}_{phase}"] = f"空拓扑：{name}{phase_name}"


def group(row):
    if row["case"].startswith("alpha11_topology"):
        operation, offset = divmod(int(row["attempt"]), 121)
        assert (offset == 0) == (row["case"] == "alpha11_topology")
        name = ["link", "cut", "connect", "unlink"][operation % 4]
        return f"topology_{name}_{'edit' if offset == 0 else 'followup'}"
    return row["case"]


def rows(path):
    with path.open() as stream:
        yield from csv.DictReader(line for line in stream if not line.startswith("#"))


def quantile(values, fraction):
    ordered = sorted(values)
    return ordered[max(0, math.ceil(len(ordered) * fraction) - 1)]


def stats(values):
    return {"n": len(values), "mean_ms": sum(values) / len(values) / 1e6,
            "p50_ms": quantile(values, .50) / 1e6, "p99_ms": quantile(values, .99) / 1e6,
            "max_ms": max(values) / 1e6, "over_10ms": sum(v > LIMIT for v in values)}


def kclass(k):
    return "0" if k == 0 else "1–2" if k <= 2 else "3–255" if k <= 255 else "256–4096" if k <= 4096 else ">4096"


def main():
    runs = json.loads((HERE / "runs.json").read_text())
    assert len(runs["runs"]) == 2 * len(CASES)
    assert all(r["exit_code"] == 0 for r in runs["runs"])
    buckets = {}
    extremes = []
    paired = 0
    compared = None
    totals = collections.Counter()
    summary = {"groups": {}, "runs_identity": "runs.json"}
    for case, count in CASES.items():
        n = 0
        for old, new in zip(rows(OUT / f"{case}-tree.csv"), rows(OUT / f"{case}-direct.csv"), strict=True):
            keys = [key for key in old if not key.endswith("_ns") and key not in EXCLUDE]
            compared = keys if compared is None else compared
            assert keys == compared
            for key in keys:
                assert old[key] == new[key], (case, n, key, old[key], new[key])
            assert int(new["trajectory_nodes"]) == int(new["trajectory_released"]) == int(new["query_depth"]) == 0
            assert int(new["trajectory_buffers"]) == int(new["trajectory_buffers_released"])
            label = group(new)
            if label not in buckets:
                buckets[label] = {"tree": [], "direct": [], "phases": collections.Counter(),
                                  "kclasses": collections.Counter(), "over_work": collections.Counter(),
                                  "all_work": collections.Counter(), "intervals": 0,
                                  "tree_bytes": 0, "direct_bytes": 0, "direct_buffers": 0,
                                  "scratch_tree": 0, "scratch_direct": 0, "peaks": []}
            b = buckets[label]
            for mode, row in [("tree", old), ("direct", new)]:
                b[mode].append(int(row["frame_total_ns"]))
            b["intervals"] = max(b["intervals"], int(new["max_trajectory_intervals"]))
            b["tree_bytes"] += int(old["trajectory_bytes"])
            b["direct_bytes"] += int(new["trajectory_bytes"])
            b["direct_buffers"] += int(new["trajectory_buffers"])
            b["scratch_tree"] = max(b["scratch_tree"], int(old["scratch_bytes"]))
            b["scratch_direct"] = max(b["scratch_direct"], int(new["scratch_bytes"]))
            totals["tree_nodes"] += int(old["trajectory_nodes"])
            totals["tree_bytes"] += int(old["trajectory_bytes"])
            totals["direct_buffers"] += int(new["trajectory_buffers"])
            totals["direct_bytes"] += int(new["trajectory_bytes"])
            work_keys = PHASES + ["K", "predictions", "seed_predictions", "seeds",
                                 "finalizations", "reservations", "boundary_queries",
                                 "trajectory_queries", "read_nodes", "read_items", "undo_entries"]
            for key in work_keys:
                b["all_work"][key] += int(new[key])
            if int(new["frame_total_ns"]) > LIMIT:
                phase = max(PHASES, key=lambda key: int(new[key]))
                kc = kclass(int(new["K"]))
                b["phases"][phase] += 1
                b["kclasses"][kc] += 1
                for key in work_keys:
                    b["over_work"][key] += int(new[key])
                extreme = dict(new, fixture=case, dominant_phase=phase, k_class=kc,
                               paired_tree_ns=old["frame_total_ns"])
                extremes.append(extreme)
            n += 1
        expected = count * 121 if case == "topology" else count
        assert n == expected, (case, n, expected)
        paired += n
    for label, b in buckets.items():
        old, new = stats(b["tree"]), stats(b["direct"])
        summary["groups"][label] = {
            "tree": old, "direct": new,
            "mean_change_percent": (new["mean_ms"] / old["mean_ms"] - 1) * 100,
            "max_intervals": b["intervals"], "tree_trajectory_bytes_total": b["tree_bytes"],
            "direct_trajectory_bytes_total": b["direct_bytes"], "direct_buffers_total": b["direct_buffers"],
            "scratch_tree_max_bytes": b["scratch_tree"], "scratch_direct_max_bytes": b["scratch_direct"],
            "over_dominant_phase_counts": dict(b["phases"]), "over_K_counts": dict(b["kclasses"]),
            "all_mean_work": {key: value / new["n"] for key, value in b["all_work"].items()},
            "over_mean_work": {key: value / new["over_10ms"] for key, value in b["over_work"].items()} if new["over_10ms"] else {},
        }
    summary["paired_inputs"] = paired
    summary["compared_fields"] = compared
    summary["totals"] = dict(totals, tree_over_10ms=sum(g["tree"]["over_10ms"] for g in summary["groups"].values()),
                            direct_over_10ms=len(extremes))
    summary["process_memory"] = {}
    for case in CASES:
        summary["process_memory"][case] = {}
        for mode in ["tree", "direct"]:
            log = (BUILD / f"{case}-{mode}.log").read_text()
            rss = re.search(r"(\d+)\s+maximum resident set size", log)
            footprint = re.search(r"(\d+)\s+peak memory footprint", log)
            assert rss and footprint, (case, mode)
            summary["process_memory"][case][mode] = {
                "max_rss_bytes": int(rss.group(1)), "peak_memory_footprint_bytes": int(footprint.group(1))}
    assert paired == 425356
    extremes.sort(key=lambda row: int(row["frame_total_ns"]), reverse=True)
    summary["largest_direct_frames"] = extremes[:20]
    with (HERE / "over-10ms.csv").open("w") as stream:
        # A valid header is emitted even when no frames exceed the threshold.
        fields = list(extremes[0]) if extremes else list(next(rows(OUT / "long_ring-direct.csv"))) + ["fixture", "dominant_phase", "k_class", "paired_tree_ns"]
        writer = csv.DictWriter(stream, fieldnames=fields)
        writer.writeheader()
        writer.writerows(extremes)
    (HERE / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n")
    if "--performance-only" in sys.argv:
        print(json.dumps(summary["totals"], ensure_ascii=False, indent=2))
        return
    tests = (BUILD / "tests-release.log").read_text()
    test_count = sum(map(int, re.findall(r"test result: ok\. (\d+) passed;", tests)))
    assert test_count == 144
    assert "error:" not in (BUILD / "clippy.log").read_text()
    checkpoint = json.loads((HERE / "checkpoints.json").read_text())
    assert all(entry["equal"] for entry in checkpoint["cases"])
    lines = [
        "# 2026-11-21 取消轨迹树后的性能复测", "",
        "全部帧内轨迹已替换成直接停／动区间：1／2 区间内联，更多区间存连续数组；不再创建、共享或平衡轨迹树。",
        "本轮与保存的旧树二进制串行配对，覆盖相同的 425,356 个确定性输入，保留 4096／8192 个独立段。",
        f"新筛出的 **>10ms 为 {len(extremes):,} 帧**；同一窗口旧树为 **{summary['totals']['tree_over_10ms']:,} 帧**。",
        "本轮没有普遍、明显的加速：长环平均耗时几乎不变，空环、长链和失败撤销略升。超限帧的减少主要来自长环。",
        "[全部新超限帧](performance-direct-2026-11-21/over-10ms.csv) · [完整统计](performance-direct-2026-11-21/summary.json)",
        "", "## 各场景计时", "",
        "严格按 `frame_total_ns > 10,000,000` 筛选。下列百分比为平均耗时变化，负数表示降低；",
        "机器频率与其他进程负载未锁定，1 次配对回放的孤立尖峰不能用于估计稳定发生概率。", "",
        "| 场景 | 帧数 | 旧均值 ms | 新均值 ms | 变化 | 新 P99 ms | 新最大 ms | 旧 >10ms | 新 >10ms |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for label, g in summary["groups"].items():
        old, new = g["tree"], g["direct"]
        lines.append(f"| {LABELS.get(label, label)} | {new['n']:,} | {old['mean_ms']:.3f} | {new['mean_ms']:.3f} | {g['mean_change_percent']:+.1f}% | {new['p99_ms']:.3f} | {new['max_ms']:.3f} | {old['over_10ms']:,} | {new['over_10ms']:,} |")
    lines += ["", "## 新超限帧的阶段与交接量", "",
              "阶段分类取六个核心阶段中耗时最大的阶段；表示该帧的主要耗时位置，不能把单次计时直接当作因果证明。",
              "`K = pushes + pops` 是物品队列边界操作量，同一次段间交接通常计 2；失败帧按撤销前尝试工作计数。", "",
              "| 场景 | 新超限 | 主阶段：帧数 | K 分组：帧数 |",
              "| --- | ---: | --- | --- |"]
    for label, g in summary["groups"].items():
        if g["direct"]["over_10ms"]:
            phases = "；".join(f"{key.removesuffix('_ns')} {value}" for key, value in g["over_dominant_phase_counts"].items())
            ks = "；".join(f"{key}：{value}" for key, value in g["over_K_counts"].items())
            lines.append(f"| {LABELS.get(label, label)} | {g['direct']['over_10ms']:,} | {phases} | {ks} |")
    ring = summary["groups"]["alpha11_long_ring"]
    failed = summary["groups"]["cohort_rollback"]
    stable = summary["groups"]["segments_stable"]
    lines += ["",
              f"长环 {ring['direct']['over_10ms']:,} 个新超限帧中，{ring['over_dominant_phase_counts'].get('boundary_plan_ns', 0):,} 个以规划阶段最重，",
              f"另按交接量统计，{ring['over_K_counts'].get('0', 0):,} 个没有段间交接（K=0）。百万件场景则有 {stable['over_dominant_phase_counts'].get('motion_ns', 0)}／{stable['direct']['over_10ms']} 个超限帧以运动阶段最重。",
              f"提交后失败的 {failed['direct']['over_10ms']} 帧全部超限，均以规划阶段最重；总耗时还包含物品更新、提交和撤销。",
              "这些帧已没有轨迹树，且没有轨迹缓冲分配；剩余成本仍包括预测与前沿传播、规划数组、物品队列和事务工作。"]
    lines += ["", "## 本轮最大的十帧", "",
              "| 场景 | attempt | 新 ms | 对应旧 ms | 规划 ms | 运动 ms | 提交 ms | 撤销 ms | K |",
              "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"]
    for row in extremes[:10]:
        cols = [LABELS.get(row["case"], row["case"]), row["attempt"]] + [
            f"{int(row[key])/1e6:.3f}" for key in
            ["frame_total_ns", "paired_tree_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns", "rollback_ns"]
        ] + [row["K"]]
        lines.append("| " + " | ".join(cols) + " |")
    lines += ["", "## 表示与内存", "",
              "`Curve` 从一个 8 字节共享根变为 40 字节直接值，因此规划数组占用有所增加。内联轨迹不分配堆内存。",
              "连续数组支持任意区间数；查询累计端点使用二分定位，克隆、切片与拼接按区间数做线性工作，不再共享后缀。",
              "本轮压力夹具最大区间数为 1／2；三段及 1024 段验证的是正确性，未将它们的性能外推为长轨迹保证。",
              "补偿距离仍保留两个 f64；累计移动／停止时间反查保留首次达到量的时间语义。", "",
              f"本轮旧树累计创建 {totals['tree_nodes']:,} 个节点、申请 {totals['tree_bytes']:,} 字节；",
              f"新版所有压力帧轨迹树节点为 0，数组缓冲分配为 {totals['direct_buffers']:,} 次、{totals['direct_bytes']:,} 字节。",
              "累计申请字节不是常驻内存；内联值计入规划 scratch。scratch 是记录的规划数组容量之和，不是完整内存峰值；通用容器内存和进程 RSS 单独看。", "",
              "| 场景 | 最大区间数 | 旧 scratch 最大字节 | 新 scratch 最大字节 |",
              "| --- | ---: | ---: | ---: |"]
    for label, g in summary["groups"].items():
        lines.append(f"| {LABELS.get(label, label)} | {g['max_intervals']} | {g['scratch_tree_max_bytes']:,} | {g['scratch_direct_max_bytes']:,} |")
    lines += ["", "各进程的最大 RSS 与 macOS peak memory footprint 由 `/usr/bin/time -l` 实测。",
              "包括独立预热、初始化、计时、CSV 缓冲和最终校验，不能当作仅仿真帧的内存；RSS 与 footprint 也不能混用。", "",
              "| 夹具 | 旧最大 RSS MiB | 新最大 RSS MiB | 旧 peak footprint MiB | 新 peak footprint MiB |",
              "| --- | ---: | ---: | ---: | ---: |"]
    for case, memory in summary["process_memory"].items():
        values = [memory[mode][key] / (1024 * 1024)
                  for key in ["max_rss_bytes", "peak_memory_footprint_bytes"]
                  for mode in ["tree", "direct"]]
        lines.append("| " + case + " | " + " | ".join(f"{v:.2f}" for v in values) + " |")
    lines += ["", "## 正确性与复现", "",
              f"完整核心 release 单元／集成测试 {test_count} 项通过；核心 lib、tests、examples 的 release clippy `-D warnings` 通过。",
              "新增 1024 区间的逐点 follow／cap 与首次到达反查核验、sub-ULP 精度核验、三段准入与数组生命周期核验。",
              "合法小路口控制产生 3 个区间，以连续数组表示，所有数组在帧结束释放。它单独测试，未混入压力计时。",
              f"425,356 对正式帧逐字段匹配 {len(compared)} 个未改变含义的非计时字段，全部一致。",
              "另将相同源码夹具分别编译到替换前快照与新版，在未计时回放中对选定帧逐字节比较所有导出物品位置、预约及诊断结果。",
              f"共 {checkpoint['checkpoint_count']} 个检查点，{len(checkpoint['cases'])} 个场景均完全一致；详细 SHA 与检查点见 [checkpoint 对照](performance-direct-2026-11-21/checkpoints.json)。",
              "这些导出坐标是公开 f64；低位补偿精度另由单元测试和既有随机参考测试核验。",
              "性能夹具每次结束均完整 validate；失败夹具还检查完整导出状态等于初态与全部撤销条目恢复。",
              "五个固定规模场景各 10,000 帧，预热 32 帧后重建；拓扑 3100 次编辑×121 帧，保持闭环／切段／连接／断链的编辑帧和后续帧分别统计；",
              "失败撤销为预热 32 帧后 256 次 AfterCommit。两种表示共 850,712 个正式计时样本。",
              "计时包含记录入缓冲，排除 CSV 批量写出；阈值筛选不使用 loop_total_ns。", "",
              "保留旧的 trajectory_nodes／trajectory_released／query_depth 列供历史读取，新版均为 0。",
              "trajectory_queries 在新版计的是直接查值／反查／移动起点调用，不再计树递归，不能逐项与旧查询次数等同。",
              "trajectory_bytes 改为连续数组容量申请字节；新增 trajectory_buffers、trajectory_buffers_released、max_trajectory_intervals。",
              "缓冲计数按初始申请、克隆和扩容代次统计；扩容可能原地完成，不等同于系统 malloc／free 次数。",
              "脚本与 CSV 都保存到工作区，构建产物、未计时完整快照和完整日志保存在 `/tmp/rust-conveyor-direct-20261121/`。", "",
              "```sh",
              "CARGO_TARGET_DIR=/tmp/rust-conveyor-direct-20261121/target cargo test --release --lib --tests",
              "CARGO_TARGET_DIR=/tmp/rust-conveyor-direct-20261121/target cargo build --release --examples",
              "cp /tmp/rust-conveyor-direct-20261121/target/release/examples/trajectory_leaf_retest /tmp/rust-conveyor-direct-20261121/direct",
              "python3 docs/reports/performance-direct-2026-11-21/run.py",
              "python3 docs/reports/performance-direct-2026-11-21/checkpoints.py",
              "python3 docs/reports/performance-direct-2026-11-21/analyze.py",
              "```", "",
              "运行脚本拒绝覆盖已有 CSV；复跑需选新的输出目录。旧树时间对照用本次修改前保留的默认二进制，SHA 与上次报告一致。",
              "[运行身份与完整命令](performance-direct-2026-11-21/runs.json) · [原始 CSV](../../results/trajectory-direct-2026-11-21/)",
              "· [实现](../../src/trajectory.rs) · [复跑脚本](performance-direct-2026-11-21/run.py)", ""]
    report = ROOT / "docs/reports/2026-11-21-direct-trajectory-performance.md"
    report.write_text("\n".join(lines))
    manifest_paths = sorted(OUT.glob("*.csv")) + [HERE / "summary.json", HERE / "over-10ms.csv", HERE / "runs.json", HERE / "checkpoints.json", report]
    verification = {"paired_inputs": paired, "compared_field_count": len(compared), "release_tests_passed": test_count,
                    "clippy_passed": True, "tree_nodes_in_direct": 0, "buffer_counts_balanced": True,
                    "fresh_over_10ms": len(extremes),
                    "sha256": {str(path.relative_to(ROOT)): sha(path) for path in manifest_paths}}
    (HERE / "verification.json").write_text(json.dumps(verification, indent=2) + "\n")
    print(json.dumps({"paired": paired, "totals": summary["totals"], "groups": {
        k: {"old": v["tree"], "new": v["direct"]} for k, v in summary["groups"].items()}}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
