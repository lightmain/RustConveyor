from pathlib import Path
import json

ROOT=Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT=Path("/tmp/rust-conveyor-buffer-reuse")
a=json.loads((OUT/"analysis.json").read_text())
t=a["timing"]
alloc=a["allocations"]
def triplet(s):
    return " / ".join(f'{s[k]:.4f}' for k in ["mean_ms","p99_ms","max_ms"])
def change(before,after):
    return f"{(after/before-1)*100:+.1f}%"
lines=[
"# 固定容量事件与规划缓冲复用（2026-11-21）",
"",
"本轮已实现候选内联存储、离开事件容器池、批次及每帧工作区复用，并移除重复的目标集合、组内映射和提交赢家映射。"
"修改前基线包含此前查询复用优化，未用 HEAD 替代当前基线；未提交或 push。",
"",
"## 已实现",
"",
"- `InlineVec<T, N>` 使用安全 Rust 的 `[Option<T>; N]`，候选上限 3、离开事件上限 2。溢出返回 `Error::Invariant`。"
"不新增依赖，不改变 `speed × dt ≤ minimum` 的事件边界。",
"- 候选直接内联在批次容器。离开事件使用每个 Simulator 独立的两槽 Box 池："
"空 Motion 不申请事件容器，首个事件才租用；Drop 先清空事件、释放轨迹，再归还空容器。"
"池内不保留对自身的 Rc，避免引用环；handoff 直接移交原事件容器。",
"- `Graph` 保留每组已排序的汇合目标和全局对象对应的组/组内索引。"
"Producer 仍参与空队列来源的竞争；候选冻结、请求、替换、发布和通知顺序保持一致。",
"- `BatchBuffers` 复用 candidates、next、selected、queue、held、motions。"
"held 按目标 slot 直接索引，每批仅重置该组目标；motions 在发布时 drain，保留容器容量。",
"- 成功路径在提取最终计划对象时清空对应工作区 slot，合并遍历，避免另扫全局数组；"
"错误路径仍完整清理轨迹和对象。held 只保存标量索引，下一批使用前重置对应目标。",
"- 每个 Simulator 复用 motions/frontiers/gates/winners/producers、ready/pending/seeds 和最终计划对象 Vec。"
"普通路径按原排序填充种子缓冲。",
"- 计划对象缓冲由 `FramePlan::Drop` 在执行结束或错误退出时归还；规划错误也归还工作区并释放其中的轨迹。",
"- 提交按已缓存输出 slot 读取计划赢家；收尾直接遍历计划对象。",
"",
"本轮未实现 AVL 节点或长轨迹池。含借用的 FrameViews 仍每帧重新建立。"
"保留容量意味着峰值容量会留到 Simulator 销毁，拓扑缩小时不会立即收缩。",
"",
"## 干净版本性能",
"",
"每个场景、每个版本为两轮 × 2,000 帧，共 4,000 帧。"
"第一轮 before→after，第二轮 after→before，各场景逐个串行执行。"
"每次用另一实例预热 120 帧后丢弃，再从相同初态重建；因此首帧建缓存也计入统计。"
"原始 Recorder、墙钟及线程 CPU 记录在内存缓冲，计时阶段不输出 CSV。"
"干净驱动没有 allocator 探针，计时期间没有并行编译或状态检查。",
"",
"下表为 step 外部墙钟，单位 ms；每格依次为均值 / P99 / 本样本最大值。"
"P99 使用最近秩 `ceil(0.99 × N)`。",
"",
"| 场景 | 修改前 | 修改后 | 均值变化 |",
"|---|---:|---:|---:|",
]
for case in t:
    b,c=[t[case][v]["all"]["wall_ns"] for v in ["before","after"]]
    lines.append(f"| {case} | {triplet(b)} | {triplet(c)} | {change(b['mean_ms'],c['mean_ms'])} |")
lines+=["","`cohort` 是 8,192 个抽象对象的分流再汇合夹具；"
"`centerline_merges` 是 1,024 组实际中心线汇合。"
"`long_ring` 的 8,192 个抽象对象与 `centerline_long_ring` 的压缩产品中心线"
"属于不同表示，不能把它们的绝对耗时当同一实现的前后对比。",
"",
"| 分流再汇合：单轮墙钟均值 / P99 / 最大值（ms） | 修改前 | 修改后 |",
"|---|---:|---:|"]
for repeat in ["1","2"]:
    b,c=[t["cohort"][v]["repeats"][repeat]["wall_ns"] for v in ["before","after"]]
    lines.append(f"| 第 {repeat} 轮 | {triplet(b)} | {triplet(c)} |")
