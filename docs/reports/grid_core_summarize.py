"""Validate and summarize the grid_bench CSV using only the standard library."""
import argparse
import csv
import hashlib
import json
import math
from collections import defaultdict
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("csv", type=Path)
    parser.add_argument("output_prefix", type=Path)
    args = parser.parse_args()
    groups = defaultdict(list)
    with args.csv.open() as source:
        for raw in csv.DictReader(source):
            assert None not in raw and all(v is not None for v in raw.values()), raw
            row = {
                k: v if k in ("case", "success") else int(v)
                for k, v in raw.items()
            }
            success = row["success"] == "true"
            assert row["success"] in ("true", "false")
            assert row["requests"] <= row["candidates"]
            assert row["finalizations"] == row["objects"]
            assert row["undo_entries"] == row[
                "undo_released" if success else "undo_restored"
            ]
            if row["case"] in ("grid_idle", "split_items", "split_rollback",
                               "empty_branches", "cohort_rollback"):
                assert row["geometry_reads"] == row["geometry_visits"] == 0
            if row["case"] in ("grid_cut", "grid_join"):
                assert row["geometry_moves"] <= 256
                assert row["geometry_visits"] < 1024
            assert success == (row["case"] not in ("split_rollback", "cohort_rollback"))
            groups[(row["case"], row["n"])].append(row)
    records = []
    for (case, n), rows in sorted(groups.items()):
        samples = [r["sample"] for r in rows]
        assert samples == list(range(len(rows))), (case, n, samples)
        times = sorted(r["total_ns"] for r in rows)
        record = dict(case=case, n=n, samples=len(rows))
        for name, q in (("p50_ns", .5), ("p95_ns", .95), ("p99_ns", .99)):
            record[name] = times[math.ceil(q * len(times)) - 1]
        record["max_ns"] = times[-1]
        record["max_work"] = {
            k: max(r[k] for r in rows)
            for k in rows[0] if k not in ("case", "n", "sample", "success")
        }
        records.append(record)
    expected = {
        (case, n)
        for case, sizes in (
            ("grid_idle", (1024, 16384, 1000000)),
            ("grid_cut", (1024, 16384, 1000000)),
            ("grid_join", (1024, 16384, 1000000)),
            ("split_items", (1024, 16384, 1000000)),
            ("split_rollback", (1024, 16384, 1000000)),
            ("empty_branches", (16, 256, 4096)),
            ("cohort_rollback", (16, 256, 4096)),
        ) for n in sizes
    }
    assert groups.keys() == expected
    summary = dict(
        source=str(args.csv), sha256=hashlib.sha256(args.csv.read_bytes()).hexdigest(),
        rows=sum(len(rows) for rows in groups.values()), groups=records,
        timing="Simulator frame_total_ns; CSV formatting/I/O excluded",
        quantiles="nearest rank",
        scratch="tracked vector capacity plus tree payload; excludes container overhead and short-lived SCC temporaries",
    )
    args.output_prefix.with_suffix(".json").write_text(
        json.dumps(summary, indent=2) + "\n"
    )
    lines = [
        "# 方格与多出口核心实测汇总", "",
        f"有效采样 {summary['rows']:,} 行，21 组；原始 CSV SHA-256：`{summary['sha256']}`。",
        "时间单位 µs；使用最近秩分位。CSV 格式化和 I/O 不计入帧耗时。",
        "失败组在提交阶段后撤销，测量完整失败尝试；不能当作成功帧吞吐量。", "",
        "| 案例 | 规模 | 样本 | p50 | p95 | p99 | 最大 |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for r in records:
        quantiles = " | ".join(f"{r[k] / 1000:.3f}" for k in
                               ("p50_ns", "p95_ns", "p99_ns", "max_ns"))
        lines.append(f"| {r['case']} | {r['n']:,} | {r['samples']} | {quantiles} |")
    lines.extend([
        "", "完整工作量上限见同名 JSON。汇总程序核对：R≤Q、定稿数、日志释放/恢复、",
        "正常帧零几何访问、切合接缝≤256格搬运、成功/失败类型及样本连续性。",
        "scratch_bytes 是已计容器容量与树载荷估计，不是完整堆分配或 RSS。",
    ])
    args.output_prefix.with_suffix(".md").write_text("\n".join(lines) + "\n")
    print(f"validated {summary['rows']} rows in {len(records)} groups")


if __name__ == "__main__":
    main()
