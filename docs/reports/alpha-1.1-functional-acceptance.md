# alpha-1.1 功能验收

在仓库根目录运行：

```sh
cargo run --release -p conveyor_viewer
```

首次编译会下载 egui/eframe 的桌面依赖。核心 CLI 的默认 Cargo 目标仍是根包，
不需要启动图形界面。界面采用英文控件，以下给出对应操作。

## 控件与读数

默认暂停、固定 `dt=1/60s`、无插值。`Run / Pause` 运行或暂停，
`Step` 只执行一帧，`Reset` 重建当前预置场景并暂停。
`Playback ×` 改变帧执行频率，物理步长与带速保持原值；
`Zoom` 和拖动画布只影响观察比例，`Fit canvas` 恢复视图。

白圈是段边界，箭头是流向；粗线是具有真实长度的传送带，细绿色线表示端口关系，
不计作额外传送带长度。物品颜色与数字保持 ItemId，
橙色外圈表示上一观察到的成功帧位置没有变化，黄色外圈标记正在跟踪的物品。
初始化尚未执行观察单步时不显示等待外圈；编辑更换句柄本身不算位移。
鼠标悬停物品可读精确位置，点击物品会选择其所属段并跟踪该 ItemId；
也可以在 `Track ItemId` 中输入编号。

编辑区的第一下拉框选择上游 `Source`，第二下拉框选择下游 `Target`；
未选择时均显示 `Choose`。`Target input` 选择普通入口0或汇入的入口0/1。
`Link ports` 连接端口并保留段边界，`Merge queues` 合并两段自由端点和队列，
`Unlink source output` 断开上游出口。`Cut source` 在入口坐标的内部整数位置切断；
`Create junction` 把该坐标开始的一格替换为汇入节点。
编辑在一个成功模拟帧内提交，失败显示 `Rejected` 并恢复状态；
成功后旧句柄可能失效，需要选择新句柄。
为了保证绘制长度准确，界面合并要求两条画出的路径首尾相接；
分离布局仍可用端口 Link，细线表明其连接。

选择段后可读 `Entrance space / min`、队头到出口距离、物品数、端口和逻辑键。
对于带消费器的选中段，`Consumer enabled` 可关闭/开启消费；
每次改变会暂停播放并经同一整帧事务提交一个成功帧。
底部记录成功帧统计、预测/起点/定稿/轨迹计数，以及实际帧内交接时刻。
`Capture frame diagnostics` 控制此记录；CLI 默认关闭捕获。

## 逐项验收

| 项目 | 操作 | 通过标准 |
| --- | --- | --- |
| 连续接缝 | 选择 `Continuous seam`，点一次 `Step` | Item 1 转到 S2，入口位置 `0.006666667`；Item 2 位置 `0.256666667`；底部交接时刻 `0.010000000s`，间距0.25 |
| 固定步长 | 暂停后记录帧号，改变 Playback，再点一次 Step | 帧号只增加1，模拟时间增加1/60s；暂停时不自动变化 |
| 一段/多段 | 分别选择 `One long belt` 和 `Split equivalent route`；各 Reset 后执行相同次数 Step | 对照物品沿整条8格路线位置与输出顺序；两预置均从frame1的同一状态开始，多段跨界后仍同速 |
| 停止与恢复 | 在等价路线选中消费端，关闭 Consumer enabled，运行至堵塞，再打开 | 没有越界、重叠或丢件；重新开始输出；核心参考测试对两种分段长期逐件比较 |
| 两段内部微隙环 | 选择 `Two-segment micro gap ring`，慢放并观察，记录跟踪位置 | 8件物品守恒；有内部小于Δ的空隙，已有物品持续移动，间距合法 |
| 多段内部微隙环 | 选择 `Eight-segment micro gap ring`，运行至少1200模拟帧 | 32件守恒，空隙传播，跟踪物品发生实际位移；允许部分物品本帧保守等待 |
| 紧密停止环 | 选择 `Tight stopped ring`，Run或多次Step | 32件位置保持静止，帧号继续增加；这是本版允许的保守停止规则 |
| 汇入竞争 | 选择 `Junction competition`，Step并观察紫色节点 | 两入口同时靠近出口，只选择一个安全候选进入；另一个等待；成功接收后轮流，ItemId连续 |
| 合并/切断 | 选择 `Open route for merge / cut`，Source=S2、Target=S3，点 Merge queues；选择新S4，在坐标4 Cut | 合并后1段8格，切断后两段各4格；旧句柄失效，物品仍可按原ItemId定位；图形总长度8保持 |
| 保留边界连接 | 切断后选择上游/下游新句柄，点 Link ports | 保持两段而恢复透明接缝；可继续单步、跟踪和关闭消费器 |
| 切环/重连 | 选择 `Editable empty ring`，Source=S1，坐标1点Cut；Source=S9、Target=S10点Link ports | 8段闭环变为9段开放路线，再成为9段闭环；图形路径长度始终16 |
| 添加汇入 | 在上述场景选择长度至少1的普通段，在合法起始整数坐标点Create junction | 该格成为紫色单格节点，剩余路径/邻居和ItemId继承；底部J增加 |
| 非法编辑 | 开放路线选Source=S2、Target=S2，点Link ports；或Cut输入0/小数/段长 | 显示拒绝原因，成功帧号、物品和原端口不变；之后合法操作仍可执行 |
| 跟踪跨段 | 连续接缝跟踪Item 1，再单步；合并/切断后继续查询原ItemId | 原ID颜色/标识保持，所属段和入口位置更新；消费后明确显示已离开 |

界面面向小世界，不提供生产工程的全局公平、不同速度或多出口运力分配。
`One long belt` 与 `Split equivalent route` 的肉眼对照适合作为快速验收；
数值正确性以独立逐件参考和回归测试为准。

## 自动复验

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --release
cargo run -p conveyor_viewer -- --smoke
mkdir -p docs/reports/alpha-1.1-gui
cargo run -p conveyor_viewer -- --verify-ui docs/reports/alpha-1.1-gui
```

`--smoke` 在同一模拟库上推进全部九个场景160帧，并检查布局实际长度、
合并/切断和稳定物品定位。`--verify-ui` 打开真正的桌面 GL 窗口，
按本次绘制的按钮矩形注入 egui 鼠标按下/释放事件，核对操作结果，
保存原生视口截图并自动退出。场景和对象选择是自动回归的直接设置，
按钮行为通过真实 UI 输入事件触发。
它不依赖 macOS 辅助功能权限，也不等同于人工点击验收。
