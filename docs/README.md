# 文档总览

> **硬约束（不可协商）**：MCP 工具只产出审批页面，永不修改系统；任何破坏性动作都必须由**人在结果页面上**勾选并确认后，由页面服务执行。命令行只有 `wsys preview`（演练）与 `wsys request`（申请审批并交页面给用户）两种能力，不能替人批准。详见 `02-设计/INTERFACE-page-json-v1.md` §11 v1.4。

> 本仓库遵循 DDD（文档驱动开发）。**代码不得先于文档**：任何逻辑变更先落文档，再改代码，
> 最后同步 `.dev` 索引（原则 7：文档逻辑一致性）。

## 阅读顺序

| 顺序 | 文档 | 你会得到什么 |
|---|---|---|
| 1 | [01-调研/CONTEXT-ANALYSIS-upstream.md](01-调研/CONTEXT-ANALYSIS-upstream.md) | MangoDisk 能复用什么、为什么能做到 vendor 零改动、Windows 取舍、上游瑕疵清单 |
| 2 | [02-设计/REQUIREMENT-v1.md](02-设计/REQUIREMENT-v1.md) | 15 条功能需求 + 9 条非功能需求 + 明确不做的 7 件事 + 验收基线 |
| 3 | [02-设计/TECHNICAL-SOLUTION.md](02-设计/TECHNICAL-SOLUTION.md) | 总体架构、单进程理由、数据流、10 条 ADR、安全设计、上游同步策略 |
| 4 | [02-设计/INTERFACE-page-json-v1.md](02-设计/INTERFACE-page-json-v1.md) | **唯一契约**：`page-json/v1`、11 级风险、审批协议、HTTP 端点、动作目录、错误码、一致性检查项 |
| 5 | [02-设计/DESIGN-domain-map.md](02-设计/DESIGN-domain-map.md) | 一级/二级功能 → 域 → 工具 → 动作的完整映射矩阵与每域实现规格 |
| 6 | [03-实现逻辑/](03-实现逻辑/) | 逐模块实现逻辑（随域落地增量补） |
| 7 | [04-规范/](04-规范/) | 风险分级、破坏性闸门、统一反馈、渲染规范（继承 winMgr 并适配本产品） |
| 8 | [05-测试/TEST-PLAN.md](05-测试/TEST-PLAN.md) | 测试策略、契约测试清单、端到端验收步骤 |

## 三层结构（与代码一一对应）

```
契约（INTERFACE）  ──  page-json/v1 + 动作目录 + 审批协议
   │
   ├─ 数据层   crates/wsys/src/page/{model,dims,store}.rs
   ├─ 决策层   crates/wsys/src/actions/{controls,catalog,prechecks}.rs
   ├─ 执行层   crates/wsys/src/actions/{mod,runners}.rs
   ├─ 适配层   crates/wsys/src/{mcp,cli,page/http}.rs
   └─ 业务层   crates/wsys/src/domains/*.rs  →  vendor/mangodisk-core
```

## 三条硬约束（贯穿全部文档与代码）

1. **MCP tool 永不执行破坏性动作** —— 只产出审批页面；
2. **破坏性动作只有 `actions::execute` 一个入口** —— 必须持有一次性审批单；
3. **单一服务器 / 单一结果结构 / 单一渲染** —— 一个进程、`page-json/v1`、`assets/report.html`。

## 与外部文档的关系

- MangoDisk 业务调研（13 个一级 / 60+ 二级功能）：`D:\dsh-workspace\MongoDisk-research\docs\*`
- 参考产品的规范（风险分级 11 级、统一结果反馈、破坏性闸门）：
  `D:\Users\towyq\Documents\Projects\winMgr-mcp-server\docs\05-规范要求\*`、
  `docs\02-技术设计\结果页架构设计.md`

本仓库的 `docs/04-规范/` 是对上述规范的**适配版**，差异点单独标注。