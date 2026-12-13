# 设备、中段插拔与路由

本页覆盖 `rust_conveyor::api::Network` 的端头产消设备配置、端口批量收发、中段按位置/ID/区间插拔、合流优先级、声明式分流路由以及逐段带速控制接口。


## 产消设备配置

### `Network::set_producer` / `set_producer_with_tag` / `producer_tag`

```rust
pub fn set_producer(
    &mut self,
    key: SegmentKey,
    slot: usize,
    enabled: bool,
    quota: usize,
) -> Result<(), Error>

pub fn set_producer_with_tag(
    &mut self,
    key: SegmentKey,
    slot: usize,
    enabled: bool,
    quota: usize,
    tag: ItemTag,
) -> Result<(), Error>

pub fn producer_tag(&self, key: SegmentKey, slot: usize) -> Result<ItemTag, Error>
```

在空闲输入槽位上配置或更新自动生产者设备。每帧在 `tick()` 内按 `quota` 上限与入口空间自动生成新物品（新 ID 递增分配），并在 `Tick.events` 中发射 `Event::Produced`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `slot` | `usize` | 输入槽位索引（`0..entry.port_count()`）。 |
| `enabled` | `bool` | 是否启用生成；`false` 保留配额与标签配置但暂停生成。 |
| `quota` | `usize` | 单帧最大生成件数（须在 `1..=64`）。 |
| `tag` | `ItemTag` | 产出物品附带的分类标签（`set_producer` 不改动既有标签，默认 `ItemTag::DEFAULT`）。 |

- **返回值**：配置成功返回 `Ok(())`；`producer_tag` 返回 `Ok(ItemTag)`。槽位越界返回 `UnsupportedObject`，槽位已连接上游传送带返回 `OccupiedEndpoint`，`quota` 越界返回 `InvalidConfig`。

### `Network::set_consumer`

```rust
pub fn set_consumer(
    &mut self,
    key: SegmentKey,
    slot: usize,
    enabled: bool,
    quota: usize,
) -> Result<(), Error>
```

在空闲输出槽位上配置自动消费者设备。每帧在 `tick()` 内消费到达出口的物品（上限 `quota`），并在 `Tick.events` 中发射 `Event::Consumed`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `slot` | `usize` | 输出槽位索引（`0..exit.port_count()`）。 |
| `enabled` | `bool` | 是否启用消费。 |
| `quota` | `usize` | 单帧最大消费件数（须在 `1..=64`）。 |

- **返回值**：`Ok(())`；槽位已连接下游段返回 `OccupiedEndpoint`，配额越界返回 `InvalidConfig`。

### `Network::configure_devices`

```rust
pub fn configure_devices(&mut self, commands: &[DeviceCommand]) -> Result<(), Error>
```

批量原子预检并应用一组生产者/消费者配置命令。若批内对同一 `(segment, producer, slot)` 重复指定、任一命令配额越界或目标端口已绑定上下游连接，则整批拒绝，不产生部分写入。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `commands` | `&[DeviceCommand]` | 设备配置命令切片。 |

- **返回值**：`Ok(())`；预检失败返回 `InvalidConfig`、`InvalidSegment`、`UnsupportedObject` 或 `OccupiedEndpoint`。


## 端口显式批量收发

### `Network::insert_items` / `insert_items_tagged`

```rust
pub fn insert_items(
    &mut self,
    key: SegmentKey,
    slot: usize,
    ids: &[ItemId],
    limit: usize,
) -> Result<ExchangeResult, Error>

pub fn insert_items_tagged(
    &mut self,
    key: SegmentKey,
    slot: usize,
    items: &[(ItemId, ItemTag)],
    limit: usize,
) -> Result<ExchangeResult, Error>
```

在帧边界向未连接且未启用自动生产者的 `Single` 入口槽位（`slot == 0`）按 FIFO 顺序显式推入由宿主指定 `ItemId` 的物品。全量输入列表均会校验 ID 唯一性（即使超过 `limit`）；当入口剩余空间不足 `minimum` 时提前停止，仅实际入队的物品计入 `stats.produced` 并记录 `entry_route`。不推进帧时钟。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识（须为 `EntryPolicy::Single`）。 |
| `slot` | `usize` | 必须为 `0`。 |
| `ids` / `items` | `&[ItemId]` / `&[(ItemId, ItemTag)]` | 待入队物品（长度须 `<= 64`，非零且全局唯一）。 |
| `limit` | `usize` | 本次最多结算件数（须 `<= 64`）。 |

