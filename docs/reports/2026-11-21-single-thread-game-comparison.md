# RustConveyor 与三款工厂游戏的单线程性能比较

检索截止：2026-11-21。范围是模拟计算成本、传送带更新粒度及线程分工，不比较画面 FPS、售价或玩法。

**判断：当前历史大量分段夹具的内部优化效果明显，但不能据其耗时判断产品中心线相对这三款游戏的单线程性能水平。** 三款游戏的公开资料没有提供与当前夹具同硬件、同拓扑、同语义的单工作线程跑分。

**更正：本项目已经实现中心线合段。** `rebuild_centerlines` 沿连续普通路径组段；无分合流的纯环在初始化时拆成两条路径，局部编辑也会 join 透明接缝。上述长环夹具直接创建并连接 8192 个抽象普通段，绕过产品中心线合段。因此，不能由它推出“同样地图中 Factorio 的逻辑更新单元一定比我们少”，也不能将“进一步合段”当成已证实的产品差距。[生产组段规则](../../src/centerline.rs#L189-L272)、[局部 join](../../src/centerline_edit.rs#L769-L799)、[夹具构造](../../src/alpha_bench.rs#L39-L77)。

中心线在 `planning_cache::prepare` 中触发 branch 路径，进入 `branch_plan`；下述候选刷新、传播计时来自历史普通段夹具，不能直接套到中心线产品路径。[规划器分流](../../src/motion_plan.rs#L378-L385)。

“单进程”并不等于“单线程”。一个进程可以有主线程、渲染线程和模拟工作线程。Factorio 的部分更新阶段已经并行，Satisfactory 的 Factory Tick 分配到多个线程，戴森球的新框架按阶段组织多线程任务。不能把这些游戏的多核整厂表现直接当成单线程指标。<a href="#source-5">[cite:5]</a><a href="#source-7">[cite:7]</a><a href="#source-8">[cite:8]</a>

## 本项目目前能确定的性能

本次复用已经完成的长环测量，没有重新跑游戏或修改生产代码。版本为 `1bf269a7cbd7212607037589bc2c7d240626353d`，平台 Apple M4 Pro、macOS 26.5.1、rustc 1.98.1。夹具含 8192 个独立普通段和 32768 件物品。以下是两次粗粒度重放的等权结果；均值并不是峰值或最坏时延。<a href="#source-1">[cite:1]</a>

| 指标 | 无交接组 | 集中交接组 K>4096 | 来源 |
|---|---:|---:|---|
| 样本帧数 | 18750 | 626 | [cite:1] |
| 墙钟均值 / tick | 4.690ms | 8.027ms | [cite:1] |
| 当前线程 CPU 均值 / tick | 4.669ms | 8.003ms | [cite:1] |
| 按墙钟均值倒数换算的处理能力 | 213.2 tick/s | 124.6 tick/s | [cite:1]，计算值 |
| 60Hz 时间预算的墙钟占比 | 28.1% | 48.2% | [cite:1]，计算值 |
| 60Hz 单核时间预算的 CPU 占比 | 28.0% | 48.0% | [cite:1]，计算值 |
| 每逻辑段·tick 的墙钟归一化成本 | 572.5ns | 979.9ns | [cite:1]，计算值 |
| 在带物品·tick 当量 / 墙钟秒 | 约 699 万 | 约 408 万 | [cite:1]，计算值 |

计算公式：`tick/s = 1000 / tick耗时(ms)`；预算占比为 `tick耗时 / (1000 / 60)`；物品当量为 `32768 × tick/s`。最后一行衡量承载这些在带物品时的计算成本，**不是传送带每秒送出多少件货，也不是声称每件物品都调用了一次独立更新函数**。这些换算没有包含快照、日志刷盘及游戏其他系统，也不代表实际完整应用能持续达到该 tick 速率。<a href="#source-1">[cite:1]</a>

内部前后对照更能证明进展：两轮全帧均值分别从 9.657ms 降到 5.102ms、从 9.331ms 降到 4.933ms，处理能力约提高 1.89 倍，耗时减少约 47.1%–47.2%。这是同一项目的前后比较；不能把“旧版全部帧”与“新版仅无交接帧”混用计算收益。<a href="#source-2">[cite:2]</a>

## 同维度的游戏对照

| 维度 | RustConveyor 当前长环 | Factorio | Satisfactory | 戴森球计划 |
|---|---|---|---|---|
| 线程口径 | 当前核心单线程 | 存在串行部分，也有部分更新并行 | Factory Tick 分配到主线程及其他工作线程 | 帧内分阶段，多线程动态分配任务 |
| 已核实的更新组织 | 产品中心线已合段；本次夹具保留独立普通段 | 连续带合并为 transport line，按间隙整体推进 | Conveyor Chain，集中管理链段及物品数组 | 逻辑任务按阶段组织，使用动态分配和工作窃取 |
| 同夹具、同硬件的单线程毫秒数 | 本项目有上述测量 | N/A，本轮未取得 | N/A，本轮未取得 | N/A，本轮未取得 |
| 公开数字的性质 | 仅该长环核心及其统计收尾 | 官方有历史优化收益和多线程案例，非我们的夹具 | 本轮核实了 API 结构和线程模型，未取得对应单线程跑分 | 官方同存档的新旧多线程整厂逻辑时间 |
| 可用于此次判断的部分 | 单线程成本、固定工作量及尖峰 | 连续带聚合与减少每 tick 工作的策略 | 链组织、缓存和线程组的策略 | 多线程任务粒度、负载平衡及同步策略 |
| 证据时期 | 2026-11-21 | 2017 带算法；2024 更新优化；2026 Wiki 核验 | 2026-11-18 SDK；技术文档访问于 2026-11-21 | 2025-09-29 发布；2026-02-12 官方技术文 |
| 来源 | [cite:1] | [cite:3][cite:4][cite:5] | [cite:6][cite:7] | [cite:8][cite:9] |

表内 N/A 表示本轮未取得可直接比较的测量，不表示游戏没有相关工具或性能数据。没有用零值、玩家整厂 FPS 或推测的倍率填补缺口。

## Factorio：最值得借鉴的是减少更新单位

官方 FFF #176 介绍了两层优化：连续皮带合成 transport line；用物品间距表示状态，正常移动通常只改变首尾间隙，堵塞压缩则维护最后一个正间隙的位置。其描述的摊销性质依赖连续带、压缩后间隙保持等条件，不能概括成“Factorio 整个传送系统每帧都是 O(1)”。<a href="#source-3">[cite:3]</a>

该机制并非仅存在于旧文章：2026 年更新的官方 Wiki 仍明确说连续带上的物品可以整体移动；2024 年 FFF #421 也明确指出 transport line 被切成逐格小段会增加更新成本，整段读取皮带内容能减少这种拆分。<a href="#source-4">[cite:4]</a><a href="#source-5">[cite:5]</a>

我们已有中心线合段、间距表示和局部队列优化。**这组特殊夹具仍保持大量独立逻辑边界，但这不是双方产品分段规则的比较**：每帧检查、预测全部 8192 段，候选刷新约 0.614ms、传播约 2.111ms，普通段上的三轮设备检查及纯统计约 0.809ms。<a href="#source-1">[cite:1]</a> 这些数字支持研究夹具中的重复查找和扫描，不能证明产品应再次合段，也不能把整段传播耗时都归于重复访问。

这组长环人为保留独立普通段，不能据此推断中心线合并后实际地图的性能，也不能据此计算 Factorio 比我们快多少。FFF #176 中的段长限制及优化倍率是当时的实现和测量，不能当成 2026 年的限制或我们的相对倍率。<a href="#source-3">[cite:3]</a>

语义也有差异：Factorio Wiki 说明其内部位置单位是 1/256 格，tick 为 1/60 秒；本夹具使用补偿浮点距离，最低间距为 `0.25 − 2^-22`，其中微间隙小于 Factorio 的位置网格。公平基准需要选择双方都能表达的共同输入，不能强行复制微间隙并假设仍是相同问题。<a href="#source-4">[cite:4]</a><a href="#source-1">[cite:1]</a>

Factorio 也不是“所有逻辑只跑一个线程”。FFF #421 描述了皮带读数和部分控制行为的并行化，以及把电网更新多线程化但因内存吞吐受限而未获得整厂收益的案例。这个案例提示要先测计算与数据访问瓶颈，而不是把线程数量直接当成性能倍率；**它不证明 RustConveyor 当前也已经内存带宽受限**。<a href="#source-5">[cite:5]</a>

## Satisfactory：链级组织与多线程 Factory Tick

截至 2026-11-18 的 SDK 头文件包含 `AFGConveyorChainActor`，其接口及注释明确描述 `BuildChain`、将物品从各皮带迁移到链上、集中物品数组、头尾索引、缓存可用空间，以及 Conveyor Tick Group。代码还说明链物品数组在初始化后不再调整大小。<a href="#source-6">[cite:6]</a>

这些是实际 API 和注释证据，足以确认链级组织；但文件是声明而不是 `Factory_Tick` 函数体，**不能据此断言链更新为 O(1)，也不能量化链合并节省了多少时间**。

专业 Modding 文档说明 Factory Tick 会在不同线程上执行，负载分配也可能让同一个建筑在主线程或工作线程更新。它还区分 factory simulation time 与 Unreal game time：卡顿时两种时间可能不同。因此，玩家报告的画面 FPS 不是可直接换算的固定模拟 tick/s。该线程描述来自专业社区技术文档，标注为 P2，未将其扩展为精确性能跑分。<a href="#source-7">[cite:7]</a>

对我们的启示是链级数据组织及缓存，随后才是独立任务如何分组并行。Satisfactory 的整厂多核表现不能作为它单个工作线程的处理能力。

## 戴森球计划：公开改善主要来自框架和调度

官方在 2025-09-29 发布新的多线程系统。发布说明明确列出分拣器、传送带和货物渲染等逻辑采用动态任务分配，同时调整阶段内的同步和执行顺序。<a href="#source-8">[cite:8]</a>

2026-02-12，Youthcat Games 在 AMD GPUOpen 发布的官方技术文给出同一存档的新旧框架案例：整厂逻辑时间从约 22ms 变为 11.7ms，分拣器阶段从约 3.6ms 变为 2.4ms；其解释包括核心绑定、工作窃取、阶段内组合不同任务和降低同步开销。这里是该存档的**多线程整厂及阶段墙钟时间**，不是一条传送带或一个线程的运行时间。<a href="#source-9">[cite:9]</a>

`22 / 11.7 ≈ 1.88`，所以处理速度提高约 88%，对应的是耗时减少约 46.8%，并不是耗时减少 88%。这些都是其内部前后收益，不能用 `11.7 / 4.69` 推断我们更快。该公开案例未提供与我们的夹具可对齐的对象规模、拓扑和同硬件单线程结果。<a href="#source-9">[cite:9]</a>

这说明成熟工厂游戏也会因负载不均、任务粒度和阶段等待而损失性能。我们的阶段 wall/CPU 数据对未来并行设计有用，但不能把两者之差直接归因于该游戏文章讨论的某一种操作系统行为。

## 是否已经到较好的位置

**用于继续开发：有可用基础。** 当前夹具在普通帧和集中交接帧的平均成本均低于目标 tick 的时间预算，内部两轮对照有稳定的大幅改善。<a href="#source-1">[cite:1]</a><a href="#source-2">[cite:2]</a>

**用于声称商业游戏级单核性能：证据不足。** 当前是绕过产品合段的特殊夹具，尚未包含真实游戏的生产设备、电力、分拣器、AI、物流或渲染。其时间预算占比不等于同规模产品中心线地图的预算占比。且两次 CPU 诊断共 20000 帧仍出现 46 个超过 10ms 的帧，其中 5 帧的线程 CPU 自身也超过 10ms；平均时间不能代表硬实时保证。<a href="#source-1">[cite:1]</a>

**用于判断是否值得继续优化：仍值得。** 目前在普通段夹具中明确可研究的方向是同阶段重复对象查找、反复进行静态 id→slot 映射、无适用设备时的全段扫描，以及队列根未变化时仍重写归属。产品中心线的热点和净收益需要在它自己的规划路径上测量；不能将“减少边界”作为尚未验证的首要建议。将来存在多个独立组件时，也可在同一进程内研究任务并行。这是研究优先级判断，并非本轮已经实现或测得的收益。

Factorio 的夹子不应简单理解为“每放一个夹子，就必然在那个格子永久断开 transport line”。FFF #176 描述了夹子追踪线内物品，以及夹子或侧装载附近的动态拆分、合并和较短范围；其中示例范围属于 2017 年的实现说明，不能当成当前版本固定限制。我们尚未取得当前版本足够精确的分段规则来与本项目逐一对齐。<a href="#source-3">[cite:3]</a>

## 真正排出单线程名次所需的测试

需要在同一台机器上运行共同可表达的传送带夹具，并保存各软件版本、存档和线程配置。主要对照允许每款软件按自身正常机制合并连续皮带；同时记录物理长度、在带物品数和实际逻辑线/链/边界数，避免只看“带格数量”。

至少区分自由流动、满带堵塞、集中交接和分合流，并分别测模拟 CPU、墙钟、尾延迟及额外游戏系统开销。支持单工作线程配置的游戏要明确该配置；其他无法隔离的阶段标为不可直接比较。Factorio 的固定 tick 与 Satisfactory 的 factory time 口径也要单独核对。<a href="#source-4">[cite:4]</a><a href="#source-7">[cite:7]</a>

本轮未运行三款游戏，未伪造对应地图、对象数或相对速度。可复算的当前指标保存在 [metrics.json](single-thread-game-comparison-2026-11-21/metrics.json)。

## 来源与证据等级

<a id="source-1"></a>[cite:1] **P0，本项目原始测量及报告，2026-11-21。** [长环时间分解](2026-11-21-long-ring-time.md)；[逐帧数据、分析及校验](long-ring-time-2026-11-21/)。计算取 `analysis.json → summary → coarse1/coarse2 → K0/K4097plus`。本项目数值为实测；新换算为算术派生。

<a id="source-2"></a>[cite:2] **P0，本项目配对测试，2026-11-21。** [动态候选与取消恢复的 summary.json](dynamic-candidates-2026-11-21/summary.json)。计算取 `long_ring/long_ring_reverse → timing → before/after → all → frame_total_ns`。

<a id="source-3"></a>[cite:3] **P0，Factorio 官方开发者原文，2017-02-03；历史实现说明。** [FFF #176 — Belts optimization for 0.15](https://www.factorio.com/blog/post/fff-176)。用于间隙及连续带算法，不用于推算当前相对跑分。

<a id="source-4"></a>[cite:4] **官方 Wiki，公开规则与技术说明；页面最后编辑 2026-03-05。** [Transport belts / Physics](https://wiki.factorio.com/Transport_belts/Physics)。整体移动机制引用原开发者文章，不作为一份独立跑分。

<a id="source-5"></a>[cite:5] **P0，Factorio 官方开发者原文，2024-07-26。** [FFF #421 — Optimizations 2.0](https://www.factorio.com/blog/post/fff-421)。用于 transport line 拆分成本、控制行为并行和电网内存吞吐案例。

<a id="source-6"></a>[cite:6] **Coffee Stain SDK 头文件，专业 Modding 仓库分发；API 结构证据，非完整实现或跑分。** [FGConveyorChainActor.h，固定提交 43b9c2e](https://github.com/satisfactorymodding/SatisfactoryModLoader/blob/43b9c2ebc2ebd6355c28d405cd41e64e88058e05/Source/FactoryGame/Public/FGConveyorChainActor.h)。提交时间 2026-11-18，提交说明 `Update headers to CL520140`。

<a id="source-7"></a>[cite:7] **P2，专业 Modding 技术文档，访问于 2026-11-21。** [Factory Tick](https://docs.ficsit.app/satisfactory-modding/latest/Development/Satisfactory/FactoryTick.html)。用于线程分配和 factory time 口径；文档未给出本轮所需单线程跑分。

<a id="source-8"></a>[cite:8] **P0，戴森球官方 Steam 更新公告，2025-09-29。** [New Multithreading System is Live，官方公告归档页](https://store.steampowered.com/news/posts/?feed=steam_community_announcements&appids=1366540&enddate=1759276800)。确认新框架发布及传送带等任务的动态分配。

<a id="source-9"></a>[cite:9] **P0，Youthcat Games 官方署名技术文，2026-02-12；公开性能案例为单一开发者案例。** [Dyson Sphere Program — new multithreading dev log](https://gpuopen.com/learn/dyson-sphere-program-new-multithreading/)。其数字为该存档框架前后比较，不是独立跨游戏跑分。

证据结论：本项目成本与内部改进 **CONFIRMED**；Factorio 聚合及部分阶段并行 **CONFIRMED**；Satisfactory 链 API **CONFIRMED**，线程口径有专业技术文档支持；戴森球新框架发布 **CONFIRMED**，其毫秒案例 **SINGLE-SOURCE**。本项目与三款游戏的同负载单线程快慢排序 **INSUFFICIENT DATA**。
