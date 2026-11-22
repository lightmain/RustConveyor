#!/usr/bin/env python3
"""Summarize real-window samples without interpreting CPU times as GPU times."""
import json
import math
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EVIDENCE = ROOT / "docs/reports/alpha-1.2"
METRICS = [
    "core_ns", "item_extract_ns", "descriptions_ns", "shared_update_ns",
    "tessellation_ns", "mesh_prepare_ns", "host_cpu_ns", "interval_ns",
]


def percentiles(values):
    ordered = sorted(values)
    return {
        name: ordered[min(len(ordered) - 1, math.ceil(len(ordered) * q) - 1)]
        for name, q in [("p50", .5), ("p95", .95), ("p99", .99), ("max", 1)]
    }


def process_time(log):
    match = re.search(r"([\d.]+)\s+real\s+([\d.]+)\s+user\s+([\d.]+)\s+sys", log)
    return dict(zip(["real_seconds", "user_seconds", "system_seconds"],
                    map(float, match.groups()))) if match else None


def main():
    result = {}
    lines = [
        "# alpha-1.2 配对实测",
        "",
        "每案例独立初始化；预热 120 次更新，采样 600 次；同机 release、DPR 2、"
        "1280×820、垂直同步。每更新固定推进 1/60 秒；暂停案例不推进。",
        "数值单位为微秒，分位采用 nearest rank。原始纳秒样本见各 profile 目录。",
        "",
        "| 前端 | 案例 | 核心 p50/p95 | 物品提取 p50/p95 | 绘制描述 p50/p95 | 共享更新 p50/p95/p99/max | 帧间隔 p50/p95/p99/max |",
        "| --- | --- | --- | --- | --- | --- | --- |",
    ]
    for host in ["eframe", "native", "painter"]:
        samples = json.loads((EVIDENCE / f"profile-{host}/samples.json").read_text())
        grouped = {}
        for sample in samples:
            grouped.setdefault(sample["case"], []).append(sample)
        cases = {}
        for case, rows in grouped.items():
            assert len(rows) == 600
            expected_frames = [0] * 600 if case == "paused" else list(range(121, 721))
            assert [row["frame"] for row in rows] == expected_frames, (host, case, "frame sequence")
            summary = {metric: percentiles([r[metric] for r in rows]) for metric in METRICS}
            summary["interval_minus_shared_update_ns"] = percentiles([
                max(0, r["interval_ns"] - r["shared_update_ns"]) for r in rows
            ])
            edits = [r["edit_ns"] for r in rows if r["edit_ns"]]
            assert len(edits) == (20 if case == "running_edits" else 0)
            summary["edits"] = {"count": len(edits), **(percentiles(edits) if edits else {})}
            summary["samples"] = len(rows)
            summary["cells"] = [min(r["cells"] for r in rows), max(r["cells"] for r in rows)]
            summary["items"] = [min(r["items"] for r in rows), max(r["items"] for r in rows)]
            cases[case] = summary

            def cell(metric, names=("p50", "p95")):
                return "/".join(f"{summary[metric][n] / 1000:.1f}" for n in names)

            lines.append(
                f"| {host} | {case} | {cell('core_ns')} | {cell('item_extract_ns')} | "
                f"{cell('descriptions_ns')} | {cell('shared_update_ns', ('p50','p95','p99','max'))} | "
                f"{cell('interval_ns', ('p50','p95','p99','max'))} |"
            )
        log = (EVIDENCE / f"profile-{host}.log").read_text()
        rss = re.search(r"(\d+)\s+maximum resident set size", log)
        footprint = re.search(r"(\d+)\s+peak memory footprint", log)
        result[host] = {
            "cases": cases,
            "run": json.loads((EVIDENCE / f"profile-{host}/run.json").read_text()),
            "maximum_rss_bytes": int(rss[1]) if rss else None,
            "peak_footprint_bytes": int(footprint[1]) if footprint else None,
            "idle": json.loads((EVIDENCE / f"idle-{host}/idle.json").read_text()),
            "process_time": process_time(log),
            "idle_process_time": process_time((EVIDENCE / f"idle-{host}.log").read_text()),
        }
    lines.extend([
        "",
        "全部指标的 p50/p95/p99/max、20 次运行中编辑样本、内存峰值和启动到首个更新"
        "耗时见 [performance.json](performance.json)。",
        "",
        "`descriptions_ns` 包含格/线臂遍历、图元与文字布局，排除了单列的物品位置提取；"
        "`shared_update_ns` 包含这些阶段及面板、输入和模拟。Bevy 的 tessellation / "
        "mesh_prepare 分别是三角化与 Mesh 资产准备，缓存命中时为零。",
        "",
        "eframe `host_cpu_ns` 来自上一帧 IntegrationInfo（UI 更新与绘制）；"
        "Bevy 是 First 到 Last 的主世界调度跨度，不含独立 RenderApp/GPU 执行。"
        "二者不是相同计时边界，不能用此列直接宣称完整 CPU/GPU 性能收益。",
        "实际帧间隔覆盖宿主、提交、等待和同步；`interval_minus_shared_update_ns` "
        "是未分解余量，不能单独归为同步等待或 GPU 时间。未采集 GPU 时间。",
        "",
        "暂停案例强制重绘以比较相同采样节奏；不能据此推断自然空闲时的耗电。",
        "另做约 5 秒自然空闲探针，只请求测量截止时的唤醒；"
        "更新次数与实际时长见 JSON 的 idle 字段。Painter 是 Bevy 宿主中的 egui 画布对照。",
        "process_time / idle_process_time 是整进程（含启动）的 user/sys/real 秒数，"
        "不是单帧 CPU 时间，也不是设备耗电量。",
    ])
    (EVIDENCE / "performance.json").write_text(json.dumps(result, indent=2))
    (EVIDENCE / "performance.md").write_text("\n".join(lines) + "\n")
    print(json.dumps({h: {"rss_bytes": v["maximum_rss_bytes"], "run": v["run"]} for h, v in result.items()}, indent=2))


if __name__ == "__main__":
    main()