- **返回值**：`Ok(ExchangeResult)`，包含实际成功入队的 `ids` 与 `count`。非 `Single` 入口返回 `UnsupportedObject`，端口已占用返回 `OccupiedEndpoint`，物品 ID 非法/冲突返回 `InvalidItem`，超出限制返回 `InvalidConfig`。

### `Network::extract_items`

```rust
pub fn extract_items(
    &mut self,
    key: SegmentKey,
    slot: usize,
    limit: usize,
) -> Result<ExchangeResult, Error>
```

在帧边界从空闲 `Single` 出口槽位（`slot == 0`）提取**已精准抵达出口（剩余距离为 0）**的物品，最多 `limit`（`<= 64`）件。不预测后续移动，不推进帧时钟，提取件数计入 `stats.consumed`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识（须为 `ExitPolicy::Single`）。 |
| `slot` | `usize` | 必须为 `0`。 |
| `limit` | `usize` | 最大提取件数（须 `<= 64`）。 |

- **返回值**：`Ok(ExchangeResult)`。


## 中段插拔（任意位置、按 ID、按区间）

中段插拔允许机械臂、分拣器、手动物品拾取或自定义建筑直接对传送带任意有效位置执行帧边界增删，不切断传送带拓扑，复杂度为 `O(log B)`。

### `Network::insert_item_at*`

```rust
pub fn insert_item_at(
    &mut self,
    key: SegmentKey,
    position: f64,
    id: ItemId,
) -> Result<(), Error>

pub fn insert_item_at_with_tag(
    &mut self,
    key: SegmentKey,
    position: f64,
    id: ItemId,
    tag: ItemTag,
) -> Result<(), Error>

pub fn insert_item_at_units(
    &mut self,
    key: SegmentKey,
    position_units: u64,
    id: ItemId,
) -> Result<(), Error>

pub fn insert_item_at_units_with_tag(
    &mut self,
    key: SegmentKey,
    position_units: u64,
    id: ItemId,
    tag: ItemTag,
) -> Result<(), Error>
```

在段内 `[0, length]` 任意位置插入单个物品。原子校验段内前后邻居间距以及通过上下游透明接缝的跨段间距（均须 `>= config.minimum`）。不推进时钟且不记录 `entry_route`（查询 `entry_route(id)` 为 `None`）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `position` / `position_units` | `f64` / `u64` | 距段入口的距离（米或精确刻度）。 |
| `id` | `ItemId` | 新物品唯一非零标识。 |
| `tag` | `ItemTag` | 可选分类标签（默认 `ItemTag::DEFAULT`）。 |

- **返回值**：`Ok(())`；位置越界返回 `InvalidConfig`，物品 ID 非法或冲突返回 `InvalidItem`，违背最小间距返回 `InsufficientSpace`。

### `Network::extract_item` / `extract_item_units`

```rust
pub fn extract_item(&mut self, id: ItemId) -> Result<Location, Error>
pub fn extract_item_units(&mut self, id: ItemId) -> Result<(SegmentKey, u64), Error>
```

通过全局稳定 `ItemId` 直接摘取传送带上任意位置的单个物品，返回其摘取前所在位置，同时清除关联的 `entry_route` 并释放任何指向该物品的合流预留锁（`node_hold`）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `ItemId` | 待提取物品标识。 |

- **返回值**：`extract_item` 返回 `Ok(Location)`；`extract_item_units` 返回 `Ok((SegmentKey, position_units))`。物品不存在返回 `Err(Error::InvalidItem)`。

### `Network::extract_items_in_range` / `extract_items_in_range_units`

```rust
pub fn extract_items_in_range(
    &mut self,
    key: SegmentKey,
    start: f64,
    end: f64,
    limit: usize,
) -> Result<ExtractResult, Error>

pub fn extract_items_in_range_units(
    &mut self,
    key: SegmentKey,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<Vec<(ItemId, u64)>, Error>
```

提取段内半开区间 `[start, end)`（当 `end == length` 时包含末端出口点）中按**下游到上游**排序的最多 `limit`（`<= 64`）个物品。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `start` / `end`（或 `_units`） | `f64` / `u64` | 区间起止偏移，须满足 `0 <= start <= end <= length`。 |
| `limit` | `usize` | 单次最大提取数量（须 `<= 64`）。 |

- **返回值**：`extract_items_in_range` 返回 `Ok(ExtractResult)`；`extract_items_in_range_units` 返回 `Ok(Vec<(ItemId, u64)>)`。区间非法或 `limit > 64` 返回 `InvalidConfig`。


