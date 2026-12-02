# 宿主运输接口

状态：2026-11-23 首版公开门面、加权片段和 Godot 批量桥接已实现；
ProjectFactory 功能接入与完整回归已通过，独立实现复审阻断项已关闭。
本页面向 Rust 和 Godot 宿主开发者，维护当前公开契约；
后续工作见 [接入方案](../plans/plan-package-integration.md) 与 [0.2.0 – 0.4.0 演进计划](../plans/plan-0.2-to-0.4-roadmap.md)。

## 边界与单位

入口为 `rust_conveyor::api`。其他实验模块仍保留供既有观察器和测试使用，
不属于这个新接口的兼容承诺。核心无引擎依赖，Godot 绑定是独立 crate。

`Network` 在创建线程使用，不是 `Send` 或 `Sync`。
宿主拥有世界几何、空间占用、生产配方、库存、物品类型和渲染。
包拥有在带物品、运动、间距、堵塞和端口交接。
路径坐标单位为米，速度为米/秒，时钟为秒；使用固定 `Config.dt` 推进，
一次 `tick` 恰好推进一个 tick，不隐含累积真实时间。

长度为正且有限的宿主运输度量，须不小于最小间距、
严格大于单 tick 自由运动距离，不超过 `2^30`。
ProjectFactory 使用三维带面弧长；包不接收二维方格坐标。
统一全局速度、统一间距、最多三入口和三出口。
同时合流和分流的逻辑段长度至少为 2 米；超过当前能力返回错误。
完全密集环采用现有保守调度，不保证无空隙启动。

`SegmentKey` 是宿主提供的非零稳定键。运行时 `SegmentId` 不从门面暴露。
`ItemId` 为非零整数，导入时原样保存，必须在整个网络唯一；
自动生产的身份严格高于所有已导入身份。
`set_identity_limit` 可限制宿主键、片段和物品身份范围；Godot 默认使用
`1..=i64::MAX` 上限，可由宿主收紧，身份不经浮点数传递。

## 已有接口

| 操作 | 契约 |
| --- | --- |
| `new` / `config` / `capabilities` | 配置校验、能力声明 |
| `initialize_clock` / `last_identity` | 空实例导入宿主 tick 与已退休身份，避免重建后重新分配旧身份 |
| `segments` / `segment_specs` / `segment_spec` / `links` | 显式布局检查，包含完整入口/出口策略；全量结果按稳定键排序 |
| `active_devices` | 全部已配置的生产/消费端口，包含 disabled 端口，供宿主拒绝越权设备 |
| `add_segment` | 导入 metric 逻辑段，播种按下游到上游排序；先校验再发布 |
| `add_segment_gaps` / `SeedGap` | 按下游到上游导入物品间补偿距离，避免长路径浮点全局坐标差损失精度 |
| `add_path` / `add_path_gaps` | 导入稳定 `PieceId` 与加权长度；由补偿片段总和确定段长 |
| `piece_location` / `piece_at` / `locate_on_path` | 按稳定片段或物品查询片段、加权前缀和片段内坐标 |
| `split_before` / `join_paths` | 复用共享 AVL 的片段边界编辑，返回退休/新建段键与片段 AVL 访问数 |
| `connect` / `disconnect` | 显式连接端口，两端同时维护；单段自连接拒绝 |
| `split` / `join` | 非整数距离的局部切分/合并，退休旧键并由宿主提供新键，不推进时钟 |
| `remove_segment` | 拆除指定逻辑段并断开邻居，返回全部移除物品身份 |
| `set_producer` / `set_consumer` | 帧边界更新有限 quota，不能覆盖运输连边 |
| `configure_devices` | 整批预检；重复端口命令、非法 quota/槽位整批拒绝 |
| `insert_items` / `extract_items` | 帧间有限入口插入/出口提取，返回实际身份与成交数，不推进时钟 |
| `set_merge_priorities` | 已支持合流的优先等级配置 |
| `tick` | 成功帧返回帧号、统计、实际成交身份及核心分阶段耗时 |
| `locate` | 物品身份查询，返回宿主逻辑段键与沿带坐标 |
| `entry_route` | 最近进入当前段的已知入口；未知来源返回 `None`，无效物品返回错误 |
| `count` / `sample` | 指定区间的只读数量及有限条数采样 |
| `sample_adjacent_ranges` | 同段连续非空区间共享精确边界，各行保留独立上限及完整数量 |
| `snapshot` / `restore` | 显式完整逻辑检查点；新实例校验成功后由宿主替换 |
| `failure` / `validate` | 停止原因和显式全量诊断 |

