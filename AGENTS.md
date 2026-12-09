
# git仓库管理规则

每次进行大的修改之前都commit提交。commit message使用中文。

修改完之后不要进行commit，等用户检查完之后再commit。

# 诊断快照阅读规范

排查 `diagnostics/*.json` 诊断快照时，**禁止直接全文读取原始 JSON 文件**。优先使用快照阅读工具查看摘要，再按需下钻：

- 概览摘要：`cargo run -p conveyor_viewer_shared --bin inspect_snapshot -- <快照路径>`
- 按段明细：`--seg <段ID>`（可重复）
- 操作流水 / 网格地图 / 严格重放 / 继续推演：`--ops`、`--world`、`--replay`、`--trace <帧数>`
