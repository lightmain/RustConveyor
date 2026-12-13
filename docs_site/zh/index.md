# conveyor-belt-engine

`conveyor-belt-engine` 是一个启发自异星工厂等自动化类游戏的，用 Rust 编写的单线程、确定性传送带仿真引擎。它基于定点数，连续表示物体在传送带上的位置。

它面向工厂建造类游戏与物流网络仿真，提供与游戏引擎无关的 `api` 接口（实现了物品沿传送带中心线运行、对中心线进行增删维护的逻辑）与 2D 四连通 `grid_adapter` 适配层（可直接适用于2维网格场景）。

项目内部基于小块 AVL 树压缩队列与 `i64` 定点刻度维护百万级物品的精确间距与连续时间调度，支持多带速、中段插拔、2或3路合流与分流、不需全局重建的局部编辑以及场景二进制快照。

## 引入依赖

```toml
[dependencies]
rust_conveyor = { git = "https://github.com/lightmain/conveyor-belt-engine.git" }
```

> 当前 Cargo crate 名称为 `rust_conveyor`，代码导入路径为 `rust_conveyor::api` 与 `rust_conveyor::grid_adapter`。

## 文档索引

| 章节 | 覆盖范围 |
| --- | --- |
| [基础类型、配置与错误](/zh/api/types-and-config) | `Config`、`Error`、常量、`ItemId`、`ItemTag`、端口策略、`SplitRouting`、`Stats`、`Event`、`Tick` |
| [网络与段拓扑管理](/zh/api/network-topology) | `Network` 生命周期、元信息查询、建段与删段、端口连接/断开、段切分与合并 |
| [加权路径操作](/zh/api/weighted-paths) | `PieceId`、`PieceSpec`、`add_path*`、片级定位、按片切分/合并、片局部插拔 |
| [设备、中段插拔与路由](/zh/api/exchange-and-routing) | 产消设备配置、端口批量收发、中段按位置/ID/区间插拔、合流优先级、分流路由、逐段带速 |
| [步进、采样与快照](/zh/api/simulation-and-snapshot) | `tick` 固定帧步进、物品定位、入队路由追踪、区间计数与分页采样、`RCNV v3` 快照编解码 |
| [2D 网格适配层 (grid_adapter)](/zh/api/grid-adapter) | `Coord`、`Direction`、`Cell`、`LineArm`、`build` / `delete`、`CenterlineDelta` 与 `Simulator` 网格中心线接口 |
| [技术原理与性能测试](/zh/principles-and-benchmarks) | 小块 AVL 压缩队列、定点单位与舍入契约、单帧连续时间规划、节点变速与路由语义、同机基准实测 |

## 模块边界约定

- **`rust_conveyor::api`**：中心线模拟层。调用方只持有 `SegmentKey`、`PieceId`、`ItemId` 等稳定外部身份，所有编辑在帧边界执行；无效输入在提交前原子拒绝，内部不变量失败会进入 `Stopped` 停机态。
- **`rust_conveyor::grid_adapter`**：2D 网格适配层。既可通过 `arm_pieces` 将半格 `LineArm` 映射到 `api::Network` 的加权路径，也可直接通过 `Simulator` 与 `CenterlineDelta` 执行局部增量拓扑编辑。