生产事件意味着包已经在入口插入该身份；宿主只对成功帧的
`Produced` 扣除已预留库存。消费事件意味着物品已离开传送带；
宿主按 `Consumed` 给目标设备入库。quota 是上限，不是成交保证，
其合法范围为 1～64。生产在运动之后插入，因此新产物不在本 tick 运动。
物品类型由宿主通过成交入口/身份关联，包不逐物品回调宿主。

`api::Frame`（`Tick` 的别名）同时返回
`Transferred { source, output, target, input, item }`，记录真实提交的跨段交接，
不是预计路由或诊断捕获。事件只在成功帧发布；失败帧可能已有内部修改，
但不返回可结算帧。宿主以世界代次和 `stats.frame` 去重，不按列表位置猜测物品类型。
成交来源维护成本按成交量计费，每条来源更新为有序映射操作，
不新增每 tick 全物品或全世界来源扫描；它不是运输调度器本身的复杂度承诺。

`entry_route` 仅在生产、显式插入或跨段交接后已知。初始播种没有来源；
切分/合并退休原入口后不推断新入口，同一段键被重新使用也不复活旧来源。
已知来源保存于快照并校验物品、当前段与入口槽位；消费和拆除清理来源。
入口槽位是当前段的局部端口，不是方向向量；方向和三维路径仍由宿主维护。

`SeedGap` 的首项距离从逻辑段出口量至第一件物品，后续距离从前一件
物品量至下一件；距离为 `distance + correction`，两分量均须有限。
首项不得为负，后续补偿距离不得小于最小间距，总和不得超过段长。
宿主可从局部路径片段构造距离，无需先转换成大数全局坐标再相减。
metric 合流使用与中心线相同的独占预约及未选入口等待距离。

### Weighted Pieces And Exchanges

`PieceId` is nonzero and unique among live pieces, independently of `ItemId`.
The identity limit also applies to pieces. Lengths are positive finite values;
individual pieces may be shorter than a tick, but each resulting logical segment
must satisfy the metric segment constraints above. `add_path` ignores the supplied
`SegmentSpec.length` and derives it from a compensated weighted sum.

The network owns the piece trees and stable identity index. They use the existing
`avl_rope` structural kernel, not a linear exported-path lookup. Identity/prefix
and position lookup are logarithmic; split/join perform logarithmic AVL work in
both the piece and item trees, plus ordered segment/index bookkeeping.
`PathChange.visited_nodes` measures piece AVL mutations only, not total CPU cost.
Initial import and explicit whole-path removal/snapshot are output-sized.
Boundary equality belongs to the downstream piece; the terminal outlet belongs
to the last piece. Internal piece cuts and mixed weighted/unweighted joins are
rejected. General arbitrary piece replacement is not supplied by this slice.

Corrective behavior (verified in the dated corrective review slice): joins must
reject return connections on every port before retiring either segment.
Detaching an input retires its merge reservation, so removal or subsequent
explicit extraction leaves an immediately restorable checkpoint.
Metric automatic production places each accepted identity at position zero
after motion; positive spacing therefore admits at most one per stationary
inlet per tick, even when quota is larger. Legacy compact production is unchanged.

Weighted coordinate lookup treats the supplied binary64 value as an exact
distance and compares against compensated prefixes. `PieceLocation.start` is
a rounded display value, not a precision-preserving cut token. Coordinate
`split` rejects nonrepresentable or ambiguous rounded piece boundaries.
`split_before` instead retains the identity's rank and compensated prefix for
both piece ownership and item partitioning.
`locate_on_path` retains the item's compensated coordinate and the selected
piece prefix until the final local `f64` result. An exact terminal identity
returns the last piece and that piece's full length; an interior coordinate
that merely rounds to the outlet does not receive terminal ownership.
Cut/join rebasing retains subtraction residuals and preflights strict resulting
heads, tails and seams before retiring segments. If endpoint rounding makes a
translated item fall outside the new segment, the edit rejects atomically;
it does not clamp the item or relax spacing.