lines+=["","| 分流再汇合：K 分组 | 样本数/版本 | 修改前墙钟均值 / P99 / 最大值（ms） | 修改后 | 修改前→后规划均值（ms） |",
"|---|---:|---:|---:|---:|"]
for k,b in t["cohort"]["before"]["by_K"].items():
    c=t["cohort"]["after"]["by_K"][k]
    lines.append(f"| {k} | {b['wall_ns']['n']} | {triplet(b['wall_ns'])} | {triplet(c['wall_ns'])} | "
                 f"{b['boundary_plan_ns']['mean_ms']:.4f} → {c['boundary_plan_ns']['mean_ms']:.4f} |")
lines+=["","K 是本帧 queue push+pop 总次数。稳定期同步重负载仍每 15 帧出现，K=16384；"
"工作区复用减少其处理成本，保留物理事件相位和同帧事件量。",
"",
"| 场景 | 修改前 CPU 均值 / P99 / 最大值（ms） | 修改后 |",
"|---|---:|---:|"]
for case in t:
    b,c=[t[case][v]["all"]["cpu_ns"] for v in ["before","after"]]
    lines.append(f"| {case} | {triplet(b)} | {triplet(c)} |")
lines+=["","未固定 CPU 核、频率或其他系统负载。最大值仅表示本次观测样本，"
"有系统调度波动；完整两轮及按 K 分组数据保留，不能把历史报告的另一轮绝对时间混入本次收益。",
f"分流再汇合修改后的最慢帧是第 {t['cohort']['after']['max_frame']['repeat']} 轮"
f" attempt={t['cohort']['after']['max_frame']['attempt']}、K={t['cohort']['after']['max_frame']['K']}："
f"墙钟 {t['cohort']['after']['max_frame']['wall_ns']/1e6:.3f} ms，"
f"同帧线程 CPU {t['cohort']['after']['max_frame']['cpu_ns']/1e6:.3f} ms。"
"整组最大值的下降幅度小于 P99，不能用另一阶段的更低最大值替代正式结果。",
"",
"## 独立分配统计",
"",
"另用 System global allocator 计数，分别重放 400 帧。下面排除首帧，按 K 分组取均值。"
"alloc 包含 alloc_zeroed、不包含 realloc；累计申请字节包含 realloc 的新大小。"
"探针只在 step 区间计数，建场景、写结果和校验不计入；探针耗时不进入上表。",
"",
"| 场景 / K | alloc 次数：前→后 | realloc 次数：前→后 | 累计申请字节：前→后（MB） |",
"|---|---:|---:|---:|"]
for case in alloc:
    for k,b in alloc[case]["before"]["by_K"].items():
        if case=="long_ring" and int(k) not in [0,max(map(int,alloc[case]["before"]["by_K"]))]:
            continue
        c=alloc[case]["after"]["by_K"][k]
        lines.append(f"| {case} / {k} | {b['alloc_calls']:.2f} → {c['alloc_calls']:.2f} | "
                     f"{b['realloc_calls']:.2f} → {c['realloc_calls']:.2f} | "
                     f"{b['alloc_bytes']/1e6:.3f} → {c['alloc_bytes']/1e6:.3f} |")
lines+=["","这些是累计 allocator 请求，不能解释为 RSS 或存活内存。"
"仍有队列身份索引、事务与 FrameViews 分配；不能称整个 step 已实现零分配。",
"表格排除首帧但保留之后的池扩容。另取 attempt 200–399："
f"cohort / K=16384 的 alloc 均值为 {alloc['cohort']['before']['late_by_K']['16384']['alloc_calls']:.2f}"
f" → {alloc['cohort']['after']['late_by_K']['16384']['alloc_calls']:.2f}，"
f"realloc 为 {alloc['cohort']['before']['late_by_K']['16384']['realloc_calls']:.2f}"
f" → {alloc['cohort']['after']['late_by_K']['16384']['realloc_calls']:.2f}。"
"完整早期扩容仍在上表和原始记录中。",
"",
"`long_ring` 的分配表展示 K=0 和采样中的最大 K，其余分组见 analysis.json。",
"",
"| 场景 | 400 帧累计净申请差值：修改后−前（MiB） |",
"|---|---:|"]
for case in alloc:
    net=alloc[case]["after"]["counted_net_bytes_after_400"]-alloc[case]["before"]["counted_net_bytes_after_400"]
    lines.append(f"| {case} | {net/2**20:.3f} |")
