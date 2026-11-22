# alpha-1.2 Bevy 前端实验

本次依据 [版本计划](../../plans/plan-alpha-1.2.md)实施共享前端与独立 Bevy
原生二维画布。实现保留 eframe 对照入口和 Bevy Painter 中间模式。
**S0～S5 的实现与本机自动验收已完成，建议保留实验入口。**
系统原生输入、实际 DPR 1、精确 1600×1000 内容区仍有环境缺口，
完整里程碑验收未全部闭合。没有提交、打标签或发布。

## 验收结果

| 项目 | 实际结果与证据 |
| --- | --- |
| 基线继承 | 冻结原版 170 项测试通过；十预设及选段/优先级共 12 张静态画布与迁移后 eframe 逐像素相同 |
| 工作区检查 | debug/release 各 174 项测试通过；格式、严格 Clippy、release 构建通过；完整日志见 [checks/](checks/) |
| 模拟合同 | 十预设每个模式各推进 600 步，完整诊断状态和操作日志相同；一次键盘动作、焦点屏蔽、时钟上限和故障停止通过 |
| 默认与最小尺寸 | 1280×820、850×600，各 26 对真实截图；状态、控件矩形和坐标变换差异为 0 |
| 较大尺寸 | 请求 1600×1000，双方实际被 macOS 限制为 1600×962；26 对截图的同条件对照通过 |
| 运行时 resize | 850×600 → 请求 1600×1000（实际 1600×962）→ 1280×820，3 对截图对照通过；纹理正确恢复 |
| 原生像素 | 上述 81 对截图纯色内部最多相差 1/255；字体/抗锯齿边缘最大通道差 63/255，单独保留差异图 |
| 几何审计 | 带、源、物品、段头/段尾、选择的纯色内部掩码，双向 1 逻辑像素容限内无未匹配像素 |
| Painter 中间模式 | 默认 26 组状态/控件/坐标相同，纯色内部一致；字体/边缘最大通道差 60/255 |
| 诊断互通 | eframe → Bevy、Bevy → eframe 的 schema 3 加载初态相同，真实窗口单步并重新导出，两 CLI 均重放成功 |
| 旧 schema | 共享模型测试核验 schema 2 操作重放和严格布局比较边界，以及已移除路线模式拒绝行为 |

交互截图覆盖十预设、合并/分离选段、三路优先级、供料/吸收与真实队列、
运行中建造/删除、预览与取消、跨画布释放、方向/工具快捷键、中键平移、
居中、缩放上下限、非法输入拒绝、按钮/F8 导出。
原始核心故障停止通过共享层注入测试，两个绘制模式都保留原错误并停止运行。
这些逻辑输入结果与下文未完成的操作系统原生输入验收有明确边界。

静态基线检查还保留了一个差异：优先级画面的滚动条淡入相位导致最大 10/255
差值，范围仅在物理 x=500～503 的滚动条上；画布及其他上部面板内容相同。
最终两前端对照使用同一 egui 时间序列，控件与视图无需放宽位置容差。
高色差像素主要位于中文字形、无限源符号及抗锯齿边缘；查看放大图未见缺图元、
错层级或错位置。不能将“纯色符合容限”解释为整个窗口逐像素相同。

完整摘要见 [acceptance.json](acceptance.json)、[visual-audit.json](visual-audit.json)；
各差异目录的 `comparison.json` 保留逐张结果。
段标记、选段轮廓与虚线的局部对照见 [marker-detail.png](marker-detail.png)。
最终源码/可执行文件摘要及核心基线核验见 [delivery.json](delivery.json)。

## 性能结论

配对实测覆盖空白、普通预设、4096 格/16384 物品长带、缩放视野、运行中编辑、
暂停强制重绘，每案例独立初始化、预热 120、采样 600。三模式各 3600 条样本，
运行案例的采样帧严格为 121～720，暂停帧为 0；编辑案例各 20 次。
最终六个世界和视图指纹在 eframe、Bevy 原生、Bevy Painter 中完全相同。
原始样本、全分位、内存和时间边界见 [performance.md](performance.md)与
[performance.json](performance.json)。

| 指标 | eframe | Bevy 原生 | Bevy Painter |
| --- | ---: | ---: | ---: |
| 普通预设共享更新 p50 | 109.4 µs | 127.5 µs | 125.9 µs |
| 大量物品位置提取 p50 | 12.33 ms | 12.63 ms | 12.47 ms |
| 大量物品共享更新 p50 | 13.07 ms | 13.18 ms | 13.23 ms |
| 大量物品实际帧间隔 p50 | 14.16 ms | 13.81 ms | 14.24 ms |
| 整轮进程峰值 RSS | 238.1 MiB | 2540.5 MiB | 327.7 MiB |
| 约 5 秒自然空闲更新次数 | 9 | 554 | 564 |
| 空闲整进程 user + sys（含启动） | 0.29 s | 3.27 s | 1.94 s |
| Profile 初始化到首个宿主更新 | 0.237 s | 0.275 s | 0.234 s |

