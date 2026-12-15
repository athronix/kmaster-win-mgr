# 需求基线 v1（Phase 2.1）

> 基线化条件：每条需求都有验收方式。变更需在此文档新增版本段，不允许"只在代码里改"。

## 1. 产品定义

**win-systemmgr-mcp** 把 MangoDisk 的 Windows 系统治理能力，交付为：
1. 一组**只读** MCP 工具（agent 可安全调用，永不改系统）；
2. 一个**统一审批页面**（人在这里做决策，所有破坏性动作都在这里被授权并执行）；
3. 一套**CLI**（人类/CI 入口，与 MCP 同域同语义，破坏性动作走同一审批门）。

一句话：**agent 负责"看清"，人负责"决定"，同一个进程负责"执行"。**

## 2. 功能需求（FR）

| ID | 需求 | 验收 |
|---|---|---|
| FR-01 | MangoDisk 的每个一级功能对应一个域，每个二级功能对应一个工具或工具参数分支 | `docs/02-设计/DESIGN-domain-map.md` 覆盖矩阵；`session_status` 列出已实现/规划中 |
| FR-02 | 每个工具只读，且必须产出 `page-json/v1` 结果页 | 契约测试 `tool_list_is_read_only_and_annotated`；页面可渲染 |
| FR-03 | 结果页含：标题/副标题/概览/分区(tier)/条目(id/name/detail/size/tags/dims/actions)/动作表/告警 | `PageBuilder::build` 的 6 条归一化规则 + 契约测试 G3 |
| FR-04 | 风险分级 11 级（L0–L10），级别 → 确认步骤唯一派生 | `actions::controls`；契约测试 `g4_*`、`large_selection_escalates_to_l8` |
| FR-05 | 破坏性动作只能经审批执行，审批单一一次性 + TTL | `g6_execution_requires_an_approval`、`approval_is_one_shot_and_binds_the_item_set` |
| FR-06 | L9/L10 必须打字确认（"确认"/"删除"） | `decide()` 校验 typedText；CLI `--typed` |
| FR-07 | 规模自动升档：删除类 ≥200 MiB 或 ≥2000 文件 → L8 | 契约测试 |
| FR-08 | 每个动作给出**影响说明**与是否需管理员、是否不可恢复、是否有备份 | 目录注册期自检 |
| FR-09 | 平台不支持的能力返回"能力缺失页"，不伪装成功 | `capability_page()`；域实现约定 |
| FR-10 | 未实现的工具**不进入** `tools/list`，但在 `session_status` 中列为规划中 | `planned_tools_are_not_callable` |
| FR-11 | 规则显示中文名（261 条）与描述/影响 | `domains::labels`；单测 |
| FR-12 | CLI 支持：`mcp` / `serve` / `tools` / `status` / `<tool>` / `page` / `apply` | `wsys --help` |
| FR-13 | 页面内置「演练模式」开关，默认开启 | `report.html` + `dryRun` 默认 true |
| FR-14 | 执行后逐项回填状态（✓/⚠/✗/☠）与汇总 | 页面执行态规范；`/api/progress` |
| FR-15 | 操作审计：每次执行写 `audit.jsonl` | `actions::audit` |

## 3. 非功能需求（NFR）

| ID | 需求 | 验收 |
|---|---|---|
| NFR-01 | 单机单进程：MCP + 页面服务 + 域会话在同一进程 | `wsys mcp` 同时起 HTTP 线程 |
| NFR-02 | 仅绑定 `127.0.0.1`；所有 `/api/*` 需 32 hex token | `header_token_matches`；curl 无 token 返回 401 |
| NFR-03 | 页面 XOR HTML 全部转义，禁止 `innerHTML` 直插 | 渲染页审查 + `html_escape` |
| NFR-04 | `vendor/` 零改动，上游同步 = 整目录替换 | `git diff vendor/` 仅 UPSTREAM.md |
| NFR-05 | 单二进制分发，无运行时依赖 | `cargo build --release` 产物可独立运行 |
| NFR-06 | 首屏可用 < 2s（不含扫描）；扫描类工具在描述中标注耗时 | 手工计时 |
| NFR-07 | 失败必须可归因：错误码 15 种 + 原因文案 | `error::ErrorCode` |
| NFR-08 | 提权缺失时明确 `ELEVATION_REQUIRED`，不静默降级 | `actions::execute` 提权门 |
| NFR-09 | 许可合规：本仓库 GPL-3.0-only | 根 `Cargo.toml` |

## 4. 明确不做（设计边界）

| # | 不做 | 理由 |
|---|---|---|
| 1 | 不做 GUI 应用 | MCP/页面已覆盖交互 |
| 2 | 不做远程/多机 | v1 只服务本机 |
| 3 | 不提供"按名字删目录/杀进程"的工具 | 一切操作必须来自扫描结果 |
| 4 | 不提供 `--force` 跳过审批 | 破坏"只有人能决定"的模型 |
| 5 | 不实现回收站通道 | Core 只有永久删除；页面必须显式说"不可恢复" |
| 6 | 不暴露隐私明细 label 给模型（默认关闭） | 私密数据最小化 |
| 7 | 不复制 MangoDisk 前端 | 只借鉴交互语义 |

## 5. 交付物

1. 可运行的 `wsys.exe`（含 `mcp` / `serve` / CLI 三个入口）；
2. 统一渲染页 `assets/report.html`；
3. 契约文档与域映射矩阵；
4. 契约测试 + 端到端验证记录；
5. `.dev` 六大索引与任务树。

## 6. 验收基线（Phase 4 门槛）

- `cargo build -p wsys` 通过；
- `cargo test -p wsys` 全绿（含 12 条契约测试）；
- `cargo clippy -p wsys -- -D warnings` 零告警；
- 人工端到端：`cleanup_scan --open` → 页面勾选 → 演练执行 → 逐项结果可见；
- 无 token 的 `/api/*` 请求返回 401。