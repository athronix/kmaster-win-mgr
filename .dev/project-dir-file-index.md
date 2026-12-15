# 项目目录与关键文件索引

> 更新时机：任何文件新增/删除/移动。最后同步：CL-001

## 顶层结构

| 路径 | 说明 |
|---|---|
| `Cargo.toml` | workspace；`[workspace.package]` 与 MangoDisk 上游完全一致（保证 vendor 零改动） |
| `vendor/` | 从 MangoDisk 原样复制的 4 个 crate（core / platform / privileged / privileged-protocol）。**禁止修改** |
| `vendor/UPSTREAM.md` | 记录上游版本、commit、同步日期 |
| `crates/wsys/` | 本产品唯一自有 crate（lib + bin `wsys`） |
| `assets/report.html` | 唯一渲染实现（单文件、零外部依赖） |
| `icons/windows/icon.ico` | vendor/mangodisk-privileged 的 build.rs 需要（`../../icons/windows/icon.ico`） |
| `docs/` | 调研 / 设计 / 规范 / 测试文档 |
| `.dev/` | 六大索引 + 任务树 |

## crates/wsys 关键文件

| 文件 | 职责 | 关键约束 |
|---|---|---|
| `src/lib.rs` | 模块装配、版本常量、日志初始化 | 无业务逻辑 |
| `src/main.rs` | 进程入口 → `cli::run` | 只做转发 |
| `src/error.rs` | 对外错误码 `ErrorCode`（15 个）+ `CoreError` 映射 | 错误码是契约，不随 Core 变化 |
| `src/paths.rs` | 状态目录、`server.json`、原子写、token、提权检测 | 所有落盘集中在此 |
| `src/client.rs` | 回环 HTTP 客户端 + `ensure_server()` | 只用 std，无 HTTP 依赖 |
| `src/cli.rs` | CLI 适配器（工具调用 / page / apply） | 破坏性动作必须走 `actions::execute` |
| `src/mcp.rs` | MCP stdio 适配器（JSON-RPC，逐行） | **不得引用 actions**（测试 G1 守卫） |
| `src/page/model.rs` | `page-json/v1` 数据结构 + `PageBuilder`（6 条归一化规则） | 唯一结果结构 |
| `src/page/dims.rs` | 三层维度推断（risk/state/action） | 域未给则推断 |
| `src/page/store.rs` | 页面 / 审批单 / 任务的内存存储（页面不落盘、审批落盘） | 审批一次性 + TTL 10 分钟 |
| `src/page/http.rs` | 本地页面服务（渲染 + 审批 + 执行 + 进度） | 唯一执行 HTTP 入口；token 鉴权 |
| `src/actions/mod.rs` | `execute()`：唯一破坏性入口 | 强制消费审批单 + 复算级别 + 前置校验 |
| `src/actions/controls.rs` | 级别 → `requires`/`kinds`/`iconHints`/`steps` 派生（对齐 RISK_LEVELS） | 单一真相源 |
| `src/actions/catalog.rs` | 21 个动作定义 + `/api/actions` 载荷 | 注册期自检（label/impact/steps） |
| `src/actions/prechecks.rs` | 6 个前置判别器 + worst 聚合 | fail 阻断 |
| `src/actions/runners.rs` | 动作执行器（已实现 4 个，其余返回 CAPABILITY_MISSING） | 唯一调 Core 变更 API 的地方 |
| `src/domains/mod.rs` | 工具注册表（7 个已实现 + 25 个规划中） | 规划中工具不进 `tools/list` |
| `src/domains/volumes.rs` | `volumes_list` / `volumes_system` | 只读 |
| `scripts/sync-vendor.ps1` | 上游同步（镜像式 + 同步后复核 + 写校验清单） | 运维脚本 |
| `scripts/check-vendor-drift.ps1` | vendor 漂移检测（CI 用，有漂移 exit 1） | 运维脚本 |
| `vendor/VENDOR-MANIFEST.json` | 901 文件 sha256 基线 + 上游 commit | 生成物 |
| `src/domains/explorer.rs` | `explorer_scan`：settings 的 Explorer/任务栏视图 | 只读；复用 settings 计划 |
| `src/domains/leftovers.rs` | `leftovers_scan`：Windows 能力缺失说明页 | 只读 |
| `src/domains/duplicates.rs` | `duplicates_scan` / `duplicates_page` + 服务端建议保留 | 只读；单槽会话 |
| `src/domains/privacy.rs` | `privacy_scan` / `privacy_plan` + 关浏览器两步编排 | 只读；`session.extra.privacyScanId` |
| `src/domains/maintenance.rs` | `maintenance_scan` + 异步 job runner（sink 等待终态） | 只读；`session.extra.maintenanceScanId` |
| `src/domains/settings.rs` | `settings_scan` / `settings_plan`（6 分类 + plan 两段式） | 只读；`data/zh-CN.settings.json` 标签 |
| `src/domains/startup.rs` | `startup_scan` / `startup_plan`（来源分组 + plan 两段式） | 只读；`session.extra.startupScanId` |
| `src/domains/apps.rs` | `apps_scan` / `apps_inspect`（capability 5 组 / 组件明细） | 只读；`catalog_revision` 绑定 |
| `src/domains/analysis.rs` | `analysis_scan` / `analysis_children` / `analysis_remainder`（20%/5% 分档） | 只读；会话 80 槽、单页 500、快照 2 槽 |
| `src/domains/large_files.rs` | `large_files_scan` / `large_files_filter`（10 GB/1 GB 分档） | 只读；会话 8 槽 |
| `src/domains/conformance.rs` | `conformance_run`：12 项契约自检 | 只读；发布前必跑 |
| `src/domains/cleanup.rs` | `cleanup_scan`（规则 → 分区 → 条目） | 只读 |
| `src/domains/history.rs` / `session.rs` | `history_list` / `session_status` / `page_list` / `page_get` | 只读 |
| `src/domains/labels.rs` | 中文规则词条（261 条）+ 分组标签 | 数据来自上游 locale |
| `crates/wsys/data/zh-CN.cleanup.json` | 从 MangoDisk `src/locales/zh-CN.json` 抽取的规则文案 | 数据文件，同步时整体替换 |
| `crates/wsys/tests/contracts.rs` | 契约测试 G1/G3/G4/G6 + 审批一次性 + 升档 | 质量门 |

