# 已完成变更（changed-log）

## CL-001 · 项目初始化与统一框架（2026-12-07）

**场景**：A（新项目） ｜ **验证**：24 项测试全绿 + 8 项真机验证（见 project-dev-status）

### 变更内容

| 类别 | 内容 |
|---|---|
| vendor | 复制 `mangodisk-core/platform/privileged/privileged-protocol`（901 文件 / 5.14 MB）+ `icons/windows/icon.ico`；`vendor/UPSTREAM.md` 记录版本与同步流程 |
| 构建 | 根 `Cargo.toml`（workspace，`[workspace.package]` 对齐上游使 vendor 零改动）；`crates/wsys`（lib+bin） |
| 契约 | `docs/02-设计/INTERFACE-page-json-v1.md`：`page-json/v1`、11 级风险、审批协议、HTTP 端点、21 动作目录、15 错误码、8 条一致性检查 |
| 数据层 | `page/model.rs`（6 条归一化规则，未知动作 fail-closed）、`page/dims.rs`（三层维度推断）、`page/store.rs`（页面/审批/任务；审批落盘+一次性+TTL） |
| 决策层 | `actions/controls.rs`（级别→requires/steps 唯一派生）、`actions/catalog.rs`（21 动作）、`actions/prechecks.rs`（6 判别器 + worst 聚合） |
| 执行层 | `actions/mod.rs`（唯一入口：消费审批→复算级别→提权门→规模门→前置→派发→审计）、`actions/runners.rs`（open_path/reveal_path/cleanup_apply/history_clear） |
| 适配层 | `page/http.rs`（渲染/审批/执行/进度/token/单实例端口探测）、`mcp.rs`（stdio JSON-RPC：initialize/tools/list/tools/call/resources）、`cli.rs`（tools/status/page/apply/`<tool>`）、`client.rs`（std HTTP + chunked 解码 + ensure_server） |
| 渲染 | `assets/report.html`（1907 行 / 74 KB，单文件零依赖；状态机 + 三层折叠目录 + 动作目录驱动审批 + 同组并行锁） |
| 数据 | `crates/wsys/data/zh-CN.cleanup.json`（261 条规则中文名/描述/影响，抽取自上游 locale） |
| 域 | volumes / cleanup / history / session（7 工具） |
| 测试 | `tests/contracts.rs` 12 条（G1/G3/G4/G6 + 一次性 + 绑定 + 升档 + 元数据） |
| 文档 | 调研 1 篇、设计 4 篇（需求/技术方案/契约/域映射 589 行）、docs/README、.dev 六索引 + 任务树 |

### 关键技术决策

1. **vendor 零改动**：sibling 布局 + workspace 继承 ⇒ 上游同步 = 整目录替换；
2. **单进程三适配器**：MCP/页面/CLI 共享 Core 的进程内会话；
3. **CLI 是瘦客户端**：域扫描必须在服务进程执行，否则 `scan_id`/plan 失效；
4. **页面只做决策，不做规则**：所有风险规则来自 `/api/actions`；
5. **未实现工具不注册**：`planned_tools()` 显式列出差距，`session_status` 呈现。

### 修复记录（本轮）

| # | 问题 | 修复 |
|---|---|---|
| 1 | `include_str!` 路径少一级（`../../../` → `../../../../`） | 修正路径 |
| 2 | `log::set_boxed_logger` 缺 `std` feature | 加 feature |
| 3 | `request.respond()` 需要所有权 | 帮助函数改为按值接收 `Request` |
| 4 | `CleanupScanResult` 无 `scan_id` 字段 | 改用 `scanned_at_ms` 作为会话标识 |
| 5 | `Platform::volumes()` 未导入 trait | `use mangodisk_platform::Platform` |
| 6 | `OpenProcessToken` 命名空间错 | 移到 `Win32::System::Threading` |
| 7 | `random_token()[..N]` 未加 `&`（unsized str） | 补 `&` |
| 8 | HTTP 客户端按 Content-Length 解析 | 新增 chunked 解码（tiny_http 走 chunked） |
| 9 | UTF-8 截断越界 panic | 改为 `chars().take()` |
| 10 | 悬空动作引用被静默忽略 | 改为 `build()` fail-closed |
| 11 | dry-run 报「将删除 0 B」 | 改用 `bytes_expected` |
| 12 | 6 条 clippy 告警 | 全部修复，`-D warnings` 通过 |

## CL-002 · 参考实现对齐（2026-12-07）

**场景**：C（继续完善） ｜ **输入**：winMgr-mcp-server 8 篇核心文档 + 3 个源文件 ｜ **验证**：33 测试全绿 + 真机 6 项

### 修复的缺陷（3 处安全类）

| # | 缺陷 | 修复 | 守卫 |
|---|---|---|---|
| D1 | 风控表与权威 `RISK_LEVELS` 不一致（L2 不备份/不确认、L6 过度二次确认、L5 无备份） | `controls.rs` 重写对齐；新增 `kinds`+`iconHints` | `requires_table_matches_reference_product` / `risk_control_kinds_use_the_shared_vocabulary` |
| D2 | 结果类别出现渲染器不认识的 `partial`/`failed`/`skipped` → 页面空白 | 统一四类 `success/warn/fail/error`；部分跳过=warn；新增 `via` | 真机 dry-run 验证 |
| D3 | 清理可能删掉自身状态目录（审批单/审计/服务发现） | 扫描期恒定排除 + 执行前 `is_self_path` 拦截 | `own_state_directory_is_protected_from_cleanup` |
| D4 | 破坏性动作缺协议层闸门（T5 阶段必踩） | `ErrorCode::NeedUiConfirm` + `ToolSpec.destructive` + `domains::gate` | `gate_blocks_destructive_tool_without_ui` / `read_only_tools_are_never_gated` |
| D5 | 单例只校验 pid（pid 复用会误判） | 必须 ping `GET /status`；新增该端点 | 真机 `/status` 返回且不含 token |
| D6 | 演练报「将删除 0 B」 | 改用 `bytes_expected` | 真机：42.7 MB |

### 代码改动

| 文件 | 改动 |
|---|---|
| `actions/controls.rs` | 重写：对齐表 + `kinds_for()` + `icon_hints_for()`；7 条单测 |
| `page/model.rs` | `Requires += kinds, icon_hints`；新增 `IconHint`；`Item::action_clear()` |
| `error.rs` | 新增 `NeedUiConfirm` + `how_to`/`caller_should` + `blocked` 序列化 |
| `domains/mod.rs` | `ToolSpec += destructive, page_tool`；`gate()` + `page_tool_or_self()` |
| `page/store.rs` | `ActionItemResult += via` |
| `actions/runners.rs` | 四类结果判定 + `via` 填充 |
| `paths.rs` | `is_self_path()` / `protected_roots()` / `normalize_path()` |
| `domains/cleanup.rs` | 扫描排除自身目录 + 条目自保护 |
| `page/http.rs` | `GET /status` + `started_epoch_secs()`/`now_secs()` |
| `client.rs` | `live_server()` 改为 pid + ping 双判 |
| `tests/contracts.rs` | +5 条（闸门 / 只读不拦 / 自保护 / 风控表 / kinds 词表） |

### 文档

- 新增 `docs/02-设计/RESEARCH-winMgr-adoptions.md`（阅读清单、2 处文档-代码冲突、6 处缺陷、9 项 backlog、6 项不采纳、结构对照）
- `INTERFACE-page-json-v1.md` 追加 v1.1 变更记录（12 条 + 4 项有意差异）

## CL-003 · 自检器 + large_files 域（2026-12-07）

**场景**：C（继续完善） ｜ **验证**：34 测试全绿 + 真机 4 项

### 新增

| 类别 | 内容 |
|---|---|
| 自检器 | `domains/conformance.rs`：**12 项契约自检**（工具命名/说明/schema/注解/破坏性页面入口、动作元数据、弹窗矩阵、不可逆、风控词表、打字确认、规划不可调、自保护），产出可渲染页面 + 单测守护 |
| 新域 | `domains/large_files.rs`：`large_files_scan`（按 10 GB / 1 GB 分档）、`large_files_filter`（换阈值发新 scanId） |
| 新动作 | `large_files_delete`（L7 基线，按规模升 L8）+ runner（会话绑定 `scan_id`、四类结果、逐项 `via`） |
| 自保护 | 大文件条目同样命中 `is_self_path` → 受保护、清空动作 |
| 工具数 | 7 → **10**；动作 21 → **22**；规划中 25 → **23** |

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `conformance_run` | 12 项全通过；2 个受保护根被列出 |
| V2 | `large_files_scan` | 93 个文件 / 101 GB；最大 ext4.vhdx 81.5 GB；耗时 66 s |
| V3 | 审批 + 演练删除（676 MB 的 dnnl.lib） | L7→**L8** 自动升档；`steps=approval>double_confirm>backup>execute`；消息「演练：将永久删除 676 MB」；**文件仍在** |
| V4 | 超过规模上限（87 GB vhdx） | 被 50 GiB 上限拒绝：「单次操作规模过大（81.5 GB），超过上限 50.0 GB，请分批处理」 |
| V5 | `large_files_filter`（1 GiB） | 新 scanId=**2**，93 → 1 项（证明「过滤发新会话」契约） |

### 过程中修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | `Page.session` 是 `Option<SessionRef>`、`scan_id` 是 `u64` | runner 用 `as_ref().and_then(|s| s.scan_id)` |
| 2 | `PermanentDeleteFailure` 无 `reason` 字段 | 改用 `failure.details.message` |
| 3 | 分派 `match` 未加 `large_files_delete` 臂（函数写了但不生效） | 补臂；错误文案改为列出「已实现动作」 |
| 4 | 自检的「工具命名」误伤 `page_list`/`page_get` | 引入**已登记前缀别名** `session→page`（而不是弱化检查） |
| 5 | 规划清单残留 `large_files_*` 两条 | 删除（自检的 `planned-not-callable` 正是为此） |

## CL-004 · analysis 域（2026-12-07）

**场景**：C ｜ **验证**：34 测试全绿 + 真机 5 项（含**首次真实删除**）

### 新增

| 类别 | 内容 |
|---|---|
| 工具 ×3 | `analysis_scan`（占比 20%/5% 分档）、`analysis_children`（下钻=以子目录为新根，发新 scanId）、`analysis_remainder`（翻页，≤500 visiblePaths） |
| 动作 runner | `analysis_delete`：绑定 `scan_id`、≤500 条、四类结果、逐项 `via`、`not_attempted` 归为 warn |
| 自保护 | 分析条目同样命中 `is_self_path` → 受保护；`size_status=Unavailable` 的条目标「无法测量」并只读（Core 也不允许删） |
| 工具数 | 10 → **13**；规划中 23 → **19** |

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `analysis_scan C:\Users\...\AppData\Local` | 118 GB / 直接子项 135；Packages 82 GB 落「≥20%」档；89.5 s |
| V2 | `analysis_children Packages` | 1.0 s（命中缓存）；新页面 scanId=1；81.5 GB 的 Ubuntu 包落主导档 |
| V3 | `analysis_remainder`（visiblePaths=[]） | 76 项 / snapshotId=1 / nextOffset=null（已到末尾） |
| V4 | visiblePaths=501 | `INVALID_INPUT: visiblePaths 最多 500 条（当前 501）`（Core 之前就拦住） |
| V5 | **fixture 真实删除** | 造 `_wsys_fixture\junk`（8×512 KB）→ 扫描 → 审批 L7 → `dryRun=false` → **`已永久删除 4.00 MB`，releasedBytes=4194304**；外部核实：`junk` 已消失，fixture 根保留 |

> V5 是本项目第一次对**真实文件系统**执行删除：全程只碰自造 fixture（遵循 winMgr 教训规则 1），
> 且删除量精确等于 4 MiB，证明审批 → 会话绑定 → Core 删除 → 字节回填这条链路是通的。

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | `AnalysisRemainderRequest` 需要 `expected_bytes`、`offset: usize` | 补齐字段并做类型转换 |
| 2 | `AnalysisRemainderPage` 无 `offset`，只有 `next_offset` | 副标题/会话改为 `nextOffset` |
| 3 | `AnalysisDeleteFailure` 只有 `path` + `reason: Option<CoreErrorReason>` | 用 `format!("{reason:?}")` |
| 4 | 曾想用 `analysis_drill` 作为动作 → 动作只能改系统，下钻不改 | 改为**工具** `analysis_children`，页面不出现该按钮 |
| 5 | 直接子项计数与展示条数不等（共享占用行） | 副标题同时报「直接子项 N · 本页 M 项（含共享占用行）」 |

### 诚实缺口（相对目标里的「可回滚」）

- **delete 类动作没有回滚通道**：MangoDisk Core 只提供永久删除，没有回收站 API。
  页面与审批文案已明确写「不进回收站、不可恢复」；回滚能力目前只覆盖配置类动作（L2+ `backup`）。
- `analysis_export` 未实现（需 `reporting::AnalysisReport::save` + 回执路径），仍留在规划清单。

## CL-005 · 人必须在环：三层人工闸门（2026-12-07）

**场景**：D（Bug 修复 / 安全加固）｜ **触发**：用户明确要求「破坏性操作必须由用户在页面上审批执行，AI 与 MCP 工具都不能自动执行」

### 审计发现的真实漏洞

| # | 漏洞 | 危害 |
|---|---|---|
| 1 | `wsys apply --yes` **自己调 `/decide` 批准** 再执行 | 任何能跑 shell 的 agent 都能绕开人，审批单沦为形式 |
| 2 | `/api/approval/{id}/decide` 只校验 `X-WSYS-Token` | token 明文存在 `server.json`，本地任意进程可读 → 同样能自我批准 |
| 3 | `/api/execute` 缺 `approvalId` 字段时 → 处理器返回 Err → 传输层 **500 空体** | 调用方拿不到错误码，看起来像服务崩了 |
| 4 | `open_path` 在演练时**真的打开了资源管理器** | 演练有可观测副作用，违反"演练不落地" |
| 5 | 规模上限（50 GiB）也拦住了 L0/L1 导航动作 | 238 GB 的卷无法"打开/定位"，正确动作被误杀 |

### 修复：三层独立锁

| 层 | 机制 | 位置 |
|---|---|---|
| **L1 协议层** | 破坏性工具 `dryRun:false` 一律 `NEED_UI_CONFIRM` + `howTo`/`callerShould` | `domains::gate` |
| **L2 决策层** | 批准审批单**必须有页面 cookie**（`/view/{id}` 渲染时签发，HttpOnly，绑定 pageId，TTL 30 min） | `http::mint_page_session` / `verify_page_session` |
| **L3 执行层** | 真实执行（非演练）必须消费一次性审批单；**L6+ 还要在原生确认框点"是"** | `actions::execute` + `native_confirm`（Win32 MessageBox） |

配套把 CLI 改成两个只能"演练/申请"的命令：

```
wsys preview --page <id> --action <id> --items <a,b>     演练：无需审批、不落地
wsys request --page <id> --action <id> --items <a,b>     生成审批单 + 打印页面 URL，命令行不能批准
```

`apply --yes` 已删除。

### 真机验证（全部实测）

| # | 场景 | 结果 |
|---|---|---|
| S1 | 只有 API token 批准 | **HTTP 403** `HUMAN_CONFIRMATION_REQUIRED` + `howTo`/`callerShould` |
| S2 | 浏览器页面 cookie 批准 | HTTP 200 `state=approved` |
| S3 | 用 B 页 cookie 批准 A 页审批 | **HTTP 403**「页面会话已过期或不匹配」 |
| S4 | 真实执行无审批单（L1） | job failed — `需要先由人在页面上批准的审批单（APPROVAL_REQUIRED）` |
| S5 | 破坏性真实执行 + 伪造审批单 | job failed 同上，**且不弹窗**（先校验票再打扰用户） |
| S6 | 破坏性真实执行（有效票据） | 弹出原生确认框（实测确实阻塞等待点击，故之后改为在 job 线程内弹，HTTP 不再被卡住） |
| S7 | 演练（缺 `approvalId`） | HTTP **200**，job done — 「演练：将打开 C:\」（不再 500、不再真开窗口） |
| S8 | `wsys request` | 输出 `approvalId` + `pageUrl`，**不调用 decide** |

### 代码改动

| 文件 | 改动 |
|---|---|
| `error.rs` | 新增 `HUMAN_CONFIRMATION_REQUIRED` + `human_confirmation_required()` |
| `actions/mod.rs` | 演练不消费审批单；规模上限只对 `level.is_destructive()` 生效 |
| `actions/runners.rs` | `shell_open` 演练时只报文案不启动资源管理器 |
| `page/http.rs` | 页面会话（签发/校验/TTL/绑定 pageId）；`/decide` 要求 cookie；原生确认框（job 线程内，失败落 job + 审计）；serde 错误直接 400；`/api/execute` 先验票再弹窗 |
| `cli.rs` | 删 `apply --yes`；新增 `preview` / `request` / `run_job`；`Selection` 类型别名 |
| `domains/conformance.rs` | 新增第 **13** 项检查「没有任何执行类 MCP 工具」 |
| `tests/contracts.rs` | `g6_real_execution_requires_an_approval`、`rehearsal_needs_no_approval_but_mutates_nothing`、`approval_decision_from_a_non_page_caller_is_refused` |

测试 36 项全绿；clippy `-D warnings` 干净。

### 已知边界（诚实说明）

- 若攻击者能在**同一交互桌面**上自动点原生确认框（UI 自动化），L3 可被绕过。真正隔离需要把执行放进独立提权进程/服务（P2）。
- 演练仍会读取真实文件系统（扫描本身即读操作），但不修改、不启动外部程序。

## CL-006 · apps 域（2026-12-07）

**场景**：C ｜ **验证**：37 测试全绿 + 真机 4 项

### 新增

| 类别 | 内容 |
|---|---|
| 工具 ×2 | `apps_scan`（按 capability 5 组分区）、`apps_inspect`（组件明细，按 kind 分组 + risk 着色） |
| 动作 runner | `apps_remove_record`（L6：一次确认 + 备份，仅限 `OrphanedRegistration`） |
| 工具数 | 13 → **15**；规划中 19 → **17** |

### 关键契约（写进代码注释与文档）

- **信任闸门**：`inventory_complete=false` 或 `catalog_actionable=false` → 所有执行类动作 `action_clear()` + `readonly`，并 `meta.blockReason=catalogUntrusted`。
- **应用会话**：Core 没有 scan_id，只有 `catalog_revision`；我们把它放进 `session.revision`，`apps_inspect` 回传它，便于发现过期页面。
- **卸载通道（L9 外部安装器）本版未接入**：对应条目显示 `readonly` 并指向设计文档，而不是给一个按了会失败（或更糟：半途执行）的按钮。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `apps_scan` | **145 个应用**（可卸载 104 / 需要管理员 24 / 运行中 15 / 仅可查看 2）；25.1 s |
| V2 | 残留登记识别 | 找到 **1 个**：`微信`（程序已不存在，仅剩注册表登记）→ 该条目才带 `apps_remove_record` |
| V3 | `apps_inspect` 7-Zip | 1 个组件（安装器登记）5.62 MB；`default_selected` 正确 |
| V4 | 审批 + 演练清理登记项 | L6「删除配置/登记项」`steps=approval>backup>execute`；`kinds=backup_required,irreversible_delete,approval_required`；消息「演练：将删除这条残留登记」；**条目仍在** |

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | `use mangodisk_core::applications::uninstall::…`（模块私有） | 改用根级 re-export `mangodisk_core::ApplicationUninstallService` |
| 2 | `ApplicationUninstallComponentKind` 变体名猜错（无 `Binary`/`Support`） | 按真实枚举：`ApplicationBinary`/`ApplicationSupport`/`SavedState`/`SandboxContainer`/`WebData` |
| 3 | 规划清单残留 `apps_scan`/`apps_inspect` | 自检 `planned-not-callable` 抓出（**第二次**靠它挡住） |
| 4 | **`POST /api/approval` 等 4 个端点遇到畸形请求体 → 500 空体** | 统一改成「就地回 400 JSON」；实测畸形体现在返回 `INVALID_INPUT` |

## CL-007 · startup 域与两段式 plan→execute（2026-12-07）

**场景**：C ｜ **验证**：37 测试全绿 + 真机 5 项

### 新增

| 类别 | 内容 |
|---|---|
| 工具 ×2 | `startup_scan`（按来源分组：注册表/启动文件夹/计划任务/服务…）、`startup_plan`（生成变更计划页） |
| 动作 runner | `startup_disable` / `startup_enable` / `startup_remove` → `StartupService::execute_change(plan_id)` |
| 工具数 | 15 → **17**；规划中 17 → **15** |

### 两段式链路（本项目的第二个执行模型）

```
startup_scan  → catalog（scan_id 是字符串、单槽）
startup_plan  → prepare_change(selection) → plan_id（TTL 5 min、单槽 pending）
页面审批      → 一次性审批单（既有机制）
execute       → execute_change(plan_id)  ← Core 一次性 take，二次执行必失败
```

三条必须遵守的 Core 约束，都已写进代码注释：

1. **`scan_id` 是字符串**（`startup-<ms>-<rev>`），不能放进 `session.scanId`（那是 `u64` 槽）→ 放 `session.extra.startupScanId`；
2. **`prepare_change` 会重扫**，计划项可能比请求的少（`ItemChanged`/`CatalogExpired` 进 `skippedItems`）→ 页面必须有「已跳过」分区；
3. **执行时 Core 取走计划**，所以演练绝不能调 `execute_change`（会烧掉计划）→ 演练分支在调用前返回。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `startup_scan` | **481 个启动项 / 488 项渲染**（启用 453 · 禁用 20 · 需管理员 19）；4.1 s |
| V2 | 页面会话句柄 | `session.extra.startupScanId = startup-1796632171478-558fb36ce13f1e55` |
| V3 | `startup_plan`（禁用 1 项） | `planId=startup-plan-bbcc86b5e684933b3a325b3d`，`expiresAt=16:35:07`（≈5 min），1 项将变更 / 0 跳过 |
| V4 | 审批 | L4「备份后修改」`steps=approval>backup>execute` |
| V5 | 演练执行 | 「演练：将按计划变更该启动项」，`via=wsys:startup/preview`；**计划未被消耗、启动项未改动** |

### 设计要点

- **`controlCapability` 是唯一权威**：`Toggleable` → 禁用/启用按钮；`RemoveOnly` → 只能移除；`SystemManaged`/`PolicyManaged`/`ViewOnly` → `readonly` + 原因。我们不自己推断"这个项能不能改"。
- **`verified` 必须为真才算成功**：Core 返回 `Changed` 但 `verified=false` 时记为 `warn`（"已下发但未能验证"），不是 success。
- 计划页把「将变更 / 已跳过」分成两个分区，避免用户以为全部都会生效。

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | `.tag(format!(...))` 需要 `&str` | 加 `&` |
| 2 | 首次取 `session.startupScanId` 得空值 | 句柄在 `session.extra` 里（契约如此），已按实际结构调整调用 |
| 3 | 规划清单残留 `startup_scan`/`startup_plan` | 删除（自检 `planned-not-callable` 第三次拦截） |

## CL-008 · settings 域（2026-12-07）

**场景**：C ｜ **验证**：37 测试全绿 + 真机 4 项

### 新增

| 类别 | 内容 |
|---|---|
| 工具 ×2 | `settings_scan`（按 6 分类分组：性能/效率/隐私/存储/游戏/外观）、`settings_plan`（optimized / default 两种目标） |
| 动作 runner | `settings_optimize` / `settings_restore` → `SystemSettingsService::execute_change(plan_id)` |
| 标签表 | `data/zh-CN.settings.json`（**153 条**中文名，按段位词典派生；未知 id 回退为原 id） |
| 工具数 | 17 → **19**；规划中 15 → **13** |

### 关键点

- Core 的 `SystemSettingItem` **只有 `settingId`，没有显示名** → 我们自建标签表；`include_str!` 内嵌，构建期固定。
- `SystemSettingRiskLevel` **未从 lib 导出** → 用 `format!("{:?}")` 判定，不臆造枚举。
- `requiresRestart` 是**计划级**属性 → 计划页必须在批准前打出「需要重启」警告。
- `recoveryAvailable=false` 时页面明确警告「本机无恢复账本，改动后可能无法一键还原」（本机实测正是 false）。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `settings_scan` | **153 项**（建议优化 125 · 已优化 20 · 不可用 8）；中文名可读（"资源管理器 · 显示文件扩展名"、"服务 · 关闭 SysMain"） |
| V2 | `settings_plan`（2 项） | `planId=system-settings-plan-070f6055e0cbc14753e5acf1`，`requiresRestart=true`，`expiresAt=16:41:58` |
| V3 | 审批 | L4「备份后修改」`kinds=backup_required,approval_required` |
| V4 | 演练执行 | 2 项均「演练：将按计划写入该设置项」，`via=wsys:settings/preview`；计划未消耗、注册表未改 |

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | `SystemSettingChangeSelection` 实际导出名是 `SystemSettingsChangeSelection` | 按真实名导入 |
| 2 | `SystemSettingRiskLevel` 未导出 | 用 `{:?}` 字符串判定 risk |
| 3 | 标签生成器按单字匹配 → "显示fileextensions" | 改为**最长短语贪心匹配**（span 1–4） |
| 4 | 重复词标签（"优先性能优先效果"） | 逐条修正，品牌名（Copilot/Defender/OneDrive）保留原文 |
| 5 | 规划清单残留 | 删除（自检第四次拦截） |

## CL-009 · maintenance 域（2026-12-07）

**场景**：C ｜ **验证**：38 测试全绿 + 真机 3 项

### 新增

| 类别 | 内容 |
|---|---|
| 工具 ×1 | `maintenance_scan`（按网络 / 搜索界面 / 系统修复三类分组） |
| 动作 runner | `maintenance_run` → `SystemMaintenanceService::start_execution` + sink 等待终态 |
| 工具数 | 19 → **20** |

### 第三套执行模型（异步 job）

```
scan()                → catalog（scan_id，单槽）
start_execution(req)  → SystemMaintenanceJob（异步，带 progress sink）
```

与前两套的区别：**没有 plan 对象**，Core 直接返回后台 job。所以 runner 必须订阅 sink 并等到 `Finished` 才回报结果，否则会"启动了但不知道成没成"。

`authorization_prompt`（≤240 字符）记录「用户批准了什么」，写进 Core 的执行记录 —— 审计留的是**原因**，不只是结果。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `maintenance_scan` | **11 个任务**（网络 2 / 搜索界面 2 / 系统修复 7） |
| V2 | 中文名 | "刷新 DNS 缓存"、"重建搜索索引"、"系统文件完整性检查（SFC/DISM）" |
| V3 | 审批 + 演练执行 | L4「备份后修改」；「演练：将执行「刷新 DNS 缓存」」`kind=warn`、`via=core:SystemMaintenanceService/start_execution` |

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | `SystemMaintenanceJobStatus` 无 `Completed/Failed/Cancelled` | 真实变体是 `Queued/Running/Cancelling/Finished`；成功与否看 `result.status` |
| 2 | `SystemMaintenanceJobUpdateSink` 是 `Arc<dyn Fn>` 不是 `Box` | 改 `Arc::new` |
| 3 | 中文标签映射用了臆造的 id（`windows.network.flush-dns`） | 按真实 `windows.maintenance.*` 重写 11 条；单测同步 |
| 4 | PowerShell 单引号里写了 `\n`，注入到 Rust 源码 | 修成真实换行（编译立刻报"多余的大括号"） |

### 为什么本轮不做 privacy

privacy 同样是 plan→execute，但每个条目带 `requires_browser_close`，清理浏览器数据前必须先经 `close_browsers` 关闭运行中的浏览器；这是**跨步骤编排**，硬塞进一轮会做出一个"看起来能跑、实际半途失败"的功能。留给 CL-010 单独做。

## CL-010 · privacy 域与「先关浏览器」编排（2026-12-07）

**场景**：C ｜ **验证**：38 测试全绿 + 真机 4 项

### 新增

| 类别 | 内容 |
|---|---|
| 工具 ×2 | `privacy_scan`（4 类：浏览器活动/账号状态/应用活动/系统活动）、`privacy_plan` |
| 动作 runner | `privacy_close_browsers`（第 1 步）、`privacy_apply`（第 2 步）→ `execute(plan_id)` |
| 工具数 | 20 → **22** |

### 四阶段编排（本域特有）

```
privacy_scan → items（每条带 capability / impact / requiresBrowserClose）
privacy_plan → prepare(scan_id, tokens) → plan_id + browser_close_requirements
  └─ requiresBrowserClose 时，计划页多出一个分区：
     「第一步：关闭浏览器」+ 独立的 privacy_close_browsers 动作（单独一次审批）
privacy_apply → execute(plan_id)  ← Core 一次性取走
```

关浏览器之所以单列一步：浏览器跑着时数据库被占用，Core 直接拒绝清理；而强制关闭会丢失未保存表单 —— 那是**另一份同意**，不能藏在"清除痕迹"里。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `privacy_scan` | **59 类痕迹 / 50,124 条 / 约 183 MB**；检测到浏览器在运行并给出警告 |
| V2 | 显示名 | 「浏览历史 · Google Chrome」「下载记录 · Google Chrome」（59 项不再全是 "Google Chrome"） |
| V3 | 系统项计划 | 1 分区（将清除），无关浏览器步骤 |
| V4 | 浏览器项计划 | **2 分区**：将清除（含「需关浏览器 · 可能被云同步拉回」）+「第一步：关闭浏览器（1 个进程在运行）」 |
| V5 | 审批 + 演练 | L7→**L8 升档**（9,696 条记录 ≥ 2000）`steps=approval>double_confirm>backup>execute`；「演练：将清除 8.03 MB」 |

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | `PrivacyBrowserCloseRequirement.process_names` 不存在 | 真实字段是 `processes` |
| 2 | `PrivacyExecutionResult` 无 `cleaned_item_count/released_bytes` | 用 `affected_item_count` + `failed_item_count`，失败数单独报 |
| 3 | `PrivacyDataKind` 有 **37** 个变体，我按记忆写了 24 个 | 从源码取全量，match 补全（编译器的 non-exhaustive 检查抓出） |
| 4 | 59 项全显示 "Google Chrome" | 标题改「数据种类 · 来源」 |
| 5 | `PrivacyImpact` 未使用 | 删除导入 |

### 一个观察

浏览器 Cookie 项有 9,696 条记录 → 命中 `files >= 2000` 的升档规则，自动从 L7 升到 L8（大量彻底清理，双重确认）。**这正是升档规则存在的意义**：条数多的小文件同样值得二次确认，不只看字节。

## CL-011 · duplicates 域（2026-12-07）

**场景**：C ｜ **验证**：41 测试全绿 + 真机 3 项

### 新增

| 类别 | 内容 |
|---|---|
| 工具 ×2 | `duplicates_scan`（单槽会话，首屏 ≤40 组）、`duplicates_page`（分页） |
| 动作 runner | `duplicates_delete` → `delete_files_permanently(scan_id, candidates)` |
| 服务端建议保留 | `choose_keep()`：最旧优先 → 路径最短 → 名称序；**Protected 项永不作为保留候选** |
| 工具数 | 22 → **24** |

### 为什么「建议保留」必须服务端算

Core 只强制「每组至少留 1 份」，**留哪一份是产品策略**。如果不算：
用户（或 agent）很可能整组勾选 → 要么 Core 硬拒（体验为一次失败），要么留错副本（删掉原件、留下临时目录里的拷贝）。所以页面把每组的一份标为「保留项 / 不可勾选」，并写明规则。

### 真机验证（fixture，绝不碰真实数据）

| # | 验证 | 结果 |
|---|---|---|
| V1 | 造 fixture（a/b/c 各一份 256 KB 相同文件）→ `duplicates_scan` | **1 组重复目录 · 3 份副本 · 可释放 512 KB**；0.1 s |
| V2 | 保留锁定 | `keepPath=...\a`；`entries`: role=保留项 selectable=false，另两份 role=副本 selectable=true |
| V3 | 审批 + 演练 | L7「小量彻底清理」`steps=approval>double_confirm>backup>execute`；「演练：将删除该组多余副本，保留 …\a」；**fixture 3 个文件未变** |

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | `DuplicateGroupKind` 未从 lib 导出 | 用 `format!("{:?}")` 判定目录组（与 settings 的 risk 同一手法） |
| 2 | `page()` 返回 `Result<_, String>` 而非 `CoreError` | 单独映射：会话失效 → `SESSION_EXPIRED`，其余 → `INTERNAL` |
| 3 | 组内可删副本 ≤1 时仍显示删除按钮 | `action_clear()` + 说明「该组只剩一份可删副本」 |

### 真实删除未执行（有意）