原生模式在普通场景还需约 145.4 µs 的三角化和 103.5 µs 的 Mesh 资产准备
（各 p50，在共享更新之后计费），静止画布可缓存这两阶段。大量物品场景的主要瓶颈
仍在共享物品位置提取，迁移渲染没有消除这一成本。本轮帧间隔有局部改善，
但样本量与不同宿主计时边界不足以支持整体性能胜出结论。

Painter 对照把持续空闲更新定位到当前 Bevy 默认宿主循环：
`WinitSettings::game()` 在窗口获得焦点时持续运行，而 eframe 依赖重绘请求唤醒。
原生模式的大幅额外 RSS 出现在原生相机/纹理/网格路径，已与 Painter 宿主成本区分；
尚未将它进一步分解到资产缓存、渲染器和 GPU 驱动，也没有据此判定泄漏。
进程 peak footprint 同样见 JSON，它与 RSS 是不同口径，不相加。

因此继续保留 eframe 为对照与常用入口，Bevy 保持实验。后续迁移的前提是处理
原生渲染内存、空闲唤醒与共享位置提取成本，并补齐原生输入/DPR 验收。
GPU 时间未测；宿主 CPU 跨度不等同于 GPU 工作，帧间隔减共享更新的余量也没有
被单独归类为同步等待。启动计时从 Profile 创建开始，未包含此前的进程加载和
初始 Viewer 构造，也没有测到首次 GPU 呈现。开发和编译成本见
[执行记录](../../plans/alpha-1.2-execution.md)。

## 运行与结构

```sh
cargo run --release -p conveyor_viewer
cargo run --release -p conveyor_viewer_bevy
cargo run --release -p conveyor_viewer_bevy -- --painter
```

共同参数支持 `--scene 0..9`、`--size 1280x820`、`--snapshot-dir <目录>`、
`--load-snapshot <文件>`、`--replay <文件>`、`--replay-updated <文件>`、
`--smoke`。核心默认目标保持不变。

`viewer_shared` 保存唯一模型、诊断、编辑器状态、控件、字体、时钟和画布描述。
eframe 入口只适配窗口与回调；Bevy 使用主线程 `NonSend` 资源保存同一 Viewer，
在 `EguiPrimaryContextPass` 执行业务更新，限定 egui `max_passes=1`。
输入在 egui BeginPass 前注入，退出、截图与尺寸命令在 EndPass 后转给宿主。
两入口没有独立模拟或物品运动模型。

原生画布将共享有序绘制描述转换成一个 `Mesh2d` 批次。网格、带、源、物品、
预览、选择和段标记全部在原生相机绘制；文字使用同一 egui 字体布局和字体纹理。
画布以逻辑坐标定位，按实际 DPR 建立离屏目标，由 egui 在原画布矩形显示。
关闭 MSAA、色调映射与抖动；浮点目标中混合预乘 gamma 颜色，再显式解析成 sRGB，
避免与 eframe 混合语义不一致。几何和文字严格共享绘制顺序。

几何缓存按画布尺寸、描述和字体 atlas 尺寸失效；atlas 局部更新也刷新字体材质绑定，
图像 resize 后重建解析材质绑定，
避免继续采样已退休纹理。原生提交只读取已提交模型和预览。
完整 UI 仍遍历物品并查询位置，不能据此承诺核心局部编辑的复杂度上界。

依赖锁定 Bevy `0.17.3`、bevy_egui `0.38.0`、egui/eframe `0.33.3`。
`cargo tree -i egui` 证明没有分裂的 egui 类型。
核心与原 eframe crate 保持 `0.1.1`；新增共享层与 Bevy crate 为 `0.1.2`。
实际验证平台为 macOS 26.5.1、Apple M4 Pro / Metal、Rust 1.98.1、实际 DPR 2。
中文字体来源及摘要见 [baseline.json](baseline.json)；其他系统使用共享字体回退，
尚未运行验证。
Cargo 提示第三方 `block 0.1.6` 存在未来 Rust 兼容性提醒；当前工具链上的
严格 Clippy 和构建通过，这不等于已验证未来编译器。

## 证据与复现

