# 文档索引

> 版本：v0.1.0 ｜ 最后同步：CL-001

| 文档 | 说明 | 状态 |
|---|---|---|
| `docs/README.md` | 文档总览与阅读顺序、三层结构、三条硬约束 | ✅ |
| `docs/01-调研/CONTEXT-ANALYSIS-upstream.md` | MangoDisk 上游可复用资产、隔离策略（vendor 零改动原理）、平台取舍、上游瑕疵 | ✅ |
| `docs/02-设计/REQUIREMENT-v1.md` | 需求基线（功能/非功能/验收） | ✅ |
| `docs/02-设计/TECHNICAL-SOLUTION.md` | 总体架构、进程模型、数据流、上游同步策略 | ✅ |
| `docs/02-设计/INTERFACE-page-json-v1.md` | **唯一契约**：结果页 JSON、风险分级、审批协议、HTTP 端点、动作目录、错误码 | ✅ 基线 |
| `docs/02-设计/DESIGN-domain-map.md` | 一级/二级功能 → 域 → 工具 → 动作映射矩阵（127 个二级功能） | ✅ |
| `docs/03-实现逻辑/*.md` | 逐模块实现逻辑 | 🚧 增量 |
| `docs/04-规范/*.md` | 继承自 winMgr 的规范（风险分级、破坏性闸门、统一反馈）+ 本产品适配 | 🚧 |
| `docs/02-设计/RESEARCH-winMgr-adoptions.md` | winMgr 规范参考：阅读清单、文档-代码冲突、6 处缺陷修复、9 项 backlog、6 项不采纳 | ✅ |
| `docs/05-测试/TEST-PLAN.md` | 测试策略、12 条契约测试清单、L3/L4 验证脚本、未覆盖清单 | ✅ |
| `.dev/README.md` | 开发说明（含上游同步流程） | ✅ |
| `.dev/plan-action-tree-list.md` | plan-first 任务树 | ✅ |

## 外部参考（只读）

- `D:\dsh-workspace\MongoDisk-research\docs\01-业务功能全景.md`
- `D:\dsh-workspace\MongoDisk-research\docs\02-执行逻辑与交互体验.md`
- `D:\Users\towyq\Documents\Projects\winMgr-mcp-server\docs\05-规范要求\*`
- `D:\Users\towyq\Documents\Projects\winMgr-mcp-server\docs\02-技术设计\结果页架构设计.md`

## 补齐（CL-024）

| 文档 | 状态 |
|---|---|
| `docs/03-交付/INSTALL.md` | **新增**：安装、MCP 接入、验证基线（32 工具 / 0.69 s / 14 项自检）、三种形态、数据位置、卸载、排障、已知限制、能力边界 |
| `docs/02-设计/INTERFACE-page-json-v1.md` | 更新至 **v1.21**（CL-014…CL-023 全部变更记录） |
| `docs/02-设计/RESEARCH-winMgr-adoptions.md` | 已含刻意偏离：elevate 来源、无 trash_first、审批 TTL、consume-before-dispatch、`needs_admin` 与 `requires.elevate` 解耦 |
| `.dev/changing-log.md` | 里程碑 + 后续优先级（P1 原生框抗自动化 / P2 回收站 / P3 异步 scan / P4 Core 边界） |
| `.dev/plan-action-tree-list.md` | 补 G1–G10 + T6.4 完成证据，新增风险 R5–R7 |