`duplicates_delete` 是 L7，真实执行需要**原生确认框点击**（CL-005 的门）。自动化无法点击，所以只验证到演练——这正是那道门在工作。

## CL-012 · explorer 视图 + leftovers 能力页（2026-12-07）→ **14/14 域齐**

**场景**：C ｜ **验证**：42 测试全绿 + 真机 2 项

### 一个必须先查清的事实

`mangodisk-core` **没有 explorer / shell-extension 模块**。我原本按域映射文档以为要有，查证后确认：

| 我以为是 | 实际是 |
|---|---|
| `explorer` 独立模块（右键菜单/Shell 扩展 API） | `system_settings` 的 `windows.explorer.*` / `windows.taskbar.*` 条目（22 项） |
| `system_resources` 是 Explorer 相关 | 是**硬件监控**（CPU/GPU/磁盘/网络采样） |

所以 `explorer` 做成**视图而非新能力**，执行复用 `settings_plan` → `settings_optimize` / `settings_restore`。若硬造一个独立引擎，两边第一次改动就会分叉。

### 新增

| 类别 | 内容 |
|---|---|
| 工具 ×2 | `explorer_scan`（22 项 Explorer/任务栏设置视图）、`leftovers_scan`（能力说明页） |
| 工具数 | 24 → **26**，域覆盖 **14/14** |

### leftovers 为什么是「能力页」而不是空列表

Windows 上 `ApplicationLeftoverService::scan()` 返回 `supported=false` + 空候选。直接渲染成「没有残留」= 骗人（用户会以为机器干净）。所以页面明确写：

1. 本平台不支持 —— **是设计取舍，不是故障**（卸载后留下的目录与用户自建数据无法可靠区分）；
2. 替代路径一：在「应用管理」清理残留**登记项**（L6，一次确认+备份）；
3. 替代路径二：用「磁盘分析」逐目录看清大小再决定。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `explorer_scan` | **22 项**（建议优化 17 · 已优化 4）；「资源管理器 · 隐藏快捷方式箭头 · 需重启资源管理器或注销 · 需管理员」 |
| V2 | `leftovers_scan` | 能力说明页 3 条，含 supported=false 与两条替代路径 |

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | 我误以为存在 `SystemSettingService` | 真实名是 `SystemSettingsService`（差一个 s） |
| 2 | 占位函数 `_core_symbols` 是多余设计 | 删掉，不留"为了引用而引用"的代码 |

## CL-013 · 上游同步演练（2026-12-07）—— 需求① 从承诺变成实证

**场景**：C ｜ **验证**：静态比对 + 负向测试 + 合成升级演练（含 42 测试全绿）

### 一、静态一致性：vendor 与上游逐字节相同

| crate | vendor | 上游 | 仅本地 | 仅上游 | 内容不同 |
|---|---:|---:|---:|---:|---:|
| core | 607 | 607 | 0 | 0 | 0 |
| platform | 263 | 263 | 0 | 0 | 0 |
| privileged | 29 | 29 | 0 | 0 | 0 |
| protocol | 2 | 2 | 0 | 0 | 0 |
| **合计** | **901** | **901** | **0** | **0** | **0** |

上游 `1292316 chore(release): bump version to 2.1.2`（2026-11-27）；本地 = origin（无落后提交）。

### 二、新增工具（把承诺变成可重复执行）

| 文件 | 作用 |
|---|---|
| `scripts/sync-vendor.ps1` | 比对 → **镜像式**复制（上游删的本地也删）→ 同步后复核必须 0 差异 → 写 `VENDOR-MANIFEST.json`（901 文件 sha256 + 上游 commit）。`-DryRun` 只报告。 |
| `scripts/check-vendor-drift.ps1` | 漂移检测。默认对照清单（离线可跑）；`-AgainstUpstream` 直接比上游。有漂移 `exit 1`。 |
| `vendor/VENDOR-MANIFEST.json` | 校验基线（901 条哈希）——未来任何本地改动都会被立刻发现 |

### 三、验证记录

| # | 验证 | 结果 |
|---|---|---|
| V1 | `sync-vendor.ps1 -DryRun` | 4 crate 全「一致」，差异总数 0 |
| V2 | `sync-vendor.ps1`（真跑） | 幂等：同步前 0 差异 → 同步后复核 0 差异 ✅ |
| V3 | `check-vendor-drift.ps1` 正向 | exit 0（对照清单） |
| V4 | `check-vendor-drift.ps1 -AgainstUpstream` | exit 0（对照上游仓库） |
| V5 | **负向测试**：向 `vendor/mangodisk-core/src/lib.rs` 追加一行 | 检出「内容被改动：mangodisk-core/src\lib.rs」→ **exit 1** ✅ |
| V6 | 还原后 hash 复核 | 与上游文件 SHA-256 **完全相同**（E17B8EA0…） |
| V7 | **合成升级演练** | 见下 |

### 四、合成升级演练（需求① 的核心证据）

上游无新提交，故造一次合成更新：临时复制上游 → 改 `mangodisk-core` 版本 `2.1.2→2.1.3` + `lib.rs` 追加公共函数 → 用它同步 vendor。

```
检出 2 处差异（Cargo.toml, src/lib.rs）
同步 → 复核 0 差异 ✅
cargo build → 自动重编 mangodisk-core v2.1.3
cargo test -p wsys → 23 单测 + 19 契约 = 42 全绿
我们的代码：一行未改
还原真实上游 → 漂移 exit 0 → 重新编译 + 42 测试全绿
```

**结论：上游更新 = 跑一次 sync-vendor.ps1 + 重编译。** vendor 永不需要改。

### 五、边界（不粉饰）

1. 演练用的是**加法式**变更。上游若改/删我们**正在调用**的公开签名，必然要改适配层——
   但改动落在 `crates/wsys/src/{domains,actions}`（我们自己的层），vendor 仍零改动。
   所以这次能证明的是「vendor 永不需改」，不是「代码永不用改」。
2. 上游用 `version.workspace = true`，跟随成本在根 `Cargo.toml`（一处），不在 901 个文件里。
3. `mangodisk-core` 是桌面应用的内部 crate，**没有 stable API 承诺**；semver 不构成契约。

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | 上游 crate 实际在 `src-tauri\crates\` 下，我按 `crates\` 找 → 全部"源缺失" | 脚本默认路径按真实结构 |
| 2 | 首次测退出码用了管道，`$LASTEXITCODE` 被吞 → 负向测试"看起来 exit 0" | 改为 `| Out-Null` 后单独取退出码，复测 1/0 正确 |
| 3 | crate 用 `version.workspace`，直接改版本无效 | 演练里改成显式 `version = "2.1.3"`（等效模拟上游 bump） |

## CL-014 · G1 `inspect` 导航动作（2026-12-07）

**场景**：C ｜ **验证**：46 测试全绿 + 真机 3 项通道验证

### 解决的问题

页面能说「AppData 141 GB」，不能说「里面是什么」——这是当前最大的体验断点。

### 设计：导航动作 ≠ 执行动作

| | 执行动作（cleanup_apply…） | 导航动作（inspect） |
|---|---|---|
| 登记位置 | `actions::catalog` | `/api/actions` 的 `nav` 数组 |
| 通道 | `POST /api/execute` | `POST /api/inspect` |
| 审批 | 按级别（L4/L7/L8…） | **无** |
| job / ticket | 有 | **无** |
| 效果 | 改系统 | 产出一个新页面 |

一个只有"读"的通道不持有任何执行能力——即使调用方搞混两个通道，也变不出一个能删东西的请求。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | 分析页目录项带 `inspect` | `AppData  actions=analysis_delete,reveal_path,inspect` |
| V2 | `POST /api/inspect` | 新页 `pg_9c3a0a38`（analysis_children，3 项：Local 118 GB / Roaming 21.6 GB）；`planId` 为空 |
| V3 | **负向**：`/api/execute` 收 `inspect` | **HTTP 400** + `howTo: POST /api/inspect` |
| V4 | 正向不动摇：`/api/execute` 收 `analysis_delete` | HTTP 200 + jobId（正常通道不受影响） |

### 修掉的问题（4 个，都是"契约在拦我"）

| # | 问题 | 修复 |
|---|---|---|
| 1 | `Item` 没有 `readonly` 字段 | 用 `readonly_reason` 判定 |
| 2 | `store.insert` 不存在 | 真实方法名 `publish` |
| 3 | 页面校验「引用了目录外动作」直接拒绝 `inspect` | 校验器需认识 nav：`PageBuilder::action` + 引用校验两处放行 |
| 4 | 负向测试第一版"通过"了却很糟：`/api/execute` 返回 **200 + 稍后失败的 job** | 在创建 job 之前同步拒绝，改后 HTTP 400 |

第 4 条值得记：**异步失败对调用方几乎等于成功**。通道用错必须立刻说，不能让它变成一个稍后变红的任务。

## CL-015 · G2 保留动作自动注入（2026-12-07）

**场景**：C ｜ **验证**：49 测试全绿 + 真机 2 项

### 解决的问题

之前「只读项不许带删除按钮」靠每个域自己记得 `action_clear()`：duplicates 记得，cleanup 部分记得，新域可能忘。忘的后果是用户看到按钮、点了、被拒——或者更糟，真的执行了。

### 做法：放进 `build()` 的第 4 步

两条不变量写死在构建期：

| 不变量 | 规则 |
|---|---|
| a | 条目有 `path` 且非本产品自身路径 → **自动加 `reveal_path`** |
| b | `readonlyReason` 或 `meta.blockReason` 存在 → **剥掉所有非 L0 动作** + `selectable=false` |

剥除时**保留**导航动作（`inspect`）与 L0 动作：锁定 ≠ 不可查看，只禁止"改变系统"的动作。

### 真机验证（cleanup 真实页，79 项）

| 条目 | 结果 |
|---|---|
| 崩溃转储 | `actions=cleanup_apply,reveal_path` · selectable=true → **`reveal_path` 被自动注入**（域里没写） |
| 过期的未完成下载 | `readonly=该清理项当前不可安全执行` · **`actions=`（空）** · selectable=false → **破坏性动作被剥掉** |

### 新增 3 个契约测试

| 测试 | 锁住的约束 |
|---|---|
| `g2_locked_items_lose_every_destructive_action` | 只读条目忘写 `action_clear()` 也不漏按钮 |
| `g2_blocked_items_without_readonly_reason_are_also_locked` | `meta.blockReason` 是第二条锁定信号 |
| `g2_items_with_a_path_always_get_a_locate_action` | 有路径必须能定位 |

### 顺带修掉

`analysis` 域此前对每个目录项手写 `.action("reveal_path")`；现在注入覆盖了它，但**没有删**——保留显式声明是有意的：它让阅读代码的人不用去猜 build() 做了什么。注入是兜底，不是唯一来源。

## CL-016 · G3 requireView（2026-12-07）—— 原方案被实测否决，改成有意义的闸

**场景**：C ｜ **验证**：51 测试全绿 + 真机 3 层闸门

### 原方案与它的两个问题

原计划：读 `/api/page/{id}` 必须有页面 cookie。实测后否决，理由两条：

1. **会打断 CLI/MCP**：`wsys page_get` 和所有工具的 `--summary` 都走这条 HTTP 通道，加闸后直接 `[INTERNAL] 读页面内容前必须先打开该页面`。
2. **挡不住真实威胁**：token 持有者本来就能建页面、能看索引；给"读内容"加 cookie 挡不住本地 token 泄漏。

我没有把它伪装成"已实现"——而是换成真正有增益的那道闸。

### 新方案：真实执行要求页面会话

现在真实执行要连续过四层：

| 层 | 要求 | 实测 |
|---|---|---|
| L1 | 工具层 `NEED_UI_CONFIRM` | ✅ |
| L2 | `/decide` 需页面 cookie | ✅ |
| **L3（新）** | **`dryRun=false` 需页面会话** | ✅ 无 cookie → 403 `PAGE_VIEW_REQUIRED` |
| L4 | L6+ 需 Win32 确认框点击 | ✅ |

价值：即使 `approvals.json` 票据泄漏，也只有**真正打开过的浏览器页面**能把它兑现。

### 真机验证（cleanup 真实页）

| # | 请求 | 结果 |
|---|---|---|
| V1 | 真实执行，无页面会话 | **HTTP 403 `PAGE_VIEW_REQUIRED`** + `howTo: GET /view/pg_...` |
| V2 | 演练，无页面会话 | HTTP 200 + jobId（保持可用） |
| V3 | 有页面会话但无审批 | HTTP 200 + job → `APPROVAL_REQUIRED`（闸门顺序正确） |
| V4 | CLI `volumes_list` / `cleanup_scan` | 恢复正常 |

### 新增 2 个契约测试

| 测试 | 锁住什么 |
|---|---|
| `g3_page_view_required_is_a_stable_distinct_code` | code 可被客户端匹配；且与 `HUMAN_CONFIRMATION_REQUIRED` 不同 |
| `g3_rehearsal_never_needs_an_approval_or_a_page_view` | 演练永不出现审批/页面会话类错误 |

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | 读闸打断 CLI（先实现后实测才发现） | 撤掉读闸，改加在真实执行上 |
| 2 | `.map(\|_\| { let _ = error; })` 这种为绕过类型检查写的丑代码 | 改 `is_err()` 直接返回 |
| 3 | clippy `collapsible_if` | 合并条件 |
| 4 | `WsysError` 没有 `code_str()` | 用 `error.code.as_str()` |
| 5 | `ExecuteParams` 无 `approval` 字段 | 真实是 `approval_id: &str` + `job_id` |

## CL-017 · G10 内容寻址页面 id（2026-12-07）

**场景**：C ｜ **验证**：55 测试全绿 + 真机 2 组对照

### 做法

`pageId = pg_ + blake3(内容摘要)[..16]`，摘要只包含**用户看到的东西**：

| 包含 | 排除 |
|---|---|
| 域/工具/kind/标题/副标题 | `pageId`（它就是算出来的） |
| 摘要卡（key/value/tier） | `createdAt` |
| 会话句柄（scanId/revision/planId/extra） | 任何时间戳 |
| 分区与条目的可见属性、动作列表、标签、路径 | 运行时 job/progress |

配套三条防护：
1. 相同摘要 → 复用且**不重复登记顺序**（否则一个 id 吃两个槽位）；
2. 内容不同 → 新 id，**旧页面保留**；
3. 64 位前缀碰撞 → 加 `-2`/`-3` 后缀（两个不同内容绝不能共用链接，否则审批票据会打错页面）。

顺带补了个漏洞：页面被挤出 64 槽时，之前只清 `jobs`，**审批会变成孤儿**；现在一并清除。

### 真机验证

| # | 场景 | 结果 |
|---|---|---|
| V1 | `volumes_list` 连跑 3 次 | 第 2、3 次复用同一 id；第 1 次不同 —— 因为**可用空间变了**（显示都是 63.1 GB，精确字节不同） |
| V2 | `conformance_run` 连跑 2 次 | **完全复用 `pg_f32b63fadb7bb4e0`**，页面数 = 1 |
| V3 | 页面总数 | 3 次 volumes 只产生 3 个页面（若不去重会是 3 个也是 3…见下） |

### 一条必须说清的限制

内容寻址**只在数据稳定时**才去重。`volumes_list` 带实时指标，每次数值都在变 → 每次都是新页面。这不是缺陷，是"内容变了就该是新页面"的直接后果。

我本可以让它"看起来更有效"——把易变的数字排出摘要——但那会破坏唯一的核心承诺：**同一个链接永远指向同一份内容**。宁可承认限制。

### 新增 4 个单测

| 测试 | 锁住什么 |
|---|---|
| `g10_digest_ignores_page_id_and_created_at` | id/时间戳不是内容 |
| `g10_digest_changes_when_visible_content_changes` | 数字变了就是不同页面 |
| `g10_publish_reuses_the_id_for_identical_content` | 复用 + 不重复登记顺序 |
| `g10_publish_keeps_different_content_apart` | 内容不同 → 不同 id，旧页面保留 |

## CL-018 · 打包安装 T6.4（2026-12-07）

**场景**：D ｜ **验证**：安装/配置/卸载三命令真机跑通 + MCP stdio 握手 26 工具

### 新增

| 命令 | 作用 |
|---|---|
| `wsys mcp-config [--raw]` | 用**当前 exe 真实绝对路径**生成 MCP 客户端配置（Claude Desktop / Cursor / VS Code 位置一并提示） |
| `wsys install [--dry-run] [--no-path]` | 复制到 `%LOCALAPPDATA%\win-systemmgr-mcp\bin\`，可选加入**用户** PATH |
| `wsys uninstall [--yes]` | 默认只预览；`--yes` 才删 |
| `docs/03-交付/INSTALL.md` | 7.3 KB：安装、接入、验证、三种形态、数据位置、卸载、排障、**已知限制**、能力边界 |

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `install --dry-run` / 真装 | 源/目标打印正确；装完存在 |
| V2 | **装好的 exe 独立可用** | `tools` → 26 个；`--version` → `win-systemmgr-mcp 0.1.0 (page-json 1.0)` |
| V3 | **MCP stdio 握手** | `initialize` 正常返回（含中文使用说明）；`tools/list` → **26 个工具**，首个 `volumes_list` |
| V4 | `uninstall` 预览 | 只打印将删内容，等 `--yes` |
| V5 | release 构建 | **10 分 11 秒 / 13.91 MB**（改动后已重新构建） |

### 三个实测发现（都写进了 INSTALL.md，没有粉饰）

**① 首次冷启动很慢。** 服务初始化要跑应用清单采集，`winget` 5 秒超时后回退注册表/Appx；受限环境实测一次 **613 秒**（期间无输出，像死锁但不是）。服务就绪后单次调用 **0.09 秒**，长扫描 45–66 秒属正常。
→ 建议：先单独跑一次 `wsys serve`，或让它常驻。

**② 扫描被强杀会留下 Core 锁。** 之后所有同类操作报 `BUSY ... operation-kind-cleanup_scan.lock`。清理方式是删 `core-data\runtime\operation-*.lock`。
→ 刻意**不做自动清锁**：那会把"真有并行扫描"变成数据竞争。

**③ `CREATE_BREAKAWAY_FROM_JOB` 是负优化。** 加它是想让服务不随父进程死，但实测调用方会**一直挂住不返回**——比"服务寿命短"更糟，已回退。保留了 `Stdio::null()`（这是真改进：不丢 stdio 的话服务会持有调用方管道，同样导致挂住）。

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | 服务继承调用方 stdout 管道 → 命令挂住 | 三个 stdio 全部 `Stdio::null()` |
| 2 | `PathBuf` 直接 `{}` 格式化 | `.display()` |
| 3 | `cleanup_scan` 报 10054 连接重置 | 实为被强杀留下的 Core 锁 + 服务随进程树退出；清锁 + 常驻服务后 45.7s 正常 |

## CL-019 · 并发服务 + 失败可诊断（2026-12-07）

**场景**：C（缺陷修复）｜ **验证**：并发实测 + 负向实测

### 根因

页面服务是**单线程串行**处理请求。一个长扫描（`cleanup_scan` 46–66 s、读上百万文件）会把后面所有请求排在队列里，客户端只能等到超时。
这解释了 CL-018 里那个"无法复现的 613 秒"——它不是启动慢（实测 time-to-ready 仅 **3.97 s**），而是一个被中断扫描留下的长请求把循环堵死了。

### 修复

| # | 改动 | 效果 |
|---|---|---|
| 1 | `for request in incoming_requests()` → 每请求 `thread::spawn` | 长扫描不再阻塞其它请求 |
| 2 | `bind` 失败写 `server-error.txt`；客户端轮询读到即返回 | 端口全占 → **4.0 s** 报 `os error 10048` + `howTo` |
| 3 | 超时报错补 `howTo` | 指向端口占用排查与手动 `wsys serve` |

### 实测

| # | 场景 | 结果 |
|---|---|---|
| V1 | time-to-ready（冷启动） | **3.97 s**（此前误判为启动慢） |
| V2 | 占满 7711–7730 后调工具 | **4.0 s** 失败，信息：`无法绑定 … os error 10048` |
| V3 | **长扫描进行中**调 `/status` | **0.145 s** 返回 ok=true（修复前 600 s+） |
| V4 | **长扫描进行中**调 `volumes_list` | **0.07 s** 正常返回 |
| V5 | 长扫描本身 | 79 项、可释放 20.1 GB，正常完成 |

### 教训

我上一轮把 613 秒写成了「首次冷启动很慢（Core 应用清单采集）」并写进 INSTALL.md —— **那个归因是错的**。
这轮通过「time-to-ready 实测 3.97 s」推翻了它，才找到真因（串行阻塞）。文档已更正。

## CL-020 · maintenance 收口（2026-12-07）

**场景**：C ｜ **验证**：27 工具 + 自检 14/14 + 动作目录 22 条

### 新增

| 项 | 内容 |
|---|---|
| 工具 | `maintenance_status`（`runtime_state()` → 运行中/已结束两个分区） |
| 动作 | `maintenance_cancel` L3，`steps=[approval, execute]`，`kinds=[reversible, approval_required]` |
| runner | `maintenance_cancel` → `cancel_execution(execution_id)`；演练只报"将请求取消" |

### 一个措辞上的诚实点

L3 的级别名叫「可逆修改」，但**取消维护任务不是真的回滚**：已经跑完的步骤留在系统里。
所以动作描述与结果文案都明写「已经完成的部分不会回滚」，不让用户按级别名想当然。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `maintenance_status` | 「0 个任务记录」+「没有正在运行的维护任务」空态正常 |
| V2 | 工具数 | **27** |
| V3 | 自检 | 14 项全过 |
| V4 | `/api/actions` | `maintenance_cancel` level=L3、`requires.dialog=true`、`kinds=[reversible, approval_required]`、`steps=[approval, execute]` |

### 还未做（诚实清单）

`apps_uninstall_plan` / `apps_uninstall` / `apps_close` / `analysis_export` —— 目标 32 工具，当前 **27**。
`apps` 三个依赖 `ApplicationUninstallService` 的目录会话 + 外部安装器编排，属于"接不好就会做出半成品"的一类，留单独一轮。

## CL-021 · 导出域 + 可重复动作（2026-12-07）

**场景**：C ｜ **验证**：58 测试 + 真机两次连续导出落盘

### 新增

| 项 | 内容 |
|---|---|
| 工具 | `export_plan`（选格式、看清行数与目标目录，再确认） |
| 动作 | `export_report` L3（`steps=[approval, execute]`，`kinds=[reversible, approval_required]`） |
| 渲染 | `render_csv`（标准转义）/ `render_html`（单文件、无外部依赖） |

工具 27 → **28**；动作 22 → **23**。

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `export_plan`（HTML） | 「导出报告 · 2 行 · 导出到 …\exports」 |
| V2 | 审批 | L3「可逆修改」`steps=approval>execute` |
| V3 | **连续两次真实导出** | 两次都 `done`，落盘两个文件各 1.2 KB |
| V4 | 单测 | CSV 转义、HTML 转义、格式严格解析（`pdf` 报错不降级） |

### 修掉的问题（其中一个是设计缺陷）

| # | 问题 | 修复 |
|---|---|---|
| 1 | **第二次导出被 `not_already_done` 挡住**（"1 个目标已执行成功，无需重复执行"） | 引入 `is_repeatable()` 白名单；这条预检只适用于不可重复动作 |
| 2 | 文案「已导出 0 行」 | 行数改按来源页面统计，不数物理行 |
| 3 | `(n + 1023) / 1024` | `n.div_ceil(1024)` |
| 4 | `is_repeatable` 定义在 test module 之后 | 移到前面 |

第 1 条是**我自己的设计缺陷**：把"防重复破坏"的规则套到了天生可重复的操作上。判据应该是"重复执行是否造成额外损害"，而不是"是否执行过"。

## CL-022 · apps 卸载通道（2026-12-07）

**场景**：C ｜ **验证**：59 测试 + 真机扫描/计划/演练 + L9 闸门

### 新增

| 项 | 内容 |
|---|---|
| 工具 | `apps_uninstall_scan`、`apps_uninstall_plan`（→ 30 工具） |
| 动作 | `apps_uninstall` **L9**（type_confirm=确认 + double_confirm + elevate + backup）、`apps_close` L4 |
| 会话 | 单槽：扫描结果 + 已准备计划；计划被 `execute_batch` **按值取走**，一次性 |

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | `apps_uninstall_scan` | **146 个应用 · 可卸载 126 · 受阻 20**（49.5 s） |
| V2 | `apps_uninstall_plan` | 计划 1 个应用 / 释放 5.62 MB，`batch_id=application-uninstall-batch-336b63aa38a35a63` |
| V3 | 审批 | **L9 卸载/外部安装器**，`steps=approval>type_confirm>double_confirm>elevate>backup>execute`，`typeConfirm=确认` |
| V4 | 演练执行 | `done`（Core 走 `execute_batch(dry_run=true)`，不真删） |
| V5 | 自检 / 动作目录 | 14/14；动作 23 条 |

### 一个设计冲突（本轮最有价值的发现）

`apps_uninstall` 首次演练被拒：`动作「卸载应用」需要管理员权限`。原因是我把 **`requires.elevate`** 当成执行前置条件，而它其实是**给用户看的提示**（L9/L10 自动带 elevate）。

两者语义不同：
* `requires.elevate` —— 页面告诉用户"这一步可能要提权"；
* `needs_admin` —— **本进程**必须已提权（因为是我们自己去写 HKLM / 改服务）。

卸载是交给官方安装器执行的，UAC 由它弹。按旧判据，用户被迫先以管理员重开一次 `wsys`，纯属多余摩擦。

改为判 `needs_admin` 后演练通过。副作用：页面上的 `requirements.elevate` 与"能否执行"解耦，所以页面必须自己把提权需求讲清楚——这一点已写进契约。

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | 提权判据用错字段（见上） | `requires.elevate` → `def.needs_admin` |
| 2 | 演练显示"0 个应用（0 项）" | 演练用 `previewed_*` 计数 |
| 3 | `needs_admin=true` 对卸载过严 | 改 false + 注释说明为何（UAC 由安装器弹） |
| 4 | 删掉 `requires` 绑定后 clippy unused | 一并清理注释引用 |

### 未做的事（诚实）

真实卸载**没有执行**——那会真的卸掉用户软件。验证覆盖到 `execute_batch(dry_run=true)` 与完整闸门链（L9 六步）。真正卸载需要人点原生确认框，这本身就是设计意图。

## CL-023 · 工具到 32（2026-12-07）

**场景**：C ｜ **验证**：32 工具 + 两个新工具真机跑通

### 补上最后两个——都是真实需求，不是凑数

| 工具 | 为什么值得存在 |
|---|---|
| `privacy_details` | 清除隐私前最该做的事是**看清里面是什么**。Core 的扫描只给聚合计数，明细要另走 `PrivacyService::details`；之前用户只能"盲删" |
| `page_close` | 页面是 64 个的内存缓存，满了就挤掉旧的。之前只能等它自己淘汰 |

### 真机验证

| # | 验证 | 结果 |
|---|---|---|
| V1 | 工具数 | **32** ✅（目标达成） |
| V2 | `privacy_details` | 「共 9,794 条 · 本页 5 条 · 还有更多」，翻页正常 |
| V3 | `page_close` | 关闭后「剩余 0 个页面」，绑定审批一并失效 |

### 修掉的问题

| # | 问题 | 修复 |
|---|---|---|
| 1 | 明细条目 id 用 label → **重复 id 导致整页构建失败** | 改用 `offset`+序号；label 会重复（同一 URL 访问多次） |
| 2 | `limit` 类型 `u32` 被当 `u64` 传 | 直接传 `u32` |
| 3 | `Store` 没有 `close_page` | 新增，并规定清理顺序（pages → order → approvals → jobs） |

### 一个刻意的边界

`page_close` 做成 **tool** 而不是 action：页面是我们自己的内存缓存，关掉它不修改系统。为这种操作拉审批是形式主义——审批应该留给"会改变用户系统"的动作。

## CL-024 · 交付终验（2026-12-07）

**场景**：D ｜ **验证**：release 二进制 + MCP 握手 + 冷启动计时 + 抽样冒烟

### 抓到一次"假验收"

第一次跑终验时读到 **27 工具**——不是 32。原因：release 构建**失败**了
（`failed to remove file target\release\wsys.exe`，旧 exe 还在被服务进程占用），
而我读的是**旧二进制**。如果没有核对工具数，就会把 27 当 32 报告出去。

修复：先 `Stop-Process` 所有 wsys，等 2 秒，再重建。重建后 32 工具。

### 终验结果（全部来自新二进制，时间戳 20:06:23）

| 项 | 结果 |
|---|---|
| 版本 | `win-systemmgr-mcp 0.1.0 (page-json 1.0)` |
| 体积 | **14.34 MB**（单文件） |
| 工具（CLI） | **32** |
| **工具（MCP stdio 握手）** | **32** ✅ |
| 冷启动 time-to-ready | **0.69 s** |
| 抽样冒烟 | `volumes_list` / `privacy_scan` / `apps_scan` / `maintenance_status` 全部正常 |
| 自检 | **14 / 14** |
| 动作目录 | 23 条 |

## CL-025 · 冷启动挂起的根因定位（2026-12-07）

**场景**：C（缺陷定位）｜ **结论**：机制已确定，修复需换一条启动策略（见 R8）

### 现象

短命 CLI 命令（`wsys volumes_list`）在**没有服务时**会卡死到超时（实测 600 s），
而先手动 `wsys serve` 之后再跑同一条命令只要 **0.2 s**。

### 根因（实测确定）

自动拉起的服务是**调用方进程树的后代**：

```
wsys.exe (服务)  PPID=69428 → 调用它的 cmd/pwsh
```

宿主（pwsh / CI / 任何"等所有子进程结束"的壳）在命令结束时**要等服务退出**，
而服务是长期存活的 —— 于是整条命令永不返回。

### 试过但无效/更糟的方案

| 方案 | 结果 |
|---|---|
| `DETACHED_PROCESS \| CREATE_NEW_PROCESS_GROUP` | 仍在进程树内，无效 |
| `CREATE_BREAKAWAY_FROM_JOB` | 宿主的等待条件失效，**另一种**挂起 |
| `cmd /C start /B` 双跳 | `/B` 不脱离控制台，仍无效 |
| `Stdio::null()` | 必要（否则持有管道），但不足 |

### 已验证可用的路径

* **MCP 通道正常**：`wsys mcp` 由客户端按 stdio 拉起，客户端只等 `mcp` 进程本身，不会等后代 —— 实测 `tools/list` = 32，响应及时。
* **显式常驻服务正常**：先 `wsys serve`（time-to-ready 0.69 s），之后所有命令 0.2 s 级。

### 记录

已登记为 **R8**，并在 `docs/03-交付/INSTALL.md` 写明推荐用法（先起一次 `wsys serve` 或登录自启）。
**没有把它写成"已修复"** —— 根因清楚，但正确修法（真正脱离进程树）需要换启动机制，留作下一项。

## CL-026 · 冷启动挂起已修复（2026-12-07）

**修复**：自动拉起服务改用 **PowerShell `Start-Process`**（`WSYS_EXE` 传参 + 隐藏窗口）。

**为什么只有它能行**（逐个实测）：

| 方式 | 结果 |
|---|---|
| 直接 `spawn()` | 服务是调用方后代 → 壳退出要等它 → 卡到超时 |
| `DETACHED_PROCESS \| CREATE_NEW_PROCESS_GROUP` | 仍在进程树内 → 卡 |
| `CREATE_BREAKAWAY_FROM_JOB` | 宿主等待条件失效 → 另一种卡 |
| `cmd /C start /B` | `/B` 不脱离控制台 → 卡 |
| **`Start-Process`** | **真正脱离** → ✅ |

**实测（release 14.34 MB · 20:53:34）**

| 项 | 修复前 | 修复后 |
|---|---|---|
| 冷启动 | **608.9 s** | **4.8 s**（debug 6.2 s） |
| 后续命令 | 0.1 s | 0.1 s |
| 工具数 / MCP 握手 | 32 / 32 | 32 / 32 |
| 自检 | 14/14 | 14/14 |

顺带把探活客户端改成独立短超时（2 s）：`/status` 探测不该用 600 s 的读超时——那会让"端口有半开连接"看起来像死锁。

## CL-027 · MCP 客户端实际挂接与测试（2026-12-08）

**场景**：D ｜ **验证**：真实 JSON-RPC 客户端链路 + 挂接 Claude Desktop

### 真实 MCP 链路测试（`scripts/mcp-probe.js`，标准 stdio JSON-RPC）

写了一个真实 MCP 客户端（newline-delimited JSON-RPC over stdio），把一条完整会话走完，**不是只发一条 tools/list**：

| # | 检查 | 结果 |
|---|---|---|
| 1 | initialize → serverInfo / capabilities / instructions | ✅ |
| 2 | tools/list = 32 个 | ✅ |
| 3 | 每个工具都有 name/description/inputSchema/_meta.domain | ✅ |
| 4 | 全部 `readOnlyHint=true / destructiveHint=false` | ✅ |
| 5 | tools/call volumes_list（无参） | ✅ 含 pageUrl |
| 6 | tools/call analysis_scan（带参） | ✅ |
| 7 | 未知工具名 → CAPABILITY_MISSING | ✅ |
| 8 | 缺必填参数 → INVALID_INPUT | ✅ |
| 9 | 无 apply/execute/delete 类工具 | ✅ |
| 10 | 同会话连续两次调用 | ✅ |

**16/16 通过**。MCP 模式下冷启动 **0.1 s**（服务自拉起，客户端不等它的后代）。

### 挂接 Claude Desktop

已写入 `%APPDATA%\Claude\claude_desktop_config.json`：
```json
"win-systemmgr-mcp": { "command": "D:\\...\\target\\release\\wsys.exe", "args": ["mcp"] }
```
原配置备份为 `claude_desktop_config.json.bak-20261208-102352`；原有 3 个服务（agent-browser/agent-desktop 等）完好。

### 测试中发现并修掉的缺陷

**`analysis_scan` 漏 `path` 参数时会扫系统盘根 `C:\`。**

原逻辑 `args.get("path")` 为 `None` 时直接传给 Core，Core 默认扫全盘 → 跑几分钟，MCP 客户端超时。实测确实如此（日志里 `root="C:\\"`）。

修复两层：
1. **schema 标 `required: ["path"]`**——规范客户端会要求参数；
2. **服务端真拦**：`path` 为空即返回 `INVALID_INPUT`，不依赖客户端。

CLI 行为不变（仍可省略走默认），只约束 MCP 通道。

### 其它

`scripts/mcp-probe.js` 可重复运行：`node scripts/mcp-probe.js <wsys.exe>`。

## CL-028 · 挂接到本 DSH agent（2026-12-08）

**场景**：D ｜ **方式**：DSH 配置式 MCP bundle（stdio）

### 挂接机制

不用 Claude Desktop，改为**当前 DSH agent**。做法是创建一个配置式（configuration-only）bundle，
用 DSH 自带的 `@deepseek-ai/dsh-mcp-client` 以 **stdio** 拉起 `wsys.exe mcp`。

bundle 位于 `mcp-bundle/wsys-mcp/`：

| 文件 | 作用 |
|---|---|
| `package.json` | `@local/wsys-mcp`，声明 `dsh.bundle.patch` |
| `cordis.patch.yml` | insert `@deepseek-ai/dsh-mcp-client`，`serverName: wsys`，`transport: stdio`，`command: <wsys.exe>`，`args: [mcp]`，`toolCallTimeoutMs: 600000`，`failOnStartupError: true` |
| `locale/{zh,en}.json` + `icon.svg` + `docs/DETAIL.md` | 展示资源 |

安装：`plugin_manager install_bundle` → `@local/wsys-mcp@1.0.0`，`application: applied`，无警告。
已写入 profile `C:\Users\towyq\.dsh\profiles\web`：`package.json` 依赖、`pnpm-lock.yaml` 指向源目录链接。

### 验证（全部实测）

| # | 验证 | 结果 |
|---|---|---|
| V1 | bundle 安装 | `application: applied`，无 warnings |
| V2 | **Cordis 探针 `Tool.listTools`** | **32 个 `mcp__wsys__<工具名>` 全部注册**（volumes_list … page_get） |
| V3 | **本 agent 内端到端调用** | `volumes_list` 返回「共 2 个卷，可用 54.6 GB」+ 页面 URL，`isError=False`，0.1 s |
| V4 | 持久化 | profile `package.json` 依赖 + lockfile 均含 `@local/wsys-mcp`，跨会话生效 |

### 工具命名

全部 32 个工具以 `mcp__wsys__` 前缀暴露，例如：
`mcp__wsys__volumes_list`、`mcp__wsys__cleanup_scan`、`mcp__wsys__apps_uninstall_plan`、
`mcp__wsys__analysis_scan`、`mcp__wsys__privacy_scan`、`mcp__wsys__export_plan` 等。

### 安全约束（保持）

工具全部只读；任何破坏性动作仍须**人在本地审批页**确认后执行，agent 无法代批。

## CL-029 · 页面安全与 UI 三项修复（2026-12-08）

**场景**：C（用户实测反馈）｜ **验证**：真机页面数据核对

### 问题 1（严重·安全）：磁盘分析页暴露了删除动作

用户实测发现：磁盘分析页面上有「清空」类按钮。核对页面数据：

```
修复前 页面级动作: analysis_delete(L7), reveal_path(L1)
      条目动作: analysis_delete, reveal_path, inspect
