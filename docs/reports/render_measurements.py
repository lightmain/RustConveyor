"""Render and verify the completed measurement summary using only stdlib."""
import csv
import json
import re
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REPORTS = ROOT / "docs" / "reports"
summary = json.loads((ROOT / "results" / "summary.json").read_text())
groups = summary["groups"]
expected_rows = {
    "simulate.csv": 10_000,
    "scaling.csv": 2_150_000,
    "edits.csv": 3_050_600,
    "mixed.csv": 500_000,
    "junction.csv": 150_000,
    "rollback.csv": 400_000,
    "diagnostics.csv": 10_000,
}
by_file = defaultdict(list)
for group in groups:
    by_file[group["file"]].append(group)
assert len(groups) == 61
assert {name: sum(g["rows"] for g in data) for name, data in by_file.items()} == expected_rows
assert sum(g["expected_failures"] for g in groups) == 401_429
for field in ("unexpected_failures", "timing_errors", "storage_bound_errors"):
    assert sum(g[field] for g in groups) == 0, field
for g in groups:
    assert g["repeats"] == (1 if g["file"] in ("simulate.csv", "diagnostics.csv") else 5)
    if g["case"] == "cut":
        assert g["max_moved_items"] <= 64
    if g["case"] == "connect":
        assert g["max_moved_items"] <= 256
    if g["case"] in ("edit_first_frame", "edit_followup"):
        assert g["max_moved_items"] == 0
for name, trailer in summary["drains"].items():
    match = re.fullmatch(r"# final_drain_ns=(\d+),rows=(\d+),flushes=(\d+)", trailer)
    assert match and int(match[2]) == expected_rows[name + ".csv"], name
runtime = (REPORTS / "benchmark-runtime.log").read_text()
assert len(re.findall(r"^END \w+ exit=0 ", runtime, re.M)) == 7

with (ROOT / "results" / "diagnostics.csv.alloc.csv").open() as stream:
    allocation = list(csv.DictReader(stream))
assert len(allocation) == 10_002
assert allocation[0]["phase"] == "initialization"
assert allocation[-1]["phase"] == "teardown"
assert int(allocation[-1]["live_nodes"]) == 0
created = sum(int(row["allocated_nodes"]) for row in allocation)
released = sum(int(row["released_nodes"]) for row in allocation)
assert created == released


def us(value):
    return f"{value / 1000:.3f}"


def timing(g, name):
    return " | ".join(us(g[f"{name}_{p}_ns"]) for p in ("p50", "p95", "p99", "max"))

with (ROOT / "results" / "simulate.csv").open() as stream:
    baseline_rows = list(csv.DictReader(line for line in stream if not line.startswith("#")))
