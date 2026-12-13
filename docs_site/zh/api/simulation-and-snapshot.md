# 步进、采样与快照

本页覆盖 `rust_conveyor::api::Network` 的固定帧仿真步进、物品查询与路由追踪、区间计数与分页采样，以及 `RCNV v3` 二进制快照持久化接口。


## 仿真步进

### `Network::tick`

```rust
pub fn tick(&mut self) -> Result<Tick, Error>
```

向前推进**一个**确定性固定仿真帧。内部按“预留/合流仲裁 → 边界连续时间运动规划 → 批量队列推进 → 跨段转移与产消结算 → 统计汇总”事务执行；若成功则推进 `stats.frame += 1` 并更新所有物品的 `entry_route`；若发生内部不变量错误则回滚并置实例为 `Stopped` 态。

- **参数**：无。
- **返回值**：`Ok(Tick)`，包含：
  - `stats: Stats`：帧结束后的统计汇总。
  - `events: Vec<Event>`：本帧实际提交的全部 `Transferred`、`Produced`、`Consumed` 事务事件。
  - `total_ns` / `plan_ns` / `motion_ns` / `commit_ns`：各阶段耗时（纳秒；`wasm32` 目标为 `0`）。
  - `visited_nodes: u64`：本帧 AVL 树访问节点数。
- **错误**：实例已停机返回 `Err(Error::Stopped)`；帧号或物品 ID 耗尽返回 `Err(Error::IdExhausted)`；数值/不变量异常返回 `Numerical` / `Invariant`。


## 物品定位与路由追踪

### `Network::locate` / `locate_units`

```rust
pub fn locate(&self, item: ItemId) -> Result<Location, Error>
pub fn locate_units(&self, item: ItemId) -> Result<(SegmentKey, u64), Error>
```

通过全局物品索引在 `O(log B)` 时间内查询任意活动物品当前所在的 `SegmentKey` 及距该段入口的偏移（米或精确整数刻度）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `item` | `ItemId` | 活动物品标识。 |

- **返回值**：`locate` 返回 `Ok(Location)`；`locate_units` 返回 `Ok((SegmentKey, position_units))`。物品不存在返回 `Err(Error::InvalidItem)`。

### `Network::entry_route`

```rust
pub fn entry_route(&self, item: ItemId) -> Result<Option<EntryRoute>, Error>
```

查询物品最近一次通过跨段转移（`Transferred`）、自动生产（`Produced`）或端口 `insert_items*` 进入**当前所属段**时的入口槽位编号。常用于合流入口处的视觉动画插值。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `item` | `ItemId` | 活动物品标识。 |

- **返回值**：`Ok(Some(EntryRoute { segment, input }))` 或 `Ok(None)`（若物品为初始导入、中段 `insert_item_at*` 插入，或其原入口因段切分/合并而退役，则永不猜测方向，明确返回 `None`）。物品不存在返回 `Err(Error::InvalidItem)`。


## 区间计数与分页采样

所有区间采样接口均遵循统一的半开区间语义 **`[start, end)`**；仅当 `end == segment_length` 时包含末端出口点。相邻区间共享精确的整数刻度边界序号，绝不会因浮点舍入导致同一物品被漏采或重复采样。输出始终按**下游到上游**排序，仅遍历与区间相交的 AVL 子树。

### `Network::count`

```rust
pub fn count(&self, key: SegmentKey, start: f64, end: f64) -> Result<usize, Error>
```

在 `O(log B)` 时间内统计落在 `[start, end)` 区间内的物品总数，无需遍历物品本身。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `start` / `end` | `f64` | 区间起止（米），须满足 `0.0 <= start <= end <= length`。 |

- **返回值**：`Ok(usize)`；段不存在返回 `InvalidSegment`，区间越界或倒序返回 `InvalidConfig`。

### `Network::sample`

```rust
pub fn sample(
    &self,
    key: SegmentKey,
    start: f64,
    end: f64,
    limit: usize,
) -> Result<SamplePage, Error>
```

采样段内 `[start, end)` 区间中的物品（返回 `id`、公制 `position` 与 `tag`），最多返回 `limit` 项，同时在 `SamplePage.required` 中报告该区间实际匹配的总件数。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `start` / `end` | `f64` | 区间起止（米）。 |
| `limit` | `usize` | 返回条数上限。 |

- **返回值**：`Ok(SamplePage)`；参数非法返回 `InvalidConfig`，段不存在返回 `InvalidSegment`。

### `Network::sample_units` / `sample_units_tagged`

```rust
pub fn sample_units(
    &self,
    key: SegmentKey,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<(Vec<(ItemId, u64)>, usize), Error>

pub fn sample_units_tagged(
    &self,
    key: SegmentKey,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<(Vec<(ItemId, u64, ItemTag)>, usize), Error>
```

精确整数刻度版本的区间分页采样，返回 `(items, required)`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `start_units` / `end_units` | `u64` | 区间起止刻度，须满足 `0 <= start_units <= end_units <= length_units`。 |
| `limit` | `usize` | 返回条数上限。 |

- **返回值**：`Ok((Vec<...>, required))`。

### `Network::sample_adjacent_ranges`

```rust
pub fn sample_adjacent_ranges(
    &self,
    key: SegmentKey,
    boundaries: &[f64],
    limit: usize,
) -> Result<Vec<SamplePage>, Error>
```

一次调用批量采样由严格递增边界 `boundaries = [b_0, b_1, ..., b_k]` 划分的 `k` 个连续相邻区间 `[b_0, b_1), [b_1, b_2), ..., [b_{k-1}, b_k)`。每个区间共享精确的内部序号切分点；当所有子区间数量均不超过 `limit` 时，仅执行一次共享 AVL 区间扫描并切分结果。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |
| `boundaries` | `&[f64]` | 至少 2 个严格递增边界点（量化后也须严格递增），且均落在 `[0.0, length]` 内。 |
| `limit` | `usize` | **每个子区间**各自的返回条数上限。 |

- **返回值**：`Ok(Vec<SamplePage>)`，长度为 `boundaries.len() - 1`；边界数 `< 2`、非严格递增或越界返回 `Err(Error::InvalidConfig)`。


## 版本化二进制快照（RCNV v3）

`RCNV v3` 快照采用精确整数刻度编码，完整保存 `Config`、帧时钟、身份上限、全部段规格与逐段带速、合流优先级与预留锁、声明式 `SplitRouting` 规则、加权路径结构、全部物品的精确差分刻度间距与 `ItemTag`、以及 `entry_route` 与统计累计值。反序列化后的网络在后续任意帧步进中与原网络逐位等价。

### `Network::snapshot`

```rust
pub fn snapshot(&self) -> Result<Vec<u8>, Error>
```

将当前完整网络状态序列化为自包含的 `RCNV v3` 二进制字节流。

- **参数**：无。
- **返回值**：`Ok(Vec<u8>)`；若实例已处于 `Stopped` 态返回 `Err(Error::Stopped)`。

### `Network::restore`

```rust
pub fn restore(bytes: &[u8]) -> Result<Self, Error>
```

从 `RCNV v3` 二进制字节流重建完整 `Network` 实例，并在返回前执行全量一致性与不变量校验。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `bytes` | `&[u8]` | 由 `Network::snapshot` 生成的字节切片。 |

- **返回值**：`Ok(Network)`；若魔数不匹配、版本号不是 `3`、字节截断/多余尾字节、配置或拓扑校验失败，返回 `Err(Error::InvalidConfig)` 或对应拓扑/不变量错误。