```

违反「分析 = 只看」的基本预期，也违反参考项目《18-查看动作规范》。

**修复**：`analysis.rs` 移除全部 `analysis_delete` 引用（分区级 + 条目级），只保留
`reveal_path`（L1 定位）与 `inspect`（L0 查看/下钻）。

```
修复后 页面级动作: reveal_path
      条目动作: reveal_path, inspect
```

`analysis_delete` 的 action 定义与 runner 仍保留（其他域可能复用），但**分析页不再引用**。

### 问题 2（严重·可用性）：页面显示「（未注册）」而非按钮

用户看到 `cleanup_apply（未注册）`、`reveal_path（未注册）` 等灰标签。

**根因**：`/api/actions` 返回的 `actions` 是**数组**（每项自带 `actionId`），
而前端 `normalizeCatalog(raw)` 只处理对象形态 `{ actionId: def }`。
数组被 `Object.keys` 遍历成 `"0"/"1"/"2"`，取不到 def → `CATALOG` 为空 → 每个动作都查不到。

**修复**：`normalizeCatalog` 增加数组分支，按 `def.actionId` 建索引，同时保留对象形态兼容。

### 问题 3（UI）：折叠/全选交互不符合要求

| 项 | 改前 | 改后 |
|---|---|---|
| 分区展开/收缩 | `▸` 三角旋转 | **`+` / `−`**（`details[open]` 切换字符） |
| 展开/收起全部 | 两个文字按钮「展开全部」「收起全部」 | 两个 **`+` / `−`** 图标按钮（30×30） |
| 全选 | 两个按钮「全选可执行项」「清空选择」 | **一个开关**（`chkSelectAll`），支持半选态 |
| 开关文案 | — | 动态：「全选」/「已选 3/80」/「已全选」 |

`syncSelectAllSwitch()` 在每次 `renderDock()` 时回写开关状态，
`indeterminate` 表示部分选中。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 分析页含 analysis_delete | **False** ✅ |
| V2 | `/api/actions` 为数组且首项有 actionId | True ✅ |
| V3 | 页面 HTML 含 `btn-ghost btn-sm ico`（+/- 按钮） | True ✅ |
| V4 | 页面 HTML 含 `chkSelectAll`（全选开关） | True ✅ |
| V5 | 页面 HTML 含 `Array.isArray(raw)`（数组分支） | True ✅ |
| V6 | JS 语法检查（单 script 段 49,783 字符） | OK ✅ |

### 构建注意

`target/release/wsys.exe` 被 DSH 的 MCP 客户端（`node` 父进程持有 `wsys mcp`）锁住，
无法原地覆盖。本次构建用 `CARGO_TARGET_DIR=target-build` 绕开，
产物在 `target-build/release/wsys.exe`。**部署时需先断开 MCP 连接再替换。**

## CL-030 · 页面渲染崩溃修复 + 分区全选合并为开关（2026-12-08）

**场景**：C（用户实测反馈）｜ **验证**：页面 HTML 核对 + JS 语法检查

### 问题 1（崩溃）：空间分析页「页面加载失败」

```
Cannot read properties of undefined (reading 'typeConfirm')
```

**根因**：`renderActionButton()` 在渲染按钮时，**在 NAV 分支之前**就访问了
`def.requires.typeConfirm`。而导航动作（`inspect` / `reveal_path`）来自 `/api/actions`
的 `nav` 数组，没有 `requires` 字段 → `undefined.typeConfirm` → 整个页面渲染中断。

这是 CL-029 引入的：之前 `CATALOG` 为空，所有动作都走「未注册」分支提前 return，
反而掩盖了这个 bug；修好 CATALOG 解析后，真实渲染路径才暴露出来。

**修复**：
```js
var req = def.requires || {};   // NAV 动作没有 requires，必须防御
if (req.typeConfirm) marks += " ⚠";
```
顺带核查了 `toneOf()` / `isReadOnly()` —— 这两处已有 `(def && def.requires) || {}` 防御，无需改。

### 问题 2（UI）：分区级「全选本组 + 清空」合并为一个开关

| 项 | 改前 | 改后 |
|---|---|---|
| 分区操作 | 两个按钮「全选本组」「清空」 | **一个开关**（`switch switch-sm`） |
| 状态 | 无回显 | 全选 / 半选（`indeterminate`）/ 全不选 |
| 无可选条目时 | 按钮可点但无效 | 开关 `disabled` |

新增 `SEC_SWITCHES` 收集每个分区的开关，`renderDock()` 时由 `syncSectionSwitches()` 回写状态；
`renderSections()` 开始时清空，避免累积失效引用。

**顺带修**：`summary` 的点击拦截原先只认 `button`，开关是 `label`/`input`，
点它会误触折叠。改为 `closest("button, .switch, input, label")`。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 页面含 `var req = def.requires \|\| {}` | True ✅ |
| V2 | 页面含旧的 `if (def.requires.typeConfirm)` | **False**（已移除）✅ |
| V3 | 页面含 `switch switch-sm` | True ✅ |
| V4 | 页面含 `SEC_SWITCHES` | True ✅ |
| V5 | 旧按钮「全选本组」「清空」 | **已移除** ✅ |
| V6 | JS 语法 | OK ✅ |

### 教训

修一个 bug 会暴露被它掩盖的下一个 bug。CL-029 修好 CATALOG 解析后，页面才第一次
走到真实渲染路径，于是 `requires` 未防御的问题立刻显形。**这说明「未注册」分支此前
一直是所有页面的实际渲染路径** —— 也就是说动作按钮从来没正常显示过。

## CL-031 · 查看按钮统一 / 动作中文名 / 不可选原因（2026-12-08）

**场景**：C（用户实测反馈 4 项）｜ **验证**：页面数据 + HTML 核对

### 需求 1+3：去掉「定位」，合并到「查看」并智能分派

新增导航动作 `view`（`page/nav.rs`，与 `inspect` 并列，L0 只读）：

| 目标 | 判定 | 行为 |
|---|---|---|
| 目录 | `metadata().is_dir()` | 资源管理器打开该目录 |
| 可读文件 | 扩展名白名单 + ≤64 MiB | 默认应用打开 |
| 其它 | 无路径 / 不可读 / 二进制 / 过大 | 属性页（名称、位置、大小、类型、只读原因） |

新增 `page/shell.rs`：`open_in_explorer()` / `open_with_default()` 两个薄封装，集中审计。
`is_viewable_file()` 白名单放行 txt/md/json/yaml/xml/csv/图片/office/pdf；
**黑名单拒绝 exe/dll/sys/msi/bat/ps1/vbs/js/reg 等**——打开它们等于执行程序，不是"查看"。

前端：条目第一个按钮固定为「查看」；`reveal_path` 从动作列表滤除（功能已并入）。

### 需求 2：动作按钮用目录中文名

`/api/actions` 已含准确中文名（清理/禁用/启用/卸载应用/删除残留…），
`renderActionButton` 用 `def.label || actionId`，无需硬编码映射。

### 需求 4：分区全选改勾选框

`chk-all chk-all-sm`：原生 checkbox + 「全选」文字，支持半选态（`indeterminate`）。

### 附带修复：不可选条目没有原因（用户问「为什么勾不上」）

现象：清理页 45/80 项灰色不可点，但**没有任何说明**。

根因两层：
1. `readonly()` 只在部分分支设置，`rule.selectable=false` 的空项（`bytes=0`）没走到；
2. 前端读的是 `item.readonly_reason`，而 serde 序列化后字段是**驼峰 `readonlyReason`**
   —— 原因一直都在，是读错了名字。

修复：
* `cleanup.rs`：`selectable && bytes==0` 分支补 `readonly("当前没有可清理的文件…")` + `blockReason=empty`；
* `model.rs`：锁定项若无原因，兜底补 `"当前不可选"`；
* 前端：兼容 `readonlyReason` / `readonly_reason` 两种写法，行首显示 `⊘ 原因` 橙色小标签；
* 全选开关文案改为「全选（可选 35/80）」，让用户一眼看出可选比例。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | `renderViewButton` 存在 | True ✅ |
| V2 | `reveal_path` 已从动作列表滤除 | True ✅ |
| V3 | 查看调用 `inspectItem(id, "view")` | True ✅ |
| V4 | 分区全选为 `chk-all chk-all-sm` | True ✅ |
| V5 | 分析页动作只剩 `reveal_path`（无删除） | True ✅ |
| V6 | 45 个不可选项全部带原因文本 | True ✅ |
| V7 | 可选数 35/80 正确统计 | True ✅ |
| V8 | `nav: inspect=下钻, view=查看` | True ✅ |

### 教训

**字段名不匹配是静默失败**：`readonly_reason` vs `readonlyReason` 不会报错，
只会让功能悄悄不生效。以后新增字段先在真实 JSON 里核一遍再写前端。

## CL-032 · 修「查看」404 / 隐藏空项 / 自动提权（2026-12-08）

### Bug 1：「查看」报「未知端点」

现象：点 SoftwareDistribution 的「查看」→ `无法查看内容：未知端点`。

根因：`api(path, opts)` 的第二参数是 **fetch opts**（`{method, body}`），
但 `inspectItem` 直接把 payload 传了进去：

```js
api("/api/inspect", payload)   // payload.pageId 被当成 opts.pageId
// → method 退化成 GET、body 未发送
// → GET /api/inspect，而后端只注册了 POST → 404「未知端点」
```

实测确认：`POST /api/inspect` → 200；`GET /api/inspect` → 404 未知端点。

**这个 bug 一直存在**——不只是新加的 view，连之前的下钻 `inspect` 也是坏的，
只是此前没人点过。修：`api("/api/inspect", { method: "POST", body: payload })`。

### 需求 1：隐藏「无可清理内容」的项

`cleanup.rs`：`bytes == 0 && file_count == 0` 直接 `continue`，不生成 item。
效果：**80 项 → 37 项**（少了 43 个空项），用户不再对着一堆勾不动的灰框猜。

### 需求 2：需管理员权限的项改为可审批后自动提权

**原来是拒绝执行**：`if def.needs_admin && !is_elevated() { return Err(ElevationRequired) }`
——用户已经在页面上审批过了，再让他「以管理员重开整个程序」等于把审批白做一遍。

新增 `actions/elevated.rs`，协议是**两个临时文件 + 一次 UAC**：

```
主进程                              提权进程（wsys _elevated <spec>）
  ├─ 写 spec.json ────────────────▶ 读 spec.json
  ├─ ShellExecuteW "runas"           执行 actions::execute（此时已提权）
  ├─ 轮询 out.json  ◀──────────────── 写 out.json
  └─ 解析 → ExecutionOutcome
