# 方格与多出口核心 API 验收

日期：2026-11-18。对应本次核心扩展；GUI 改进暂停。
已有 `alpha-1.1` 标签及性能报告保留，版本号没有另行指定。

## 创建、位置与局部编辑

`Simulator::add_grid_path(LogicalKey, &[Cell])` 初始化压缩路径，不推进帧号；
校验占格、四邻接及声明端口，按 256 格小批次提交几何树日志。
`step_grid(GridEdit::Create { key, cells }, fault)` 则在整帧事务内创建，
包括调用输入、几何日志、格记录与帧运动，调用成本随创建规模增长。
普通段仍可使用 `add_segment` / `add_generated`，格路径是可选的核心层。

`Cell::ordinary` 声明一入一出，可转弯；`Cell::merge` 为二入一出，
必须是路径首格；`Cell::split` 为一入二出，必须是路径末格。
`Cell::merge3(position, [入口方向; 3], 出口方向)` 支持三入一出，
`Cell::split3(position, 入口方向, [出口方向; 3])` 支持一入三出。
三路设备占用四个不同格边；首合并、末分离的归属规则不变。
首合并、末分离可以共享一条至少两格的路径和同一物品队列。
每格长 1；没有声明的相邻边保持断开，端口不能占用同一条边。

`cell_at(Coord)` 返回稳定 `CellId` 和格记录。
`locate_cell(CellId)` 返回当前所属段及格秩，拆合不会改格号；
`grid_location(ItemId)` 返回格号、坐标和格内进度。
内部整数边界归下一个格，尚未交接的段末归来源最后一格、进度 1。
格索引与 ItemId 索引完全独立。

`Edit::Cut` / `Edit::Connect` 同时拆合物品和几何 AVL。
切断产生自由端点，`LinkPorts` 显式保留存储接缝；
合段要求接缝两侧分别为 Single 出口和 Single 入口，不吞掉设备。
`GridEdit::Replace { cell, device }` 不移动格，检查内部主路线和已占用外部端口。
内部合并格在其前方切段，内部分离格在其后方切段，
主路线槽 0 重新显式连接，新增侧端口自由。
换回普通格保留现有存储段，需要合段时再调用 Connect。

`GridEdit::DeleteCell` 在格两侧局部切段，删除该格及格内物品，
返回 `CellDeleted { cell, upstream, downstream }`；剩余路线端点断开。
物品恰在被删格入口时归该格；位于内部下一格入口的物品不被删除。
`Delete { segment }` 删除整段并断开所有关联端口。
`Clear { segment }` 只清空物品。两者的实际删除量计入成本；
`Stats.removed` 与 produced/consumed 分开，守恒式为：

```text
initial + produced = items + consumed + removed
```

`Insert { segment, position }` 从入口计位置，检查前后间距；
失败不推动已有物品。成功返回新 ItemId。
格号、物品号、段号均随失败恢复，不发布半完成句柄。

## 设备配置与中途端点

`Edit::PortInput` / `PortOutput`、`LinkPorts` / `UnlinkPort` 使用明确槽号；
双向链接记录来源出口槽与目标入口槽。
帧外 `set_input`、`set_port_output`、`link_ports` 适用于初始化或边界控制；
需要同运动一起撤销时使用 Edit。
无几何段可用 `EntryPolicy::Merge3` / `ExitPolicy::Split3` 启用第三槽，
旧 Merge/Split 保持两槽。槽号从 0 开始，三路使用 0、1、2。
缩减端口数之前必须显式断开或清空被取消的槽；格策略须匹配实际声明。

`GridEdit::InputAt { cell, slot, input }` 在指定格前方形成明确入口。
若原本位于段中，会切断原路线接缝；其余入口需要显式链接。
`OutputAt { cell, slot, output }` 在指定格后方形成终端，
剩余下游保持独立、入口自由。这是断开路线的终端，
不是一边让物品继续经过、一边抽走物品的采样设备。
经过式抽取设备没有在本次定义中混入该接口。
对于首格/末格的已连接端口，必须先显式断开，不能静默覆盖链接。

## 分支预约与故障

分离器以共享队头探测出口，按安全时刻排序，同刻按出口游标轮流；
入口合并按收到的请求比较安全时刻，同刻按入口游标。
只有一个活动请求/暂定目标；落选或被替换后才尝试下一候选。
一批候选固定，来源每出口最多请求一次，暂定结果不提前发布轨迹。
整批通知耗尽后确认，设备每帧最多一件，透明接缝仍支持两端点事件。
三路与两路沿用同一规则：出口轮流按实际槽数取模，
三个出口共用一件设备额度；被拒后可以继续尝试第三路，
三个入口仍只确认一件，探测和拒绝不推进游标。
出现三入口或多出口时使用联合竞争规划器。

门控交接时刻为目标安全接收时刻；来源先到达出口并等待，
不会以到达出口的时刻提前改变归属。成功提交使用确认目标，
目标侧只运动剩余帧时间。出入口游标分别在成功交接时更新。

开启 `capture_diagnostics(true)` 后，成功 Frame 的 `reservations`
保留共享确认记录；`reservations_from` 和 `reservations_into` 返回同一记录的引用。
记录含帧号/来源 LogicalKey/出料序号、已有 ItemId 或生产身份、
尝试编号、出入口槽、目标、交接秒数以及连续轨迹 `position_at(seconds)`。
位置以来源出口/目标入口为零点。生产请求在帧末接收，
确认时 ItemId 为 None，真正提交才分配 ItemId。
普通单入口的批量帧末生产沿用旧提交规则，不参与合并请求协议。
关闭捕获时不保留轨迹诊断容器，工作量计数仍可读取。

`Diagnostic::Request` 分别记录提出、暂定、拒绝、被替换。
`PlanningWork` 的 probes/candidates/requests/tentative_accepts/replacements/
rejections/retries/reservations 分开，reservations 表示确认事件，
不是只读探测数。透明接缝无物品可出料时只建立运动约束，不计物品请求。
旧单出口规划路径继续使用既有计数口径。

`Fault::AfterRequest`、`AfterReplacement` 补充既有编辑、预约、规划、
部分运动、提交和最终检查故障点。失败结果必须丢弃，
`last_attempt()` 保留实际工作计数；再次执行与无故障世界一致。

## 可复验入口

```sh
cargo test --test grid --test branches --test branch_reference --test complexity
cargo test --test three_ports
cargo test --workspace
cargo test --workspace --release
cargo run --release --bin grid_bench -- results/grid-core.csv 256
python3 docs/reports/grid_core_summarize.py results/grid-core.csv docs/reports/grid-core-measurements
```

CSV 父目录须已存在。程序将输出实际新核心的 21 组规模数据，
并在每组末尾执行守恒、身份及结构验证。
测试包括 25,600 帧独立逐件分支参考、随机转弯压缩路线、
两分离器竞争两合并格、延迟换路替换、正速/零速、启停与回环。
参考匹配使用穷举稳定分配，逐件轨迹使用复制的平面区间，
不调用生产规划器或 AVL 队列来得出参考结果。
三路扩展的 7 项回归另外验证逐件轮流、第三路绕行、
三分离器/三合并格的三次换路、生产/上游安全时刻竞争、
第三槽缩减保护、四边校验、删除/改设备与整帧撤销。
上面的 21 组性能证据对应原二路版本；没有据此宣称三路网络已完成同规模测速。