`insert_items(key,slot,ids,limit)` validates the entire supplied list before
mutation, including IDs beyond `limit`. At most 64 identities may be submitted;
`limit` is `0..=64`. Zero, duplicate/live, or out-of-range IDs reject the call.
Only accepted IDs raise `last_identity`; explicit lower retired IDs are allowed,
so avoiding reuse across host inventories remains the host's responsibility.
Accepted IDs enter at the inlet without movement, in supplied order.

`extract_items(key,slot,limit)` extracts only identities already at the outlet,
downstream first; it does not pull from the interior or predict future motion.
Both calls return `ExchangeResult { ids, count }`, with `count == ids.len()`;
insufficient capacity yields a smaller successful result, including zero.
With positive spacing, a stationary boundary generally settles at most one item.
Both operations require slot zero and a `Single` policy on the operated side,
with no link or enabled automatic device there; disabled configured devices are
allowed. Unsupported junction exchange is explicitly rejected. Successful calls
update cumulative produced/consumed statistics but emit no later duplicate tick
events. Settle host inventory from the returned result, with opaque types kept
entirely by the host.

所有公开设备设置先检查停止态，包含重复相同值的设置。
修改后内部失败会停止实例；失败不发布成交事件，不能继续推进。
宿主恢复世界、设备库存与运输同一提交时刻的组合检查点。

## 查询与快照

### 本轮顺序读取优化

状态：**当前规则，2026-11-23 已实现并通过核心、桥接、宿主回归及
百万固定／移动图形窗口验收**。`sample` 和 `sample_adjacent_ranges`
沿相交 AVL 子树与叶块读取有限页，避免每个返回矿石重复定位身份和前缀。
保持现有补偿精度、懒压缩、下游到上游顺序、完整匹配数量与每行独立上限；
区间归属仍采用精确 ordinal，显示位置沿用原前缀求和结果。
不导出完整段，不访问无关叶块，也不推进网络或更新来源身份。
节点／叶块访问按相交范围缩减；为保持原前缀的位级结果，返回矿石仍需
沿祖先合并补偿项，算术工作保留 `O(K log B)`，不能视为严格线性遍历。
这里 `K` 是返回矿石数，`B` 是队列叶块数。

先补大队列有限页访问量与补偿／懒标记结果测试并实际确认失败，再实现；
既有邻接、间隙、重复、行上限和只读契约继续验收。
执行 `cargo test -p rust_conveyor`、`cargo test -p rust_conveyor_godot`、
`cargo fmt --all -- --check` 和
`cargo clippy -p rust_conveyor -p rust_conveyor_godot --all-targets -- -D warnings`；
独立审查后安装 release 桥接并执行 ProjectFactory 完整和百万图形验证。

区间采用 `[start,end)`；当 `end` 等于段长时包含最终出口。
内部边界归属于下游区间。空区间返回零；不合法数值/越界返回错误。
采样按下游到上游顺序返回，`required` 表示完整匹配数量，
超过 `limit` 时宿主能明确识别未返回的数据。查询不改变时钟或运输状态。

区间计数使用压缩树定位，采样成本为
`O(log I + min(limit,required) log I)`；没有全量导出。
初始导入成本为 `O(I log I + log S)`，统计按新增段更新，
不反复扫描现有网络。移除及快照须按实际物品量计费。

快照为带 `RCNV` 标识的 little-endian 字节格式，
保存配置、身份上限、时钟、累计计数、宿主键、连接、队列补偿距离、
调度游标、优先等级与预约身份；不保存指针、节点树或引擎对象。
恢复重建内部缓存并做全量校验。未知版本、截断、尾随数据、
非法身份/连接/容量会失败。完整快照为显式全量操作，
不在 tick 中自动生成。当前恢复接受版本 1 和 2；无片段/来源数据时仍可写版本 1，
否则写版本 2，追加已知来源及加权片段。`capabilities.snapshot_version` 为 2；
旧版本读取器不能读取版本 2。版本 1 导入的物品来源为未知。
版本 2 额外拒绝来源身份/段/槽位错误、重复片段身份及非法加权长度。