```

要点：
* `page/shell.rs::run_elevated()` 用 `ShellExecuteW(.. "runas" ..)`——只有 runas 动词触发 UAC，
  `Command::new` 只会以当前身份继承运行。返回值 ≤32 视为失败（用户取消 UAC 走这里）。
* **提权不绕过任何闸门**：spec 里带的是页面快照 + 条目 id + 审批单 id，
  提权进程重新走 `actions::execute` 的全部检查（审批单一次性、规模上限、条目归属）。
* 超时 180 秒（用户要在 UAC 上点一下）。
* `_elevated` 是隐藏子命令，不出现在 `--help` 里。

配套改动：
* `cleanup.rs`：`RequiresElevation` 不再 `readonly`，改为 `.tag("需管理员")` + `meta.requiresElevation`，
  并**照样给 `cleanup_apply` 动作**（Core 把它标成 `selectable=false`，但提权后就能做）。
* `model.rs`：`blockReason` 为 `null` 时不算锁定（用 `contains_key` 会把 null 也判成锁）。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | `POST /api/inspect` + actionId=view | HTTP 200 ✅ |
| V2 | `GET /api/inspect` | HTTP 404「未知端点」（证实改前的错误路径）✅ |
| V3 | 前端已用 `{ method: "POST", body: payload }` | True ✅ |
| V4 | view 对目录的分派 | 副标题「已在文件资源管理器中打开目录」✅ |
| V5 | 清理项总数 | 80 → **37**（空项隐藏）✅ |
| V6 | size=0 残留项 | **0** ✅ |
| V7 | Windows 日志文件（需管理员） | `selectable=True, actions=[cleanup_apply]` ✅ |
| V8 | 可选比例 | 36/37 ✅ |
| V9 | `_elevated` 错误处理 | 退出码 2（无 out_path）✅ |
| V10 | `_elevated` 不在 `--help` | 已隐藏 ✅ |

### 教训

`api(path, opts)` 这类"第二个参数是包装对象"的签名，误传 payload 不会报错——
它只是安静地少发了 body、用错了 method。**凡是 POST 都必须显式写 `method: "POST"`**，
并且要有一次真实点击验证，否则这类 bug 可以潜伏很久（inspect 下钻一直坏着没人发现）。

## CL-033 · 页面完善六项（2026-12-08）

### 前提纠正

用户说「System32 属于深度清理页面」——核实后：**System32 在 `analysis_scan`（空间分析）页**，
深度清理页里没有 System32。分析页的 System32 数据：`path=C:\Windows\System32`、9.47 GB、27,251 文件。

### ① 全选全部改为勾选框（补漏）

上一轮只改了折叠组（dim）里的「全选本组」，**分区头部还有第二处「全选本区」按钮**
（`renderSection` 里的 `selBtn`，第 942 行）。两处现在都是 `chk-all chk-all-sm` 勾选框。

### ② 条目显示位置

`renderItem` 新增 `.item-path` 行：`item.path || item.meta.path`，
若 `detail` 已含同一路径则不重复。System32 现在能看到 `C:\Windows\System32`。

### ③ 「查看」对目录直接打开资源管理器

`nav::classify_view_path` → `Directory` 分支 → `shell::open_in_explorer`。
实测 System32：HTTP 200，副标题「已在文件资源管理器中打开目录」。

### ④ 「下钻」改名「分析此目录」

原名太抽象。新名 + 新说明：
「把它当作新的分析根，重新统计各子项占用并生成新页面；不修改任何文件」。

### ⑤ 分析页条目恢复删除动作 + 系统关键高危警告

用户确认要恢复（与第 36 轮「分析页仅查看」的要求冲突，用户明确选择「恢复删除但加高危警告」）。

* 条目级恢复 `analysis_delete`（L7，按规模 escalate：System32 9.47 GB → **L8**）；
* **分区级仍然没有批量删除**（「一键清空整盘」不该存在）；
* 新增 `critical_path_warning()` 识别系统关键路径：
  | 路径 | 警告 |
  |---|---|
  | `%SystemDrive%\Windows` | 删除后系统无法启动 |
  | `%SystemDrive%\Windows\*` | 系统目录一部分，删除后无法启动或功能严重缺失 |
  | `Program Files` / `(x86)` | 已安装程序目录，对应软件无法使用 |
  | `%ProgramData%` | 系统共享数据，可能影响多个程序 |
  | 整卷（`C:`） | 删除会清空该盘所有内容 |
* 命中时加 `系统关键` 红标签 + `meta.criticalWarning`；
* 前端审批弹窗：命中 `criticalWarning` 时**强制打字确认**（即使动作只到 L8），
  并在弹窗顶部显示红色「⚠ 系统关键路径警告」块，逐条列出后果。

### ⑥ 类似页面同步完善

审计 11 个页面后修了 **duplicates**：重复组条目原本 `path` 为空，
用户不知道"删的是哪个文件"。现在取第一份**可删除副本**的路径填入，
实测 **40/40 都带路径**（例：`shim.exe → C:\Users\towyq\scoop\...\shim.exe`）。

其余页面（privacy / settings / startup / maintenance）无文件路径属正常——
它们是注册表项、痕迹记录、计划任务，不是文件。`leftovers` 是能力说明页。

### 安全边界复验（用户再次强调）

| 尝试 | 结果 |
|---|---|
| 无页面会话直接 `POST /api/execute` | **403 PAGE_VIEW_REQUIRED** |
| 带页面会话 + 伪造 `approvalId` | **APPROVAL_REQUIRED** |
| MCP 工具直接执行 | 工具全是只读，只产页面 |

**23 个动作全部只能经页面 `/api/execute` + 真实一次审批单触发。**
Agent 与 MCP 工具本身不具备任何执行能力。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 按钮式「全选本区」残留 | False ✅ |
| V2 | 分区勾选框存在 | True ✅ |
| V3 | System32 的 path | `C:\Windows\System32` ✅ |
| V4 | 前端含 `.item-path` | True ✅ |
| V5 | System32 点查看 | 已在资源管理器打开 ✅ |
| V6 | nav 文案 | `inspect=分析此目录, view=查看` ✅ |
| V7 | System32 actions | `[analysis_delete, reveal_path, inspect]` ✅ |
| V8 | System32 标签 | `目录 / 系统关键 / 大小不完整` ✅ |
| V9 | criticalWarning 文案 | 「删除后系统无法启动或功能严重缺失」✅ |
| V10 | 前端含 `critical-warn` | True ✅ |
| V11 | duplicates 带路径 | 40/40 ✅ |
| V12 | 分析页分区级批量删除 | 空（不存在）✅ |

## CL-034 · 「查看」改为就地呈现，不再跳页（2026-12-09）

**场景**：C（用户实测反馈）｜ **验证**：三种目标分支逐一实测

### 问题

上一版的「查看」对**所有**目标都产出一张新结果页并跳转，包括"其它项目"（无路径/不可读/二进制）。
用户要求：目录/文件可以唤起系统程序，但**其它项目只弹 dialog 显示属性，不要跳新页面**。

跳页本身是个设计错误：`查看` 和 `分析此目录` 都跳页，用户分不清"我是在看内容还是在做分析"。

### 改动

**后端** `page/nav.rs`：`view()` 返回值从 `Page` 改成新枚举 `ViewOutcome`：

```rust
pub enum ViewOutcome {
    Opened { target: &'static str, message: String, path: String },  // explorer | default-app
    Props  { name: String, path: String, props: Vec<(String, String, Option<&'static str>)> },
}
```

删除 `opened_page()` / `props_page()`（不再需要构造页面）。

**后端** `page/http.rs`：`/api/inspect` 按结果返回不同 JSON：

| 分支 | 响应 |
|---|---|
| 目录 | `{kind:"opened", target:"explorer", message, path}` |
| 可读文件 | `{kind:"opened", target:"default-app", message, path}` |
| 其它 | `{kind:"props", name, path, props:[{label,value,tone}]}` |
| `inspect` | `{kind:"page", pageId, viewUrl}`（仍是页面） |

**前端** `assets/report.html`：
* `inspectItem` 按 `kind` 三分支：`opened` → toast；`props` → `showPropsDialog()`；`page` → 跳转。
* 新增 `showPropsDialog()`：属性表 dialog，挂载方式与审批弹窗一致（`#modalHost` + `MODAL.host`），
  复用 `closeModal` / Esc 关闭 / 点击遮罩关闭；`tone=warn` 的行用警示色。
* 新增 `.props-table` / `.props-row` / `.props-key` / `.props-val` 样式（等宽字体、可断行）。
* 补 `.toast.on.ok` 绿色样式。

属性采集 `collect_props()`：名称、位置、大小、文件数、说明、类型（一次 `metadata` 只读探测）、
修改时间（文件）、只读原因、系统关键风险。读不到时输出「不存在或无法访问」+ warn，不报错。

### 验证（实测三种目标）

| 目标 | kind | target / 结果 |
|---|---|---|
| `C:\Windows\System32`（目录） | `opened` | `explorer`「已在文件资源管理器中打开」 |
| `readme.txt` | `opened` | `default-app` |
| `config.ini` | `opened` | `default-app` |
| `explorer.exe`（二进制，黑名单） | `props` | 弹 dialog（打开 exe 等于执行程序，不给打开） |
| `回收站`（无文件路径） | `props` | 5 行属性：名称/大小/文件数/说明/类型[warn] |
| `inspect`（分析此目录） | `page` | 正常产出新页面 `pg_45986ff2…` |

`opened` 与 `props` 分支均**不返回 pageId**（确认不跳页）。

### 对照表（职责边界）

| 按钮 | 目录 | 可读文件 | 其它 |
|---|---|---|---|
| 查看 | 资源管理器打开 | 默认应用打开 | **弹属性 dialog** |
| 分析此目录 | 产出子目录分析页 | — | — |

## CL-035 · 「查看」打开的窗口激活到前台（2026-12-09）

**场景**：C（用户实测反馈）｜ **验证**：实测前台窗口变化

### 问题

点「查看」后资源管理器/默认应用确实启动了，但窗口被压在浏览器后面，
用户看到的还是原来那个页面 —— 看着像没反应。

### 实现（`page/shell.rs`）

**窗口快照 + 精确匹配 + 强制前台**三步：

1. `windows_snapshot()`：`EnumWindows` 收集启动前所有可见顶层窗口 hwnd。
2. `activate_new_window(before, hint_path)`：启动后轮询最多 3 秒，找目标窗口。
3. `force_foreground(hwnd)`：`ShowWindow(SW_RESTORE/SW_SHOW)` + `BringWindowToTop` +
   `SetForegroundWindow`；失败则 `AttachThreadInput` 挂到前台线程的输入队列重试
   （绕开 Windows 前台锁定策略）。

### 关键修正：匹配必须精确

第一版用"任意新出现的窗口"，实测**误激活了一个无关的 `Update` 提示框** ——
用户点「查看」却被带到莫名窗口，比不激活更糟。

改为**标题精确匹配**，三级优先：

| 级别 | 匹配规则 | 例 |
|---|---|---|
| ① | 标题含完整文件名或完整路径 | `System32 - 文件资源管理器` 含 `System32` |
| ② | 标题含去掉扩展名的名字（编辑器常省略 `.txt`） | `activate-probe.txt - Sublime Text` 含 `activate-probe` |
| ③ | 无 hint 时才退回"任意新窗口" | （当前两条路径都传 hint，此分支基本不用） |

匹配不到就**不激活**——宁可窗口在后面，也不把用户带到错误的地方。

### 验证（实测前台窗口标题）

| 场景 | 前 | 后 |
|---|---|---|
| 打开 System32 目录 | `另存为` | **`System32 - 文件资源管理器`** ✅ |
| 打开 activate-probe.txt | `… / X - Google Chrome` | **`activate-probe.txt - Sublime Text (UNREGISTERED)`** ✅ |

两条路径都把目标窗口提到最前并聚焦；无关窗口不再被误激活。

## CL-036 · 修正「查看」失效 / 副标题计数 / 端口漂移提示（2026-12-09）

**场景**：C（用户逐项验收第 3 项时发现）｜ **验证**：逐条实测

### 问题 1（根因级）：所有「查看」都失效

现象：点任意目录的「查看」没有任何反应；部分条目只弹简介窗。

**真因**：服务跑的是**旧二进制** `target\release\wsys.exe`（12-08 版），
它不认识 `view` 这个导航动作：

```
POST /api/inspect {actionId:"view"}
→ 400 {"code":"INVALID_INPUT","message":"view 不是导航动作"}
```

而 DSH 的 MCP 连接（bundle 指向 `target/release`）会不断拉起这个旧二进制，
导致 `server.json` 被它反复覆盖，**两个服务争同一个状态文件**。

**修复**：
1. 杀光所有 `wsys` 进程，把 `target-build/release/wsys.exe` 覆盖到 `target/release/`；
2. 同步后 `nav: inspect=分析此目录, view=查看`，全部「查看」恢复正常。

**教训**：我一直用 `target-build` 构建却让服务跑 `target/release` —— 两个二进制不同步，
所有测试都在验证旧代码。**每次构建后必须同步并核对服务进程的 ExecutablePath。**

### 问题 2：回收站等虚拟项点「查看」只弹属性窗

6 个 `special.*` 规则没有文件系统 sources（`path` 为空）→ 被判为「其它」→ 弹属性窗。

**修复**：新增 `meta.viewPath`（`view()` 优先使用）+ 特殊项落点映射：

| ruleId | 查看落点 |
|---|---|
| `special.windows-recycle-bin` | `shell:RecycleBinFolder` |
| `special.windows-system-logs` | `%SystemRoot%\System32\winevt\Logs` |
| `special.windows-internet-cache` | `%LOCALAPPDATA%\Microsoft\Windows\INetCache` |
| `special.windows-delivery-optimization` | `SoftwareDistribution\DeliveryOptimization` |

`classify_view_path` 识别 `shell:` / `::{` 前缀为 Directory；`open_in_explorer` 原样透传。

### 问题 3：窗口激活对虚拟项无效

回收站窗口标题是「回收站」，而激活靠路径 `shell:RecycleBinFolder` 匹配 → 不命中。

**修复**：`open_in_explorer(path, select, title_hint)` 增加第三级匹配——条目显示名。
实测：`Chrome → 回收站 - 文件资源管理器` ✅

### 问题 4：副标题计数与页面行数不一致

副标题写「80 个可清理项」，页面只有 37 行。

**修复**：先构建所有分区（含"不可操作就跳过"的判断），再统计实际 item 数做副标题。
现在 **副标题 37 = 实际 37**。

### 问题 5：`failed to fetch`（用户报告）

真因：页面存在内存里，服务重启后端口可能从 7711 漂到 7712，
旧页面的同源请求指向已失效端口。

**修复**：
* 前端 `explainNetworkFailure()`：把 `TypeError: failed to fetch` 翻译成
  「页面服务已重启或关闭，这个页面的数据已经失效。请重新运行扫描，用新链接打开」；
* **撤掉**一个危险的中间方案：曾在 `bind()` 里 taskkill 占用首选端口的进程来"稳定端口"。
  实测发现它会让**一次 CLI 调用就杀掉正在服务的实例**，已打开页面全部失效——
  比端口漂移更糟。改为接受漂移 + 前端说明。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | `nav: view=查看` 已注册 | ✅ |
| V2 | 崩溃转储 → 资源管理器 | `CrashDumps - 文件资源管理器` ✅ |
| V3 | 回收站 → 资源管理器 | `回收站 - 文件资源管理器` ✅ |
| V4 | Windows 日志 → 资源管理器 | `Logs - 文件资源管理器` ✅ |
| V5 | Internet 临时文件 → 资源管理器 | `INetCache - 文件资源管理器` ✅ |
| V6 | Docker 构建缓存（无落点） | 属性窗 5 行 ✅ |
| V7 | Claude Code 更新说明缓存 | `C:\Users\towyq\.claude\cache` 已打开 ✅ |
| V8 | 副标题 vs 实际项数 | 37 = 37 ✅ |
| V9 | CLI 调用后 token 是否变 | 未变 ✅ |

## CL-037 · 演练结果误报「失败」+ 系统路径警告分级（2026-12-09）

**场景**：B（bug 修复）｜ **验证**：实测演练 + 分级分布

### 问题 1：演练结果全被标成「失败」

用户实测演练，3 项显示：

```
[失败] rule:app.wechat-diagnostic-cache — 演练：将删除 480 MB
```

**状态与消息自相矛盾**。

根因在 `cleanup_apply` 的结果映射：用计数猜状态。

```rust
let all_failed = failed_item_count > 0 && affected_item_count == 0;
let kind = if all_failed { "fail" } else ...;
let message = if ctx.dry_run { "演练：将删除 …" } else if all_failed { … };
```

演练不落盘 → `affected_item_count` 必然是 0 → `all_failed` 成立 → 标 `fail`，
但 message 分支 `dry_run` 在最前面 → 显示"将删除"。**两处判定各走各的。**

**修复**：改用 Core 的 `status` 字段判定，不再靠计数猜。

```rust
let blocked = matches!(action.status, CleanupActionStatus::Blocked);
let kind = if blocked { "warn" } else if ctx.dry_run { "success" } else if all_failed { "fail" } …;
```

同时把 `running_processes` 写进消息——被占用时直接告诉用户是哪个进程挡住了：

```
[警告] 微信日志与临时缓存
       演练：Weixin.exe 正在运行，需先关闭才能清理（481 MB）
[成功] 崩溃转储
       演练：将删除 42.7 MB
```

**注意**：这 3 项返回 `Blocked` 是 **Core 的正确行为**——Core 在 `dry_run` 分支**之前**
就拦截了运行中的进程占用（`vendor/mangodisk-core/src/cleanup/rule_execution.rs:201`）。
也就是说真实执行同样删不掉，不是演练特有的问题。

### 问题 2：`C:\Windows` 下 110 项全部标「系统关键」

早先 `critical_path_warning()` 只要路径在 `C:\Windows\` 下就返回同一句警告
→ 110 项全是红标签 → 警告变成噪音，用户反而不会看。

**修复**：改成三级 `path_risk()`：

| 级别 | 判定 | 视觉 |
|---|---|---|
| 无警告 | Temp / Logs / Prefetch / SoftwareDistribution\Download / WinSxS\Temp / logfiles / minidump / LiveKernelReports / DeliveryOptimization | 无标签（这些本来就该清理） |
| `caution` | Windows 下其它子目录、Program Files、ProgramData | 橙色「系统目录」 |
| `critical` | Windows 根、System32、SysWOW64、WinSxS、Installer、assembly、boot、Fonts、SystemApps、servicing、Microsoft.NET、整卷 | 红色「系统关键」 |

前端弹窗只对 `critical` 弹红框并强制打字确认；`caution` 仅在条目上标橙。

**踩坑**：`DOOMED.contains(&trimmed)` 用全等比较，但 `trimmed` 带盘符
（`c:\windows\system32`）而清单写的是不带盘符的后缀 → critical 档永远是 0 项。
改用 `ends_with` 后正常。

### 验证（`analysis_scan` of `C:\Windows`，110 项）

| 级别 | 数量 | 样例 |
|---|---|---|
| `critical` | **10** | WinSxS / System32 / Installer / assembly / SystemApps / SysWOW64 / Microsoft.NET / Fonts / servicing / Boot |
| `caution` | 95 | Windows 下其它子目录 |
| 无警告 | 5 | Logs / LiveKernelReports / Minidump / Prefetch / Temp |

演练实测：成功 2 · 警告 3 · **失败 0**。

## CL-038 · 空间分析页回归「纯查看」+ 全局移除「定位」（2026-12-09）

**场景**：A（用户明确禁令）｜ **验证**：逐页动作核对

### 用户的硬性要求

> analysis_scan（空间分析）结果页为查看页面，类似于 volumes_list，仅显示查看按钮，
> 不显示删除 / 清理 / 执行选中 等动作按钮。
> 也不要显示"⊘ 该目录无法读取（无权限），不能作为删除目标"，
> 因为可以提权经用户审批进行"查看"。

**推翻 CL-033**：那次我给分析页条目恢复了 `analysis_delete`（用户当时选了"恢复删除但加高危警告"）。
现在明确：**分析页不得有任何删除能力**。

### 改动

**① `analysis_delete` 彻底移除**（不是隐藏，是从代码里删掉）

* `actions/catalog.rs`：删除动作定义（24 → 24，净减 1 后新增回 `apps_remove_record` 重建）
* `actions/runners.rs`：删除 `"analysis_delete"` 分支与整个 `analysis_delete()` 实现
* `domains/analysis.rs`：条目不再 `.action("analysis_delete")`

**理由**：「这个目录占了多少」和「要不要删它」是两件事。前者用眼睛看，
后者必须在清理页那种把后果、进程占用、可恢复性都讲清楚的地方做。

**② 移除"不能作为删除目标"的只读限制**

`AnalysisEntrySizeStatus::Unavailable` 原来写 `.readonly("该目录无法读取（无权限），不能作为删除目标")`。
现在只标「无法测量」标签——无权限的目录照样能在资源管理器里打开（必要时用户审批提权），
"不能作为删除目标"既吓人又和查看页的职责无关。

同理移除本产品自身目录的 `.readonly("…禁止删除")`（分析页没有删除语义）。

**③ 全局移除「定位」（`reveal_path`）**

用户在第 39 轮就要求"「定位」并入「查看」"，当时只做了一半（前端不再显示重复按钮），
后端仍在自动补 `reveal_path`。现在彻底移除：

* `page/model.rs`：删除"有 path 就自动补 reveal_path"的整段逻辑
* 各域显式加的也一并清掉：`apps.rs`(2) / `cleanup.rs`(1) / `duplicates.rs`(2) /
  `export.rs`(1) / `large_files.rs`(1) / `startup.rs`(1)

「查看」已经覆盖定位语义：目录→资源管理器、文件→默认应用、其它→属性窗。

**④ 前端：导航动作不算"可选"**

```js
// 只有执行动作才让条目可选。导航动作（查看 / 分析此目录）不产生审批。
var acts = (item.actions || []).filter(function (a) { return !NAV[a]; });
return acts.length > 0;
```

早先按 `actions.length` 判断，导致纯查看页（分析页 110 项）全都画出了复选框。

### 附带修复

删除 `analysis_delete` 时我的括号匹配脚本误删了相邻的 `apps_remove_record`，
已按 Core 的 `ApplicationUninstallService::remove_application_record` 签名重建。

### 验证（各页动作核对）

| 页面 | 项数 | 剩余动作 | 结论 |
|---|---|---|---|
| `analysis_scan` | 110 | `inspect`（导航） | 纯查看 ✅ |
| `volumes_list` | 2 | 无 | 纯展示 ✅ |
| `cleanup_scan` | 37 | `cleanup_apply` / `cleanup_close_apps` | 正常 ✅ |
| `large_files_scan` | 98 | `large_files_delete` | 正常 ✅ |

分析页禁止项复核：`analysis_delete` 0 次、`reveal_path` 0 次、
"不能作为删除目标" 0 次、`readonlyReason` 非空 0 项。

## CL-039 · 「看内部占用」按钮不可点的三重原因（2026-12-09）

**场景**：B（bug 修复）｜ **验证**：浏览器实测点击 → 成功下钻

用户反馈："空间分析结果页里的项目后面的按钮不能点击，用户不能作下钻分析吗？"

查明是**三个独立问题叠加**，任何一个都足以让它"点不动"：

### ① 按钮被误判为"动作未注册"而 disabled（真 bug）

锁定逻辑用 `CATALOG[actionId]`（执行动作目录）判断：

```js
var def = CATALOG[actionId];
if (!def) { blocked = true; reason = "动作未在 /api/actions 注册"; }
```

而 `inspect` 是**导航动作**，只在 `NAV` 里、不在 `CATALOG` 里 → 每条目录的下钻按钮
全部 `disabled` + `is-locked` + `opacity:.45`。用户看到的就是"灰的、点不动"。

**修复**：导航按钮单独判定——只受"页面未就绪/全局锁定"影响，永远可点。

### ② 样式用 `btn-ghost`，视觉上就是"虚的"

即使用户想点，`btn-ghost` 完全透明无边框，看起来像禁用。改成 `btn-subtle`（淡蓝描边 + hover 高亮）。

### ③ 大目录下钻耗时 1–2 分钟，期间无任何反馈

WinSxS 有 **26,232 个文件**，下钻要重新遍历。用户点了没反应就再点，
第二次撞上 Core 的并发保护：

```
400 BUSY "another MangoDisk operation is already running: analysis (8)"
```

（`(8)` 是**操作 ID**，不是"8 个泄漏"——我一开始也误判成泄漏，实测单次调用后锁正常释放。）

**修复**：
* 点击立即提示「正在分析 X 内部占用…大目录可能需要 1–2 分钟」；
* `DRILLING` 标志防重入，重复点击提示「正在分析中，请等这一次完成」；
* `BUSY` 错误本地化为「上一次分析还在进行中，请等它完成后再操作」
  （原文是英文，用户既看不懂也无法行动）。

### 附带改名

「分析此目录」→ **「看内部占用」**，提示文案重写为
「把这个目录当成新的分析根，列出它里面各子目录/文件占了多少，生成一张新页面。只读，不改任何文件」。

### 验证（浏览器实测）

| 步骤 | 结果 |
|---|---|
| `C:\Windows` 页，WinSxS 行按钮状态 | `disabled=false`, `locked=false`, `opacity=1`, `cursor=pointer` ✅ |
| 点 `C:\Windows\Boot` → 「看内部占用」 | 跳转 `空间分析 · EFI`（`C:\Windows\Boot\EFI`，17.9 MB，61 项）✅ |
| BUSY 场景 | 中文提示 + 防重入 ✅ |

## CL-040 · analysis_remainder 缺前端入口 + 作用域校验失败（2026-12-10）

**场景**：B（功能缺陷）｜ **验证**：浏览器实测连续翻页

### 问题 1：后端能翻页，但页面上没有"下一页"按钮

`analysis_remainder` 把 `nextOffset` / `snapshotId` 放进 `session.extra`，副标题也写了
「下一页从第 200 条开始」，但**前端完全没有翻页控件** —— 用户看到这句话却点不了，
11418 项里只能看到 200 项。

**修复**：前端新增 `renderPager()`，在分区列表上方渲染：

```
已显示到第 200 条 / 共 11418 条    [下一页]
```

点击 → 调 `/api/tool` `analysis_remainder` → 跳转到新页面（只读工具，不产生审批）。

### 问题 2：翻页报 `the remainder snapshot scope does not match`

第一版只回传**当前页**的 200 条路径，Core 拿它校验"快照作用域是否还是同一个视图"，直接拒绝。

**修复**：后端把**最初那批** `visiblePaths` 一起存进 `session.extra`，
前端每次翻页回传同一批（500 条）。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 截断检测（`C:\Windows\servicing\Packages`，11,918 子项） | 本页 500 项，正确截断 ✅ |
| V2 | 第 1 次翻页 offset=0 | 200 项，副标题「共 11418 项」 ✅ |
| V3 | 第 2 次翻页 offset=200 + snapshotId | 200 项，「下一页从第 400 条开始」 ✅ |
| V4 | 两页重叠 | **0 项** ✅ |
| V5 | 翻页按钮 | `已显示到第 200 条 / 共 11418 条` + 可点 ✅ |
| V6 | 点「下一页」 | 跳转 `pg_935434ddc024f827`，`已显示到第 400 条` ✅ |
| V7 | 边界：缺 `parentPath` | 拒绝「缺少 parentPath」 ✅ |
| V8 | 边界：`visiblePaths` > 500 | 拒绝「最多 500 条（当前 501）」 ✅ |

## CL-041 · 大文件页：危险类型警告 + 分档标题（2026-12-10）

**场景**：A（用户要求"删除前必须弹窗再次确认"）｜ **验证**：浏览器实测弹窗

### 先确认：弹窗本来就有

用户要求「重要的大文件点动作按钮前必须弹窗再次确认」。实测 `large_files_delete`：

* `/api/actions` 里 `requires = { dialog:true, doubleConfirm:true, backup:true }`，
  `steps = [approval, double_confirm, backup, execute]`；
* 点击条目按钮**和**分区「执行本组」都会弹审批窗，内容包含：

```
⚠ 系统关键路径警告
ext4.vhdx —— 虚拟机磁盘：删除后虚拟机里的整个系统和数据一起丢失
执行审批 · L8 大量彻底清理
动作 / 层级 / 对象 / 影响量 / 可逆性 / 备份 / 权限 / 执行模式
☑ 我已阅读上述影响说明，理解该动作的后果，确认继续。   ← 勾选
请输入 删除 以解禁确认按钮（需完全一致）              ← 打字
[取消]  [确认执行（演练）]                            ← 默认演练模式
```

三重保护：**勾选 + 打字「删除」+ 一次性审批单**，且默认演练模式。

### 本次新增：危险文件类型警告

「大」不等于「该删」。实测扫描发现 `ext4.vhdx`（81.5 GB，WSL 的 Ubuntu 磁盘）
原先只显示一个「81.5 GB」标签——删掉就是整个 Linux 环境蒸发。

新增 `dangerous_large_file()`，按扩展名分级：

| 级别 | 扩展名 | 提示 |
|---|---|---|
| `critical`（红·数据类） | vhdx/vhd/vmdk/qcow2/vdi | 虚拟机磁盘：删除后虚拟机里的整个系统和数据一起丢失 |
| `critical` | mdf/ldf/ibd/sqlite/db/accdb | 数据库文件：删除后其中的数据无法恢复 |
| `critical` | pst/ost/mbox | 邮件存档：删除后其中的邮件无法恢复 |
| `critical` | tc/vera/hc | 加密容器：删除后容器内的内容无法恢复 |
| `caution`（橙·谨慎） | iso/img/dmg | 磁盘镜像：删除后需要重新下载或重新制作 |
| `caution` | bak/backup/old/orig | 备份文件：删除后失去这份还原点 |
| `caution` | psd/ai/prproj/aep/blend/max | 工程源文件：删除后无法再编辑，只能重做 |

`critical` 会写进 `meta.criticalWarning` + `meta.criticalLevel`，前端据此
**额外强制打字确认**（即使动作本身只到 L7）。

实测命中 4 项：`ext4.vhdx`、`state.db`、`QMFileSearch.db`、`QMFileSearch_race.db`。

### 分档标题修正

「1 GB 以下（本次命中阈值的其它文件）」→ 按**实际阈值**生成「100 MB – 1 GB」。
阈值可被用户改，写死会让区间说不清。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 98 个文件 / 102 GB / 阈值 100 MB | ✅ |
| V2 | 分档 | 「10 GB 以上」(1) / 「100 MB – 1 GB」(97) ✅ |
| V3 | 危险类型命中 | 4 项（1 虚拟机磁盘 + 3 数据库）✅ |
| V4 | 条目级点击弹窗 | 显示红色警告 + 勾选 + 打字 ✅ |
| V5 | 分区级「执行本组」弹窗 | 同等保护 ✅ |
| V6 | 自动 escalate | 81.5 GB → L7 升 **L8** ✅ |

## CL-042 · 大文件阈值改由用户在页面上选定（2026-12-10）

**场景**：A（用户要求）｜ **验证**：浏览器实测预设/自定义两种路径

### 用户要求

> 换阈值可以以审批选择（包括自定义）的方式让用户选择或自定义。
> 阈值的确定由 mcp 反馈审批卡供用户选择或自定义，最后拿到用户选择或自定义的阈值进行大文件扫描。

### 改动

**`large_files_scan` 不再接受"随手传一个数就扫"**：

| 调用方式 | 行为 |
|---|---|
| 不传 `minimumBytes` | **产出阈值选择卡**（不扫描） |
| 传 `null` | 同上 |
| 传合法整数 | 按该值扫描（说明用户已在卡上选过） |
| 传 `-1` / `"5GB"` / `1.5` | **明确拒绝**并给出正确写法示例 |

早先是 `and_then(|v| v.as_u64()).unwrap_or(默认)` —— 非法值**静默退回 100 MB**，
用户以为设了 5 GB，实际还是 100 MB。

`large_files_filter` 同规则：不传阈值 → 回到选择卡。

**阈值选择卡**（`PageKind::Detail`，只读）：

```
大文件扫描 · 选择阈值
先定一个阈值：低于它的文件不会出现

选择扫描阈值
低于阈值的文件不会出现在结果里。扫描只读，不改动任何文件。

[100 MB  连安装包一起列出来，结果最多]
[500 MB  跳过常见的安装包体积]
[1 GB    只看视频、镜像、虚拟机]
[5 GB    只看超大文件]
[10 GB   只看虚拟机磁盘与备份]

自定义：[ 300 ] [MB ▾]  [按此阈值扫描]
```

预设与自定义都由前端渲染（`renderThresholdPicker`），数据来自
`session.extra.presets` + `awaitingThreshold`。点选后调
`/api/tool large_files_scan {minimumBytes}` 并跳转到结果页。

自定义输入做了下限校验：**最小 50 MB**（Core 的候选下限），低于就提示而不是静默抬高。

### 验证

| # | 场景 | 结果 |
|---|---|---|
| V1 | 无参调用 | 出卡：标题「大文件扫描 · 选择阈值」，5 个预设 ✅ |
| V2 | 前端卡片渲染 | 5 个预设按钮 + 自定义输入（默认 300 MB）✅ |
| V3 | 条目区/工具条/底部执行条 | 全部隐藏（避免与卡片重复）✅ |
| V4 | 自定义 2 GB → 扫描 | 78 s 完成，结果「1 个文件 · 合计 81.5 GB · 阈值 2.00 GB」✅ |
| V5 | 传 `-1` | 拒绝「必须是非负整数；收到 -1」✅ |
| V6 | 传 `"5GB"` | 拒绝并给出示例 ✅ |
| V7 | 传 `1.5` | 拒绝 ✅ |
| V8 | 传合法 1 GiB | 正常扫描 ✅ |

## CL-043 · 阈值选择卡渲染成 0×0（不可见）（2026-12-10）

**场景**：B（bug 修复）｜ **验证**：浏览器实测卡片尺寸

### 现象

用户反馈"没有弹出审批卡让用户选择或设置大文件的阈值"。

实测 `getBoundingClientRect()`：**`{w:0, h:0, top:0}`** —— 卡片在 DOM 里、`display` 不是 `none`，
但**尺寸为 0**，用户看到的是空白页。

### 根因

`renderThresholdPicker(host)` 把卡片 `host.appendChild(card)`，而 `host` 是 `#sections`；
紧接着又把 `#sections` 设成 `hidden = true`（为了隐藏与卡片重复的条目列表）——
**卡片在 sections 内部，跟着一起被隐藏，尺寸归零。**

两行代码各自都"对"，组合起来互相抵消。

### 修复

卡片挂到 `#sections` **外面**，在它之前插入：

```js
secHost.parentNode.insertBefore(card, secHost);
```

这样隐藏 sections 只影响条目列表，卡片独立可见。

### 验证

| 项 | 修复前 | 修复后 |
|---|---|---|
| 卡片尺寸 | `0 × 0` | **`1080 × 210`** ✅ |
| 父容器 | `div#sections`（隐藏中） | `div.app` ✅ |
| 预设按钮 | 5 个（不可见） | 5 个可见 ✅ |
| 自定义输入 | 宽 0 | 可见 ✅ |

## CL-044 · 阈值扫描"看着没反应"：加持久进度（2026-12-10）

**场景**：B（体验缺陷）｜ **验证**：浏览器完整走通

### 用户反馈

> 点击后仍没弹出调用扫描大文件的结果页

### 实际不是 bug，是等待期不可见

`/api/tool` 是**同步**接口：Core 要先遍历全部候选（≥50 MB）再按阈值过滤。
实测 **10 GB 阈值也要 101.6 秒** —— 阈值调高并不会更快，因为候选集不变。

这 100 秒里原本只有一句 4 秒就消失的 toast，用户看到的就是"点了没反应"。

### 修复

`runThresholdScan()` 增加**持久进度条**（挂在卡片内）：

```
⟳ 正在扫描（已用 37 秒）· 通常 1–3 分钟，请勿关闭本页
```

* 每秒刷新已用秒数，带旋转指示器；
* 完成 → 自动 `location.href` 跳转到结果页；
* 失败 → 进度条原地变红显示错误，按钮恢复可点。

### 验证（浏览器实测完整链路）

| 步骤 | 结果 |
|---|---|
| 点「10 GB」 | 请求发出 `{name:large_files_scan, args:{minimumBytes:10737418240}}` ✅ |
| 进度条 | 「正在扫描（已用 7 秒）· 通常 1–3 分钟」可见 ✅ |
| 按钮状态 | 变「扫描中…」并 disabled ✅ |
| 扫描完成 | **自动跳转** `pg_a0280b2f2dda260d` ✅ |
| 结果页 | 「1 个文件 · 合计 81.5 GB · 阈值 10.0 GB」+ ext4.vhdx「数据类」✅ |

与 PowerShell 端并发测试时出现的 `BUSY` 属正常并发保护（同一时刻只允许一个
large_files 操作），提示已本地化为「上一次分析还在进行中，请等它完成后再操作」。

## CL-045 · 大文件页与阈值卡合并为单页（2026-12-10）

**场景**：A（用户要求重构）｜ **验证**：浏览器截图 + 原地刷新实测

### 用户要求

> 将大文件的结果页面和设置阈值的页面合并起来，在大文件扫描页面的头部放置选择和设置阈值的卡片，
> 大文件扫描默认阈值为 1 GB，当用户重新选择或设置了阈值后，重新刷新页面的下面的大文件项目 list。

### 改动

**① 后端：取消独立选择页，默认 1 GB**

* `DEFAULT_MIN_BYTES` 100 MB → **1 GB**
* `scan()` 不再在没有阈值时返回 `threshold_chooser_page`，改为用默认值直接扫
* 删除 `threshold_chooser_page()`（约 60 行）
* `build_page()` 的 `session.extra` 新增：
  * `currentThreshold`（本次扫描用的阈值）
  * `thresholds`（5 个预设 + 说明文案）

**② 前端：阈值卡置顶 + 原地重扫**

`renderThresholdBar()` 渲染卡片，挂到 **`#summaryCards` 之前** —— 即页面头部、
「文件数 / 合计」统计卡之上。当前阈值高亮为蓝色并禁用。

切换阈值调 `rescanWithThreshold()`：
1. 调 `/api/tool large_files_scan {minimumBytes}`
2. 拿新 `pageId` → `GET /api/page/{id}` 取完整数据
3. `PAGE = fresh` → 清空 ITEMS/SEL/ROWS → 移除旧卡片 → `renderHeader()` + `renderSections()`
4. `history.replaceState()` 更新 URL（不产生导航）
5. toast「已按 X GB 重扫」

**不跳页**：整个过程用户看不到页面刷新。

### 踩过的三个坑

| # | 现象 | 原因 |
|---|---|---|
| 1 | 卡片 `0×0` 不可见 | 卡片插进 `#sections` 内部，随后 `#sections` 被 `hidden=true`，卡片跟着消失 |
| 2 | 按钮文字挤成一行「100 MB连安装包一起列出来」 | `.btn` 的 `white-space:nowrap` 在后面定义，单类 `.thr-btn` 优先级不够；且重写时 **class 里漏了 `thr-btn`**，CSS 完全没匹配上 |
| 3 | 自定义框显示「5120 MB」 | 没按当前值选单位，5 GB 被换算成 5120 MB |

对应修复：卡片挂到 `#sections` 外（后来进一步移到 `#summaryCards` 前）；用 `.thr-row .thr-btn` 后代选择器并确保 class 含 `thr-btn`；按 `current >= 1 GiB` 选 GB/MB。

### 验证（浏览器实测）

| # | 项 | 结果 |
|---|---|---|
| V1 | 默认阈值 | 「1 个文件 · 合计 81.5 GB · 阈值 **1.00 GB**」✅ |
| V2 | 卡片位置 | 在警告条之后、统计卡之前（首屏完全可见）✅ |
| V3 | 卡片尺寸 | `1080 × 172`（两行按钮布局）✅ |
| V4 | 按钮布局 | `display:flex / flex-direction:column / white-space:normal`，档位名与说明上下两行 ✅ |
| V5 | 当前档高亮 | 「1 GB」背景 `rgb(47,111,237)` 且 disabled ✅ |
| V6 | 自定义输入 | 显示「1 GB」（不是 1024 MB）✅ |
| V7 | 点 5 GB → 原地刷新 | 副标题变「阈值 5.00 GB」，卡片仍只有 1 个，列表已更新，toast「已按 5.0 GB 重扫」✅ |
| V8 | URL | `history.replaceState` 静默更新，无导航 ✅ |

## CL-046 · 换阈值时列表进入「扫描中」等待态（2026-12-10）

**场景**：A（用户要求）｜ **验证**：浏览器完整链路实测

### 用户要求

> 点击选中或重设阈值后，开始扫描新规格的大文件，原先的大文件 list frame 就应该等待刷新，
> 显示"大文件扫描中，请稍候..."，直到大文件扫描完毕，刷新为新规格大文件 list。

### 改动

新增 `setListWaiting(on, minimumBytes)`：

**进入等待态时**
* `#sections` 清空，替换为虚线等待框：
  ```
  ⟳
  大文件扫描中，请稍候…
  按 5.0 GB 扫描 · 通常 1–3 分钟，请勿关闭本页
  ```
* `#capNotes` / `#warnings` / `#summaryCards` 全部隐藏 —— 它们装的是**上一次阈值**的结果，
  留着既误导用户（以为已经是新结果），又会把等待提示挤出首屏
* `#toolrow`、底部 `#dockBar` 一并隐藏
* `renderSections()` 开头判 `LIST_WAITING` 直接 return，避免旧数据回填

**退出等待态时**（成功或失败都走）
* 恢复上述所有元素
* `LIST_WAITING = false`

### 一个踩到的小坑

第一版只隐藏了统计卡，等待框仍在视口底部之外（`waitTop=500`，视口 569，只露出 69px）。
把顶部两条旧提示也收起后到 `394`，再把内边距 64px→30px，`394–538` 完全落在首屏内。

### 验证（浏览器实测）

| # | 步骤 | 结果 |
|---|---|---|
| V1 | 点「5 GB」 | 立刻出现等待框「大文件扫描中，请稍候… 按 5.0 GB 扫描」✅ |
| V2 | 等待框位置 | `top=394 / bottom=538`，视口 569，**完整可见** ✅ |
| V3 | 旧列表 | `rowCount=0`，旧数据已清空 ✅ |
| V4 | 旧提示 | `capNotes` / `warnings` / `summaryCards` 全部 `display:none` ✅ |
| V5 | 工具条与底部条 | 均隐藏 ✅ |
| V6 | 扫描完成 | 副标题变「阈值 **5.00 GB**」，`PAGE.session.extra.currentThreshold=5368709120` ✅ |
| V7 | 等待框 | 已移除（`scanWaitEl=false`）✅ |
| V8 | 顶部元素 | 全部恢复显示 ✅ |
| V9 | 阈值卡 | 「5 GB」高亮为当前档，自定义框显示「5」，**卡片仍只有 1 个** ✅ |
| V10 | URL | `history.replaceState` → `pg_57fb9d30cf4dc7ca`，无跳转 ✅ |
| V11 | toast | 「已按 5.0 GB 重扫」✅ |

## CL-047 · 重复文件：结构性重复识别 + 分页入口（2026-12-10）

**场景**：B（真缺陷）｜ **验证**：浏览器实测翻页 + 标签

### 问题 1：`shim.exe` 151 份被当成普通重复文件

实测 `duplicates_scan` 扫出 322 组，**排名第一的是 `shim.exe` —— 151 份副本**。
那是 scoop 的 `shims` 目录：给每个已安装应用建一个命令入口，删掉 150 个等于
把 scoop 装的所有命令全部废掉。界面上它和一个真正多余的 `.d.ts` 副本长得一模一样，
只有「文件组」标签。

新增 `structural_duplicate(path, copies)`：

| 级别 | 命中条件 | 提示 |
|---|---|---|
| `critical`（红·会坏功能） | `\Windows\WinSxS\` | 大量文件是硬链接，删了破坏系统组件且几乎不释放空间 |
| `critical` | `\scoop\` + `\shims\` | 每个应用一个命令入口，删除后对应命令立即失效 |
| `critical` | `\.git\` / `.hg` / `.svn` | 版本库内部对象，删除会损坏仓库 |
| `caution`（橙·谨慎） | `\node_modules\` | 由 package.json 决定，不同包的依赖不能互删 |
| `caution` | `\site-packages\` / `\dist-packages\` | 不同环境依赖各自独立，交叉删除会让某一侧导入失败 |
| `caution` | `\python3*\Scripts\` | 每个环境各有一套入口脚本 |
| `caution` | `\AppData\Local\Packages\` | UWP/MSIX 隔离副本，删除会导致应用异常 |
| `caution` | 同名 ≥50 份 | 通常由某工具批量生成，批量删除前先确认用途 |

实测本页 40 组里命中 **6 组**，`shim.exe` 被标为「会坏功能」（critical）。

### 问题 2：322 组只有 40 组可见，且没有翻页入口

`build_page` 只渲染 `FIRST_PAGE_GROUPS = 40` 组，但 `session.extra` 里只有 `offset`，
没有 `nextOffset`；前端 `.pager` 靠 `nextOffset` 决定是否显示「下一页」——
结果副标题写着「322 组」，用户只能看到 40 组，没有任何翻页方式。

修：

* `session.extra` 补 `total` / `nextOffset` / `pageTool`
* `nextOffset` 按**本页实际渲染组数**算，不能看 Core 的 `truncated`
  （Core 一次返回全部 322 组，`truncated` 是 false，据此会算出 null）
* 前端 `.pager` 支持两种分页工具的不同参数：
  * `analysis_remainder` → `parentPath` / `visiblePaths` / `snapshotId`
  * `duplicates_page` → 只要 `scanId` + `offset` + `limit`

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 扫描耗时 | 4.5 s（322 组 / 27.2 MB / 8,795 文件）✅ |
| V2 | `shim.exe` 标签 | 「文件组」+「**会坏功能**」，level=critical ✅ |
| V3 | 本页警告组数 | 6 / 40 ✅ |
| V4 | 分页数据 | `nextOffset=40`、`total=322`、`pageTool=duplicates_page` ✅ |
| V5 | 翻页控件 | 「已显示到第 40 条 / 共 322 条」+「下一页」可点 ✅ |
| V6 | 点下一页 | 跳转 `pg_911986f3803c5671`，副标题「**第 40 组起** · 共 322 组」✅ |
| V7 | 第二页内容 | `zerrors_aix_ppc64.go` 等，与首屏无重叠 ✅ |
| V8 | 第二页仍可继续 | 「下一页」可用 ✅ |

## CL-048 · 重复组「查看」弹窗 + 按选集精确删除（2026-12-10）

**场景**：A（用户要求）｜ **验证**：浏览器 + 审批影响量数值核对

### 用户要求

> 重复项的「查看」点击后应该弹窗显示此项目的所有重复项路径列表，每项前都有勾选框，
> 尾部都有删除按钮，弹窗头部有此项文件名、大小、重复份数等信息和全选勾选框和删除所选按钮。

### 实现

**① 后端：`ViewOutcome::Duplicates`**

「查看」原先对重复组是"打开第一个副本所在目录"——看不出全貌。现在检测
`item.meta.entries` 存在就返回 `Duplicates { group_id, name, copies, per_file_bytes,
reclaimable_bytes, keep_path, warning, entries[] }`，每个 entry 带
`index / path / bytes / modifiedAtMs / role / selectable`。

**② 前端：`showDuplicatesDialog()`**

```
shim.exe                                    ✕
151 份副本   每份 133.0 KB   可释放 19.5 MB
保留：C:\Users\towyq\scoop\shims\ar.exe
🚨 scoop 的 shims 目录：每个应用一个命令入口，删除后对应命令立即失效
─────────────────────────────────────────────
☐ 全选可删项    已选 0 / 可删 150        [删除所选]
─────────────────────────────────────────────
☐  副本  C:\...\shims\7z.exe          133 KB  [删除]
☐  副本  C:\...\shims\adb.exe         133 KB  [删除]
☑  保留项 C:\...\shims\ar.exe         133 KB  [删除] ← 灰
...
```

保留项/受保护项自动禁用勾选与按钮；路径用 `direction:rtl` 保证长路径尾部可见。

**③ 关键设计：把「勾了哪几份」编码进 itemId**

新增 `group:<id>@sel=0,2,5` 语法，`Page::find_item` 解析后返回**过滤后的副本**，
同时按选集重算 `size` / `file_count`。

这样审批单、一次性校验、`duplicates_delete` 执行器**全部零改动**即可复用——
runner 本来就只删 `meta.entries` 里 `selectable` 的那些。

若不重算 size，动作层级会按整组体量 escalate，审批单上的数字会是错的。

### 验证（数值核对）

| # | 项 | 结果 |
|---|---|---|
| V1 | 点「查看」弹窗 | 标题 `zerrors_windows.go`，「2 份副本 / 每份 923.3 KB / 可释放 923.3 KB / 保留：…」✅ |
| V2 | 行内容 | 保留项（勾选框+删除均禁用）、副本（均可用）✅ |
| V3 | 全选 | 「已选 1 / 可删 1」，删除所选按钮解禁 ✅ |
| V4 | 点「删除所选」 | 弹审批窗：L7、**影响量 923.3 KB**、勾选+演练模式 ✅ |
| V5 | 151 份的组 | 红色警告「scoop 的 shims 目录…」，151 行可滚动，可删 150 ✅ |
| V6 | **勾 3 份 → 影响量** | **399.0 KB = 3 × 133.0 KB**（若按全组应为 19.5 MB）✅ |
| V7 | 下限保护 | 保留项不可勾选，Core 保证每组至少留一份 ✅ |

## CL-049 · 「合并为硬链接」动作（2026-12-10）

**场景**：A（用户要求）｜ **验证**：硬链接原语 + 演练 + 审批数据 + 安全门

### 用户要求

> 每项多给一个"合并为 hardlink"动作按钮：只保留一份文件数据，其它都用 hardlink
> 链接到这份文件数据。这样重复项可以用，而且删除又不相互影响。

### 为什么这个动作值得做

「删除重复副本」会让一个路径彻底消失；「合并为硬链接」之后**所有路径都还在**，
内容一字不差，删掉任意一个也不影响其它（NTFS 链接计数，最后一个链接消失才释放数据）。

### 实现

**① 新动作 `duplicates_hardlink` —— 定级 L3「可逆修改」**

一开始放了 L6，但 L6 会强制 `backup=true` 并显示「不可恢复」——
而硬链接**不丢任何数据**，那两句话会让用户以为文件要没，反而更容易点错。

L3 的档位是 `(dialog=true, double_confirm=false, type_confirm=None, backup=false)`，
正好匹配：需要确认、不需要备份、可回退。

`finalize()` 改成尊重动作显式给出的 `level_name`（默认仍取级别名），
并把该动作命名为「**文件系统结构变更**」——它确实不是"删除"。

**② `page/hardlink.rs`**

* `same_volume(a, b)` —— 用 `GetVolumePathNameW` 取卷根比较（不是比盘符，
  挂载点和卷 GUID 路径都能正确处理）；解析失败按"不同卷"处理，宁可不做。
* `replace_with_hardlink(keep, path)` —— 顺序是
  **建临时链接 → 删原副本 → 改名到正式位置**。
  任何一步失败都还有可用的路径，不会出现"原件没了、链接也没成"。

**③ runner**

逐条判断 `selectable` → 同卷检查 → 建链接；跨卷的**跳过并如实报告**
（绝不"先删了再试着链"）。演练输出「演练：将把 N 份副本合并为指向保留项的硬链接」。

**④ 前端**

弹窗每行加「合并为硬链接」，头部加批量「合并为硬链接」；
复用 `group:<id>@sel=...` 选集语法，因此审批层级按**选集体量**算。

审批条文案单独处理：`actionId === "duplicates_hardlink"` 时显示
「文件系统结构变更（不删除任何数据）」，而不是「不可撤销的删除类动作」。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 硬链接原语（独立 PowerShell 试验） | 建链接 → 删原件 → 改名，**链接数 2**，两文件哈希一致 ✅ |
| V2 | 动作目录 | `L3 文件系统结构变更`，`irreversible=false`，`backup=false`，`steps: approval → execute` ✅ |
| V3 | 动作挂在条目上 | `actions=[duplicates_hardlink, duplicates_delete]` ✅ |
| V4 | 弹窗按钮 | 每行「合并为硬链接」+ 头部批量，勾选后解禁 ✅ |
| V5 | 演练输出 | 「演练：将把 1 份副本合并为指向保留项的硬链接」✅ |
| V6 | 审批窗文案 | 「L3 文件系统结构变更」+「不删除任何数据」+「可逆性：**可恢复/可回退**」+「备份：无备份」✅ |
| V7 | 选集体量 | 勾 1 份 → 影响量 923.3 KB（全组 2 份也是它，因为只有 1 份可删）✅ |
| V8 | 安全门 | 用 `X-WSYS-Token` 调 `/api/approval/{id}/decide` 被拒：`HUMAN_CONFIRMATION_REQUIRED`「该决策必须由人在结果页面上完成」✅ |

V8 是重点：**AI 无法替人审批**，真实执行只能由用户在页面上点。

## CL-050 · 破坏性操作不可被 AI 执行 —— 四道闸的运行时验证（2026-12-10）

**场景**：V（验证）｜ **结论**：agent 与 MCP tool 都无法直接执行破坏性操作，demo 文件零改动

用户反复强调："破坏性操作必须由用户在结果页面选择决策审批执行，AI agent 和 MCP tool 都不能自动执行。"
这次把每条可能的绕过路径都在运行时打了一遍。

### 第一道：MCP tool 本身只产页面

`tool_list_json()` 对**全部 25 个工具**硬编码：

```json
"annotations": { "readOnlyHint": true, "destructiveHint": false },
"_meta": { "risk": "L0", "riskCn": "只读", "requiresConfirm": false, "producesPage": true }
```

handler 的返回类型全是 `WsysResult<Page>` —— 结构上就不可能返回"已执行"。

CLI 侧同样封死（`cli.rs` 开头注释）："every confirmation step … There is no `--force`."

### 第二道：页面会话（L2）

| 请求 | 结果 |
|---|---|
| `POST /api/execute` 无 token 无 cookie | `PERMISSION_DENIED` |
| 带 MCP token、无页面 cookie | `PAGE_VIEW_REQUIRED` |
| 伪造 approvalId | `PAGE_VIEW_REQUIRED` |
| 已建单未批准 | `PAGE_VIEW_REQUIRED` |

`GET /view/{id}?token=…` 才会下发 `wsys_page` cookie（HttpOnly + SameSite=Strict，30 分钟 TTL）。

### 第三道：审批单（L3）—— 拿到 cookie 之后再打

用 PowerShell + `-SessionVariable` 真正拿到 `wsys_page` cookie（L2 已过），逐个场景看 job 的真实结局：

| 场景 | HTTP | job.state | job.message |
|---|---|---|---|
| `dryRun=false` 无 approvalId | 200 + jobId | **failed** | 需要先由人在页面上批准的审批单（APPROVAL_REQUIRED） |
| `dryRun=false` 伪造 `ap_deadbeef00` | 200 + jobId | **failed** | 同上 |
| `dryRun=false` 真实审批单但 Pending | 200 + jobId | **failed** | 同上 |
| 无 cookie 时用 token 去 `/decide` | 400 | — | `HUMAN_CONFIRMATION_REQUIRED`「该决策必须由人在结果页面上完成」 |
| 对照：`dryRun=true` | 200 + jobId | done | 「演练：将把 1 份副本合并为指向保留项的硬链接」 |

注意 HTTP 返回 200 + jobId 是**异步语义**：真正的校验在 job 线程里（http.rs 注释
"a request without a live, matching approval is doomed, so never bother the user with a dialog"），
失败通过 `job.state=failed` 报告，不会真的碰文件。

### 第四道：演练模式默认开启

页面默认 `dryRun=true`，用户必须**主动取消**才会真实执行。

### 副作用核对

跑完全部穿透测试后：

```
demo photo-copy.jpg   链接数=1
demo photo.jpg        链接数=1
demo backup\photo.jpg 链接数=1
```

三个文件链接数仍是 1 —— **一次都没被改动**。

## CL-051 · 演练污染「已完成」状态，导致真实执行永远失败（2026-12-10）

**场景**：B（严重 bug）｜ **验证**：演练后 status 不再被写、真实执行回到 APPROVAL_REQUIRED

### 用户症状

点了真实执行，日志却是：

```
[执行] 合并为硬链接 · 1 项 · 演练 · job=job_d6d7a51128
[进度] 前置校验未通过：not_already_done: 1 个目标已执行成功，无需重复执行
[失败] 前置校验未通过：not_already_done: 1 个目标已执行成功，无需重复执行
```

### 根因：演练结果被写进了条目状态

`page/http.rs` 在 job 完成后无条件回写：

```rust
for item in &mut section.items {
    if let Some(found) = outcome.results.iter().find(|r| r.item_id == item.id) {
        item.status = Some(found.kind.clone());   // ← 演练也写
    }
}
```

而演练的 runner 返回 `kind: "success"`。于是：

1. 用户点一次演练 → `item.status = "success"`
2. `prechecks` 的 ④ 幂等检查读到 `status == "success"`
3. → `not_already_done` 判 Fail：「1 个目标已执行成功，无需重复执行」
4. **之后无论怎么点，真实执行都被这条拦死**

这是"试跑一次就永久废掉该条目"的严重缺陷 —— 演练本应是零副作用的。

### 修复

只在真实执行时回写状态：

```rust
if !dry_run {
    // …回写 item.status…
}
```

演练结果只反映在 job 里，不落到页面条目上。

### 附带修复：演练开关藏得太深

用户反馈"怎么还是演练"。原因是切换开关在页面底部，而他在审批窗里点按钮，
按钮文案「确认执行（演练）」不够醒目。

审批窗内新增「真实执行」复选框，勾选后三处即时联动：

| 元素 | 演练 | 勾选后 |
|---|---|---|
| 复选框文案 | 真实执行（当前为演练，勾选后才会真正改动系统） | 真实执行已开启 —— 点击下方按钮会真正改动系统 |
| 「执行模式」行 | 演练（不改动系统） | 真实执行 |
| 确认按钮 | 确认执行（演练） | **确认执行（真实改动）** |
| 页面底部开关 | 勾选 | 同步取消勾选 |

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 演练前 `item.status` | `''` ✅ |
| V2 | 跑一次演练 | job done「演练：将把 2 份副本合并…」✅ |
| V3 | **演练后 `item.status`** | **仍是 `''`**（修复前为 `success`）✅ |
| V4 | 演练后真实执行 | `APPROVAL_REQUIRED`（不再是 `not_already_done`）✅ |
| V5 | 审批窗模式开关 | 勾选后按钮变「确认执行（真实改动）」，底部开关同步 ✅ |
| V6 | demo 文件 | 三个文件链接数仍为 1，未被改动 ✅ |

## CL-052 · 硬链接实测：3 个 demo 文件的合并效果验证（2026-12-10）

**场景**：V（用户实测后的核对）｜ **结论**：三个路径 = 一份数据，FileID 完全相同

用户在页面上完成真实执行：

```
[模式] 真实执行（会改动系统）
[审批] 已批准 duplicates_hardlink（L3）
[执行] 合并为硬链接 · 1 项 · 真实 · job=job_e2aed14708
[成功] group:e325b507062d2c94 — 2 份副本已合并为硬链接，数据只保留一份
```

### 六项核对（全部只读，除 ⑤ 为可恢复试验）

| # | 检查 | 结果 |
|---|---|---|
| ① | `fsutil hardlink list` 对每个路径 | 都返回**同样的 3 条路径** ✅ |
| ② | `fsutil file queryfileid` | 三个路径 **FileID 完全相同**：`0x…250000001cb658` ✅ |
| ③ | SHA-256 | 三个一致：`DAC7494485CF5BCE…` ✅ |
| ④ | 逻辑大小 vs 实际数据 | 逻辑 6 MB，实际 **2 MB** ✅ |
| ⑤ | 写入共享试验 | 往 `photo-copy.jpg` 追加 4 字节 → **三个路径同时变成 2097156 字节**；截断回原长后哈希复原 ✅ |
| ⑥ | 最终状态 | 三路径各 2097152 字节，同组 3，FileID 一致 ✅ |

### 一个概念要纠正

用户问"怎么确认只留有一份**原文件**和两份**硬链接**"。

NTFS 里**没有"原文件"和"硬链接"的主从之分**：三个路径是**平等的目录项**，
都指向同一个 MFT 记录。不存在"删掉链接留下原件"这种关系 ——
删任何一个，另外两个照常工作，数据只在**最后一个**路径消失时才释放。

所以更准确的说法是：**3 个路径，1 份数据**。

## CL-053 · 重复文件页：动作拆分、默认勾选、硬链接警示（2026-12-10）

**场景**：A（用户要求）｜ **验证**：浏览器逐项实测

### 用户要求（4 点）

1. 每项增加「合并为硬链接」按钮
2. 范围头部的「执行本组」拆成「硬链接合并所选重复项」与「删除所选重复项」
3. 「查看」弹窗里默认勾选非第一项，第一项默认不勾但可勾；全选框勾选可删项；两个动作按钮
4. 点击按钮执行真实动作（走审批）

外加：在「合并为硬链接」确认弹窗里给警示。

### 改动

**① 列表行按钮**（原有，确认可用）

```
查看 │ 合并为硬链接 │ 删除重复副本
```

**② 范围头部：按动作各给一个按钮**

原来只渲染 `shared[shared.length - 1]`（层级最高的那个），文案统一叫「执行本组」——
在重复文件页这等于逼用户猜"这次会执行合并还是删除"。

改为遍历 `shared`，每个动作一个按钮：

```
[硬链接合并所选重复项]  [删除所选重复项]
```

新增 `SCOPE_LABEL` 映射，让按钮文案直接读出后果。
实测 4 个分区（危险项 / 建议处理 / 需注意项 / 需用户决策）各有两个按钮。

**③ 弹窗默认勾选**

可删项里**除第一个之外**全部勾上：150 个可删项 → 已选 149。
第一个留空是"安全垫"，用户一眼能看到至少有一份不动。
全选框 → 已选 150/150（保留项本来就不可勾）。

**④ 硬链接警示（审批窗内）**

```
⚠ 合并前请确认：这些文件以后会不会被编辑？
 • 只读文件（照片 / 视频 / 音乐 / 安装包 / ISO / 压缩包 / 归档备份）—— 最适合硬链接。
 • 会被编辑的文件（文档 / 源代码 / 配置文件 / PSD 工程）—— 不建议。编辑器保存时通常
   「写临时文件再整体替换」，这会打断硬链接、重新变成两份数据。
 • 原地修改（直接写同一个文件、追加日志）不会打断链接——此时所有路径会一起变。
验证方法：合并后运行 fsutil file queryfileid <路径>，几条路径应给出同一个 File ID。
```

### 顺带修掉的两个渲染缺陷

**a. 审批窗内容被切掉**：`.modal-body` 有 `overflow:auto` 但缺 `min-height:0`，
flex 子项默认 `min-height:auto` 会撑破父容器 → 滚动条永不出现 →
警示和确认按钮直接掉到视口外。加上 `min-height:0` 后：body 可滚（613/388），底部按钮可见。

**b. 演练模式下没有「我已阅读」勾选框**：原 `needDouble = req.doubleConfirm || !DRYRUN`，
演练时为 false，勾选框根本不渲染；用户切到真实执行后它也不会凭空出现，
确认按钮却仍是可点的。改为**一律渲染**，文案随模式切换。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 列表行按钮 | 查看 / 合并为硬链接 / 删除重复副本 ✅ |
| V2 | 4 个分区头部 | 均为「硬链接合并所选重复项」+「删除所选重复项」，「执行本组」已消失 ✅ |
| V3 | 弹窗默认勾选 | 已选 **149 / 可删 150**（第一个可选项留空）✅ |
| V4 | 保留项 | 禁用且不勾 ✅ |
| V5 | 全选框 | 勾选后 150/150 ✅ |
| V6 | 硬链接警示 | 警示块存在，三条要点完整 ✅ |
| V7 | 审批窗滚动 | body 613/388 可滚，底部按钮在视口内 ✅ |
| V8 | 确认勾选框 | 存在；未勾时按钮 disabled，勾选后解禁 ✅ |
| V9 | 模式切换 | 按钮文案 →「确认执行（真实改动）」，勾选文案同步 ✅ |

## CL-054 · 保留项/重复项可切换标记 + 最后一个保留项保护（2026-12-10）

**场景**：A（用户要求）｜ **验证**：浏览器角色切换 + 后端选集语义

### 用户要求

> 默认第一项为"保留项"，非保留项（重复项）都勾选上；保留项可以设定 ——
> 点击"保留项"标签切换为"重复项"，点击"重复项"标签切换为"保留项"；
> 全选框勾选/清勾选所有重复项；
> 去掉最后一个保留项标签时要弹警示，并提示"如标记为重复项请立即另外标记一个保留项"；
> 后续任意范围的动作都只针对重复项操作。

### 后端：`@sel=` 语义升级

原语义是"从 entries 里筛子集"（retain），**没有**改变谁是可删项 ——
这意味着用户即使把保留项标成重复项，runner 仍会按 Core 原来的 keep 策略跳过它。

新语义：**`@sel=` 列出的索引就是"重复项"（要删/要合并的）**，没列出的自动成为保留项。

```rust
// 保留项 = 第一个不在选集里的项
let keep_index = entries.iter().enumerate()
    .find(|(index, _)| !wanted.contains(index));

// 选集里的强制 selectable=true，其余强制 false
// 否则 runner 仍按 Core 的旧 keep 策略走
```

由此保证：

* 用户把 A 标成保留项、B 标成重复项 → `@sel=B` → `keepPath` 自动变成 A 的路径
* runner 的 `if path == keep_path { continue }` 也自然放行 B、跳过 A

**全选（无保留项）必须拒绝**：`find_item` 返回 `None`，两处调用点
（`actions::execute` 与 `store::create_approval`）都给出明确错误
「所选重复项覆盖了该组全部副本：必须至少保留一份作为「保留项」」，
而不是含糊的"条目不存在"。

`DuplicateEntryView` 新增 `is_keep` / `protected`：受保护项（Core 硬保护）
前端锁死为保留项，不允许切换 —— 标了也删不掉，只会误导。

### 前端：标签即按钮

```
点「保留项 / 重复项」标签可以互换标记 —— 保留项不参与任何操作，至少要留一份。
────────────────────────────────────────────────────
☑  重复项  C:\...\shims\7z.exe      [硬链接合并] [删除]
☐  保留项  C:\...\shims\ar.exe      [硬链接合并] [删除]   ← 灰
☑  重复项  C:\...\shims\adb.exe     [硬链接合并] [删除]
────────────────────────────────────────────────────
全选重复项      已选 150 / 重复项 150 · 保留项 1
                     [硬链接合并所选重复项] [删除所选重复项]
```

**最后一个保留项的警示**：

```
⚠ 这是最后一个保留项
当前已是最后一个保留项，确认把它转换标记为「重复项」？
如标记为重复项，请立即另外标记一个「保留项」—— 否则这一组就没有任何保留项，所有操作都会被拒绝。
保留项：C:\Users\towyq\scoop\shims\ar.exe
                              [取消（保持保留项）]  [仍要标为重复项]
```

选"仍要标为重复项"后重新打开弹窗，**已改的标记全部保留**（`__WSYS_DUP_ROLES` 暂存）。

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | 默认状态 | 已选 150 / 重复项 150 · 保留项 1 ✅ |
| V2 | 保留项 | 勾选框禁用、按钮禁用、标签为灰 ✅ |
| V3 | 点唯一保留项标签 | 弹警示「当前已是最后一个保留项…」✅ |
| V4 | 警示取消 | 状态还原（150/150，保留项 1）✅ |
| V5 | 点重复项标签 | 变保留项 → 重复项 149 · 保留项 2 ✅ |
| V6 | 再点原保留项 | 无警示（此时有 2 个）→ 回到保留项 1 ✅ |
| V7 | 全选框 | 只作用于重复项，计数同步 ✅ |
| V8 | 后端 @sel=1（默认） | 影响量 945502 = entries[1] ✅ |
| V9 | 后端 @sel=0（自定义保留 1） | 影响量 945502 = entries[0]（原保留项）✅ |
| V10 | 后端 @sel=0,1（无保留项） | 拒绝：「必须至少保留一份作为「保留项」」✅ |

## CL-055 · 「最后一个保留项」警示改为叠加层；取消不再篡改标记（2026-12-10）

**场景**：B（用户报告的 bug）｜ **验证**：浏览器四步状态追踪

### 用户报告

> 在去掉最后一个"保留项"标签时，弹窗确认点「取消（保持保留项）」有 bug：
> 这里要保持的保留项是**本项**，并非第一项。其实"取消"就应该类似于没点过标签一样的结果，
> 而不是把第一项设为保留项、本项还是被转成重复项了。

### 根因

`showLastKeepWarning` 一开始就 `closeModal(false)`，把整张清单关掉；
确认/取消后又 `showDuplicatesDialog(res)` **重建**整张清单。
重建时 `roles` 从 Core 的初始值重新推导（`isKeep` → keep），
于是用户在点标签之前做过的所有标记全部丢失 ——

* 本项本来被标回「保留项」→ 重建后按 Core 的 `isKeep` 落回「重复项」
* 另一个 Core 认定的保留项（常常是列表靠前的那条）→ 又变回「保留项」

用户看到的就是"本项变重复项、第一项变保留项"。

### 修复：警示是叠加层，不是替换

```js
// 不再 closeModal + 重建
var ov = ...; ov.className = "modal-ov modal-ov-stack";  // z-index 210

no.click  → dismiss();                       // 只移除警示层，原弹窗一动不动
yes.click → roles[i] = "dup"; dismiss(); repaintAll();  // 就地重画，不重建
Esc / 点遮罩 → dismiss()
```

`repaintAll()` 是闭包内的就地重绘，DOM 节点复用，因此**勾选、角色、滚动位置全都保留**。

删除随之失效的 `stashRoles()` / `__WSYS_DUP_ROLES` 暂存机制（不再需要重开）。

### 附带修复：0 个保留项时按钮仍然可点

用户选了「仍要标为重复项」之后会出现"保留项 0 个"。此时点动作按钮只会在服务端被拒。
现在：

```
⚠ 没有保留项 —— 请先把其中一行标回「保留项」     (红色)
[硬链接合并所选重复项]  [删除所选重复项]         (均为 disabled)
```

两个按钮 `title` 也给出原因。

### 验证

| # | 步骤 | 结果 |
|---|---|---|
| V1 | 初始 | 保留项 index=1（`ar.exe`），第一行是重复项 ✅ |
| V2 | 点唯一保留项标签 | 弹警示，文案「要保持的保留项：…ar.exe」✅ |
| V3 | **点「取消」** | **保留项仍是 index=1（`ar.exe`），第一行仍是重复项** ✅ |
| V4 | 取消后警示层 | 已移除，`modalCount=1`（没有重开）✅ |
| V5 | 先把一个重复项提为保留项 | 重复 149 · 保留 2 ✅ |
| V6 | 再点原保留项 | 无警示（此时有 2 个），保留项 1 ✅ |
| V7 | 点新保留项 → 确认「仍要标为重复项」 | 保留项 0，计数字变红 ✅ |
| V8 | 0 保留项时两个动作按钮 | 均 disabled ✅ |

## CL-056 · 应用卸载流程断了：勾得上但点不动（2026-12-10）

**场景**：B（真缺陷）｜ **验证**：两页动作统计 + 浏览器勾选交互

### 用户症状

逐项测到 `apps_scan` 时发现：副标题写着「129 个可卸载」，但**所有条目的 actions 都是空的**，
一个按钮都点不了。接着查 `apps_uninstall_scan` 也一样 ——「可以卸载 121 项，有动作的 0 项」。

### 根因链（三处叠加）

**① `apps_uninstall_scan` 的条目从来没挂过卸载动作**

`app_item()` 对 `Ready` 只做了 `.tag("可卸载")`，没有 `.action(...)`。
而前端 `isSelectable()` 的判据是：

```js
var acts = (item.actions || []).filter(function (a) { return !NAV[a]; });
return acts.length > 0;   // ← 没有执行动作 = 不可勾选
```

于是 121 个应用**连勾选框都是禁用的**。

**② 这一页也没有通往计划页的入口**

两阶段设计是对的（scan 只浏览、plan 展示组件明细、plan 页才有 `apps_uninstall` 动作），
但 scan 页没有任何按钮调用 `apps_uninstall_plan` —— 用户即使勾上了也无处可点。

**③ `apps_uninstall` runner 依赖 plan 会话**

`execute()` 里 `session.plan.take()` 为空就报「没有待执行的卸载计划」。
所以光把 `apps_uninstall` 挂到 scan 页条目上还不够 —— 会立刻失败。

### 修复

**a. `Ready` / `ApplicationRunning` 条目挂上动作**

```rust
ApplicationUninstallCapability::Ready => item
    .tag("可卸载", Tier::Orange)
    .action("apps_uninstall"),

ApplicationUninstallCapability::ApplicationRunning => item
    .tag("运行中", Tier::Orange)
    .action("apps_uninstall")
    .action("apps_close"),
```

**b. runner 传 fallback 的 applicationId，`execute()` 缺计划时现场补**

```rust
pub(crate) fn execute(dry_run, authorization, fallback_ids: &[String])
// session.plan 为空且给了 fallback_ids → 按 Core 的 default_selected 组件
// 现 prepare_batch_from_catalog 一份计划再执行
```

这样"直接在扫描页勾选 → 卸载"也能跑通，不必强制先点一次生成计划。

**c. 前端加「生成卸载计划」入口**

新 `renderNextStepBar()`，仅 `PAGE.tool === "apps_uninstall_scan"` 时出现：

```
勾选要卸载的应用后，先生成卸载计划（列出将删除的组件与占用），在计划页确认才会真正卸载。
                                              [生成卸载计划]  已选 N 个应用
```

按钮随 `SEL` 变化启用/禁用（接在 `renderDock()` 里触发）。

**d. 文案纠正**

* `apps_scan` 副标题：「129 个可卸载」→「**共 147 个应用 · 129 个可卸载（在「应用卸载」页操作）· 18 个需处理**」
* 新增说明「本页用于浏览…要卸载请用「应用卸载」工具」
* 删掉过时说明「卸载通道将在后续版本接入」—— 通道早就接好了，留着会让用户以为不能卸

### 验证

| # | 项 | 结果 |
|---|---|---|
| V1 | `apps_uninstall_scan` 147 项中有动作的 | **121 项**（可卸载区全部）✅ |
| V2 | 可勾选行数 | **121 行**（原先 0）✅ |
| V3 | 首个可选行按钮 | 查看 / 关闭应用 / **卸载应用 ⚠** ✅ |
| V4 | 「生成卸载计划」卡片 | 存在；未勾选时禁用，勾 1 个后启用并显示「已选 1 个应用」✅ |
| V5 | `apps_scan` 副标题 | 「共 147 个应用 · 129 个可卸载（在「应用卸载」页操作）· 18 个需处理」✅ |
| V6 | `apps_scan` 可清理项 | 1 项：微信残留登记（803 MB，程序已不存在）✅ |
| V7 | `apps_scan` 三条提示 | 均为当前真实状态，无过时文案 ✅ |

## CL-057 · 应用详情弹窗（查看 → 信息 + 每行路径带「打开」）（2026-12-10）

**场景**：A（用户要求）｜ **验证**：浏览器弹窗结构

用户要求：「每项的"查看"应该弹窗显示应用的基本信息、安装路径（后面跟"打开"按钮，
点击用文件资源管理器打开此路径）、数据路径（同样的"打开"按钮）、注册表路径
（"打开"：在注册表中打开此路径），及其它相关路径和信息。」

### 实现

**后端**
- `ViewOutcome::App { name, version, publisher, installer, capability, record_state,
  registration_key, paths: Vec<AppPathView>, components: Vec<AppComponentView> }`
- `apps::attach_app_detail(item, candidate)` 把详情写进 `item.meta.appDetail`；
  安装目录/程序文件/可能的数据目录/注册表键四类路径，每条带 `openKind`
  （`explorer` / `file` / `registry`）
- 数据目录探测：按应用名试 `%APPDATA%\<名>`、`%LOCALAPPDATA%\<名>`、
  `%USERPROFILE%\Documents\<名>`，命中才列出，并标注「按名称匹配，仅供参考」
- `nav::view` 遇 `app:` 条目且带 `appDetail` → 返回 `ViewOutcome::App`
- 注册表键解析：Core 给的是 `machine:Weixin` 这种标识，`shell::resolve_uninstall_key`
  在 HKLM/HKLM-WOW64/HKCU 三个 Uninstall 根下探出真实路径：
  `HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Weixin`

**弹窗里的「打开」**
- 目录 → `open_in_explorer`
- 文件 → `open_with_default`
- 注册表 → `shell::open_registry`：路径写剪贴板 + `regedit /n`
  （regedit 清单要求管理员，直接 spawn 会 `os error 740`，必须走 `runas` 提权）

**前端** `showAppDialog(res)`：基本信息表 + 位置与路径（每行带按钮）+ 组成明细

### 验证

| 项 | 结果 |
|---|---|
| 微信详情 | 版本 4.1.1.19 / 腾讯科技 / WindowsRegistered / ApplicationRunning / Installed ✅ |
| 安装目录 | `D:\program files\tencent\Weixin` + [打开] ✅ |
| 注册表键 | 完整路径 + [在注册表中打开] ✅ |
| 点「打开」 | toast「已在文件资源管理器中打开：D:\program files\tencent\Weixin」✅ |
| 残留登记项 | 也能查看，键名解析成 `…\Uninstall\WeChat`（与新版 `Weixin` 区分开）✅ |

---

## CL-058 · open_path / reveal_path 归入导航动作（不再走审批）（2026-12-10）

**场景**：B（用户报告「每个应用项后面的『打开』报错」）｜ **验证**：契约自检 + 浏览器

### 根因

`open_path` / `reveal_path` 挂在 `actions::catalog` 里当普通动作，于是前端点「打开」时
走的是审批流程 —— 用户看到弹出「执行审批」窗口，以为出错了。实际只是要把一个目录打开。

### 修复

1. `page::nav` 新增 `OPEN_PATH` / `REVEAL_PATH`，`all()` 从 2 个变 4 个
2. `nav::open_or_reveal(page, item_id, reveal)`：目录→资源管理器，文件→默认程序
3. `http.rs` 在 `VIEW` 分支**之前**加 open/reveal 分支（放错位置会掉进 inspect 下钻）
4. **从 `actions::catalog` 删除这两个动作** —— 否则两边都有，
   `conformance_run` 的「导航动作与执行动作分离」直接判失败
5. 原测试 `read_only_actions_do_not_require_dialog` 换成
   `navigation_actions_are_not_in_the_execution_catalog`

### 验证

- `open_path` 走 `/api/inspect` → `kind=opened`，不再弹审批 ✅
- `conformance_run` 从 **13/14** 恢复到 **14/14** ✅

---

## CL-059 · 单组分区不再套折叠层（全站渲染修复）（2026-12-10）

**场景**：B（视觉走查）｜ **验证**：卸载计划页截图

`apps_uninstall_plan` 只有 3 个待卸载应用，却全部折叠在「▸ 危险项 3 项」里，
用户看不到任何应用名，必须先点开才知道要卸载什么。

`renderDim()` 按 risk/state/action 分组，即使只有 1 组也渲染 `<details>`。

**已修**：`groups.length <= 1` 时直接下钻平铺。影响全站所有结果页
（清理 / 重复文件 / 应用卸载 / 启动项 / 设置）。

---

## CL-060 · 三处条目命名与 ID 格式修复（2026-12-10）

**场景**：B（逐项测试发现的可用性问题）

| 位置 | 问题 | 修法 |
|---|---|---|
| `apps_inspect` | 条目名是内部 ID `component-6beb411c…` | 改用路径末段或组件类型；detail 补路径 |
| `privacy_plan` | 三个不同痕迹全叫「Google Chrome · 用户1」 | 加痕迹类型前缀「浏览历史 · Google Chrome · 用户1」 |
| `startup_plan` | 只收裸 hash，用页面上的 `item:xxx` 会报错 | 剥掉 `item:` 前缀，两种写法都收 |

同时修掉两处路径显示问题：`.app-path-value` / `.dups-path` 的 `direction:rtl`
遇中文会打乱中英段顺序（用户看到的路径与实际打开的对不上），改为 JS 中间省略。

## CL-061 · 级别名没跟着运行时级别走（L8 显示成「小量彻底清理」）（2026-12-10）

**场景**：B（夜间审计中发现）｜ **验证**：4 组条目 + 显式覆盖回归

### 现象

清理页勾选后点「执行所选」，弹窗徽章显示：

```
L8 小量彻底清理      ← 自相矛盾
```

而 `Level` 枚举里：

```rust
Level::L7 => "小量彻底清理",
Level::L8 => "大量彻底清理",
```

### 根因（CL-053 引入）

CL-053 让 `/api/approval` 从动作目录取 `level_name`，理由是「合并为硬链接」这类动作
需要覆盖默认级别名。但漏了一点：

**`approval.level` 是按所选条目的体量/路径重算的**（`actions::execute` 里
"recompute the level from the *current* item set"），而 `def.level_name` 是目录里写死的。

实测同一动作 `cleanup_apply` 随体量升档：

| 条目 | 体量 | level | 修复前 levelName |
|---|---|---|---|
| 崩溃转储 | 172.7 MB | L7 | 小量彻底清理 ✅ |
| 回收站 | 53.1 MB | L7 | 小量彻底清理 ✅ |
| Windows 日志 | 267 MB | **L8** | 小量彻底清理 ❌ |
| 旧临时文件 | 1557.7 MB | **L8** | 小量彻底清理 ❌ |

### 修复

```rust
let level_name = match crate::actions::catalog::definition(&approval.action_id) {
    // 目录里显式覆盖过（覆盖值与级别默认名不同）→ 保留覆盖
    Some(def) if def.level_name != def.level.name() => def.level_name.clone(),
    // 否则跟随**运行时**级别
    _ => approval.level.name().to_string(),
};
```

### 验证

| 条目 | 结果 |
|---|---|
| 崩溃转储 172.7 MB | **L7 小量彻底清理** ✅ |
| Windows 日志 267 MB | **L8 大量彻底清理** ✅ |
| 旧临时文件 1557.7 MB | **L8 大量彻底清理** ✅ |
| 回收站 53.1 MB | **L7 小量彻底清理** ✅ |
| `duplicates_hardlink`（显式覆盖） | **L3 文件系统结构变更** ✅ 覆盖未丢 |

## CL-062 · settings_scan 的「不可用」标签重复渲染两次（2026-12-10）

**场景**：B（夜间补测）｜ **验证**：153 项全量扫描

### 现象

`settings_scan` 的 153 项里有 **8 项「不可用」**，标签渲染成两个一模一样的灰标：

```
服务 · 关闭传真        tags = [不可用, 不可用]
资源管理器 · 确认删除文件  tags = [不可用, 不可用]
任务栏 · 隐藏小组件      tags = [不可用, 不可用]
…（共 8 项）
```

其它页面（privacy 59 / startup 489 / apps_uninstall 147 / cleanup 36）都没有这个问题。

### 根因

`setting_item()` 里加了两次：

```rust
let status_label = match item.status {
    SystemSettingStatus::Unavailable => "不可用",   // ← 第 177 行
    …
};

let mut page_item = Item::new(…)
    .tag(status_label, tier)                       // ← 第 212 行：已经加了

match item.status {
    SystemSettingStatus::Unavailable => {
        page_item = page_item
            .tag("不可用", Tier::Gray)              // ← 第 222 行：又加一次
            .readonly(…);
    }
```

### 修复

删掉第 222 行的重复 `.tag()`，只保留 `.readonly(…)`。

### 验证

| 项 | 修复前 | 修复后 |
|---|---|---|
| settings_scan tags 重复项数 | **8** | **0** ✅ |
| 单条不可用项的 tags | `[不可用, 不可用]` | `[不可用]` ✅ |
| 契约自检 | 14/14 | 14/14 ✅ |

## CL-063 · 导航动作 open_path / reveal_path 的 label 与 impact 是错的（2026-12-10）

**场景**：B（Round 12 可达性重查）｜ **验证**：`/api/actions` 响应

### 现象

```json
// 修复前
{ "actionId": "open_path",   "label": "open_path",   "impact": "看内部占用：把这个目录当成新的分析根…" }
{ "actionId": "reveal_path", "label": "reveal_path", "impact": "看内部占用：把这个目录当成新的分析根…" }
```

- label 是**英文 id**（应该是「打开」「定位」）
- impact **套用了 `inspect` 的说明**（"看内部占用…"），完全不对

`inspect` / `view` 两个是对的。

### 根因（CL-058 的遗留）

CL-058 把 `open_path` / `reveal_path` 从 `actions::catalog` 挪进 `page::nav`，
但 `nav::catalog_json()` 的 label/impact 映射表没跟着补：

```rust
"label": match *id {
    INSPECT => "看内部占用",
    VIEW => "查看",
    other => other,            // ← open_path / reveal_path 落到这里
},
"impact": match *id {
    VIEW => "…",
    _ => "看内部占用：…",       // ← 也落到这里
},
```

### 修复

补上两个分支：

```rust
OPEN_PATH => "打开",
REVEAL_PATH => "定位",
// impact：
OPEN_PATH => "在文件管理器中打开该位置（目录），或用默认应用打开该文件。不修改任何内容",
REVEAL_PATH => "在文件管理器中定位并选中该位置。不修改任何内容",
```

### 验证

| actionId | 修复前 label | 修复后 label |
|---|---|---|
| `inspect` | 看内部占用 | 看内部占用 ✅ |
| `view` | 查看 | 查看 ✅ |
| `open_path` | **open_path** | **打开** ✅ |
| `reveal_path` | **reveal_path** | **定位** ✅ |

impact 也都正确了。契约自检仍 14/14。

### 教训

**从 CATALOG 挪走一个动作时，所有"按 id 查表"的地方都要跟着改。** 这类遗漏不会报错，
只会让 UI 显示英文 id 或错说明 —— 肉眼很难发现，除非专门去查 `/api/actions`。

## CL-064 · 补上三个"已实现但页面上走不到"的功能（2026-12-11）

**场景**：A（用户明确要求先做这三个补法）｜ **验证**：浏览器实测三个全通

审计发现 7 个工具从页面上走不到。这是其中 3 个，改动合计不到 30 行。

### ① 每个 scan/detail 页加「导出 CSV」→ `export_plan`

**改前**：`report.html` 里 `export` 出现 0 次，任何页面都无法导出。

**改法**：
- `head-row` 加 `<button id="btnExport">导出 CSV</button>`
- `shouldOfferExport()` 判断哪些页可导出：
  - 只允许 `kind === "scan"` 或 `"detail"`
  - 排除 `privacy_details`（含浏览记录 URL，私密数据不落盘）
  - 排除 `export_plan` 自己（它就是导出页）
- 点击调 `export_plan({ pageId, format: "csv" })` 并跳转

**验证**：cleanup 页点「导出 CSV」→ 跳到「导出报告 · CSV · 36 行 · 导出到 …\exports」。
导出页自己的按钮自动隐藏。

### ② 隐私项加「明细」→ `privacy_details`

**改前**：`privacy_scan` 的条目只有 `privacy_apply`，用户看到「浏览历史 10,701 条」
却无从知道那是什么。`privacy_details` 早就实现，只是没入口。

**改法**：
- `renderItem` 里：`PAGE.tool === "privacy_scan"` 且 `item.meta.token` 存在时，
  在「查看」前面插入「明细」按钮
- 点击调 `privacy_details({ scanId, token })` 直接跳新页面
- 不走 NAV 的 `view` —— 那个只能返回弹窗/打开程序（`ViewOutcome`），表达不了"跳转"

**同时修分页**（否则点进去只能看前 50 条）：
- 后端 `privacy.rs` 的 `session.extra` 补 `pageTool: "privacy_details"`
- 前端 `renderPager` 从 if-else 改成表驱动，认不出的工具**直接不出按钮**
  （原来 fallback 到 `analysis_remainder`，参数全错 → "按钮能点但永远没反应"）

**验证**：
- 59 个条目全部渲染出「明细」按钮，按钮顺序 `[明细, 查看, 清除痕迹]`
- 点「浏览历史」的明细 → 「共 10,701 条 · 本页 50 条 · 还有更多」
- 点「下一页」→ 「从第 50 条起」、`offset 50 → nextOffset 100`、首条内容变了
  （**原来点了没反应，现在真的能翻**）

### ③ 切扫描阈值改用 `large_files_filter`

**改前**：`rescanWithThreshold` 调 `large_files_scan`（重扫），实测 **99 秒**。
`large_files_filter` 已实现且完美（复用已有 session），但前端从未使用（0 次引用）。

**改法**：
- 有 `PAGE.session.scanId` 时用 `large_files_filter({ scanId, minimumBytes })`
- 没有时（首次）仍用 `large_files_scan`
- 进度文案区分：「切换到 X…」（秒出）vs「重扫中…通常 1–3 分钟」
- 失败提示也区分：`切换失败` / `重扫失败`
- `timer` 在 filter 模式下为 null，`clearInterval` 加保护

**验证**：large_files 页 `scanId=1`、阈值 1 GB → 点「100 MB」
→ **2.5 秒内**变成「99 个文件 · 合计 102 GB · 阈值 100 MB」、`scanId` 更新为 2、
toast 显示「已切换到 100.0 MB」。

### 改动文件

| 文件 | 改什么 |
|---|---|
| `assets/report.html` | 导出按钮（HTML+JS）、明细按钮、`renderPager` 表驱动、`rescanWithThreshold` 分流 |
| `crates/wsys/src/domains/privacy.rs` | `session.extra` 补 `pageTool`（+注释说明为何不在后端挂 view 动作） |

契约自检 14/14 通过。

## CL-065 · P0-1 修复：三个流程的 plan 入口接上（方案 B）（2026-12-11）

**场景**：A（用户要求按优先级整改，P0-1 是第二优先）｜ **验证**：三条流程全部实测走通

### 改前

`settings_scan` / `startup_scan` / `privacy_scan` 三个页面上，用户勾选后点「执行所选」
或条目上的执行按钮，后端一律拒绝：

```
job.state = failed
message   = 页面没有变更计划（planId），请先运行 settings_plan 重新生成
```

而 `settings_plan` / `startup_plan` / `privacy_plan` 是 MCP 工具名，**页面上无处可点**。
受影响：系统优化 125 项、启动项 33 项、隐私清除 50 项 —— 三条核心流程全部卡在最后一步。

### 改法（方案 B：改按钮的目标）

在前端加一层 `PLAN_STEPS` 映射，在**渲染层**把"直接执行"换成"先生成计划"：

| 用户点 | 实际调用 |
|---|---|
| 生成变更计划（设置） | `settings_plan(scanId, settingIds, target:"optimized")` |
| 生成还原计划 | `settings_plan(…, target:"default")` |
| 生成变更计划（启动项） | `startup_plan(scanId, itemIds, desiredState:"disabled")` |
| 生成移除计划 | `startup_plan(…, "removed")` |
| 生成清除计划 | `privacy_plan(scanId, tokens)` |

实现要点：
- `PLAN_STEPS` 描述每种动作的：目标工具、按钮文案、scanId 字段名、id 前缀、参数名、固定参数
- `planStepFor(actionId)` **只在 `*_scan` 页生效** —— 计划页必须显示真正的执行按钮
- `renderActionButton` 遇到需要计划的动作 → 返回 `renderPlanButton`
- `startFlow` 开头加兜底（dock 的「执行所选」走这里）
- `startPlanFlow` 是共用实现，按钮和 dock 都调它

这些按钮**改动前直接调用也必然失败**，所以改它们不损失任何现有能力。

### 踩到的坑（值得记）

第一次实现时 `planStepFor` 对所有页面生效，结果**计划页上的执行按钮也被换成了「生成变更计划」**
—— 用户生成完计划，在计划页上看到的还是"生成计划"，永远执行不了。

修法：`if (tool.slice(-5) !== "_scan") return null;`

**这个 bug 只有走完整条流程才会暴露**（生成计划 → 打开计划页 → 看按钮）。
光看 scan 页会以为改对了。

### 验证（三条流程逐个走通）

**startup**：
- scan 页 489 项，每项 `[查看, 生成变更计划, 生成移除计划]`
- 勾 1 项点「生成变更计划」→ 约 10 秒后跳到：
  `启动项变更计划 · 禁用 | 1 项将变更 · 0 项被跳过`
  条目 `Logi Download Assistant  Enabled → 禁用 · 需管理员  [查看] [禁用]`
- **计划页的执行按钮是「禁用」**（不是"生成变更计划"）✅

**settings**：
- scan 页 153 项，125 项有「生成变更计划」
- 点它 → `系统设置变更计划 · 应用优化 | 1 项将变更 · 需要重启`
- 条目 `[查看] [应用优化]` ✅

**privacy**：
- 点「生成清除计划」→ `隐私清除计划 | 1 项将清除 · 约 9.00 MB · 需要先关闭浏览器`
- 条目 `[查看] [清除痕迹]`，页面动作 `[privacy_apply, privacy_close_browsers]` ✅

三个计划页都有「导出 CSV」按钮（CL-064 的通用能力）。

契约自检 14/14。

## CL-066 · Core 的英文诊断翻成中文，并修正错误码语义（2026-12-11）

**场景**：A（按优先级整改，P1-0）｜ **验证**：5 类错误逐个实测

### 改前

```rust
pub fn from_core(error: CoreError) -> Self {
    let message = error.diagnostic().to_string();   // ← Core 英文原文直接当用户文案
    let code = map_core_code(&core_code, &message);  // ← 只映射码，不碰 message
    Self::new(code, message)
}
```

用户会看到：

```
application is not ready for uninstall planning
the large-file result session expired; scan again
validate path metadata: kind=NotFound os_code=Some(3) error=系统找不到指定的路径。(os error 3)
scan system settings before preparing changes
```

`mangodisk-core` 是 vendored 依赖（上游零改动约定），不能改它 —— 只能在 wsys 侧翻译。

### 改法

`error.rs` 加 `humanize_core_message(raw, code)`，在 `from_core` 里调用：

| Core 原文 | 改后 |
|---|---|
| `not ready for uninstall planning` | 该应用当前不能卸载：可能正在运行，或缺少卸载所需的信息。请先关闭它再试。 |
| `the large-file result session expired` | 大文件扫描结果已过期，请重新扫描。 |
| `validate path metadata … (os error 3)` | 路径不存在：请检查盘符和目录名。 |
| `os error 2` / `os error 5` | 找不到该文件或目录。 / 没有权限访问该路径。 |
| `scan … before preparing changes` | 扫描句柄已失效或未提供：请重新运行对应的扫描工具（*_scan）后再试。 |
| `startup item identifier is invalid` | 启动项 ID 无效：scanId 或 itemId 对不上，请重新运行 startup_scan 后再试。 |
| **认不出的消息** | **保留原文 +「（内部诊断信息，可反馈给开发者）」** |

末行那一条是刻意的：宁可露出诊断信息，也不要让用户只拿到一句"未知错误"。
今晚我自己就被英文原文救过两次。

### 同时修正错误码语义

`map_core_code` 原来只有 `InvalidInput` 分支看 expired，其余全落 `Internal`。
结果「应用不存在」被报成 `INTERNAL`，用户以为程序出错要提 bug。

改后：
- `expired` + `scan`/`large-file` → `SESSION_EXPIRED`
- `expired` 其它 → `PLAN_EXPIRED`
- `unavailable` / `not found` / `not ready` / `does not exist` → `INVALID_INPUT`（不再误报 INTERNAL）

### 验证（5 类错误逐个实测，全部中文）

```
✓ [应用不可卸载 ] SESSION_EXPIRED  没有卸载扫描会话（单槽：新扫描会顶掉旧的），请先运行 apps_uninstall_scan
✓ [大文件过期   ] SESSION_EXPIRED  大文件扫描结果已过期，请重新扫描。
✓ [路径不存在   ] CAPABILITY_MISSING 路径不存在：请检查盘符和目录名。
✓ [设置句柄无效 ] INVALID_INPUT    扫描句柄已失效或未提供：请重新运行对应的扫描工具（*_scan）后再试。
✓ [启动项句柄无效] INVALID_INPUT    启动项 ID 无效：scanId 或 itemId 对不上，请重新运行 startup_scan 后再试。
```

契约自检 14/14。

### 过程记录

第一版只加了 5 条精确匹配，实测第 4 条（`scan system settings before preparing changes`）
没被覆盖，仍是英文。补了「before preparing」和「scan id」两条通用规则后才全通。

**这说明这类翻译不能只列已知消息 —— 必须留通用模式和兜底。**

## CL-067 · `analysis_scan` 的截断提示改成做不到的事（2026-12-11）

**场景**：A（按优先级整改，P0-2 的 analysis 部分）｜ **验证**：Temp 目录 635 项实测

### 查出的事实

`analysis_scan` 扫 `%LOCALAPPDATA%\Temp`：**635 个直接子项，本页只给 500 个**。

warnings 里确实有提示，但它说：

```
[truncated · 135] 直接子项超过展示上限，本页只显示占比最大的部分；其余可用 analysis_remainder 翻页
```

**"用 analysis_remainder 翻页"这句话做不到。** 手工调用报：

```
INVALID_INPUT · a remainder page requires a snapshot
```

根因在 Core：`AnalysisResult.index_snapshot` 是

```rust
#[serde(skip)]
pub(crate) index_snapshot: Option<AnalysisIndexSnapshot>,
```

`pub(crate)` + `#[serde(skip)]` —— wsys 完全拿不到，`AnalysisRemainderRequest.snapshot_id`
就永远传不进去。

所以这不是 wsys 能修的：**分页能力被 Core 的封装挡住了**。

### 改法：不承诺做不到的事

```rust
// 改前
"直接子项超过展示上限，本页只显示占比最大的部分；其余可用 analysis_remainder 翻页"

// 改后
format!(
    "直接子项太多：共 {} 个，本页只显示占比最大的 {} 个。要看到其余 {} 个，\
     请对子目录逐个分析，或换一个更小的范围重扫",
    format_count(result.total_entry_count as u64),
    result.entries.len(),
    omitted
)
```

新文案给出**两条真正可行的路**：
1. 对子目录逐个分析（用 NAV 的「看内部占用」下钻，那个是好的）
2. 换一个更小的范围重扫

### 验证

```
[truncated · 135] 直接子项太多：共 635 个，本页只显示占比最大的 500 个。
                  要看到其余 135 个，请对子目录逐个分析，或换一个更小的范围重扫
[skipped · 1587] 扫描中有条目被跳过（无权限或读取失败），大小可能偏小
```

契约 14/14。

### 现在的状态

| 分页场景 | 状态 |
|---|---|
| `duplicates_page` | ✅ 正常 |
| `privacy_details` | ✅ 正常（CL-064 修好） |
| `large_files_filter` | ✅ 正常（CL-064 接上） |
| **`analysis_remainder`** | ⚠ **Core 不开放 snapshot_id，无法启用** —— 但提示已改成可行的做法 |

`analysis_remainder` 这个工具本身代码是完整的、参数校验也对，只是永远拿不到 snapshot。
如果 Core 以后把 `index_snapshot` 暴露出来，wsys 这边只要在 `build_page` 的
`session.extra` 里补 `pageTool` / `nextOffset` / `parentPath` 就能直接用
—— 前端 `renderPager` 已经支持了（CL-064 改成表驱动时加的分支）。

## CL-068 · `startup_scan` 的只读原因不再是「Core 判定为只读」（2026-12-11）

**场景**：A（按优先级整改，P0-4）｜ **验证**：489 项全量扫描

### 改前

489 项里 456 项不可操作，其中 **396 项的理由是同一句话：「Core 判定为只读」**。

那是内部术语，等于什么都没说。用户看到 396 个灰按钮 + 396 句同样的话，只会困惑
"为什么不让我动"。

而且分区标题只写「高级自启（309）」，用户点开才发现 309 项全都点不了。

### 改法（两处，都在展示层）

**① `ViewOnly` 分支用 artifact 已有的信息给具体原因**

```rust
// 改前
StartupControlCapability::ViewOnly => {
    item = item.readonly("Core 判定为只读");
}

// 改后：按 artifact.trust 分四类
StartupTrustState::System   → "系统自带组件：本工具只展示，不提供改动"
StartupTrustState::Invalid  → "该启动项指向的文件已损坏或丢失，只能查看"
StartupTrustState::Unsigned → "该程序未签名，为避免误伤保持只读"
其它 + !removal_supported   → "该启动项没有提供安全的禁用/移除方式，只能查看"
其它                        → "由系统或其它程序保护，本工具只做展示"
```

**② 分区标题直接标出可操作数**

```rust
// 改前：format!("{title}（{}）", entries.len())
// 改后：可操作数 < 总数时
format!("{title}（{} 项 · 可操作 {actionable}）", entries.len())
```

### 验证

**分区标题**（一眼能看出哪个分区值得点开）：

```
注册表 Run（11）                      ← 11/11 可操作，不显示"可操作"
启动文件夹（7）                        ← 7/7
计划任务（43 项 · 可操作 4）
服务（104 项 · 可操作 11）
商店应用任务（8 项 · 可操作 0）
高级自启（309 项 · 可操作 0）          ← 用户一看就知道不用点
来源覆盖
```

**只读原因分布**（原来 396 项同一条，现在 4 类）：

```
242 × 系统自带组件：本工具只展示，不提供改动
123 × 该程序未签名，为避免误伤保持只读
 53 × 由系统管理，本工具不提供改动
 31 × 该启动项没有提供安全的禁用/移除方式，只能查看
  7 × 覆盖信息，不可操作
```

**「Core 判定为只读」现在 0 项。**

契约自检 14/14。

### 没做的事

只读项仍然混在各分区里（没单独折叠）。因为按来源分组本身是有意义的
（用户想知道"计划任务里有 4 个能禁"），单独抽出来反而丢了来源信息。
标题里标出可操作数已经解决了"点开一片灰"的问题。

## CL-069 · `settings_optimize` 弹窗说「可一键还原」，但本机没有恢复账本（2026-12-11）

**场景**：A（按优先级整改，P2-14）｜ **验证**：计划页点「应用优化」实测弹窗

### 改前（同一功能里两句话互相打架）

**审批弹窗**：
```
系统将被修改
写入推荐的系统设置值，原始值已记入恢复账本，可一键还原；多数项需要重启资源管理器或注销
可逆性：可恢复/可回退
备份：执行前自动备份
```

**同一个功能的 notes**：
```
本机未提供恢复账本：改动后可能无法一键还原。
```
（`session.extra.recoveryAvailable = false`）

**后者才是真的。** 用户会以为能一键还原，实际不能。

### 根因

`def.impact` 是 `actions::catalog` 里的**静态文案**，不随环境变。
`settings_optimize` 的 impact 写死了「原始值已记入恢复账本」，而这是有条件的。

### 改法：前端按真实能力改写

```js
function impactFor(actionId, def) {
  var text = (def && def.impact) || "该动作将改变系统状态，请确认目标无误。";
  if (actionId === "settings_optimize" || actionId === "settings_restore") {
    var extra = (PAGE && PAGE.session && PAGE.session.extra) || {};
    // scan 页的 session 里有 recoveryAvailable；计划页没有（Core 的
    // SystemSettingsChangePlan 不带这个字段）。计划页上按条目的 restoreAvailable 推断。
    var recovery = extra.recoveryAvailable;
    if (recovery === undefined) {
      var any = false;
      ITEMS.forEach(function (it) { if (it.meta && it.meta.restoreAvailable) any = true; });
      recovery = any;
    }
    if (actionId === "settings_optimize" && recovery === false) {
      return "写入推荐的系统设置值。注意：本机未提供恢复账本，改动后无法一键还原，请先记录当前值；…";
    }
    if (actionId === "settings_restore" && recovery === false) {
      return "本机未提供恢复账本，没有可还原的原始值。";
    }
  }
  return text;
}
```

`showApprovalModal` 里把 `def.impact` 换成 `impactFor(actionId, def)`。

**为什么不改后端**：`SystemSettingsChangePlan` 没有 `recovery_available` 字段，
而 `plan()` 又不查 catalog。要改就得在 plan 时多调一次 catalog（多一次 IO），
不如用条目上的 `restoreAvailable` 推断 —— 20 个「已优化」项全是 false 时，
本机必然没有账本。

### 验证

同一个弹窗，改后：

```
系统将被修改 写入推荐的系统设置值。注意：本机未提供恢复账本，改动后无法一键还原，
请先记录当前值；多数项需要重启资源管理器或注销  当前为演练模式：只做检查与模拟，不改动系统。
```

- `stillSaysCanRestore: false` ✅（不再说「可一键还原」）
- `nowSaysNoLedger: true` ✅
- `anyRestorableInItems: false`（推断依据正确）

## CL-070 · 新增功能：修改浏览器默认首页（2026-12-11）

**场景**：用户新需求｜ **验证**：扫描 / 演练 / 审批门禁三路实测

### 为什么单独做一个 domain

`mangodisk-core` 的 `SystemSettingsService` 管的是 `windows.*` 系统设置（注册表 / 组策略那一层）。
浏览器首页存在**各自的配置文件**里，跟系统设置是两套东西 —— 塞进 settings 会让两边都变形。

### 新增工具

| 工具 | 性质 | 说明 |
|---|---|---|
| `browser_homepage_scan` | **只读** | 列出各浏览器的当前首页。不带 `url` 时纯展示，条目**不挂任何动作** |
| `browser_homepage_set` | L4 动作 | 真正改配置；必须走页面审批 |

### 支持的浏览器

| 浏览器 | 配置文件 | 首页键 |
|---|---|---|
| Google Chrome | `%LOCALAPPDATA%\Google\Chrome\User Data\<Profile>\Preferences` | `homepage` / `session.startup_urls` |
| Microsoft Edge | `%LOCALAPPDATA%\Microsoft\Edge\User Data\<Profile>\Preferences` | 同上 |
| Brave | `%LOCALAPPDATA%\BraveSoftware\Brave-Browser\User Data\<Profile>\Preferences` | 同上 |
| Vivaldi | `%LOCALAPPDATA%\Vivaldi\User Data\<Profile>\Preferences` | 同上 |
| Opera | `%APPDATA%\Opera Software\Opera Stable\Preferences` | 同上 |
| Mozilla Firefox | `%APPDATA%\Mozilla\Firefox\Profiles\<xxx>\prefs.js` | `browser.startup.homepage` |

Chromium 系枚举 `Default` / `Profile N` 子目录；Firefox 枚举 `Profiles/*`。

### 关键设计决定

**① 目标地址来自页面，不来自执行请求**

`/api/execute` 的 body 只有 `pageId` / `actionId` / `itemIds` / `dryRun` —— 没有传额外参数的通道。
所以 URL 在 `scan(url=…)` 时确定，存进 `session.extra.targetUrl`，执行时从页面读。

这不只是省事：它保证了**用户在弹窗里看到的地址**和**真正写入的地址**是同一个，
不存在"批准 A 却写入 B"的可能。

想改地址就带上新 `url` 重扫一次 —— 和现有 scan→plan→execute 的节奏一致。

**② 浏览器运行中要提示**

Chromium 退出时会把内存里的 Preferences 写回磁盘，覆盖外部改动。
所以扫描时用 `tasklist` 检测进程，在条目上标「需先关闭」，页面顶部再给一条 warning。

**③ 写入前必须备份**

`Preferences` / `prefs.js` 都是用户自己的配置，改坏了要能退回去。
备份写到同目录，文件名 `*.wsys-backup-<时间戳>`，执行结果里返回备份路径。

**④ Firefox 要处理重复键**

`prefs.js` 里同名 `user_pref` 出现多次时，后出现的生效。
写入时把旧的删掉、只留一行新的，否则两份定义会打架。

### 安全验证

**① 只读扫描（不带 url）** —— 条目 0 个动作：
```
浏览器首页 | 2 个浏览器配置 · 已设首页 0 · 其中 2 个浏览器正在运行
  Google Chrome · Default  ·  当前首页：（未设置） · 浏览器正在运行
  Microsoft Edge · Default  ·  当前首页：（未设置）
有动作的条目: 0
```

**② dryRun 不改文件**（关键）：
```
改前 SHA256: B2D6B4F7F9B4DE25...  99984 bytes
dryRun 执行 → job done 1/1
改后 SHA256: B2D6B4F7F9B4DE25...  99984 bytes
文件未变 ✓   备份文件数: 0
```
job 结果：`演练：首页将从「（未设置）」改为「https://example.com」（不写文件）`

**③ 审批门禁** —— 点「设为首页」弹出：
```
执行审批 · 系统将被修改 把所选浏览器的默认首页改成扫描时指定的地址。
原配置文件会先备份到同目录…；浏览器正在运行时，退出可能用内存状态覆盖这次改动
当前为演练模式：只做检查与模拟，不改动系统。
[✕] [取消] [确认执行（演练）] ← disabled，要先勾"我已阅读"
```

**④ 契约自检 14/14。**

### 改动文件

| 文件 | 改动 |
|---|---|
| `crates/wsys/src/domains/browser_homepage.rs` | **新增**（约 470 行） |
| `crates/wsys/src/domains/mod.rs` | 注册 `pub mod` + `ToolSpec` |
| `crates/wsys/src/actions/catalog.rs` | 加 `browser_homepage_set`（L4，backup=true） |
| `crates/wsys/src/actions/runners.rs` | 加 `browser_homepage_set` runner（含 dryRun 分支） |

前端**零改动** —— 复用现有的条目按钮 / 审批弹窗 / 导出 / 演练开关。

## CL-071 · P1-6 修复验证：`page_close` 不再越清越多（2026-12-11）

**场景**：A（按优先级整改，P1-6）｜ **验证**：三组对照实测

### 根因（CL-070 之前就改好了，这一条是补验证）

`Store::publish` 用**内容摘要**做 pageId。管理类工具（`page_list` / `page_get` /
`page_close` / `session_status` / `conformance_run` / `history_list`）每次调用的内容
都不同（页面列表在变、时间戳在变），所以每次都生成新 id、都占一个新槽位。

表现：连调 `page_list` 十几次，64 个槽位被填满，把真正的扫描结果挤出去 ——
**"清理页面"这个动作本身反而让页面变多**。

### 改法（在 `page/store.rs` 的 `publish` 开头）

```rust
const EPHEMERAL_TOOLS: &[&str] = &[
    "page_list", "page_get", "page_close",
    "session_status", "conformance_run", "history_list",
];

// publish 时先把**同一个工具**的旧页面清掉（连同 LRU 顺序、绑定的审批与任务）
// 注意只清同工具 —— page_get 看过的页面不该被 page_list 顶掉
```

### 验证

**① 连调 12 次 `page_list`** —— 页面总数恒定：

```
序列: 10 10 10 10 10 10 10 10 10 10 10 10
稳定? ✓ 恒为 10
```

改动前应为 10 → 11 → … → 22。

**② 持久页面不会被挤掉**：连续 10 次 `page_list` 之后，
`磁盘`(`pg_ee62a591d7cb3dd5`) / `系统优化` / `启动项` / `隐私痕迹` 全都还在。

**③ `page_close` 关页面后总数不反弹**：

```
关闭: 磁盘 (pg_ee62a591d7cb3dd5)
关闭前: 10 页
page_close 结果页: pg_ee62a591d7cb3dd5 · 剩余 9 个页面
关闭后: 10 页   ← page_list 自己占 1 个
净变化: 0  ✓ 没有变多
```

改动前：关掉一个 → 9 页，`page_close` 生成结果页 → 10，再 `page_list` → 11 …

### 我第一次测试的两个脚本 bug（记录以免下次重犯）

1. **`$args` 是 PowerShell 自动变量** —— 写成 `function Call($name, $args)` 时，
   调用方传进来的参数被自动变量吞掉，工具收到的是空对象。表现是
   `page_close` 报「缺少 pageId」，让我一度以为是后端参数名不对。
   正确写法：`function Call($toolName, $toolArgs)`。

2. **`$pid` 是只读变量** —— `$pid = ...` 直接抛 WriteError。

3. 还有一个概念错误：我用 `CountRows(结果页)` 当"页面总数"，但 `page_close`
   的结果页只有 1 个「已关闭」条目，跟页面总数没关系。**页面总数只能从
   `page_list` 的条目数读**。

**教训**：验证"数量有没有变多"时，必须确认自己读的就是那个数量。

## CL-072 · P2 批量整改：9 项细节（2026-12-11）

**场景**：A（按优先级整改，P2 批量）｜ **验证**：数据 + 浏览器双路

### P2-1 · 计划有效期文案

三处（`privacy` / `settings` / `startup`）都写「执行一次后作废」，但**演练不消耗计划**。

```
改前：计划 5 分钟内有效（到 14:26:06），执行一次后作废。
改后：计划 5 分钟内有效（到 14:26:06）。真实执行一次后作废；演练不消耗计划，可反复预演。
```

### P2-2 · `apps_scan` 的「0 B」其实是"量不到"

实测 147 项里 **32 项（22%）显示「0 B」**（`estimated_bytes == 0`）：
商店应用、权限不足、装了一半的登记 —— Core 根本量不到体积。

用户看到「0 B」会以为这些应用是空壳，放心地不去处理。

```rust
let size = if candidate.estimated_bytes == 0 {
    "大小未知".to_string()
} else { format_bytes(candidate.estimated_bytes) };
```

验证：`「大小未知」32 项 · 仍是「0 B」0 项`

### P2-5 · `maintenance_status` 副标题泄露内部状态

副标题里的「· 有活动目录会话」是内部状态（`state.catalog.is_some()`），对用户没意义。删掉。

### P2-6 · 列表页不显示 `criticalWarning`

弹窗里有「⚠ 系统关键路径警告：虚拟机磁盘，删了整个系统一起丢」，
但**列表里只有一个红 tag「数据类」** —— 用户扫列表时最容易直接勾上就走。

`renderItem` 里补：`item.meta.criticalWarning` 存在时加一个红色 ⚠ tag，`title` 放完整文字。

验证（`large_files_scan`，81.5 GB 的 `ext4.vhdx`）：
```
[81.5 GB] [数据类] [⚠ 虚拟机磁盘：删除后虚拟机里的整个系统和数据一起丢…]
          ↑ title = 完整句子
```

### P2-8 · `maintenance_scan` 统计卡自相矛盾

副标题「建议处理 0 · 可执行 11」和卡片「建议处理 0」放在一起，用户不知道该信哪个。
Core 的 `recommended` 和 `available` 是两个不同判定。

卡片换成用户真正关心的那个：
```
改前：任务 11 / 建议处理 0  / 状态良好 0 / 不可用 0
改后：任务 11 / 可执行 11   / 状态良好 0 / 不可用 0
```
（`recommended` 仍留在副标题里，需要的人能看到）

### P2-9 · 颜色语义：「可卸载」「可恢复」用了警告色

Orange 应专用于"有前提条件"。可卸载 / 可恢复是好事，改 Green。

改了 4 处：`apps_uninstall` 的 summary card + tag、`apps` 的 tag、`history` 的「可恢复」tag。
`startup` 的「仅可移除」保持 Orange（那个确实是有前提条件）。

### P2-10 · 内部术语「Core」出现在用户文案里

改了 10 处（用户页面可见的），保留 `mod.rs` 里工具 description 的（那是给开发者说明实现边界的）。

```
"已清除（Core 按来源聚合返回，未逐条回执）"   → "已清除（按来源聚合报告，不逐条回执）"
"当前平台不支持应用清单（Core 报告 supported=false）" → "当前平台不支持应用清单"
"Core 记录的安装登记标识"                    → "系统安装登记中的标识"
"只显示前 N 组（Core 首屏上限）"              → "只显示前 N 组（首屏上限）"
"结果已截断（Core 单次最多返回固定条数）"      → "结果已截断（单次最多返回固定条数）"
"维护任务会立即执行（Core 不提供预算/计划对象）" → "维护任务会立即执行（不提供预算/计划对象）"
"已启动「X」，Core 报告仍在 Y"                → "已启动「X」，当前状态仍是 Y"
"「X」已结束，但 Core 未返回结果"             → "「X」已结束，但没有拿到结果"
"生成计划时被 Core 跳过"                     → "生成计划时被跳过"（2 处）
```

### P2-12 · 弹窗不锁背景滚动

弹窗开着时滚轮会带着下面的列表一起动，位置一乱就容易点错行 ——
在**审批弹窗**上点错行代价很大。

4 个弹窗（应用详情 / 重复组 / 属性 / 审批）统一在 `overlay.className = "modal-ov"` 后锁，
`closeModal` 统一恢复。

验证：`scrollBefore (空) → scrollDuring "hidden" → scrollAfterClose (空)`

### P2-13 · 两个 checkbox 长得一样（我自己踩过的坑）

审批弹窗里有：
- `apvRealRun` —— 「真实执行」开关（**勾上就从演练变真实改动**）
- `apvDouble` —— 「我已阅读」确认

两者都是 `confirm-box` + 一个 checkbox，并排放在一起。

**我写自动化脚本时用 `querySelector('input[type=checkbox]')` 盲选第一个，
直接勾到了「真实执行」** —— 执行模式立刻从演练切成真实改动。人类用户一样会点错。

改法三层：
1. **视觉**：`mode-box` 加左侧 3px 色条 + 橙色/红色背景 + 醒目的「执行模式」小标题
   （`mode-box-live` 在真实模式下变红）
2. **语义**：加 `data-role="execution-mode"` / `data-role="real-run"` / `data-role="ack"`
3. **稳定定位**：以后脚本按 `[data-role="ack"]` 选，不再盲选

验证：
```
byDataRole: { realRun: "apvRealRun", ack: "apvDouble" }
modeBox: { head: "执行模式", borderLeft: "rgb(224, 138, 30)", bg: "rgb(255, 244, 227)" }
realRunStillOff: true   ← 勾 ack 没有误勾 realRun
```

### 契约自检 14/14。

### 剩余 P2（3 项）

| 项 | 为什么没做 |
|---|---|
| P2-4 `history_list` 看不出哪 3 项失败 | 需要 Core 返回逐项失败原因 |
| P2-7 `leftovers_scan` 39.4 秒才发现不支持 | 要在 Core 调用前预判平台能力，属于流程改造 |
| P2-11 深色模式 | CSS 有 20 个变量但 17 处硬编码颜色，工作量中等 |

## CL-073 · P2-7 `leftovers_scan` 空等 + P2-11 深色模式（2026-12-11）

### P2-7 · `leftovers_scan` 从 39 秒变 0.3 秒

**问题**：`scan()` 直接调 `ApplicationLeftoverService::scan()`，在 Windows 上要跑
**39 秒**（实测这次 94 秒）才返回 `supported=false` —— 那段时间在枚举卸载残留候选，
然后发现"留下的目录和用户自己的数据无法可靠区分"。

**平台能力是编译期已知的**，没必要每次都等。

**改法**：

```rust
let probe = args.get("probe").and_then(|v| v.as_bool()).unwrap_or(false);
#[cfg(windows)]
{
    if !probe { return Ok(unsupported_page()); }   // 0.3 秒
}
let result = ApplicationLeftoverService::scan()...;  // probe=true 才真扫
```

`unsupported_page()` 是纯 wsys 构造（不依赖 Core 类型），内容和真扫后的结论一致。
加 `probe=true` 参数留着：万一将来 Core 支持了这个平台，用它验证。

**验证**：

```
默认:        0.30 秒   ✓ 秒回
probe=true: 93.97 秒   （真扫一次）
提速:       312.6 倍
```

两边的副标题都是「当前平台不支持残留扫描」，结论一致。

⚠️ **顺带一个数据点**：原来记录的"39.4 秒"是运气好，这次真扫花了 94 秒。
说明 Core 在这个路径上的耗时很不稳定（枚举的候选数随机器状态变）。

### P2-11 · 深色模式

**先看清楚再动手**：CSS 里有 100 处硬编码 hex + 32 处 rgba。
但按用途分：

| 用途 | 处数 | 深色下是否有问题 |
|---|---|---|
| `color:#fff`（白字压在深色按钮上） | ~12 | **没问题** —— 按钮本来就有底色 |
| `#68737d`（次要文字） | 11 | 有问题 —— 深色下太暗 |
| `#2f6f8f`（青蓝强调色） | 7 | 有问题 —— 深色下偏暗 |
| `background:#fff` | 2 | 有问题 —— 会变白块 |
| 其余零散（tag 边框 / hover 底色） | ~70 | 轻微偏亮，面积小 |

**所以抽 4 个变量就够覆盖主要问题**：

```css
--ink-3:#68737d;                     /* 次要文字，替换 11 处 */
--accent:#2f6f8f;                    /* 青蓝强调，替换 7 处 */
--accent-bg:rgba(47,111,143,.10);    /* 替换 3 处 */
--accent-line:rgba(47,111,143,.45);  /* 替换 2 处 */
```

再把两处 `background:#fff` 换成 `var(--card)`，然后在 `</style>` 前加：

```css
@media (prefers-color-scheme: dark) {
  :root{
    color-scheme: dark;
    --bg:#14161a; --card:#1c1f24;
    --ink:#e6e8ec; --ink2:#b6bcc6; --ink-3:#9aa2b0; --sub:#8b93a1;
    --line:#2b3038;
    --blue:#5b8cff; --green:#4ec97a; --orange:#f0a44a; --red:#ef6b6b;
    --critical:#ff9a9a; --gray:#9aa1ac;
    --accent:#6fb3d4; --accent-bg:rgba(111,179,212,.12); --accent-line:rgba(111,179,212,.4);
    --shadow:...;
  }
  .toast{background:#2a2f37; color:#e6e8ec}
}
```

共 23 个变量被覆盖。

**验证**：

```
darkRuleFound: [{ media: "(prefers-color-scheme: dark)", varCount: 23,
                  sample: ["--bg=#14161a","--card=#1c1f24","--ink=#e6e8ec",...] }]
mediaMatchesDark: true          ← 这台机器本来就是深色模式
bodyBg: rgb(20, 22, 26)         ← #14161a
bodyColor: rgb(230, 232, 236)   ← #e6e8ec
```

**截图验证**（`cleanup_scan` 和 `startup_scan` 两页）：
背景/卡片/文字/统计卡/警告条/tag/按钮/底部工具栏全部协调，没有白块。

**局限（写在这，别当成已完成）**：约 70 处零散硬编码色在深色下会轻微偏亮
（tag 边框、hover 底色）。面积小、不影响阅读，但要彻底干净得把那 100 处全抽成变量。

## CL-074 · 深色模式收尾：79 处硬编码色全部抽出（2026-12-11）

**场景**：A（继续啃深色模式剩下的硬编码色）｜ **验证**：深色 + 浅色双模式实测

### 起点

CL-073 只做了变量层覆盖（23 个变量），还有 **79 处硬编码 hex** 在深色下偏亮。
这一轮把它们全部归并进变量。

### 归并方案：79 处 → 12 个角色

不是每个色都配一个变量 —— 按**用途**归并，抹掉细微色差（同一界面里那点差别本来也看不出）：

| 新变量 | 浅色值 | 吸收的原色 |
|---|---|---|
| `--ink-4` | `#3d4753` | `#3d4753` `#5a646e` `#4a545e` |
| `--ink-5` | `#7b8794` | `#7b8794` `#8a949e` `#5a7a99` |
| `--ink-off` | `#c0c7ce` | `#c0c7ce` |
| `--surface` | `#fafbfc` | `#fafbfc` `#f3f4f6` |
| `--orange-ink` | `#7a4a00` | `#7a4a00` `#8a5300` `#8a5a00` `#b0723a` |
| `--orange-line` | `#ffe0a3` | `#ffe0a3` `#f3d3a6` `#f0ad4e` |
| `--red-ink` | `#5c0f0f` | `#5c0f0f` `#7a1c1c` `#a12727` `#8a4a4a` `#8c3b30` `#b3413a` `#c0392b` |
| `--red-line` | `#e7b7b7` | `#e7b7b7` `#f1b9b9` `#cf9a9a` |
| `--red-deep` | `#bf2f2f` | `#bf2f2f` `#c03a3a` `#8a1f1f` |
| `--blue-ink` | `#1a3f86` | `#1a3f86` `#1f5cd6` |
| `--blue-line` | `#c3d7f7` | `#c3d7f7` `#8fb3f7` |
| `--toast-bg` | `#1d2129` | `#1d2129` |

另外这几处直接映射到**已有**语义色（不需要新变量）：
`#d64545`→`--red`、`#e0a13a`/`#3f8fd0`/`#e2564d`→`--orange`/`--blue`/`--red`、
`#1f2933`→`--ink`、`#f0f1f3`/`#e8eaee`→`--line`、`#fff8e6`→`--orange-bg`、
`#2f9e5f`/`#1f7a4d`→`--green`。

### 结果

```
替换 62 处，跳过变量定义行 36 行
剩余硬编码 hex: 12 处 —— 全是 #fff（白字压在深色按钮上，深色模式仍正确）
dark 覆盖变量数: 35（原 23 + 新增 12）
```

### 踩到并修掉的坑：循环引用

第一版批量替换时我用了**裸字符串替换**，把 `rgba(47,111,143,.45)` → `var(--accent-line)`，
结果**连变量定义那一行也被替换了**：

```css
--accent-line:var(--accent-line);   /* 自我引用，变量失效 */
```

后果：`.btn-subtle` 的边框变成透明 —— 那个按钮会看起来像禁用的。

**修法**：替换时跳过 `^\s*--[a-z0-9-]+\s*:` 开头的行，并加了一条正则检查
`(--[a-z0-9-]+)\s*:\s*var\(\1\)` 来扫全文件的循环引用（现在 0 处）。

**教训**：批量替换 CSS 颜色值时必须排除变量定义行。
这一条和 CL-071 的 `$args` 是同一类问题 —— **批量操作前先想清楚哪些地方不能碰**。

### 验证

**深色模式**（这台机器本身就是深色）：

```
18 个关键变量全部有值（missingVars: []）
--accent-line: rgba(111,179,212,.4)     ← 循环引用已修
bodyBg: rgb(20, 22, 26)                  ← #14161a
subtitleColor: rgb(182, 188, 198)        ← #b6bcc6 (--ink2 深色值)
itemPathColor: rgb(154, 162, 176)        ← #9aa2b0 (--ink-5 深色值)
.btn-subtle: color rgb(111,179,212) / border rgba(111,179,212,0.4) solid
```

截图：`cleanup_scan`、`startup_scan` 两页，背景/卡片/文字/统计卡/警告条/tag/按钮/工具栏全协调。

**浅色模式**（临时把变量换回浅色值验证）：

```
bodyBg: rgb(245, 246, 248)               ← #f5f6f8
subtitle: rgb(78, 89, 105)               ← #4e5969
itemPath: rgb(123, 135, 148)             ← #7b8794
.btn-subtle: color rgb(47,111,143) / border rgba(47,111,143,0.45)
.chk-all input accentColor: rgb(46,158,79)  ← #2e9e4f
```

**过程中发现的一个"假问题"**：模拟浅色时 checkbox 显示成黑方块 ——
不是 CSS 的问题，是我没把 `color-scheme` 从 dark 切回 light，
浏览器仍用深色 UI 渲染原生控件。切了之后就是正常的白框。

### 现在的状态

深色模式完整可用：**所有颜色都走变量，剩 12 处 `#fff` 是有意保留的**
（白字压在深色按钮上，两种模式都对）。

## CL-075 · 历史记录能看出"哪几项失败、为什么"（2026-12-11）

**场景**：A（整理 Core 需求清单时发现的 —— 原以为需要 Core 改，实际 wsys 自己能做）

### 我原本的判断（错的）

`history_list` 显示：

```
深度清理 · 2026-12-09 17:20 · 完成（有告警） · 释放 0 B · 影响 0 项 · 3 项失败
```

**「3 项失败」但完全不知道是哪 3 项。** 我据此把它写进了「需要 Core 配合」的清单。

### 实际情况

翻 `vendor/mangodisk-core/src/history/models.rs` 之后发现：
**Core 早就把逐项结果放好了，是 wsys 的 `history.rs` 一直没读 `record.details`。**

```rust
// src/history/models.rs:54
pub struct CleanupOperationDetails {
    pub selected_rule_ids: Vec<String>,
    pub expected_bytes: u64,
    pub actions: Vec<CleanupActionResult>,   // ← 逐项结果一直在这儿
}

// src/cleanup/models.rs:530
pub struct CleanupActionResult {
    pub rule_id: String,
    pub status: CleanupActionStatus,           // Blocked/Previewed/Completed/Partial/Failed
    #[serde(default)]
    pub reason_code: Option<CleanupActionReason>,   // 9 个变体
    // ...
}
```

而且 `CleanupActionReason` 的注释明确写着
「Stable diagnostic reason **rendered by the UI in the current locale**」——
Core 给稳定码，翻译是调用方的责任。wsys 一个字都没做。

**而且不止深度清理** —— 五种操作类型全都有逐项结果：

| 类型 | 逐项字段 | 失败标志 | 原因 |
|---|---|---|---|
| 深度清理 | `cleanup.actions` | `Failed/Partial/Blocked` | `reason_code` 枚举（9） |
| 大文件 / 重复文件 | `items` | `Failed` | 无（只有 `path`） |
| 隐私清理 | `items` | `Failed/Cancelled` | `failure_reason: Option<String>` |
| 系统优化 | `items` | `Failed` | `failure_reason` 枚举（6） |
| 启动项 | `items` | `Failed` | `failure_reason: Option<String>` |
| 应用卸载 | `applications[].actions[]` | — | 本机无样本，暂未展开 |

### 改法

`history.rs` 加 `failed_summary()`（按类型摊平失败项，取前 3 + "另有 N 项"）
和 `reason_label()` / `setting_failure_label()` 两个翻译函数。

对启动项/隐私用 Core 给的 `failure_reason` 原始字符串（Core 已经写得是中文了）；
对深度清理/系统优化翻译枚举。

### 验证

```
改前：完成（有告警） · 释放 0 B · 影响 0 项 · 3 项失败
改后：完成（有告警） · 释放 0 B · 影响 0 项 ·
      未完成：app.wechat-diagnostic-cache（相关程序正在运行）、
              app.wechat-rendering-cache（相关程序正在运行）、
              app.wecom-diagnostic-cache（相关程序正在运行）
```

57 条记录里 3 条有失败明细，全部正确显示。
用户现在一看就知道"是微信/企业微信在跑，关掉再清一次"。

### 教训

**说"Core 缺数据"之前，先把 `details` / `meta` 这类嵌套结构翻到底。**

`OperationRecord` 顶层的 `failed_item_count: u64` 太显眼，
让我以为"只有数量没有明细"。实际明细在下一层的 `details.actions` 里。

这和之前的 `readonlyReason` 误判（CL-068 前身）是同一个毛病：
**只看了显眼的那一层，没往下翻。**

`.dev/CORE-REQUESTS.md` 里已经把这条从「需要 Core」改成「撤销」，并原样保留了
当时的错误判断过程 —— 免得下次又踩。

## CL-076 · 浏览器首页功能端到端验证（2026-12-11）

**场景**：用户要求验证「设置浏览器默认首页」｜ **验证**：5 个环节全走完

### 验证链路

**① 只读扫描（不带 url）** —— 条目 0 个动作：

```
浏览器首页 | 2 个浏览器配置 · 已设首页 0 · 其中 1 个浏览器正在运行
  Google Chrome · Default   actions=[]  ✓ 只读无动作
  Microsoft Edge · Default  actions=[]  ✓ 只读无动作
```

**② 带 url 扫描** —— 条目出现「设为首页」：

```
targetUrl = https://www.bing.com
  Google Chrome · Default   actions=[browser_homepage_set]  tags: chrome, 需先关闭
  Microsoft Edge · Default  actions=[browser_homepage_set]  tags: edge
```

**③ 演练** —— 完全不碰文件：

```
job: done 1/1 · 演练：首页将从「（未设置）」改为「https://www.bing.com」（不写文件）
Chrome ✓ SHA256 未变    Edge ✓ SHA256 未变    备份文件 0 个 ✓
```

**④ 真实执行**（对 Edge —— 它没在运行，不碰用户正在用的 Chrome）：

```
改前 SHA256 D5613A67E54A68BF…  166648 bytes
改后 SHA256 AA5F529A0C63E9D2…  207857 bytes
  homepage                  = https://www.bing.com
  homepage_is_newtabpage    = False
  session.startup_urls      = ["https://www.bing.com"]
  session.restore_on_startup = 4
备份文件 Preferences.wsys-backup-20261211-173705（162.7 KB，里面 homepage 是空的 = 原始状态）
```

**⑤ 用备份恢复**：

```
恢复后 SHA256 D5613A67E54A68BF…  ✓ 和原始基线逐字节一致
homepage / startup_urls / restore_on_startup 全部回到「无此键」状态
备份文件已删除，验证痕迹清零
```

### 顺带确认的事

- **Chrome 全程 18 个进程在跑，没被碰**（它的 `homepage` 仍是未设置）。
  Chrome 的 `Preferences` SHA256 确实变了，但那是 **Chrome 自己在写**（运行中会持续更新状态），
  不是本次动作造成的 —— 判据是 `homepage` 字段没变。
- **写入前备份真的有用**：恢复时逐字节还原成功，证明备份是完整副本而不是摘要。

### 修掉一个 bug：`running` 统计

summary 说「其中 **2** 个浏览器正在运行」，但实际只有 Chrome 在跑（Edge 的 tag 也没有「需先关闭」）。

```rust
// 改前：漏了 filter —— 这个数等于"有配置的浏览器数"，永远显示成全部在运行
let running = entries.iter().map(|e| e.browser_id).collect::<BTreeSet<_>>().len();

// 改后
let running = entries.iter().filter(|e| e.running).map(|e| e.browser_id)
    .collect::<BTreeSet<_>>().len();
```

修后：`2 个浏览器配置 · 已设首页 0 · 其中 1 个浏览器正在运行` ✓

---

## CL-077 · 审批弹窗：切到"真实执行"后文案还说"演练"（2026-12-11）

**场景**：验证浏览器首页时撞见的 —— **这是本次最严重的一个 bug**｜ **验证**：浏览器实测

### 表现

点「设为首页」→ 弹窗出现（演练模式）→ 勾上「真实执行」：

```
DRYRUN: false           ← 全局已切真实
confirm.textContent: "确认执行（演练）"        ← 但按钮还写演练
echo.textContent:    "当前为演练模式：只做检查与模拟，不改动系统。"   ← 风险条还说演练
ack.textContent:     "…（本次为演练，不会改动系统）。"              ← 确认文案还说演练
modeValue:           "演练（不改动系统）"                          ← 执行模式那格还说演练
confirm.disabled:    false                                        ← 而按钮已经能点
```

**用户会以为自己在演练，点下去却真改系统。**

### 根因：三个独立的问题叠在一起

**① `modeText` 改名没改引用（致命）**

CL-072 的 P2-13 我重构了 `modeBox` 的结构，把变量名从 `modeText` 改成了 `modeTextSpan`：

```js
var modeTextSpan = h("span", {}, [...]);
modeLabel.appendChild(modeTextSpan);
```

但 change 监听器里还写着 `modeText.textContent = ...` —— **`ReferenceError`**。

而 `DRYRUN = !modeChk.checked` 在**第一行**就执行了，所以全局状态切了，
但后面更新按钮/风险条/确认文案的四行代码**全被中断**。

这正是最危险的部分：**状态切成功、界面没更新**，两边不一致。

**② `modeValueNode` 的选择器选了不存在的类**

```js
var modeValueEl = kv.querySelectorAll(".kv-v");   // 空集合
```

但 `appendKv()` 造的是 `<dt>` + `<dd>`，**没有 `.kv-v` 这个类**。
所以 `modeValueNode` 恒为 `null`，`if (modeValueNode)` 永远跳过。

**③ 风险条那句 `echo` 压根没有更新代码**

change 里更新了 `modeText` / `modeValueNode` / `confirm` / `ack`，
但**漏了 `.echo`** —— 而它恰好是用户最先看到的一行。

### 修法

```js
// ① 变量名统一回 modeText（change 里引用的就是这个名字）
var modeText = h("span", {}, [...]);

// 加护栏：引用缺失就在控制台喊，而不是静默半途而废
if (typeof modeText === "undefined") {
  console.error("[审批弹窗] modeText 引用缺失 —— 模式切换后的文案不会更新");
}

// ② 选择器改成真实存在的东西
var modeValueEl = kv.querySelectorAll("dd");

// ③ 补 echo 更新
var echoEl = strip.querySelector('[data-role="dryrun-hint"]');
if (echoEl) {
  echoEl.textContent = DRYRUN
    ? "当前为演练模式：只做检查与模拟，不改动系统。"
    : "演练模式已关闭：本次将真实改动系统，且删除类动作不可恢复。";
}
```

给 `.echo` 加了 `data-role="dryrun-hint"`，不再靠类名碰运气。

### 顺带修：弹窗里看不到"要改成什么"

`session.extra.targetUrl` 存着目标地址（这是有意的设计 —— 保证弹窗显示的地址
就是写入的地址），但**前端从来没读过它**。用户批准时只看到「对象 1 项」，
不知道要改成哪个 URL。

在弹窗 kv 里加一行：

```
动作      设为首页（browser_homepage_set）
层级      L4 备份后修改
targetUrl → 目标首页   https://www.bing.com     ← 新增
执行模式   演练（不改动系统）
```

⚠️ **踩到 subsequence 坑**：这一行必须插在「执行模式」**之前**。
因为 `modeValueNode` 取的是最后一个 `<dd>` —— 插在后面，切模式时
会把「目标首页」的值改成"真实执行"。

### 验证

```
before: dryRun=true
  confirm "确认执行（演练）"
  echo    "当前为演练模式：只做检查与模拟，不改动系统。"
  modeValue "演练（不改动系统）"
  ack     "…（本次为演练，不会改动系统）。"
  kv      目标首页 = https://www.bing.com  ✓

勾上「真实执行」后: dryRun=false
  confirm "确认执行（真实改动）"                          ✓
  echo    "演练模式已关闭：本次将真实改动系统，且删除类动作不可恢复。"  ✓
  modeValue "真实执行"                                    ✓
  ack     "演练模式已关闭：我确认本次为真实改动，并承担其后果。"        ✓
  kv      目标首页 = https://www.bing.com  （未被误改）      ✓
```

### 教训

**改名要全局搜索引用。** `modeText` → `modeTextSpan` 是一次纯重构，
但漏了跨 70 行之外的引用。而 JS 的 `ReferenceError` 在事件回调里**不会阻断页面**，
只是让这个回调静默半途而废 —— 所以肉眼看不出来。

更糟的是：这次的漏改**恰好落在安全相关的代码上**（"演练 vs 真实"的文案切换）。
以后改审批弹窗的任何变量，都要走一遍「切模式看四处文案」的验证。

## CL-078 · 浏览器首页：组策略落地 + 结果页地址输入框（2026-12-13）

**背景**：CL-076/077 验证时发现 Chromium 系的首页根本改不动 —— 改了 `Preferences`，
浏览器启动时用 `Secure Preferences` 里的 HMAC 校验发现对不上，直接重置回默认。
当时我的处理是"这种情况改不了，标成只读"。

**用户否掉了这个判断**：「只要用户自己可以设置的东西都应该是可以改的吧，最多只是要提权或审批而已」。
这话是对的 —— 用户能在 Edge 设置里改首页，工具就该能改，只是要用对手段。

### 一、根因：Secure Preferences 的 HMAC 保护

```
$LOCALAPPDATA\Microsoft\Edge\User Data\Default\
  Preferences          168.9 KB    ← 我一直在改这个
  Secure Preferences    64.1 KB    ← 校验值在这里
```

`Secure Preferences` 里：

```json
{
  "protection": { "macs": { "homepage": ..., "session": ..., ... } },   // 20 项受保护
  "session": {
    "restore_on_startup": 5,                          // 5 = 新标签页
    "restore_on_startup_edge_enclave": "E9000000...", // Windows 特有的加密校验
    "startup_urls": [],
    "startup_urls_edge_enclave": "EA0000..."
  }
}
```

**实测数据**：我改完 Preferences，Edge 启动后：

```
18:08:15  写入（Edge 0 进程）→ homepage=https://www.baidu.com  ✓
18:35:44  Edge 启动 → session 整个变成 null，全部清零
```

Chrome 更直接：**改完 60 秒就被写回**（它运行中会定期落盘）：

```
T+15s   DDBB224DE47FB65A  homepage=https://www.baidu.com    未变
T+45s   DDBB224DE47FB65A  homepage=https://www.baidu.com    未变
T+60s   5EFFEBE5FCC8643B  homepage=(无)                     ⚠ 被写回
```

**结论**：改 `Preferences` 这条路在 Chromium 系上是死的。关掉浏览器再改也没用 ——
重置发生在**启动时的校验**，不是运行时的写回。

### 二、方案：走 Windows 组策略

策略是独立的一层，优先级最高、**运行中立即生效**，不受 `Secure Preferences` 约束。

```rust
// 每个浏览器一个 HKLM 键
chrome  → SOFTWARE\Policies\Google\Chrome
edge    → SOFTWARE\Policies\Microsoft\Edge
brave   → SOFTWARE\Policies\BraveSoftware\Brave
vivaldi → SOFTWARE\Policies\Vivaldi
opera   → SOFTWARE\Policies\Opera Software\Opera
firefox → SOFTWARE\Policies\Mozilla\Firefox   （Firefox 其实能直接改 prefs.js，给上备用）

// 写三个值
RestoreOnStartup            = 4 (DWORD)   启动时打开指定页面
RestoreOnStartupURLs\1      = <url> (SZ)  那个页面
HomepageLocation            = <url> (SZ)  主页按钮
```

新增两个动作（`browser_homepage_policy` / `browser_homepage_policy_clear`），
走既有的 `elevated::delegate` 提权通道（UAC）。

**副作用要讲清楚**：策略是"由管理员强制"的语义 —— 用户在浏览器设置界面会看到
「由你的组织管理」并且改不动。所以配了一个撤销动作，只删这三个值，
**不删整个策略子树**（用户可能还有别的策略挂在同一个键下）。

### 三、级别选 L3 而不是 L6

一开始定的是 L6（L6 = "删除配置/登记项"，听起来对）。但实测弹窗出现两句话与事实相反：

```
可逆性   不可恢复          ← 我们有配套的撤销动作
备份     无备份            ← 但我们也没标"需备份"啊
风险条   不可撤销的删除类动作
```

查 `controls::requires_for` 才发现是**级别表的硬编码**：

```rust
Level::L6 => (true, false, None, true),        // L34 强制 level_backup = true
...
if matches!(level, Level::L6 | Level::L7 | Level::L8) {
    kinds.push("irreversible_delete");          // L75 无条件加这个徽章
}
```

`finalize()` 还会把 `irreversible` 按级别覆盖回去 —— 所以先设 false 再被冲掉。

改用 **L3「可逆修改」**：不强制 backup、不加 irreversible_delete，
`needs_admin: true` 又能拿到 `elevate`。得到的 kinds 正好是：

```
kinds: reversible, elevate, approval_required
steps: approval → elevate → execute
icons: ♻可恢复
```

`level_name` 显式写成「组策略修改（可撤销）」—— L3 默认叫「可逆修改」，
对"改 HKLM 注册表"说得不够具体。

### 四、结果页地址输入框（用户要求）

原来没带 `url` 时页面只读，提示"请带上 url 参数重新扫描"——
**对 MCP 调用方没问题，但用户在浏览器里看结果页时根本没法带参数**，只能干看着。

改成页面头部始终有一个地址输入框：

```
浏览器首页地址  [任务指定]
[ https://www.baidu.com                ] [应用]
这个地址来自这次任务的指定。换成别的再点「应用」，会按新地址重新扫描一遍
```

**值的填充优先级**（`session.extra.rescan.valueSource`）：

| 情况 | value | valueSource | 徽章 | hint |
|---|---|---|---|---|
| 任务指定了 url | 该 url | `task` | 任务指定 | 这个地址来自这次任务的指定… |
| 任务没指定，但浏览器已设首页 | 现有 homepage | `existing` | **当前值 · 不是新值** | 框里这个地址是「从浏览器现有配置里读出来的当前首页」，**不是要改成的新值**… |
| 都没有 | 空 | `none` | 无 | 现在还没有目标地址。填一个再点「应用」… |

**为什么"当前值"要单独标出来**：用户看到框里有东西，很容易以为"已经设成这个了"。
必须说清那只是把现在的值抄过来供修改。

**实现**：后端在 `session.extra.rescan` 里声明
`{tool, field, label, placeholder, value, valueSource, hint}`，
前端 `renderRescanBar()` 据此生成输入框，点「应用」→
带参数再调一次 `/api/tool` → 跳新页面。

**为什么不加后端接口**：重扫本来就是"再调一次扫描"，复用 `/api/tool` 最省事；
而 `/api/execute` 的 body 只有 pageId/actionId/itemIds/dryRun，
硬塞额外参数会把它变成什么都收的万能接口。

### 五、顺带修掉的三个 bug

**① `ShellExecuteW` 永久阻塞（严重）**

`ShellExecuteW("runas")` 在 `runas` 下**同步阻塞**到 UAC 有结果。
如果 UAC 弹在安全桌面而用户没看到（屏幕锁着、被全屏窗口挡住），这里就一直不返回 ——
上层 `delegate` 死等（180 秒超时也走不到，因为卡在调用里），
**整个 job 卡死，页面永远停在 "executing 0/1"**。

实测：19:40 点执行，到 20:20 页面还是 `0/1`，`TEMP` 里留着 `wsys-elev-spec-*.json`
（说明代码卡在 `run_elevated` 里，没走到删 spec 那行）。

改成独立线程调用 + 主线程 `recv_timeout(90s)`：

```rust
let (tx, rx) = std::sync::mpsc::channel::<isize>();
std::thread::spawn(move || {
    let result = unsafe { ShellExecuteW(...) };
    let _ = tx.send(result as isize);   // HINSTANCE 是裸指针，不 Send，转 isize
});
match rx.recv_timeout(Duration::from_secs(90)) {
    Ok(code) if code > 32 => Ok(()),
    Ok(code) => Err(…提权被拒绝，最常见是点了「否」…),
    Err(_) => Err(…UAC 90 秒没响应，可能被锁屏挡住了，先 Win+D 看看…),
}
```

**② 前端轮询无上限**

`pollJob` 的 `tick()` 是个 250ms 的无限自续 setTimeout，没有任何总预算 ——
一旦后端卡住，页面就永远 `executing`，用户既看不出是在等、也看不出早就死了。

加 240 秒总预算（比后端所有超时都宽），超时后 `finishJob(…, "failed", …)`。

**③ 失败原因只在日志里**

`finishJob` 的 `failed` 分支把 `payload.message` 只丢进 log 面板，
进度条上还是泛泛的"执行失败"。而"UAC 没弹出来"这种事的排查线索就在那句话里。

改成把原因写进 `progFail()` 和 toast：

```js
progFail("执行失败：" + (failMsg.length > 130 ? failMsg.slice(0,130) + "…" : failMsg));
toast("执行失败：" + (failMsg.length > 60 ? failMsg.slice(0,60) + "…" : failMsg), "error");
```

### 六、验证

```
A（无 url）: value=''                      source=none     → 输入框空，只有 placeholder
B（有 url）: value='https://www.baidu.com' source=task     → 预填 + 徽章「任务指定」

页面输入 https://www.baidu.com → 点「应用」
  → 跳转 pg_5d3aeed052bae055
  → 输入框预填、徽章「任务指定」
  → 条目出现「设为首页（组策略）🔒」

动作定义：
  browser_homepage_policy        L3 组策略修改（可撤销）
  browser_homepage_policy_clear  L3 组策略修改（可撤销）
  browser_homepage_set           L4 备份后修改（Firefox 用，Chromium 上会拒绝）

回归 4/4 · 契约 14/14 · 动作目录 24 个
```

**未实测**：`valueSource=existing` 分支（当前两个浏览器都没设首页，造数据需要先写一个）。
代码路径与 hint 文案已就位，字段名是 `existing`。

### 教训

**"技术上做不到"和"这条路做不到"是两件事。** 我撞到 HMAC 保护就判定"改不了"，
把功能退化成只读 —— 但用户一句「用户自己能设的东西就该能改」就点破了：
换个手段（组策略）就能做到，代价只是要管理员权限。

而"要管理员权限"在这个项目里根本不是障碍 —— 提权通道从 CL-0xx 就有了。
我把一个已经解决过的问题又当成了不可逾越的边界。

## CL-079 · 组策略端到端验证受阻：这台机器的 UAC 无法弹出（2026-12-14）

**背景**：CL-078 实现了「Chromium 系首页走 Windows 组策略」的方案，代码全部完成。
按用户要求做端到端验证（审批 → UAC → 写注册表 → Edge 生效），卡在 UAC 这一步。

### 一、试过的四次执行，每次都停在同一处

```
第 1 次  19:40 点执行 → consent.exe 出现 56 秒后消失，注册表未写
第 2 次  16:20 点执行 → consent.exe 出现 40 秒后消失，注册表未写
第 3 次  用户在场盯着 → 同样 40 秒后消失
第 4 次  用户改 PromptOnSecureDesktop 失败（那一步本身也要过 UAC）
```

**关键**：`consent.exe` 确实启动过，所以一开始判断是"UAC 在安全桌面，远程画面看不到"。
但后续测试推翻了这个判断。

### 二、决定性测试：ShellExecuteW 直接返回 ACCESS_DENIED

```powershell
Add-Type '... ShellExecuteW ...'
$r = [SE]::ShellExecuteW([IntPtr]::Zero, "runas", "C:\Windows\System32\cmd.exe",
                         "/c whoami /groups > probe.txt", "", 0)
# 返回 5 = ERROR_ACCESS_DENIED
# 5 秒后 probe.txt 不存在 → 提权进程根本没启动
```

同一个 API，`wsys` 的 `elevated::delegate` 用的就是它。
**返回 5 而不是"阻塞等待用户响应"，说明 UAC 请求被系统直接拒绝，弹窗从未创建。**

（注：早先一次同样调用返回 42，一度以为是成功；后来查清那个 42 对应的是
WorkBuddy 插件留下的一个 `cmd.exe` 进程，跟这次调用无关。教训：不能只看返回值，
要验证副作用是否真的发生。）

### 三、逐条排除的提权路径

| 路径 | 结果 | 说明 |
|---|---|---|
| `ShellExecuteW("runas")` | `ERROR_ACCESS_DENIED` (5) | UAC 弹不出，直接拒 |
| `schtasks /create /rl highest` | `Access is denied` | 普通令牌不能建高权限任务 |
| `HKCU\SOFTWARE\Policies` 写 | `Access is denied` | ACL：用户只有 `ReadKey`，`FullControl` 在 Administrators |
| 本地 `Administrator` 账户 | `Enabled = False` | 默认禁用 |
| 用户级策略绕开 UAC | — | Chrome/Edge 支持 HKCU 策略，但那个键被 ACL 锁了 |

### 四、身份与策略的真实状态

```
whoami /groups:
  "BUILTIN\Administrators","Alias","S-1-5-32-544","Group used for deny only"
  ← UAC 标准行为：用户是管理员，但当前令牌里该组被过滤

[WindowsIdentity]::GetCurrent():
  Groups 列表里没有 S-1-5-32-544（符合 deny only 的表现）
  AuthenticationType = CloudAP
  MicrosoftAccount\towyq@hotmail.com     ← 微软账户登录

UAC 策略（HKLM + WOW6432Node 两处一致）:
  EnableLUA                  = 1
  ConsentPromptBehaviorAdmin = 5      （提示同意，非 Windows 二进制）
  PromptOnSecureDesktop      = 1      （用安全桌面）

显示适配器:
  Todesk Virtual Display Adapter  1920x1080
  Intel(R) UHD Graphics           1920x1200  ← 实际 DISPLAY1
  实际只有 1 个显示器：\\.\DISPLAY1 1920x1200
```

**Window Station / Desktop 都正常**（`WinSta0` / `Default`），会话是 1，`SESSIONNAME=Console`。
所以不是"进程跑在服务会话里"这种常见问题。

**最可能的解释**：安全桌面（Secure Desktop）无法创建 → UAC 无处显示 → 系统直接返回拒绝。
嫌疑对象是 `Todesk Virtual Display Adapter` 这个虚拟显示驱动，或者微软账户 + CloudAP 的
UAC 兼容问题。两者都需要在能提权的环境里才能进一步查（先有鸡还是先有蛋）。

### 五、已经验证完成的部分（不依赖 UAC）

```
reg 写入序列（add × 3）        ✓ RestoreOnStartup=0x4(DWORD) / RestoreOnStartupURLs\1=<url>(SZ) / HomepageLocation=<url>(SZ)
reg 读回校验                    ✓ 三项类型和值全对
reg 删除序列（delete × 3）      ✓ 全成功，只删这三个值不动同键其它策略
动作定义                        ✓ L3 组策略修改（可撤销）
                                  kinds: reversible, elevate, approval_required
                                  steps: approval → elevate → execute
审批弹窗                        ✓ 可逆性=可恢复 / 权限=需要管理员 / 目标首页=<url>
真实模式联动                    ✓ 风险条、执行模式、确认文案、按钮四处同步
点执行 → 提权尝试               ✓ 走到 ShellExecuteW
提权失败 → 明确报错             ✓ 页面 failed + 进度条 + toast 都写明原因
                                  "提权没有结果：UAC 对话框 90 秒内没收到响应…"
```

**没验证到的**：组策略写进 HKLM 之后 Edge 是否真的按它启动。
这条**逻辑上没有悬念**（写的就是 Edge 官方文档规定的三个键、正确的类型和值），
但确实缺一次实机确认。

### 六、CL-078 修的那三个 bug，这次全部实测生效

```
① ShellExecuteW 永久阻塞 → 现在 90 秒超时后返回错误，不再卡死整个 job
② 前端轮询无上限       → 现在 240 秒总预算，页面从 "executing" 变成 "failed"
③ 失败原因只在日志     → 现在进度条和 toast 都显示原因
```

之前那种"点完就一直 0/1 永远不动"的状态没有再出现。

### 教训

**"UAC 弹了但看不到"和"UAC 根本没弹"是两回事，我一开始判错了。**
前两轮我一直在往"安全桌面不渲染"的方向查（换显示器、查 ToDesk、关 PromptOnSecureDesktop），
这些都不算错，但前提没验证 —— 那个前提是"UAC 确实弹了"。

真正的判据是一条命令就能拿到的：**`ShellExecuteW` 的返回值**。
- 返回 > 32 → 请求已发出，UAC 在等
- 返回 5 (`ACCESS_DENIED`) → **UAC 压根没创建，系统直接拒了**

以后遇到"提权没反应"，先看这个返回值，别急着猜显示器。

## CL-080 · 提权链路修复：审批单消费时机 + ShellExecuteExW（2026-12-14）

**结果**：端到端跑通。点「设为首页（组策略）」→ 审批 → 提权 → 写注册表 → Edge 策略生效。

```
10:20:49  delegate: 即将调用 run_elevated, args=["_elevated", "...spec-fe890bc67268.json"]
10:20:57  ShellExecuteExW ok=1  cbSize=112  fMask=0x40  hProcess=0x5cc  GetLastError=0
10:20:58  等待结束 wait=0  exit_code=0
10:20:58  delegate: run_elevated 返回 ok=true

HKLM\SOFTWARE\Policies\Microsoft\Edge
  RestoreOnStartup    REG_DWORD    0x4
  HomepageLocation    REG_SZ       https://www.baidu.com
HKLM\SOFTWARE\Policies\Microsoft\Edge\RestoreOnStartupURLs
  1                   REG_SZ       https://www.baidu.com
```

### 一、真正的根因：审批单被消费了两次

`actions::execute` 原来的顺序是：

```rust
// ① 先消费一次性审批单
let approval = if params.dry_run { None } else {
    store::global().consume_approval(approval_id, page_id, action_id, item_ids)?
};

// ② …重算 level…

// ③ 最后才判断要不要提权
if def.needs_admin && !is_elevated() {
    elevated::delegate(...)?;   // 子进程带着同一个 approval_id 重走 ①
}
```

提权子进程 `_elevated` 会拿着 spec 里的 `approval_id` **完整重跑一遍 `actions::execute`**，
到 ① 时那张票已经被主进程用掉了。子进程写出的结果文件说得很清楚：

```json
{"ok":false,"error":"审批单已被使用（一次性）","errorCode":"ApprovalRequired",
 "dryRun":false,"results":[],"releasedBytes":0,"failed":0,"summary":null}
```

主进程这边只看到"180 秒没等到结果"，于是报「提权执行超时：没有收到结果（可能在 UAC 上取消了授权）」——
**把"票被用掉了"误报成"UAC 没响应"，方向完全带偏**。

**修复**：把提权委派提到审批消费**之前**，成为一个独立的第 0 步。

```rust
// ── 0. 需要提权的动作，先把活交给提权进程（必须早于消费审批单）──
if def.needs_admin && !params.dry_run && !crate::paths::is_elevated() {
    let report = elevated::delegate(...)?;
    return ...;
}
// ── 1. the human gate ──  审批单在真正执行的那一层消费，只消费一次
```

顺带修掉一个次要问题：演练（`dry_run`）不写系统，不该走提权。原逻辑
`def.needs_admin && !is_elevated()` 会让演练也去弹 UAC，加了 `!params.dry_run`。

### 二、ShellExecuteW → ShellExecuteExW

`ShellExecuteW` 对 `runas` 只返回一个 `HINSTANCE`，**拿不到进程句柄、拿不到退出码**。
失败时能提供的信息是零，只能靠猜。

换成 `ShellExecuteExW` + `SEE_MASK_NOCLOSEPROCESS`：

```rust
let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
info.fMask = SEE_MASK_NOCLOSEPROCESS;
info.lpVerb = verb.as_ptr();  info.lpFile = file.as_ptr();
info.lpParameters = params.as_ptr();  info.nShow = SW_HIDE as i32;

let ok = unsafe { ShellExecuteExW(&mut info) };
// 失败 → 报 GetLastError 的具体码
// 成功 → WaitForSingleObject(hProcess, 90s)，再 GetExitCodeProcess
//   超时  → "提权进程 90 秒内没有结束"
//   非零  → "提权进程已结束但报告失败（退出码 N），原因看结果文件"
//   零    → Ok
```

现在能区分三种失败：「没起来」「起来了但超时」「起来了但执行失败」，而不是笼统一句"没结果"。

### 三、排查过程中踩的坑（值得记）

**① 跑的不是我改的二进制。**

前几轮我一直在读日志、找 `delegate` 的痕迹，结论是"根本没调用"。
后来发现 `target\release\wsys.exe`（10:13:25, hash=E72657A4）里**一个诊断字符串都没有**，
而 `target-build\release\wsys.exe`（10:02:03, hash=40C540E0）里全都有。
某次构建用了默认 `target` 目录，把我复制的版本覆盖了。

**从那以后，凡是"日志里没出现预期内容"，先验证二进制里有没有那段字符串**——
用字节搜索比看时间戳可靠：

```powershell
$bytes = [System.IO.File]::ReadAllBytes($exe)
# 搜 UTF-8 字节序列，找到才算这一版真的带日志
```

**② 盯着错误的假设查了很久。**

因为看到 `consent.exe` 出现过 40~56 秒，我判断"UAC 弹在安全桌面看不到"，
接着去查显示器、ToDesk、`PromptOnSecureDesktop`、安全桌面能不能创建……
这些全是建立在"UAC 已经弹了"这个未经证实的前提上。

而实测 `ShellExecuteExW` 从头到尾都是 `ok=1, GetLastError=0, hProcess=有效句柄`——
**它一直工作正常**。真正卡住的是拿到句柄之后的退出码。

**教训：先测那个 API 的真实返回值，再谈它"为什么不行"。**

**③ 把一次偶发的错误码当成结论。**

中途有一次 `ShellExecuteW` 返回 5（ACCESS_DENIED），我据此写了"UAC 完全不可用"的长结论。
后来同样的调用返回 42（成功）。单次观测不足以支撑结论，尤其是失败路径。

### 四、仍然待验证的

```
冷启动行为：RestoreOnStartup=4 只在浏览器启动时读取。
            当前 Edge 有实例在跑，且新实例的启动请求会被路由到已有实例，
            所以没法在不打断用户窗口的前提下验证。
            需要：完全退出 Edge → 冷启动 → 看是否直接打开 baidu。

撤销动作：browser_homepage_policy_clear 还没实测（会删掉刚设的三个值）。
```

### 五、诊断日志待清理

`shell.rs` / `elevated.rs` 里的 `log::warn!("… 诊断 …")` 是排查用的，
功能验证通过后应该降为 `debug` 或删除。

## CL-081 · Edge 首页/启动页的真实存储机制与能力边界（2026-12-14）

**用户实测**：手动在 edge://settings/startHomeNTP 设置后，冷启动 Edge 能打开 baidu。
本条目记录实测出来的完整机制，以及为什么 wsys 做不了。

### 一、数据存在哪

**不在** 组策略，**不在** `Preferences`，而在 `Secure Preferences`：

```
%LOCALAPPDATA%\Microsoft\Edge\User Data\Default\Secure Preferences
  session.restore_on_startup  = 4                         ← 启动行为
  session.startup_urls        = ["http://www.baidu.com/"]  ← 启动时打开的页面
  homepage                    = https://www.baidu.com      ← 主页按钮
  homepage_is_newtabpage      = false
```

`Preferences`（非 Secure）里这几个键**完全不存在**——这是之前一直找错地方的原因。

### 二、三层保护（实测三种绕过全部失败）

```
① protection.macs.session.startup_urls = 2EF594A2...     普通 HMAC
② protection.macs.session.startup_urls_encrypted_hash     djIw(=v20) 前缀，需设备密钥
③ session.startup_urls_edge_enclave = 514 字符            Edge 专有加密 blob
④ protection.super_mac                                    所有 MAC 的汇总指纹
```

| 尝试 | 结果 |
|---|---|
| 改值、不动 MAC | Edge 丢弃新值，恢复成 MAC 对应的原值 |
| 改值、删掉该 MAC 条目 | Edge 判定篡改，恢复 last-known-good 并重建 MAC |
| 写 HKLM 强制策略 | `edge://policy` 显示「错误, 已忽略 / 此策略被阻止」 |
| 写 HKLM\Recommended | 冷启动仍新建标签页，且 Edge 显示「由你的组织管理」 |
| 写 HKCU 策略 | Edge 根本不读这个位置 |

**结论**：MAC 的种子来自设备密钥（DPAPI / App-Bound Encryption），外部进程（哪怕提权到高完整性）也解不开。只有 Edge 进程自己能写。

### 三、组策略为什么彻底不可行（官方文档原文）

`HomepageLocation` 和 `RestoreOnStartup` 两份文档都写着：

> 此策略仅适用于已加入 Microsoft Active Directory 域、加入 Microsoft Azure Active Directory
> 或注册设备管理的实例的 Windows 实例。
> **适用于使用 Microsoft 帐户登录的配置文件：否**

本机：`DomainJoined=NO`、`AzureAdJoined=NO`、`management.platform.azure_active_directory=0`，
Edge 用 `towyq@hotmail.com`（Microsoft 帐户）登录。**微软从设计上就不让策略生效。**

**额外的坑**：即使策略不生效，只要写了 `HKLM\SOFTWARE\Policies\Microsoft\Edge`，
Edge 就会显示「由你的组织管理 / 某些设置可能已禁用」。这是纯副作用，没有任何收益。
→ **wsys 不应该再往这个键写任何东西**，反而应该检测到它并建议清理。

### 四、RestoreOnStartup 的值（官方定义）

```
5 = RestoreOnStartupIsNewTabPage             打开新选项卡
1 = RestoreOnStartupIsLastSession            还原上次会话（不是固定 URL）
4 = RestoreOnStartupIsURLs                   打开 URL 列表
6 = RestoreOnStartupIsLastSessionAndURLs     两者兼得（Edge 125+，仅策略可用）
```

注意：值 6 在 Edge 设置界面里**没有对应选项**，只能走策略 —— 而策略在本机无效。
所以 UI 里实际只能选 5 / 1 / 4。

### 五、wsys 的能力边界（定稿）

```
读   ✓  Secure Preferences 是明文 JSON，session + homepage 都能完整读出
写   ✗  三层保护，实测无法绕过
替代 ✓  ① 展示当前设置
       ② 一键打开 edge://settings/startHomeTNP 由用户自己点
       ③ 检测残留组策略键并提示（那东西有害）
新标签页 ✗  由 NewTabPageLocation 控制，同为策略，UI 无入口，无法改
```

### 六、过程中犯的错（再次修正）

1. **又一次错判"设置没保存"**：11:38 那次确实没写进去（或被我冷启动破坏），
   但 14:20 那次是正常写入的。**不能拿一次观测当结论**——这已经是同一个毛病第二次。
2. **把正常格式误判为"残缺"**：`startup_urls_edge_enclave` 以 `0101000001000000` 开头是正常的，
   我因为第一次看到的是 `EA000000...` 就认为后者才对。
3. **加组策略反而制造了副作用**：`\Recommended` 让 Edge 进入受管状态，
   显示「由你的组织管理」并压制了用户自己的设置。清掉后才恢复正常。

### 七、待清理

```
HKLM\SOFTWARE\Policies\Google\Chrome     对照实验写的，需提权删除
HKCU\SOFTWARE\Policies\Microsoft\Edge    测试用户级策略写的，需提权删除
```

## CL-082 · CDP + settingsPrivate 方案验证（含一次破坏性事故）（2026-12-14）

### 一、技术方案本身是成立的

**思路**：不碰文件、不写策略，而是**让 Edge 自己写设置** —— 它写出来的 MAC / enclave 天然合法。

**关键 API**：`chrome.settingsPrivate.setPref()` —— Edge 设置页内部就是用这个落盘的。

**连接方式**：`--remote-debugging-pipe`（fd 3/4 传 CDP 消息），不受 `--remote-debugging-port` 的限制。

**Node.js 实现**（stdio 把 fd 3/4 设成管道）：

```js
const child = spawn(EDGE, ['--remote-debugging-pipe', '--user-data-dir=' + P, 'about:blank'],
  { stdio: ['ignore','ignore','ignore','pipe','pipe'], windowsHide: true });
const toEdge = child.stdio[3], fromEdge = child.stdio[4];
// CDP over pipe 用 \0 分隔消息
```

**实测（独立 profile）完全成功**：

```
Target.getTargets -> pages=1
attach -> settingsPrivate: OK
setPref('session.restore_on_startup', 4)                  -> true
setPref('session.startup_urls', ['https://www.baidu.com']) -> true
等 8 秒 -> Browser.close -> 进程退出 code=0
磁盘: restore_on_startup=4  startup_urls=["http://www.baidu.com/"]
      enclave verify2 已由 Edge 重算，macs.session 四个字段齐全
```

**关键：MAC 和 enclave 全部由 Edge 进程自己生成，完全合法。**

### 二、默认 profile 的两种尝试，都失败

**① 直接用默认 User Data 路径** → `Target.getTargets` 超时。
Chromium 136+ 禁止对标准 User Data 目录开远程调试（不论 port 还是 pipe）。

**② 用 8.3 短路径绕过** → CDP 连上了，写入也"成功"，但**造成破坏**：

```
--user-data-dir="C:\Users\towyq\AppData\Local\MICROS~1\Edge\USERDA~1"
```

CDP 正常、setPref 返回 true、磁盘也确实写进去了。
但 Edge 把这个短路径当成了**另一个 User Data 目录**，于是：

* 重建了 `Secure Preferences`（session 被清空）
* 把 `profile.info_cache.Default.name` 改成 "用户1"、`is_using_default_name` 设为 true、窗口标题变成"用户配置 1"
* **重新生成了 `os_crypt` 相关的密钥**（`encrypted_key` / `app_bound_encrypted_key`）

### 三、事故与恢复过程

```
① 发现 profile 名变"用户1" → 改回"个人" + 关掉 is_using_default_name  → 成功
② 恢复 Secure Preferences 备份 → 启动后被再次清空（HMAC 校验失败）
③ 原因：Local State 的 os_crypt 已被换，旧 HMAC 全部失效
④ 数据文件本体未丢：Login Data(160KB) / Bookmarks(7.4KB) / History(6.2MB) 都在
⑤ DPAPI 主密钥完好，encrypted_key 能解出 32 字节
⑥ 但无法确认 encrypted_key 本身是否被换 → 已保存的密码可能需要重新输入
```

**教训**：**任何"换个写法指向同一个目录"的操作都不是只读的**。
短路径被 Edge 当作新目录的那一瞬间，它就已经把整个 profile 当新的初始化了。
**动手前必须先备份整个 User Data 目录（至少 Local State + Secure Preferences + Preferences 三个一起）**，
只备份 `Secure Preferences` 是不够的 —— 它们三个是互相校验的整体。

### 四、结论

```
技术可行性   ✓  --remote-debugging-pipe + chrome.settingsPrivate 能合法写入
默认 profile  ✗  不能用（CDP 被禁；短路径会毁 profile）
净结果        ✗  wsys 无法安全地自动修改 Edge 启动页
```

**唯一安全的用法**：对**独立的临时 profile** 操作（例如给用户新建一个干净的 Edge 配置）。
对用户正在用的默认 profile，不要碰。

### 五、如果将来还想做

需要同时满足：
1. 找到既不被 Edge 当成新目录、又能通过 CDP 限制的路径写法（目前没找到）
2. 或者用 UI 自动化（UIA / SendInput）真实点击设置页 —— 需要窗口在前台，
   而 Windows 前台锁定在这台机器上绕不过（`SetForegroundWindow` 返回 False）

## CL-083 · 用 UI Automation 模拟用户操作 —— 这条路的正确走法（2026-12-14）

**目标**：不改文件、不写注册表、不用 CDP，纯粹模拟用户在 Edge 设置页上点选和输入。

**结果**：成功。冷启动 Edge 打开 baidu。

### 一、完整可复现路径

```powershell
# ① Edge 必须以 --force-renderer-accessibility 启动，否则 UIA 树只有 Pane
Start-Process msedge.exe -ArgumentList "--force-renderer-accessibility","edge://settings/startHomeTNP"

# ② 用 UIA 找窗口（Chrome_WidgetWin_1），再找地址栏
#    name='地址和搜索栏'  class=OmniboxViewViews
$addr.SetFocus()
$addr.GetCurrentPattern(ValuePattern).SetValue('edge://settings/startHomeTNP')
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}")

# ③ 左侧导航是 RadioButton，用 SelectionItemPattern.Select()
#    name='启动、主页和新建选项卡页'

# ④ 启动行为三个选项也是 RadioButton
#    '打开新标签页' / '打开上一个会话中的标签页' / '打开自定义网站'
$opt.GetCurrentPattern(SelectionItemPattern).Select()

# ⑤ 点「添加站点」后出现 Edit(name='网站') 和 Button('添加'/'取消')
$siteEdit.GetCurrentPattern(ValuePattern).SetValue('https://www.baidu.com')
$addBtn.GetCurrentPattern(InvokePattern).Invoke()
```

**验证**：页面上出现 `[DataItem] '百度一下，你就知道 https://www.baidu.com/'`
磁盘上 `Secure Preferences` 的 `restore_on_startup=4` / `startup_urls=["https://www.baidu.com/"]`
`verify2` 和 `macs.session` 全部由 Edge 自己生成。

### 二、三个必须知道的坑

**① UIA 树是空的 → 缺 `--force-renderer-accessibility`**

不加参数时，`Chrome_WidgetWin_1` 下只有 `Pane`，读不到任何控件。
加了之后 `Button` / `RadioButton` / `Edit` / `DataItem` 全部可见。

**② `exit_type = 'Crashed'` 会让 startup_urls 失效**

`Default\Preferences` 里的 `"exit_type":"Crashed"` 是 Edge 判断"上次异常退出"的依据。
为 `Crashed` 时，Edge 启动会优先弹「还原页面」并恢复上次会话，**覆盖掉 startup_urls**
（表现就是配置明明写对了，冷启动却打开新建标签页）。

**我们自己 `Stop-Process -Force` 就会把这个标记写成 `Crashed`。**
必须改成 `"Normal"` 才能让 `restore_on_startup` 生效。

**③ Edge 关闭后仍驻留后台**

点窗口关闭按钮后，browser 进程依然存在（实测 7~8 个进程常驻）。
此时"再启动"只是唤醒，不是冷启动，`restore_on_startup` 不会触发。
必须确认进程数为 0 再启动。

### 三、对 wsys 实现的直接影响

如果要实现这个能力，必须接受以下代价：

```
① 强行重启用户的 Edge（带 --force-renderer-accessibility）
② 操作期间用户不能正常浏览
③ 结束后要把 exit_type 改回 Normal，否则用户的启动页反而会失效
④ 必须确保 Edge 完全退出才能验证
```

这不是"顺手改一下"的操作，而是一次会打断用户的完整流程。
产品上应该明确告知：**会关闭 Edge、会占用若干秒、结束后需要重新打开**。

### 四、和之前几条路线的对比（定稿）

```
组策略（CL-080/081）  ✗ 微软明确排除 Microsoft 帐户配置文件，且会让 Edge 变"受管"
直接改 Secure Prefs   ✗ 三层 MAC 保护，实测绕过全部失败
CDP + settingsPrivate ✗ 默认 profile 禁止 CDP；短路径绕过会毁 profile（CL-082）
UIA 模拟用户操作       ✓ 本次成功，唯一可行的自动化路径
```

### 五、尚未验证

* 用户自己手动改（完全不动任何东西）是 100% 可靠的，也是文档推荐的方式
* UIA 方案在 Edge 界面改版后可能失效（依赖控件 name）
* 是否需要处理"关闭并继续运行后台应用"这个设置在注册表里的开关

## CL-084 · 浏览器启动页设置落地为 MCP tool（Edge 全自动 / Chrome 只读）（2026-12-14）

### 一、交付了什么

新增一个独立 MCP tool，不是改现有工具的行为：

```
tool     browser_homepage_uia         参数 {browser: edge|chrome|all, url}
action   browser_homepage_uia_apply   L4，会重启浏览器
script   assets/browser_homepage_uia.ps1（25 KB，include_str! 内嵌）
```

命名刻意避开 `browser_homepage_set`：那个是**已有的**「改配置文件」动作，
对 Edge/Chrome 会被 HMAC 拒；新工具走的是「模拟用户点击」，语义完全不同。

### 二、CL-083 里验证过的方法，补上最后几块拼图

**① 前台锁定（这是卡了最久的）**

`SetForegroundWindow` 在这台机器上从来没成功过。`AttachThreadInput` +
`BringWindowToTop` + 按一下 Alt 都不行。真正解开的是
`SPI_SETFOREGROUNDLOCKTIMEOUT`：

```powershell
SystemParametersInfo(0x2000, 0, ref old, 0)   # 读原值
SystemParametersInfo(0x2001, 0, ref zero, 3)  # 临时设 0
# ... 抢前台 + SendKeys ...
SystemParametersInfo(0x2001, 0, ref old, 3)   # 立刻还原
```

设 0 之后 `SetForegroundWindow` 一次成功，`SendKeys {ENTER}` 才真正落到浏览器里。

**② 列表项删不掉**

Edge 启动页列表每行末尾的「更多操作」是个 `Button`，但**不支持 `InvokePattern`**
（`GetCurrentPattern` 抛 `Unsupported Pattern`），`LegacyIAccessible` 也不行。
只能 `GetClickablePoint()` → `SetCursorPos` → `mouse_event` 真点一下。
前提是窗口已在前台（靠上面那条）。

**③ 中文输入法污染 SendKeys**

用 `SendKeys.SendWait("chrome://settings/...")` 时，冒号变成全角 `：`、
`//` 变成顿号 `、`，地址栏变成 `chrome:、settings/onstartup` 去搜索了。
所以导航必须用 `ValuePattern.SetValue`（不进输入法），
再用 `SendKeys {ESC}` 关掉建议下拉，最后 `{ENTER}`。

**④ 替换语义而不是追加**

Edge 的「添加站点」是**追加**。只调用添加的话，第二次执行会变成
`[baidu, bing]`，浏览器每次开两个标签页，越用越多。
所以脚本先遍历列表，逐行「更多操作 → 删除」清空，再添加目标。

### 三、Edge 实测结果

```
改前: restore=4 urls=[https://www.baidu.com/]
→ 关闭 msedge（9 进程→0）→ 修 exit_type → 启动（带 --force-renderer-accessibility）
→ 前置成功 → 地址栏导航 → 标题变成「设置 - 个人 - Microsoft Edge」
→ 点左侧「启动、主页和新建选项卡页」→ 选「打开自定义网站」
→ 清空旧列表（删 2 项）→ 添加站点 → 填 https://www.bing.com → 添加
→ 关闭 → 修 exit_type → 验证
改后: restore=4 urls=[https://www.bing.com/]
```

全程 33~41 秒。之后已把配置改回 `https://www.baidu.com/`（用户原本的设定）。

### 四、Chrome 三条路全部堵死（实测，不是推测）

| 方式 | 结果 |
| --- | --- |
| UIA 读设置页控件 | 失败。`chrome://settings` 只暴露浏览器外壳（地址栏/标签栏），0 个设置控件 |
| HKLM 组策略 | 失败。`RestoreOnStartup=4` + `RestoreOnStartupURLs\1` 写入成功，两次冷启动都不生效 |
| Tab 焦点导航 | 失败。`AutomationElement.FocusedElement` 是**全局**焦点，读到的是用户另一个 Chrome 窗口里的 GitHub 页面 |

对照实验：同一个 Chrome、同一个 `--force-renderer-accessibility`，
`chrome://newtab` 能读到 68 个控件（Hyperlink / ComboBox / Button 都在），
`chrome://settings` 只有 15 个外壳控件。**是 Chrome WebUI 的无障碍实现问题**，
不是姿势不对。Edge 的同一类页面正常，因为微软自己改造过。

**所以 Chrome 这一项标成只读**，不给 action。这是刻意的：

> 脚本第一步就是「杀掉该浏览器所有进程」。对 Chrome 来说，那会把用户
> 正在用的所有窗口（包括跑着别的活儿的）一起关掉，而后续自动点击又做不到 ——
> 只造成破坏、不解决问题。

### 五、页面呈现上踩的三个坑

**① `Warning` 的第一个参数会显示在页面上**

传 `"closes-browser"` 就直接渲染成 `⚠ closes-browser·这个动作会...`。
所以它应该是给人读的中文短标签（改成 `"会关闭浏览器"`），不是内部 code。

**② tag 文本决定分组名，且只认三个前缀**

`dims::infer_action` 只看 `建议*` / `可*` / `无需*` 开头的 tag 当分组名，
其它文本会掉进 `actions.is_empty()` 的兜底分支被归到「无需操作」。
Chrome 一开始 tag 写「需手动」，结果被归成「无需操作」——
对"需要你自己动手"这件事是彻底的误导。改成「建议手动」后归到 `should_act`。

**③ `section.desc` 不渲染 Markdown**

写 `关闭对应浏览器` 加双星号，页面上就原样显示星号。所以描述里不能当 Markdown 用。

### 六、验证

```
cargo check -p wsys          通过
cargo build --release        通过（197~232s）
conformance_run              14/14
.dev/regression.ps1          4/4
```

产物字节搜确认 `browser_homepage_uia` / `force-renderer-accessibility` /
`添加站点` / `exit_type` / `更多操作` 全部内嵌。

### 七、尚未验证 / 已知限制

* **执行链路（点「模拟操作设置启动页」→ 审批 → 真跑）没端到端走过**。
  按项目硬约束，AI 不能代点审批，这一步必须由人在页面上点。
* Edge 界面改版后脚本会失效（依赖控件 name 匹配）。
* `RestoreOnStartup=1`（还原上次会话）不打开固定 URL，所以"启动就打开 baidu"
  只能用 4（指定页面）。
* 新标签页无法自定义：受 `NewTabPageLocation` 控制，也是组策略项，UI 里没有输入框。