## 合流优先级、声明式分流与标签查询

### `Network::set_merge_priorities`

```rust
pub fn set_merge_priorities(&mut self, key: SegmentKey, levels: &[u32]) -> Result<(), Error>
```

为 `Merge` / `Merge3` 段配置各输入槽位的优先等级。数值越大优先级越高；同优先级槽位保持轮询公平。采用工作守恒就绪阈值语义（仅当高优先输入首件物品距出口 `<= minimum + step` 时优先放行，否则允许已就绪的低优先输入通行，避免高优空窗阻塞整条合流带）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标合流段（须为 `EntryPolicy::Merge` 或 `Merge3`）。 |
| `levels` | `&[u32]` | 优先级切片；长度须等于 `entry.port_count()`，或传空切片 `&[]` 恢复全等默认优先级。 |

- **返回值**：`Ok(())`；非合流段返回 `UnsupportedObject`，长度不匹配返回 `InvalidConfig`。

### `Network::set_split_routing` / `split_routing`

```rust
pub fn set_split_routing(
    &mut self,
    key: SegmentKey,
    routing: SplitRouting,
) -> Result<(), Error>

pub fn split_routing(&self, key: SegmentKey) -> Result<SplitRouting, Error>
```

设置或读取分流段的声明式出口路由策略（`RoundRobin` / `Priority` / `Filter` / `Ratio`）。切换为 `Ratio` 时会重置平滑加权轮询的当前权重状态。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `routing` | `SplitRouting` | 路由规则；须通过 `SplitRouting::validate(exit)` 校验。 |

- **返回值**：`set_split_routing` 返回 `Ok(())`，规则与出口策略不兼容返回 `InvalidConfig`；`split_routing` 返回 `Ok(SplitRouting)`。

### `Network::item_tag`

```rust
pub fn item_tag(&self, item: ItemId) -> Result<ItemTag, Error>
```

在 `O(log B)` 时间内查询任意活动物品的 `ItemTag`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `item` | `ItemId` | 活动物品标识。 |

- **返回值**：`Ok(ItemTag)`；物品不存在返回 `Err(Error::InvalidItem)`。


## 逐段带速控制

每条段可独立配置每帧位移 `step`（允许不同段存在不同速率，包括 `0` 表示暂停），但须始终满足 `step <= config.minimum` 且 `step < segment_length_units`。

### `Network::set_segment_step_units` / `segment_step_units`

```rust
pub fn set_segment_step_units(&mut self, key: SegmentKey, step_units: u64) -> Result<(), Error>
pub fn segment_step_units(&self, key: SegmentKey) -> Result<u64, Error>
```

按精确整数刻度设置或读取某段的每帧步进距离。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `step_units` | `u64` | 每帧位移刻度（允许 `0`；不可大于 `config.minimum` 且必须严格小于该段长度刻度）。 |

- **返回值**：`set_segment_step_units` 返回 `Ok(())`，越界返回 `InvalidConfig`；`segment_step_units` 返回 `Ok(u64)`。

### `Network::set_segment_step_meters` / `segment_step_meters`

```rust
pub fn set_segment_step_meters(&mut self, key: SegmentKey, step_meters: f64) -> Result<(), Error>
pub fn segment_step_meters(&self, key: SegmentKey) -> Result<f64, Error>
```

按逻辑米设置（经 `config.meters_to_units` 量化）或读取某段的每帧步进距离。若 `step_meters > 0.0` 但量化后下溢为 `0`，会返回 `Err(Error::InvalidConfig)` 防止静默停带。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `step_meters` | `f64` | 每帧步进（米，非负有限）。 |

- **返回值**：`Result<(), Error>` / `Result<f64, Error>`。

### `Network::set_segment_speed`

```rust
pub fn set_segment_speed(&mut self, key: SegmentKey, speed: f64, dt: f64) -> Result<(), Error>
```

便捷接口：以线速度 `speed`（`m/s`）与帧时长 `dt`（`s`）计算 `speed * dt` 并量化设置段步进。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `speed` | `f64` | 线速度（`m/s`，须有限且 `>= 0.0`）。 |
| `dt` | `f64` | 帧时长（`s`，须有限且 `> 0.0`）。 |

- **返回值**：`Ok(())`；参数非法、量化下溢或超出 `minimum` / 段长限制返回 `Err(Error::InvalidConfig)`。