baseline_ordinary = sorted(
    int(row["loop_total_ns"]) for i, row in enumerate(baseline_rows)
    if i == 0 or i % 8192 != 0
)
baseline_output = [
    row for i, row in enumerate(baseline_rows) if i > 0 and i % 8192 == 0
]
assert len(baseline_ordinary) == 9999 and len(baseline_output) == 1
ordinary_quantiles = " | ".join(
    us(baseline_ordinary[(len(baseline_ordinary) - 1) * p // 100])
    for p in (50, 95, 99, 100)
)

lines = [
    "# 正式测量完整明细",
    "",
    "由 `python3 docs/reports/render_measurements.py` 从 `results/summary.json` 生成。",
    "时间单位均为微秒；每组重复合并后排序，分位值下标为 `(样本数−1)×p//100`。",
    "B/I/M/J 表示每次重复开始前的实际规模，Q 和树高是测量中的最大值。",
    "rollback 组全部是主动注入的失败尝试；diagnostics 组含成功编辑和预期失败，"
    "其时间仅用于诊断，不作为正常帧性能结论。",
    "",
    f"通过校验：{len(groups)} 组、{sum(expected_rows.values()):,} 行、"
    "401,429 次预期失败、零意外失败、零时间字段不一致、零 Q 上界违反。",
    "切断搬运≤64、连接搬运≤256；编辑后普通跟踪帧搬运为零。",
    "所有 CSV 有完整排空尾记录；七条正式命令退出码均为零；诊断 AVL 创建/析构相等。",
    "",
    "## 入口基线 CSV 输出拆分",
    "",
    "原始完整循环最大 3,084.458 µs 来自 attempt=8192 的 8192 条批量输出，"
    "该轮模拟帧为 2.333 µs。普通轮与输出轮分别展示；下文完整循环分布仍包含全部输出轮。",
    "",
    "| 分组 | 样本 | 循环 p50 | p95 | p99 | max |",
    "| --- | ---: | ---: | ---: | ---: | ---: |",
    f"| 未触发 CSV 批量输出 | {len(baseline_ordinary)} | {ordinary_quantiles} |",
    f"| CSV 批量输出 | 1 | {us(int(baseline_output[0]['loop_total_ns']))} | "
    f"{us(int(baseline_output[0]['loop_total_ns']))} | "
    f"{us(int(baseline_output[0]['loop_total_ns']))} | "
    f"{us(int(baseline_output[0]['loop_total_ns']))} |",
    "",
    "## 帧与完整循环",
    "",
    "| 文件/案例 | B | I | M | J | 样本 | 重复 | 帧 p50 | p95 | p99 | max | 循环 p50 | p95 | p99 | max |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
]
for g in groups:
    lines.append(
        f"| {g['file']}/{g['case']} | {g['B']} | {g['I']} | {g['M']} | {g['J']} | "
        f"{g['rows']} | {g['repeats']} | {timing(g, 'frame')} | {timing(g, 'loop')} |"
    )
lines.extend([
    "",
    "## 工作量与存储",
    "",
    "访问节点计数包含局部撤销快照保存，不是唯一节点数量。"
    "访问记录计数包括固定叶子扫描与搬运，不是每帧物理推进的物品数。"
    "`allocated_nodes/released_nodes` 工作计数描述队列操作；实际堆生命周期以独立分配 CSV 为准。",
    "",
    "| 案例 | B | M | J | 节点 max | 叶子 max | 记录 max | 搬运 max | 覆盖 max | K max | undo max | Q min/max | Q 首/末 | 高 max | 数值修正总数 |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- | ---: | ---: |",
])
for g in groups:
    lines.append(
        f"| {g['case']} | {g['B']} | {g['M']} | {g['J']} | {g['max_visited_nodes']} | "
        f"{g['max_visited_blocks']} | {g['max_visited_items']} | {g['max_moved_items']} | "
        f"{g['max_lazy_covers']} | {g['max_K']} | {g['max_undo_entries']} | "
        f"{g['min_Q']}/{g['max_Q']} | {g['first_Q']}/{g['last_Q']} | "
        f"{g['max_height']} | {g['numerical_repairs']} |"
    )
lines.extend(["", "## 各阶段分位", ""])
for g in groups:
    lines.extend([
        f"### {g['file']} / {g['case']} / B={g['B']}, I={g['I']}, M={g['M']}, J={g['J']}",
        "",
        "| 阶段 | p50 | p95 | p99 | max |",
        "| --- | ---: | ---: | ---: | ---: |",
    ])
    for name in ("frame", "loop", "edit", "plan", "motion", "commit", "stats", "rollback", "record", "finalize"):
        lines.append(f"| {name} | {timing(g, name)} |")
    lines.append("")
lines.extend([
    "## 最终排空与实际分配",
    "",
    "| 文件 | 尾记录 |",
    "| --- | --- |",
])
for name, trailer in summary["drains"].items():
    lines.append(f"| {name}.csv | `{trailer}` |")
phases = defaultdict(list)
for row in allocation:
    phases[row["phase"]].append(row)
lines.extend([
    "",
    "| 分配阶段 | 行数 | 创建节点总数 | 请求字节总数 | 析构节点总数 | 存活 min/max | 峰值节点 |",
    "| --- | ---: | ---: | ---: | ---: | --- | ---: |",
])
for phase, rows in phases.items():
    live = [int(row["live_nodes"]) for row in rows]
    lines.append(
        f"| {phase} | {len(rows)} | {sum(int(r['allocated_nodes']) for r in rows)} | "
        f"{sum(int(r['allocated_node_bytes']) for r in rows)} | "
        f"{sum(int(r['released_nodes']) for r in rows)} | {min(live)}/{max(live)} | "
        f"{max(int(r['peak_nodes']) for r in rows)} |"
    )
lines.extend([
    "",
    f"所有阶段合计创建 {created:,} 个 AVL 节点、析构 {released:,} 个，整实例析构后为零。",
    "请求字节只统计 NodeCell 与 Rc 头，未统计标准库集合、叶子/日志数组和拓扑链接；"
    "它是累计请求量，不等于峰值内存。进程 RSS 见 allocation-runtime.log。",
    "",
])
(REPORTS / "measurements.md").write_text("\n".join(lines))
print(f"Verified {len(groups)} groups, {sum(expected_rows.values()):,} rows; rendered measurements.md")
