# 中心线 AVL 子代理代码审查

范围：实施前提交 `b114288` 到当前工作区的Rust源代码与测试，包括未跟踪新文件。目的：中心线用几何/物品封装调用共享AVL切合，实现局部编辑和统一撤销，保持C-1物理行为。审查已完成，3项P2均修复；修补后二次审查未发现可证未解决新问题。

审查为用户要求的实现完成后独立子代理审查；三组均只读，未改文件。优先技能bits-code-guard缺少 `references/general-workflow.md`，按其缺失引用规则终止该技能流程；已搜索安装目录，未找到完整引用。改用已安装TRAE-code-review通用流程。范围由本次实施任务明确，无需再询问用户。修复属于用户已授权的完整实施。

```mermaid
flowchart LR
    A[手势TilePatch] --> B[固定邻域推导]
    B --> C[中心线delta事务]
    C --> D{成功}
    D -->|是| E[cells和World发布]
    D -->|否| F[撤销几何队列端口地图及ID]
    E --> G[录制本次patch]
    F --> G
    style B fill:#bbdefb,color:#0d47a1
    style C fill:#c8e6c9,color:#1a5e20
    style E fill:#fff3e0,color:#e65100
```

```mermaid
flowchart LR
    A[中心线按旧臂切分删除连接] --> B[LinePath与ItemQueue]
    B --> C[同一AVL split/join]
    C --> D[局部父链叶索引及结构日志]
    E[Simulator段查询] --> F[SegmentView]
    F --> G[规划与预约]
    style B fill:#bbdefb,color:#0d47a1
    style C fill:#c8e6c9,color:#1a5e20
    style F fill:#fff3e0,color:#e65100
```

| 组 | 实际审查范围 | 初轮结果 |
| --- | --- | --- |
| 共享树 | avl_rope、distance、item_queue、line_path、SegmentView及两个规划器适配 | 未发现可证新P0–P2问题；完成只读第二轮自审 |
| 中心线事务 | centerline_edit/delta/build、grid及simulation事务和接口 | 确认R2/R3，初轮置信9/10、10/10 |
| 前端诊断 | model、diagnostics、main、model_tests、ui_verify及核心调用边界 | 确认R1；schema2操作和schema3严格回放通过 |

初轮发现：

| ID | 等级 | 问题与触发 | 建议 | 状态 |
| --- | --- | --- | --- | --- |
| R1 | P2，2/2验证 | model.rs的publish_ns在cells发布后提前停止，遗漏随后World插入/删除；所有实际World变更触发。影响分项CSV及快照timing_ns[3]，total仍完整 | 将停止计时放在两份地图发布之后 | 已修；viewer20项通过，70行前端CSV重采样 |
| R2 | P2，2/2验证 | 普通中心线可被set_policies设为Merge，生产后sync_junction缺方向unwrap导致panic绕过回滚 | 策略接口先验证中心线首尾几何；同步用领域错误 | 已修；新回归修复前实际Ok、预期InvalidCell，修复后通过 |
| R3 | P2，2/2验证 | merge转split删除预约所属臂/物品，JunctionState保留旧hold且后续分流帧不清除 | 非merge的新状态清hold | 已修；新回归修复前实际旧ItemId/West、预期None，修复后通过 |

修复位置：[发布计时](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/viewer/src/model.rs#L448-L463)、[策略几何校验](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L794-L849)、[hold迁移](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline_edit.rs#L704-L720)。抽象/旧格策略接口保留，有效hold方向重排不受影响。

两个独立验证代理对全部R1–R3复核；最终修补复查代理读取源码、计划、前后测试日志，确认R1–R3全部解决，返回未解决问题列表 `[]`。没有把通过测试推论为“没有任何缺陷”；结论限于本次范围和可证问题。

验证证据：

- 修复前 `/tmp/centerline-avl-review-core-before.log`：oracle 3/5通过，两项缺陷回归按预期失败。
- 修复后 `/tmp/centerline-avl-review-core-after.log`：oracle 5/5通过，含失败恢复及后续帧状态。
- 最终 `/tmp/centerline-avl-review-final-debug-tests.log` 与 `/tmp/centerline-avl-review-final-release-tests.log`：工作区各162项通过，0失败、0忽略。
- `/tmp/centerline-avl-review-final-clippy.log`、`/tmp/centerline-avl-review-final-release-build.log`、`/tmp/centerline-avl-review-final-smoke.log`、`/tmp/centerline-avl-review-final-native-ui.log`：严格检查、构建和UI复验通过。
