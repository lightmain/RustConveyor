"""Render the reviewable report from validated measurements; no invented data."""
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


def load(name):
    return json.loads((HERE / f"{name}.json").read_text())


def q(values):
    return " | ".join(f"{values[k]/1000:,.3f}" for k in ("p50", "p95", "p99", "max"))


def oldq(g):
    return {k: g[f"frame_total_ns_{k}"] for k in ("p50", "p95", "p99", "max")}


def table(lines, headings, records):
    lines += ["", "| " + " | ".join(headings) + " |",
              "| " + " | ".join("---" if i == 0 else "---:" for i in range(len(headings))) + " |"]
    lines += ["| " + " | ".join(map(str, row)) + " |" for row in records]
    lines += [""]


def main():
    core, grid, current, tails, manifest = map(load, (
        "core-summary", "grid-summary", "current-summary", "tail-summary", "manifest"))
    gs = core["groups"]
    t = {r["run"]: r for r in tails["runs"]}
    revision = manifest["revision"]
    count = core["rows"] + grid["rows"] + current["c1_rows"] + current["edit_rows"] + tails["rows"]
    lines = [
        "# RustConveyor 性能重新测试报告", "",
        "测试日期：2026-11-19（本地时间；各命令实际起止见 manifest）。",
        f"被测版本：`{revision}`。当前中心线仲裁为 C1 公平轮换与优先级版本。", "",
        f"本轮完成 **{count:,} 条正式性能采样**：8 套原矩阵、21 组方格核心、"
        "当前 C1 场景、运行中增删建筑和尾延迟对照。另有场景行为核验与预热，不混入性能样本。",
        "所有命令串行执行，未启动 GUI。完整矩阵使用原样本量，未用历史结果替代新采样。", "",
        "环／链原CLI在旧设备夹具的构建阶段失败；本轮将夹具的新对象标识从两个适配为一个，"
        "以同一 release rlib 和原 Recorder 重跑完整18组。生产源码与原始二进制保持不变；"
        "原失败运行及其250,000条部分采样另存，不混入正式分位。", "",
        "## 1. 测试范围、术语与计时口径", "",
        "release 构建使用仓库原配置（优化构建，`debug=1`）。机器为 Apple M4 Pro，"
        "14 个逻辑 CPU、48 GiB 内存，macOS 26.5.1。系统后台负载、CPU 频率和亲和性未锁定；"
        "因此分位用于描述本机本轮分布，最大值不构成硬实时保证。",
        "编译在测速前完成；统计分析在全部测速结束后执行，避免编译或分析与测速争用 CPU。", "",
        "术语：B 是普通矩阵初始格数，I 是物品数，M 是普通段数，J 是旧式节点数；"
        "中心线是合并连续普通格后的运动路径，半格臂是从格边到中心或从中心到格边的半格路径。"
        "C1 表示物品连续通过节点中心的仲裁规则；同等级就绪入口轮换，高等级就绪入口优先。"
        "priority 是入口等级；rollback 是失败后的撤销恢复；followup 是编辑后的跟踪帧。"
        "cohort 是会争用相同目标的一组来源；scratch 是算法已计临时容器容量和树载荷估计，不等于完整堆内存。", "",
        "p50/p95/p99 分别为中位数、95% 和 99% 分位：排序后取下标 `(n−1)×p//100`；"
        "**max 是实测最大值，与 p99 分列**。表格统一使用 **µs**，进程表另标秒与 MiB。"
        "原矩阵及适配后的环／链程序的 frame 含帧内计时及记录入缓冲成本，loop 另含框架与周期性 CSV 输出；"
        "方格和新增 C1 的 frame 为 `Simulator::step` 内部计时，CSV 格式化及写出在计时外。"
        "增删建筑表计的是完整 `rebuild_centerlines` 调用墙钟，包含其内部校验和旧状态释放。", "",
        "原矩阵每重复先在独立实例预热32帧，再重建初态。方格矩阵按原程序在同一实例预热32帧；"
        "新增 C1 和尾延迟也使用独立预热，运行中编辑则在已运行32帧的世界继续增删。"
        "普通矩阵将每重复前120次尝试与后续窗口分开；下列普通表默认列后续窗口，"
        "它只表示 later，不自动等同于达到稳态。完整两窗口数据见 [完整分组表](performance-retest-2026-11-19/core-complete.md)。",
        "", "## 2. 规模、稀疏装载与短带流动（scaling）", "",
        "完整重跑43个初态，每个5×10,000帧，共2,150,000帧。"
        "transient 是物品初始有间距、随后逐渐堵停的过程；stable 是已紧密排列的停止队列；"
        "tiny_excess 是间距比最小值多 `2⁻⁴⁰` 的数值敏感场景。"
        "以下先列单段随物品总量变化的结果，其余拓扑与装载实验分表列出。",
    ]
    selections = [g for g in gs if g["file"] == "alpha11-scaling.csv" and g["phase"] == "later"
                  and g["case"] in ("scaling_transient", "scaling_stable", "tiny_excess") and g["M"] == 1]
    table(lines, ["场景", "B=I", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], f"{g['I']:,}", f"{g['rows']:,}", *q(oldq(g)).split(" | ")] for g in selections])
    selections = [g for g in gs if g["file"] == "alpha11-scaling.csv" and g["phase"] == "later"
                  and g["case"] not in ("scaling_transient", "scaling_stable", "tiny_excess")]
    table(lines, ["场景", "B / I / M", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], f"{g['B']:,}/{g['I']:,}/{g['M']:,}", f"{g['rows']:,}", *q(oldq(g)).split(" | ")]
        for g in selections])
    lines += [
        "segments_stable/empty 用百万格、百万件或空队列改变段数；loading 固定百万格、16段改变物品数量；"
        "empty_length 固定1,000件、16段改变格数；short_flow 在128格短带上测试0、1、10、63、64、65件"
        "跨队列叶块边界的生产消费；empty_world 测量空世界固定开销。16段规模结果及各场景前120帧保留在完整分组表。", "",
        "## 3. 局部切断、连接与后续维护（edits）", "",
        "每重复10,000次切断／连接，立即恢复与延迟120帧恢复交替；另跟踪末尾120帧。"
        "5次重复共50,000次操作、3,000,600个跟踪帧，总计3,050,600条采样。"
        "切口包含1,000、50,000、99,000及固定种子随机位置；这是旧段编辑接口，"
        "不能直接代表当前前端增删建筑的中心线重建成本。",
    ]
    table(lines, ["类型", "窗口", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], g["phase"], f"{g['rows']:,}", *q(oldq(g)).split(" | ")]
        for g in gs if g["file"] == "alpha11-edits.csv"])
    lines += ["## 4. 混合负载与旧式汇合节点（mixed / junction）", "",
              "mixed 在100,000格、100,000件、16段中持续生产消费，每31帧编辑、每97帧切换消费状态，"
              "共5×100,000帧。junction 使用1、16、256个旧式节点，每个有两个生产入口，"
              "定期堵塞／恢复消费，共150,000帧；它与第8章的物理中心线 C1 场景分开统计。"]
    table(lines, ["场景", "初始 M / J", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], f"{g['M']}/{g['J']}", f"{g['rows']:,}", *q(oldq(g)).split(" | ")]
        for g in gs if g["phase"] == "later" and g["file"] in ("alpha11-mixed.csv", "alpha11-junction.csv")])
    lines += ["## 5. 失败撤销与内存生命周期（rollback / diagnostics）", "",
              "rollback 覆盖1,000～1,000,000件、1或16段，在运动后或最终检查处注入失败，"
              "共400,000次失败尝试。表中为完整失败尝试耗时，**不作为成功帧吞吐量**。"
              "diagnostics 用百万件执行10,000次切合，每7次注入一次失败，并核对队列节点分配和析构。"]
    table(lines, ["场景", "初始 I / M", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], f"{g['I']:,}/{g['M']}", f"{g['rows']:,}", *q(oldq(g)).split(" | ")]
        for g in gs if g["phase"] == "later" and g["file"] in ("alpha11-rollback.csv", "alpha11-diagnostics.csv")])
    a = core["allocation"]
    table(lines, ["生命周期指标", "实测值"], [
        ["预期失败尝试（两套合计）", f"{core['expected_failures']:,}"],
        ["队列节点累计分配 / 释放", f"{a['allocated_nodes']:,} / {a['released_nodes']:,}"],
        ["队列节点峰值", f"{a['peak_nodes']:,}"],
        ["累计申请队列节点字节（非RSS）", f"{a['requested_node_bytes']:,}"],
        ["析构后存活队列节点", a["live_after_teardown"]],
    ])
    lines += ["## 6. 环、链、内部间隙与拓扑变化（alpha11 / alpha11-edits）", "",
              "内部间隙是队列中部的可用距离，scattered 是各段分散拥有间隙，tight 是满环，"
              "deep_internal 用少量长段装载最多百万件。环／链矩阵18组，每组5×10,000帧，共900,000帧。"]
    table(lines, ["场景", "初态 I / M / J", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], f"{g['I']:,}/{g['M']:,}/{g['J']}", f"{g['rows']:,}", *q(oldq(g)).split(" | ")]
        for g in gs if g["phase"] == "later" and g["file"] == "alpha11-rings.csv"])
    lines += ["拓扑矩阵在128段空环上循环闭环、切段、连接、断开，每次操作后测120帧，"
              "5×10,000次操作共6,050,000帧。空队列隔离物品接缝合法性和拓扑维护成本。"]
    table(lines, ["操作／跟踪类型", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], f"{g['rows']:,}", *q(oldq(g)).split(" | ")]
        for g in gs if g["phase"] == "later" and g["file"] == "alpha11-topology.csv"])
    lines += ["## 7. 方格几何、多出口与竞争组（grid_bench）", "",
              "完整重跑21组，共3,936条采样。grid_idle/cut/join 测1,024、16,384、百万格的空路径；"
              "split_items 测相同物品规模的双出口；split_rollback 在提交后注入失败。"
              "empty_branches/cohort_rollback 分别为空竞争组和有料竞争组撤销，n 是来源数，另有同数目标。"]
    table(lines, ["场景", "规模 n", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], f"{g['n']:,}", g["samples"], *q({k: g[k+"_ns"] for k in ("p50", "p95", "p99", "max")}).split(" | ")]
        for g in grid["groups"]])
    idle = [g for g in grid["groups"] if g["case"] == "grid_idle"]
    cut = [g for g in grid["groups"] if g["case"] == "grid_cut"]
    join = [g for g in grid["groups"] if g["case"] == "grid_join"]
    lines += [
        f"普通空帧的几何读取／修改均为0；切断最多搬运{max(g['max_work']['geometry_moves'] for g in cut)}格，"
        f"连接最多搬运{max(g['max_work']['geometry_moves'] for g in join)}格，"
        "仍体现局部接缝处理。日志释放／恢复、请求数≤候选数、每对象定稿一次等检查通过。"
        "4096来源的竞争撤销具有真实的大工作量，不能与小拓扑的调度尖峰混为一类。", "",
        "## 8. 当前 C1、公平轮换、优先级与运行中编辑", "",
        "新增14组，每组5×10,000帧，共700,000帧。merge2/3_equal 是双／三入口同级饱和供料；"
        "dt017/dt025 分别取0.017／0.25秒模拟步长；priority 取 `[0,7,7]`，"
        "absent_priority 取 `[2,9,2]` 并关闭最高等级入口供料；split3_blocked 保持东出口堵塞、"
        "南北出口可消费；shared_2to2 让同一段同时连接汇合与分流中心。"
        "ring_full/gap 是64、1024、16384格的物理满环／缺一件环，连续普通格压缩后对象数较少。",
    ]
    table(lines, ["场景", "格数", "样本", "p50", "p95", "p99", "max"], [
        [g["case"], f"{g['n']:,}", f"{g['samples']:,}", *q(g["frame_ns"]).split(" | ")]
        for g in current["groups"]])
    lines += [
        "计时轮关闭诊断捕获并检查轨迹即时释放；另在开启诊断的行为核验中逐帧检查节点确认记录、间距和布局。"
        "满环保持物品导出状态不变，缺一件环实际运动；采样期间持续核对物品守恒、定稿和撤销日志释放。",
    ]
    table(lines, ["行为核验场景", "dt 秒", "稳态汇合确认数", "入口0 / 1 / 2", "消费总数"], [
        [r["case"], r["dt"], "不适用" if r["case"] == "split3_blocked" else r["transfers"],
         "不适用" if r["case"] == "split3_blocked" else f"{r['slot0']} / {r['slot1']} / {r['slot2']}", r["consumed"]]
        for r in current["functional"]])
    lines += [
        "同级饱和入口按轮换顺序通过，稳态相邻确认间隔均为0.25秒，即4件／模拟秒；"
        "高等级的两个入口交替，空的最高等级入口不妨碍其余入口。三出口堵塞核验仍持续消费。", "",
        "运行中编辑使用64、1024、16384格的主路径，分别为空／每格一件。"
        "在世界继续推进时交替新增、删除一格独立的普通建筑，5次重复，每次128操作，合计3,840次；"
        "每操作核对模拟时间不跳变、物品总量不变，首／中／尾三个保留物品的物理坐标精确不变，"
        "随后再推进一帧并核对守恒。表中编辑耗时含整图重建，后续帧单独列 p99。",
    ]
    table(lines, ["操作", "主路径格数 / 物品数", "样本", "编辑 p50", "p95", "p99", "max", "后续帧 p99"], [
        [g["case"], f"{g['n']:,}/{g['n'] if g['occupied'] else 0:,}", g["samples"],
         *q(g["edit_ns"]).split(" | "), f"{g['followup_ns']['p99']/1000:,.3f}"]
        for g in current["edits"]])
    largest = [g for g in current["edits"] if g["n"] == 16384 and g["occupied"]]
    lines += [
        f"16,384格有料布局的增删编辑 p99 分别为"
        + "／".join(f"{g['edit_ns']['p99']/1e6:.3f} ms" for g in sorted(largest, key=lambda x: x["case"]))
        + "。该接口同步发布新状态，因此即使不切换到暂停模式，也会占用一次更新的墙钟时间。"
        "这一编辑 p99 已超过60Hz下16.667ms的一帧预算，意味着大型布局仍可能在编辑时出现可见停顿。"
        "本轮只测核心重建与随后的模拟帧，不包含前端路径推导、渲染和鼠标交互；"
        "新增建筑是独立空格，不覆盖所有删除有料分支、改方向或大型互联地图组合。"
        "局部 grid_cut/join 的结果不能替代这里的整图编辑结果。", "",
        "## 9. 尾延迟重测与结论", "",
        "尾延迟是少数慢调用形成的分布尾部。本轮在当前版本上重测历史稳定队列"
        "（1,000件、16段、已紧密停止），并加入三入口 C1 长采样。"
        "plain 只测内层帧与外层墙钟；probe 在调用前后额外取得进程用户／内核 CPU 时间、"
        "主动／非自愿上下文切换和页错误。驱动为单线程，CPU 时间精度为1µs，"
        "包含少量外围计时开销；逐帧数据先存内存、每重复结束后输出，调用期间无 CSV I/O。"
        "本轮没有修改模拟核心或插入内部阶段探针，因此能区分整次调用的计算与等待，"
        "不能定位抢占恰好发生在某条内部语句。", "",
        "CPU 竞争对照另起20个持续整数计算进程，测量结束后全部终止并等待退出。"
        "control 只在 attempt=5389 的核心返回之后请求等待2.8ms，"
        "用于验证外层墙钟能观察等待；它不应抬高核心 frame，也不是自然尖峰。"
        "去除竞争后再测 post。共4,310,000帧，全部时间序列保留在原始 CSV。",
    ]
    labels = {
        "tail-plain-short": "稳定队列 plain 短测", "tail-plain-extended": "稳定队列 plain 长测",
        "tail-probe-short": "稳定队列 probe 短测", "tail-probe-extended": "稳定队列 probe 长测",
        "tail-c1-plain": "C1 plain 长测", "tail-c1-probe": "C1 probe 长测",
        "tail-contention": "稳定队列 CPU竞争", "tail-c1-contention": "C1 CPU竞争",
        "tail-control": "受控外层等待", "tail-post": "稳定队列去竞争", "tail-c1-post": "C1去竞争",
    }
    order = list(labels)
    table(lines, ["轮次", "重复×帧", "帧 p50", "p95", "p99", "max", "帧≥1ms", "帧≥2809.209µs"], [
        [labels[name], f"{t[name]['repeats']}×{t[name]['frames_per_repeat']:,}",
         *q(t[name]["frame_ns"]).split(" | "), t[name]["counts"]["frame_ge_1000000"],
         t[name]["counts"]["frame_ge_2809209"]] for name in order])
    table(lines, ["轮次", "外层墙钟 p99", "外层 max", "CPU p99 µs", "有非自愿切换的帧"], [
        [labels[name], f"{t[name]['wall_ns']['p99']/1000:,.3f}",
         f"{t[name]['wall_ns']['max']/1000:,.3f}",
         "未采集" if t[name]["cpu_us"] is None else str(t[name]["cpu_us"]["p99"]),
         "未采集" if t[name]["mode"] == "plain" else t[name]["counts"]["involuntary_frames"]]
        for name in order])
    natural = ["tail-plain-short", "tail-plain-extended", "tail-probe-short", "tail-probe-extended",
               "tail-c1-plain", "tail-c1-probe", "tail-post", "tail-c1-post"]
    baseline = ["tail-plain-short", "tail-plain-extended", "tail-probe-short", "tail-probe-extended", "tail-post"]
    c1names = ["tail-c1-plain", "tail-c1-probe", "tail-c1-post"]
    historical = 2809.209
    threshold = sum(t[n]["counts"]["frame_ge_2809209"] for n in natural)
    lines += [
        "### 9.1 正常负载中的分位与最大值", "",
        f"正常负载的稳定队列共{sum(t[n]['samples'] for n in baseline):,}帧，"
        f"最大帧{max(t[n]['frame_ns']['max'] for n in baseline)/1000:,.3f}µs；"
        f"C1共{sum(t[n]['samples'] for n in c1names):,}帧，最大帧"
        f"{max(t[n]['frame_ns']['max'] for n in c1names)/1000:,.3f}µs。"
        f"这些正常轮中达到历史2,809.209µs阈值的帧共{threshold}个，不能只看 p99 就忽略这些尾部事件。"
        "短测、长测和外层探针轮的样本量／外围开销不同，最大值不能直接据此排名算法优劣。"
        "C1持续供料时帧内工作量随生产、接近中心、跨节点而变化；它的所有慢帧不能"
        "沿用完全静止队列的“工作量恒定”假设。", "",
        "### 9.2 墙钟、CPU 与调度证据", "",
    ]
    evidence_names = ["tail-probe-extended", "tail-c1-probe", "tail-contention", "tail-c1-contention", "tail-post"]
    table(lines, ["代表样本（各轮最大帧）", "repeat / attempt", "frame µs", "墙钟 µs", "CPU µs", "主动 / 非自愿", "次 / 主页错"], [
        [labels[name], f"{r['repeat']} / {r['attempt']}", f"{r['frame_ns']/1000:,.3f}",
         f"{r['wall_ns']/1000:,.3f}", r["cpu_us"], f"{r['voluntary']} / {r['involuntary']}",
         f"{r['minor_faults']} / {r['major_faults']}"]
        for name in evidence_names for r in [t[name]["max_frame_sample"]]])
    probe_max = t["tail-probe-extended"]["max_frame_sample"]
    contention = t["tail-contention"]["max_frame_sample"]
    observed = ["tail-probe-short", "tail-probe-extended", "tail-c1-probe", "tail-post", "tail-c1-post"]
    slow_counts = {k: sum(t[n]["counts"].get(k, 0) for n in observed) for k in (
        "probe_slow_samples", "probe_slow_with_involuntary", "probe_slow_wait_and_switch")}
    lines += [
        f"稳定队列 probe 长测最大样本的墙钟／CPU 为"
        f"{probe_max['wall_ns']/1000:,.3f}／{probe_max['cpu_us']}µs，"
        f"非自愿切换{probe_max['involuntary']}次；竞争轮最大样本为"
        f"{contention['wall_ns']/1000:,.3f}／{contention['cpu_us']}µs，"
        f"非自愿切换{contention['involuntary']}次。"
        "判断抢占证据应同时看墙钟显著大于 CPU、非自愿切换，以及工作计数是否变化。"
        "CPU 计时的1µs分辨率、前后 getrusage 调用和计时边界也会引入差值，"
        "不能把每一微秒的墙钟减 CPU 精确视为等待，或把所有未记录切换的尖峰唯一归因为调度。"
        "本轮稳定队列的节点／物品访问、撤销条目在每轮恒定，分配／释放均为0；"
        "这为比较普通帧与尖峰提供了相同工作量的对照。", "",
        f"正常负载且开启探针的各轮中，frame 或外层墙钟达到250µs的样本共"
        f"{slow_counts['probe_slow_samples']}个，其中{slow_counts['probe_slow_with_involuntary']}个记录了非自愿切换；"
        f"{slow_counts['probe_slow_wait_and_switch']}个同时满足墙钟减CPU至少250µs。"
        "后一条件提供了明显等待与调度相关的联合证据；其余样本需按工作量和阶段逐项解释，"
        "不能仅凭超过阈值就认定算法变慢。此处按外层或内层任一超阈值统计，与上表只计核心长帧的口径不同。", "",
        "模拟内部各阶段使用 `Instant` 墙钟：执行期间被抢占，恢复后相应阶段仍会计入等待。"
        "`stats_ns` 还容纳未被单独阶段覆盖的收尾余量，因此一个较大的统计桶"
        "不能直接证明统计收集消耗了同量 CPU。"
        "历史2026-11-17报告曾用内部阶段探针确认一个新捕获事件的抢占等待；"
        "该旧证据仍可解释计时机制，但本轮未重复内部探针，不能拿旧样本充当当前事件的内部位置证据。", "",
        "### 9.3 CSV 输出与受控等待的边界", "",
    ]
    io = [r for r in core["io"] if r["suite"] == "scaling"]
    table(lines, ["原CLI scaling 完整循环分类", "循环数", "loop p50", "p95", "p99", "max"], [
        [r["kind"], f"{r['samples']:,}", *q(r["loop_ns"]).split(" | ")] for r in io])
    control = next(r for r in tails["samples"] if r["run"] == "tail-control" and r["attempt"] == 5389)
    lines += [
        "CSV 输出轮按整份文件的零基行下标为8192的正整数倍识别，不能按每重复的 attempt 识别。"
        "该轮会写出前8192条记录，loop 中包含真实的批量输出开销，frame 不含该次写出；"
        "最终排空另记在 core-summary 的 drains。上表保留全部输出轮，并未删掉它们来改善端到端结果。"
        "该表混合43个初态，普通轮的高分位也含大型多段场景；不能将其直接当作稳定队列的分位，"
        "或把两类分位的差值当作纯CSV写出成本。"
        "无输出的尾延迟驱动则用于隔离模拟调用和调度，不能作为原CLI的完整循环替代。", "",
        f"受控等待的 attempt=5389 外层调用为{control['wall_ns']/1000:,.3f}µs，"
        f"同次核心 frame 为{control['frame_ns']/1000:,.3f}µs，CPU为{control['cpu_us']}µs。"
        "等待放在核心返回后，故主要增加外层墙钟；请求等待2.8ms并不保证恰好2.8ms后恢复。"
        "这一对照验证外围测量的边界，不能证明某个历史尖峰使用了 sleep。", "",
        "### 9.4 可以得出的性能结论", "",
        f"在选定正常长采样中，稳定队列 plain 的核心 p99 为"
        f"{t['tail-plain-extended']['frame_ns']['p99']/1000:.3f}µs，"
        f"三入口 C1 plain 为{t['tail-c1-plain']['frame_ns']['p99']/1000:.3f}µs，"
        "常规调用仍在微秒量级。但两轮分别出现3个和1个≥1ms核心帧；"
        "plain未采集CPU及调度计数，不能逐个确定这些事件的原因。"
        "开启探针的新样本则提供了墙钟明显大于CPU且发生非自愿切换的证据，支持抢占等待机制。", "",
        "这轮结果支持用正常负载分位描述常规体验，用独立最大值和阈值次数监测罕见长帧，"
        "并用 CPU／切换计数区分计算增长与离CPU等待。"
        "竞争轮是人工高负载，必须与自然负载分开；去竞争后的 post 是恢复对照，"
        "不是删去异常帧后的重新计算。当前实现及普通 macOS 调度均没有提供最大延迟上界，"
        "因此不能据一轮没有超阈值事件就宣称消除了尾延迟，也不能据竞争轮的最大值推断正常吞吐量。"
        "历史2,809.209µs样本没有原始 CPU／调度证据，其唯一触发原因仍无法确定。", "",
        "## 10. 进程成本、与历史结果的比较及验证", "",
        "以下是完整命令的 real/user/sys 和最大 RSS，含初始化、预热、校验、CSV输出和析构；"
        "不是单帧耗时。竞争轮的 CPU 时间只计测量进程，不包含20个计算进程。",
    ]
    table(lines, ["命令组", "real 秒", "user 秒", "sys 秒", "最大RSS MiB"], [
        [r["suite"], f"{r['real_seconds']:.2f}", f"{r['user_seconds']:.2f}", f"{r['system_seconds']:.2f}",
         f"{r['rss_bytes']/1048576:.2f}"] for r in manifest["runs"]])
    table(lines, ["失败运行（不计正式分位）", "退出码", "部分采样", "real 秒", "最大RSS MiB"], [
        [r["suite"], r["exit_code"], "250,000", f"{r['real_seconds']:.2f}", f"{r['rss_bytes']/1048576:.2f}"]
        for r in manifest["failed_runs"]])
    historical_core = json.loads((HERE.parent / "alpha-1.1-summary.json").read_text())["groups"]
    old_map = {(g["file"], g["case"], g["B"], g["I"], g["M"], g["J"], g["phase"]): g for g in historical_core}
    comparisons = []
    for g in gs:
        select = (
            (g["file"] == "alpha11-scaling.csv" and g["case"] == "scaling_stable" and g["I"] == 1000000 and g["M"] == 1)
            or (g["case"] == "mixed")
            or (g["case"] == "junction" and g["J"] == 256)
            or (g["case"] == "alpha11_long_ring" and g["M"] == 8192)
            or (g["case"] == "alpha11_long_chain" and g["M"] == 8192)
        )
        key = (g["file"], g["case"], g["B"], g["I"], g["M"], g["J"], g["phase"])
        if select and g["phase"] == "later" and key in old_map:
            old = old_map[key]
            comparisons.append([g["case"]+f" M={g['M']} J={g['J']}",
                                f"{old['frame_total_ns_p99']/1000:,.3f}", f"{g['frame_total_ns_p99']/1000:,.3f}",
                                f"{(g['frame_total_ns_p99']/old['frame_total_ns_p99']-1)*100:+.1f}%"])
    table(lines, ["相同案例／窗口", "历史p99 µs", "本轮p99 µs", "变化"], comparisons)
    lines += [
        "历史矩阵版本为 `53a2246…`，本轮为当前版本；这些是相同样本量和窗口的描述性对照，"
        "不代表只改变一个变量的 A/B 实验。背景调度、频率与版本变化同时存在，"
        "仅凭百分比不能归因到 C1 或某次优化。方格旧摘要使用最近秩，本报告统一使用 `(n−1)×p//100`；"
        "尤其32样本的 p99 会不同，因此没有直接把旧方格 p99 做百分比比较。", "",
        "所有正式命令退出码为0。原矩阵13,210,600行的完整性、分位、物品守恒、"
        "预期失败、失败状态恢复、计时桶、轨迹释放、队列存储与旧规划器计数边界检查通过；"
        "诊断分配表10,002行且析构后存活为0。方格21组连续采样及日志核验通过；"
        "新增 C1 14组和编辑12组样本连续、行为核验通过。"
        "尾延迟11轮4,310,000行连续性、计时与稳定工作量核验通过。", "",
        "预检曾修正一处测试工具断言：开启诊断时预约记录保留轨迹引用，不能要求在返回帧时全部释放。"
        "修正后四项 pilot 全部重跑通过；即时释放检查仍用于关闭诊断的正式计时轮。"
        "失败预检单独保留在 manifest 所列原始目录，不混入正式样本，生产代码未改动。", "",
        "## 11. 数据与复现资产", "",
        "- [完整核心分组表](performance-retest-2026-11-19/core-complete.md) 与"
        " [CSV](performance-retest-2026-11-19/core-summary.csv)：所有案例、初态与窗口。",
        "- [核心摘要与输出轮证据](performance-retest-2026-11-19/core-summary.json)、"
        "[方格摘要](performance-retest-2026-11-19/grid-summary.json)、"
        "[当前 C1／编辑摘要](performance-retest-2026-11-19/current-summary.json)。",
        "- [尾延迟完整摘要与样本证据](performance-retest-2026-11-19/tail-summary.json)、"
        "[保留尖峰CSV](performance-retest-2026-11-19/tail-samples.csv)：保留各重复最大帧／最大墙钟、"
        "所有frame或墙钟≥250µs及attempt=5389。",
        "- [manifest](performance-retest-2026-11-19/manifest.json)：源码、二进制、原始数据 SHA-256，"
        "各命令、退出码、资源与原始路径。",
        "- [复现说明](performance-retest-2026-11-19/README.md) 与同目录采样／分析脚本。", "",
        "交付校验另检查各阈值事件全部保留、文件链接有效、Python脚本语法及竞争进程已退出；"
        "结果见 [verification.json](performance-retest-2026-11-19/verification.json)。", "",
        f"原始逐帧 CSV 和完整运行日志保存在 `{Path(manifest['runs'][0]['csv']).parent}`，"
        "不覆盖历史数据。目录位于本机临时存储，长期留存时应按 manifest 复制并验证 SHA-256；"
        "仓库交付包含完整聚合结果及已保留的尾部证据。报告与复现资产未提交到 Git。",
    ]
    (HERE.parent / "2026-11-19-performance-retest.md").write_text("\n".join(lines)+"\n")
    print("report rendered from", count, "formal samples")


if __name__ == "__main__":
    main()