lines+=["",
"累计净申请为每个 step 的申请字节减释放字节再累计；前后世界状态相同。"
"这个差值反映本轮新增拓扑缓存和保留工作区的 allocator payload，"
"不包含 allocator 内部开销、区间外释放或 RSS，也不表示相对于修改前瞬时峰值的内存差。",
"事件池与规划 Vec 会保留峰值容量。候选内联使批次存储增大，但空 Motion 只保留紧凑的可选租借句柄。"
"scratch_bytes 现在包含最终计划对象 Vec，修改前未包含这一项，故不直接把两版 scratch_bytes 当相同口径的峰值。",
"",
"## 验证及复现",
"",
"- `cargo test --workspace --release`：170 项现有测试全部通过，包括端点离开、三出口、替换重试、中心线 handoff、编辑和故障停止。",
"- `cargo clippy --workspace --all-targets --release -- -D warnings` 和 `cargo fmt --all -- --check` 通过。",
"- 9 个场景合计 8,300 帧逐帧 validate；公开位置/gap/owner 浮点位、端口、优先级、预留、诊断指纹和全部非内存 PlanningWork 一致。",
"- 8 种条件故障的触发帧、部分状态和诊断一致；后续 step 返回 Stopped。",
"- 所有正式计时对应帧的非时间、非内存 Recorder 字段一致。",
"",
"状态指纹使用 64 位 DefaultHasher，未宣称保存或比较全部私有补偿位。"
"诊断开启的状态对照与关闭诊断的干净计时分开运行。",
"",
"证据目录：[buffer-reuse-2026-11-21](buffer-reuse-2026-11-21/)。"
"保存完整前后输入快照及哈希、仅本轮 implementation.patch、原始 CSV/clocks/work、"
"状态及故障输出、allocator 原始记录、构建/测试日志、分析 JSON 和生成脚本。",
"输入快照保留原 workspace 的 Cargo.toml/Cargo.lock；计时副本仅移除 viewer workspace，"
"独立 crate 的实际 Cargo 文件另存 compiled-manifests.json，双方使用相同驱动与配置。",
"",
"在证据目录执行 `python3 verify.py` 可离线复核证据、状态对照及 P99/最大值。"
"`python3 reproduce.py --measure` 会从归档输入构建独立副本，重新执行检查、正反序计时与分配计数；"
"可用 `--out /tmp/<新目录>` 指定复现位置。新的绝对时长以该次机器状态为准。",
]
cohort_before,cohort_after=[t["cohort"][v]["all"]["wall_ns"] for v in ["before","after"]]
lines[4:4]=[
    "分流再汇合的均值 / P99 / 样本最大值："
    f"{triplet(cohort_before)} → {triplet(cohort_after)} ms；"
    f"分别变化 {change(cohort_before['mean_ms'],cohort_after['mean_ms'])} / "
    f"{change(cohort_before['p99_ms'],cohort_after['p99_ms'])} / "
    f"{change(cohort_before['max_ms'],cohort_after['max_ms'])}。",
    "",
]
regressions=[(case,t[case]["before"]["all"]["wall_ns"]["mean_ms"],
                   t[case]["after"]["all"]["wall_ns"]["mean_ms"])
             for case in t if t[case]["after"]["all"]["wall_ns"]["mean_ms"] >
                              t[case]["before"]["all"]["wall_ns"]["mean_ms"]]
lines += ["", "## 实现取舍与复测记录", "",
          "第一版把两槽离开事件直接内联到每个 Motion。虽然明显减少申请，"
          "却使空计划和全局数组变大，部分场景出现回退。正式结果采用紧凑事件租借容器，"
          "并合并成功路径的清理遍历；第一版数据和源码保留在 pilot.tar.gz，"
          "仅紧凑事件池、尚未合并清理时的复测保留在 compact-pilot.tar.gz。",
          ""]
if regressions:
    lines.append("本次仍观测到均值上升的场景：" +
                 "，".join(f"{case} {change(b,c)}" for case,b,c in regressions) +
                 "。这属于正式样本的结果，不能宣称所有场景都更快；"
                 "可结合线程 CPU、两轮顺序及按 K 分组判断。")
else:
    lines.append("本次六个场景的墙钟均值均下降；该结论限于本机本轮采样。")
lines.append("各场景的尾部也并非全部下降；完整 P99 和最大值见上表。"
             "本轮主要收益是分流汇合的规划与临时分配成本降低，"
             "仍保留每 15 帧的同步转移相位。后续如继续优化普通稳定场景，"
             "应以单独的前后对照检查规划和缓存访问成本。")
(ROOT/"docs/reports/2026-11-21-buffer-reuse.md").write_text("\n".join(lines)+"\n")
print("Wrote docs/reports/2026-11-21-buffer-reuse.md")