## 端点（`src/page/http.rs`）

| 方法 | 路径 | 鉴权 |
|---|---|---|
| GET | `/status` · `/api/health` | 无（不含 token） |
| GET | `/` | `?token=` |
| GET | `/view/{pageId}` | `?token=` |
| GET | `/api/page/{pageId}` `/api/pages` `/api/actions` | header |
| POST | `/api/tool` | header |
| POST | `/api/approval` · `/api/approval/{id}/decide` | header |
| POST | `/api/execute` | header |
| GET | `/api/progress/{jobId}` | header |
| POST | `/api/shutdown` | header |

## 索引刷新（CL-024 · 2026-12-07）

> 当前交付形态：**14 域 / 32 工具 / 23 动作**，release 14.34 MB，MCP 握手 32 工具，冷启动 0.69 s。

### 代码规模

| 项 | 数量 |
|---|---|
| \crates/wsys\ Rust 文件 | 37 |
| 行数 | 12055 |
| 域模块 \domains/\ | 19 |
| 页面层 \page/\ | 6 |
| 动作层 \ctions/\ | 5 |

### domains/（19 个）

analysis.rs · apps_uninstall.rs · apps.rs · cleanup.rs · conformance.rs · duplicates.rs · explorer.rs · export.rs · history.rs · labels.rs · large_files.rs · leftovers.rs · maintenance.rs · mod.rs · privacy.rs · session.rs · settings.rs · startup.rs · volumes.rs

### page/（6 个）

dims.rs · http.rs · mod.rs · model.rs · nav.rs · store.rs

### actions/（5 个）

catalog.rs · controls.rs · mod.rs · prechecks.rs · runners.rs

### 文档

| 路径 | 作用 |
|---|---|
| \docs/02-设计/INTERFACE-page-json-v1.md\ | 页面契约（含 §11 变更记录 v1.1–v1.21） |
| \docs/02-设计/DESIGN-domain-map.md\ | 域→Core 能力映射 |
| \docs/02-设计/RESEARCH-winMgr-adoptions.md\ | 采纳与刻意偏离清单 |
| \docs/03-交付/INSTALL.md\ | 安装/接入/排障/已知限制/能力边界 |
| \endor/UPSTREAM.md\ | 上游同步手册 + 演练记录 |
| \endor/VENDOR-MANIFEST.json\ | 901 文件 sha256 + 上游 commit |
