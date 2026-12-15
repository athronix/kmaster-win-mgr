# .dev 索引（win-systemmgr-mcp）

| 文件 | 作用 | 最近更新 |
|---|---|---|
| `changed-log.md` | **已完成变更**逐条记录（CL-001…CL-024），含验证证据与修掉的问题 | CL-024 |
| `changing-log.md` | **进行中**变更 + 里程碑 + 后续优先级 | CL-024 |
| `project-dev-status.md` | 当前状态总览（域/工具/测试/门禁/交付） | CL-024 |
| `plan-action-tree-list.md` | 任务树（T 阶段 + G1–G10 能力节点）、风险登记 R1–R7 | CL-024 |
| `project-dir-file-index.md` | 目录与文件索引、代码规模 | CL-024 |
| `docs-index.md` | 文档索引与各文档职责 | CL-024 |

## 当前状态（CL-024 终验）

* **14 域 / 32 工具 / 23 动作**，全部工具只读、只产出审批页面
* 测试：31 单测 + 28 契约 = **59 全绿**；`clippy -D warnings` 零告警
* 自检 `conformance_run`：**14 / 14**
* release：**14.34 MB** 单文件；MCP 握手 32 工具；冷启动 **0.69 s**
* vendor：901 文件与上游逐字节一致（drift exit 0），附同步脚本与演练记录

## 不变量（每次改动都要守住）

1. MCP 工具**永不**修改系统；执行只发生在页面服务器，且必须经人在页面上批准。
2. 破坏性动作的审批**不可被命令行或 agent 代劳**（页面 cookie + 一次性票据 + L6+ 原生确认框）。
3. `vendor/` 零改动 —— 换上游版本只跑 `scripts/sync-vendor.ps1`。
4. 能力缺失要**如实说明**（`leftovers` 是说明页，不是"你很干净"）。