## Godot 桥接

### 成批三维显示

状态：2026-11-23 接口已实现，Rust 测试、Godot 针对性验证、
ProjectFactory 完整回归与百万图形性能复测通过。
最终实时编辑器复验不可用；验证采用隔离回归与独立真实图形进程。
本接口属于 Godot 桥接，运输核心继续只维护沿线路的米制坐标。

`set_display_geometry(data)` 绑定可重建的纯几何缓存。`data` 使用成批数组：
`segments`、`starts`、`lengths`、`centers`、`incoming`、`outgoing`、
`ports`（每行三入口方向）、`rises`，以及统一平面 `span`；
`fallback_ids`／`fallback_directions` 保留未知入口矿石的宿主方向。
几何不引用宿主类或场景，不写入逻辑快照；绑定失败保留此前有效几何。
成功 configure／restore 及线路结构编辑使缓存失效，需重新绑定；
运输 tick、身份和库存不因绑定或显示查询改变。

`sample_display_cells(indices, limit, offset)` 接收几何行索引、每行返回上限
及显式三维显示偏移，返回 `ok`、成批 `ids`、`positions`（三维向量）、
`row_indices`、`offsets`、`required` 和查询／三维换算的计量。
保留调用方行顺序及各行下游优先、半开区间与最终出口归属。
仅合并同段且精确相邻的查询；重复、重叠或带间隙请求不能丢失或扩大结果，
每行 limit 不得导致合并区间内的其他行被截断。
未知入口使用绑定的矿石方向或行默认方向；已知入口使用当前原生来源对应的方向。
非法索引、参数、几何或失效缓存明确返回错误，不改运输实例。
绑定拒绝退化区间、不可表示的跨度与表面范围；最终显示偏移使位置
非有限时查询返回错误。失败绑定保留此前有效缓存。

邻接采样使用核心 `sample_adjacent_ranges(key, boundaries, limit)`；
boundaries 至少两项，严格递增，定义连续非空区间。
共享精确边界 ordinal，不按舍入后的物品位置拆行，不无限读取整个区间。
`queries` 为成批查询次数，非树定位次数或复杂度保证；
`query_ns` 计量查询整理／边界定位及有限采样，
`xyz_ns` 包含入口读取、三维换算和成批返回数组写入。
两者嵌套在宿主采样调用耗时中，不能重复相加。

2026-11-24 的局部请求计划复用候选在 ProjectFactory 三轮比较中取得时间收益，
但复杂工厂的加载峰值内存回退超过重复测量波动，按综合门槛不采纳。
候选实现、计划计数及释放接口已撤下；既有成批显示契约保持。
实验与独立审查证据见 ProjectFactory
`docs/reviews/2026-11-24-final-optimization.md`。

四向、转弯、坡道、初始来源、边界、上限、合并查询、只读性与失效行为须测试。
ProjectFactory 已用旧采样后的真实三维位置做精确对照，完整验证后仅复测百万窗口。
首次几何准备／绑定应独立报告；宿主按首次读取惰性绑定时，
不能默认把该成本归入场景挂载耗时。
当前性能证据是 macOS arm64 同一夹具的单次前后比较，
不是跨平台或所有负载保证。
宿主长期证据为 ProjectFactory 的
`docs/reviews/2026-11-23-rust-ore-display.md`。

构建环境为 godot-rust 0.5.5、API 4.7，当前实测 macOS arm64 与 Windows x86_64 / Godot 4.7.2。
扩展描述另包含 Linux x86_64 库路径，
该目标尚未经本次本地验证，不能据配置认定已支持。

```sh
bash godot/install.sh /path/to/game release
```

创建 `RustConveyorNetwork`（`RefCounted`），无游戏 Autoload。
方法返回的状态字典带 `ok`，错误字典另带 `error`。
`configure` 和 `restore` 成功时替换内部网络；失败保留原网络。