冻结源码基线为 `c54f0c3070ffc2b3370905d790ad4fbe6c7fd7c3`，
工具链、文件与字体摘要记录在 [baseline.json](baseline.json)。
基线原版 170 项测试及 20 张真实窗口截图已通过并保留。

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --release
cargo build --workspace --release
python3 -m venv .venv-alpha12
.venv-alpha12/bin/python -m pip install numpy pillow
.venv-alpha12/bin/python scripts/run_alpha12_acceptance.py
.venv-alpha12/bin/python scripts/compare_frontends.py \
  docs/reports/alpha-1.2/eframe-final docs/reports/alpha-1.2/native-final \
  docs/reports/alpha-1.2/final-diff
.venv-alpha12/bin/python scripts/compare_frontends.py \
  docs/reports/alpha-1.2/eframe-min docs/reports/alpha-1.2/native-min \
  docs/reports/alpha-1.2/min-diff
.venv-alpha12/bin/python scripts/compare_frontends.py \
  docs/reports/alpha-1.2/eframe-large docs/reports/alpha-1.2/native-large \
  docs/reports/alpha-1.2/large-diff
.venv-alpha12/bin/python scripts/compare_frontends.py \
  docs/reports/alpha-1.2/resize-eframe docs/reports/alpha-1.2/resize-native \
  docs/reports/alpha-1.2/resize-diff
.venv-alpha12/bin/python scripts/audit_alpha12_visuals.py
.venv-alpha12/bin/python scripts/summarize_alpha12.py
.venv-alpha12/bin/python scripts/summarize_alpha12_acceptance.py
```

验收脚本串行启动两个真实 release 窗口，保留完整 stdout/stderr，并检查 PASS
标记和 panic 文本；不能仅使用进程退出码，部分渲染线程 panic 会以 0 退出。
需要可见桌面；比较截图必须使用相同内容区、实际 DPR 和字体。
运行时 resize 专用入口为 `--verify-resize <已存在目录>`，独立于交互流程。
性能可独立运行 `scripts/run_alpha12_acceptance.py --profiles-only`。

每张截图记录控件矩形、坐标变换、完整 schema 3 状态和视图状态。
异步截图从请求到返回冻结模拟和视图，并断言没有变化。
比较只排除计时与创建时间，导出消息仅排除文件路径。
像素审计保留差异图，分别计算纯色内部、字体/边缘及几何颜色掩码。

## 尚需人工或其他环境验收

共享逻辑输入注入能验证真实窗口渲染和 egui 处理，但绕过操作系统原生
鼠标/键盘事件。当前桌面自动化因 macOS 辅助功能权限不可用而无法执行，
以下项目没有标记通过：

- 两窗口原生点击、键盘快捷键、文本/数值焦点屏蔽、下拉菜单。
- 原生跨画布释放拖拽、中键/空格拖拽、Shift 转弯与失焦后恢复。
- 鼠标拖动 resize 边框、窗口管理器关闭；程序化 resize 与 Close 另有自动证据。
- 实际 DPR 1 环境和非 macOS 平台。

人工复验以十个预设和 [方格世界使用说明](../grid-viewer.md)为操作依据，
同时核对双方帧号、选中队列、优先等级和导出快照。
在这些项目复验前，实验保留可运行实现，不宣称完成全部原生输入验收。

## 集成过程中发现并修正的问题

- 普通 Update 中执行 egui 会在字体 pass 初始化前访问布局；改用指定上下文 pass。
- 首帧临时画布大小会产生错误居中；窗口稳定前允许重新 fit，首次真实手势后保留用户视图。
- 文字独立覆盖会盖住后画标记；改为几何和字形共用有序批次。
- 直接在线性目标混合会改变半透明颜色；使用 gamma 混合和独立解析。
- sRGB 图像 resize 使旧绑定仍指向旧纹理，整幅画布曾变成灰色；尺寸变化后刷新绑定。
- 字体 atlas 扩展会使缓存 UV 失效；atlas 尺寸变化触发重新三角化和材质刷新。
- 只冻结模拟帧不能保证异步截图的视图相同；现冻结完整视图并检查状态。
- 原始性能编辑夹具与已有交汇格冲突；移至独立空行，保持两前端相同世界。
- 字体材质的只读访问曾误用 `Assets::get_mut`，每帧产生 Modified 事件；
  现只有 atlas 完整/局部更新时才刷新绑定，最终性能使用修正后的实现。
- 初次空闲探针仅在首 pass 请求截止唤醒，后续 pass 会重置 egui deadline，
  导致 eframe 约 66 秒才完成；现每次实际更新保留同一约 5 秒截止时间。

这些失败不作为最终通过证据；最终截图与构建对应修正后的实现。
被替代的开发截图和首次性能样本归档在本地 `target/alpha12-development-evidence/`，
不会与最终对照目录混用；旧截图目录映射见 [development-archive.json](development-archive.json)。
