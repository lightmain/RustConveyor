# conveyor-belt-engine (`rust_conveyor`)

`conveyor-belt-engine` 是一个启发自异星工厂等自动化建造游戏的单线程、确定性传送带仿真引擎，使用纯安全 Rust 编写，核心库不依赖任何第三方 crate。

- **在线交互演示（WASM）**：<https://lightmain.github.io/conveyor-belt-engine/>
- **技术文档（中文 / English）**：<https://lightmain.github.io/conveyor-belt-engine/docs/zh/> · <https://lightmain.github.io/conveyor-belt-engine/docs/>

---

## 核心特性

- **压缩队列与局部编辑**：基于固定容量（64）循环叶子与小块 AVL 树维护物品间距和延迟覆盖，在百万级物品规模下保持稳定的帧耗与 $O(\log B)$ 局部拓扑编辑。
- **确定性定点仿真**：核心采用 `i64` 定点刻度与可配置标尺，避免浮点漂移，支持连续时间单帧调度与跨段交接。
- **完整物流语义**：
  - 支持 2/3 路合流（严格优先级 + 同级轮流游标）与 2/3 路分流（声明式 `ItemTag` 路由、槽位过滤与比例分配）；
  - 支持逐段带速（含停带与变速交汇）、中段按位置 / ID / 区间插拔、以及带空隙闭环的保守推进；
  - 支持 `RCNV v3` 二进制快照编解码；非法输入在提交前原子拒绝，内部不变量异常进入 `Stopped` 停机态（不维护回滚快照）。
- **清晰的分层接口**：
  - `rust_conveyor::api`：与游戏引擎无关的米制中心线网络与加权路径（`PieceId` / `PieceSpec`）接口；
  - `rust_conveyor::grid_adapter`：2D 四连通方格中心线适配层（半格 `LineArm`、`CenterlineDelta` 与网格端口规则）。

---

## 引入依赖

```toml
[dependencies]
rust_conveyor = { git = "https://github.com/lightmain/conveyor-belt-engine.git" }
```

> Cargo crate 名为 `rust_conveyor`（最低 Rust 版本 `1.94`，Edition `2024`），公开入口为 `rust_conveyor::api` 与 `rust_conveyor::grid_adapter`。

---

## 仓库结构

| 路径 | 说明 |
| --- | --- |
| `src/` | 核心库 `rust_conveyor`（分为 `core/`、`api/`、`grid_adapter/`） |
| `tests/` | 核心、定点数、分合流、变速、中段插拔与网格适配集成测试 |
| `examples/metric_host.rs` | 引擎无关的独立宿主调用示例 |
| `viewer/` | 基于 `egui` / `eframe` 的桌面端交互演示器（`conveyor_viewer`） |
| `viewer_web/` | 基于 WebAssembly + Trunk 的网页版演示器（`conveyor_viewer_web`） |
| `viewer_shared/` | 桌面端与网页端共享的界面、模型与诊断快照阅读工具 `inspect_snapshot` |
| `godot/` | Godot 4.7+ GDExtension 绑定（`rust_conveyor_godot`） |
| `bench/` | 性能基准套件与历史性能复测夹具（`conveyor_bench`） |
| `docs_site/` | 中英双语 VitePress 文档站源码（随 GitHub Pages 自动构建发布） |
| `docs/` | 契约规范（`specs/`）、演进路线（`plans/`）与阶段性评审/报告归档（`reviews/`、`reports/`） |

---

## 快速开始

### 1. 运行桌面演示器

```sh
cargo run --release -p conveyor_viewer
```

常用操作：
- 工具快捷键：`0` 选择与流量探针、`1` 拖拽建带 / 侧向分支、`2` 放置无限源（供料/吸收）、`3` 中段插拔
- 编辑与导航：左键操作、`Shift` 切换折线拐弯、右键单点/框选删除、`R` 旋转方向、滚轮缩放、中键或空格平移、`F` 居中适配
- 模拟与诊断：`P` 运行/暂停、`.` 单步推进、`F8` 导出诊断快照 JSON（也支持直接拖入快照文件重放）

无头冒烟检查与快照排查：

```sh
cargo run --release -p conveyor_viewer -- --smoke
cargo run -p conveyor_viewer_shared --bin inspect_snapshot -- diagnostics/<snapshot>.json
```

### 2. 本地预览网页演示器与文档站

```sh
# 网页版演示器（需安装 trunk 与 wasm32-unknown-unknown 目标）
cd viewer_web && trunk serve

# VitePress 双语技术文档
cd docs_site && npm ci && npm run docs:dev
```

### 3. 运行示例、测试与基准

```sh
cargo run --example metric_host
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --release
```

性能基准示例：

```sh
cargo run --release -p conveyor_bench --example centerline_avl_bench
```

### 4. Godot 绑定构建

Godot 4.7+ 插件的构建、打包与接入方式见 [godot/README.md](godot/README.md)。

---

## 主要文档

- [宿主接口契约](docs/specs/host-api.md)
- [传送带端口操作与交汇业务规则](docs/specs/belt-operation-logic.md)
- [0.2.0 – 0.4.0 演进计划](docs/plans/plan-0.2-to-0.4-roadmap.md)
- [Godot 插件说明](godot/README.md)
- 历史阶段的设计方案、代码评审与实测记录保留在 `docs/plans/`、`docs/reviews/` 与 `docs/reports/`。

---

## License

本项目以 [MIT License](LICENSE) 开源。