| 方法 | 批量格式 |
| --- | --- |
| `configure(speed,dt,minimum)` | 浮点配置 |
| `set_identity_limit(maximum)` | Positive integer bound for keys/items/pieces; rejection leaves state unchanged |
| `add_segment(key,length,ids,positions,inputs,outputs)` | `PackedInt64Array` 身份、`PackedFloat64Array` 位置 |
| `add_segment_gaps(key,length,ids,distances,corrections,inputs,outputs)` | 平行身份及补偿距离数组；长度必须一致 |
| `add_path(key,piece_ids,piece_lengths,ids,positions,inputs,outputs)` | 加权稳定片段导入；补偿片段长度总和决定段长 |
| `add_path_gaps(key,piece_ids,piece_lengths,ids,distances,corrections,inputs,outputs)` | 加权稳定片段与补偿距离联合导入 |
| `split_before(piece,upstream,downstream)` | 按稳定片段边界切分，返回 `retired`、`created`、`visited_nodes` |
| `join_paths(upstream,downstream,joined)` | 合并两条加权路径，返回 `retired`、`created`、`visited_nodes` |
| `piece_location(piece)` / `piece_at(key,position)` / `locate_on_path(id)` | 片段定位、按段位置查片段、按物品查 `(piece, position)` |
| `link_segments` / `unlink_segment` | 整数端口与逻辑键，避免覆盖 Godot 自有信号方法 |
| `layout()` | 显式完整布局、端口策略与设备清单，格式见下文 |
| `tick(producers,consumers)` | 每行四整数 `[key,slot,enabled,quota]`；enabled 仅 0/1 |
| `insert_items(key,slot,ids,limit)` / `extract_items(key,slot,limit)` | 返回 `ok`、`ids: PackedInt64Array`、`count` |
| `locate_item(id)` / `item_entry_route(id)` | 位置查询及已知入口查询 |
| `sample_ranges(keys,starts,ends,limit)` | 一次提交多个区间；limit 为每区间上限 |
| `set_display_geometry(data)` | 成批几何与未知来源方向；原子绑定可重建缓存 |
| `sample_display_cells(indices,limit,offset)` | 每行有限采样；返回矿石编号、三维位置、行归属、边界及完整数量 |
| `upload_multimesh(multimesh,transforms)` | 无运输状态的显示辅助；返回是否完成一次容量缓冲区上传 |
| `snapshot` / `restore(bytes)` | `PackedByteArray` 完整逻辑检查点 |

tick 的 `produced` / `consumed` 为三整数成交行 `[key,slot,item_id]`，
`transferred` 为五整数成交行 `[source,output,target,input,item_id]`。
三者都是 `PackedInt64Array`，仅成功 tick 返回，空成交为空数组。
范围查询返回平行 `ids` / `positions` / `entry_slots`，以及每区间 `required` 和
`ranges+1` 个 `offsets`，由相邻 offset 定位每区间实际返回数据。
`entry_slots` 为 `PackedInt64Array`，未知来源为 `-1`。
`item_entry_route(id)` 成功返回 `ok`、`known`、当前 `segment` 和 `input`；
未知来源时 `known=false,input=-1`，无效身份返回错误字典。
`stats`、`capabilities` 与 `remove_segment` 同步提供查询和身份清理。

`upload_multimesh` 为可选静态方法，接收具有 mesh 的 3D `MultiMesh` 和
批次局部坐标的 typed `Array[Transform3D]`。调用方预留足够容量，关闭颜色及
custom data；不支持的 Resource、格式、容量或缺失 mesh 返回 `false`，
不写入缓冲区。调用方保证变换和变换后边界为有限值。
成功时打包三行四列矩阵，一次上传完整容量，将 visible count 设为有效前缀长度，
自定义 AABB 只合并有效实例，并保留坐标尺度相关的浮点舍入余量。
空数组隐藏全部实例；辅助接口不要求 configure，不读取或修改运输网络。
旧扩展缺少此方法时宿主可使用引擎逐实例提交。

### Layout Manifest

`layout()` succeeds with these exact keys:

| Key | Value |
| --- | --- |
| `ok` | `true` |
| `segments` | `Dictionary`: integer segment key -> metric length |
| `segment_specs` | `PackedInt64Array`: `[key,input_count,output_count]` rows |
| `producers` | `PackedInt64Array`: `[key,slot,enabled,quota]` rows |
| `consumers` | `PackedInt64Array`: `[key,slot,enabled,quota]` rows |
| `links` | `PackedInt64Array`: `[source,output,target,input]` rows |
| `speed`, `dt`, `minimum` | Float configuration |
| `last_identity` | Integer high-water mark |

Policy counts uniquely identify the currently supported policies: input 1/2/3
means Single/Merge/Merge3; output 1/2/3 means Single/Split/Split3.
Rows are deterministically sorted: segments by key, devices by `(key,slot)`,
links lexicographically. Device rows include disabled configured endpoints;
enabled is exactly 0 or 1. An empty row array means no configured endpoints,
not "all endpoints disabled." Omitted tick commands preserve existing devices.
The Rust `active_devices` list orders `(key,producer,slot)`, consumers first.

Layout is an explicit whole-network inspection, not a tick side effect.
To validate a combined checkpoint, the host compares exact segment keys,
lengths, policies, links, all configured devices and configuration before
adopting the restored network. A native-valid consumer can still be rogue in
the host world; native restore cannot infer the host's allowed inventories.
Weighted import, lookup, and piece-boundary split/join (`add_path`,
`add_path_gaps`, `piece_location`, `piece_at`, `locate_on_path`,
`split_before`, `join_paths`) are exposed on this bridge with signed 64-bit
identities subject to `identity_limit()`. Successful `add_path`,
`add_path_gaps`, `split_before`, and `join_paths` invalidate display geometry.

`configure` defaults to `i64::MAX`; `restore` preserves the saved native
`identity_limit()` up to that bridge ceiling, rejecting content that cannot
fit the clamped bound before replacing the live network. A host reserving
`i64::MAX` as a next-ID sentinel must successfully apply
`set_identity_limit(i64::MAX-1)` before importing/producing or adopting a
restored network. Zero, negative
limits and bounds below existing keys, pieces or the identity high-water mark
are rejected atomically; a stopped instance rejects the operation.

## 分发与兼容政策

核心为 MIT、无第三方依赖的 Cargo 包；Godot 桥接依赖及原始许可/来源随
独立插件的 `notices/`、`sources/` 和 `THIRD_PARTY.json` 一起分发。
当前仅构建和验证本地产物，不表示已发布到 crates.io、创建 tag 或运行远端 CI。

声明的最低 Rust 版本为 1.94；已用 1.94.1 检查核心与 Godot 桥接。
`rust_conveyor::api` 的兼容边界由核心 crate 版本管理：
0.1.x 用于保持接口兼容的修复，破坏性接口变化进入新的 minor 版本，
并在本契约记录迁移方式。实验模块不受此承诺覆盖。
快照版本独立于 crate 版本；新增写入格式先增加版本号，
读取兼容范围见上文，不能把未知版本当作旧格式读取。
Godot 插件按对应构建清单整体安装，变更后重新启动编辑器。

| 消费方式／平台 | 当前验证范围 |
| --- | --- |
| Rust 核心，macOS arm64 | 公开门面、3D 示例及最低 Rust 版本 1.94.1 检查 |
| Godot，macOS arm64 | Godot 4.7.2，原生契约与 ProjectFactory 完整宿主验证 |
| Rust 核心，Windows x86_64 | Rust 1.100.1 全 workspace fmt/clippy、debug/release 测试、3D 示例与 `cargo package` |
| Godot，Windows x86_64 | Godot 4.7.2，`godot/build.py` release 打包产物与 `smoke.gd` 原生契约实测 |
| macOS x86_64、Linux x86_64 | 描述文件与原生构建入口；尚无本次平台验证 |
| C ABI、其他引擎、Web、移动端 | 未提供 |

## 尚未完成的范围

片段内部任意身份编辑尚未提供。ProjectFactory 已完成门面适配，
载矿编辑目前仍全量重建，显示仅使用已提交 tick 的位置。
这些限制不属于已提供接口的能力；性能测量与分发证据见
[本轮验收](../reports/2026-11-23-package-integration-acceptance.md)。
