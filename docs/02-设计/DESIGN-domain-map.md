# 设计：域映射与工具矩阵

> **依据**：`MongoDisk-research/docs/01-业务功能全景.md`（13 个一级 / 127 个二级功能）、`02-执行逻辑与交互体验.md`（逐域执行链与交互语义）、本仓 `INTERFACE-page-json-v1.md`（页面契约 / 11 级风险 / 动作目录 / 域清单）、vendored core `vendor/mangodisk-core/src/**`（只读核对 Service 签名、会话上限、历史写入点）。
> **定位**：Phase 3 编码施工图。回答四件事：哪个 tool 调哪个 Core API、页面怎么切、动作风险怎么裁、Windows 上哪些能力要放弃。
> **术语**：工具类别 `read` = 会调用 Core 产生**新结果**（耗时、占会话、可能拿锁）；`info` = 只读**已有会话 / 静态目录 / 运行时状态**，不产生扫描。
> **优先级**：工具名与域 id 一律取 INTERFACE §8 定稿值，本文不自创；契约未覆盖的地方在 §7 提建议，不在正文偷偷扩表。

---

## 1. 总表：一级功能 → 域 id → MCP 工具清单

**32 个工具 / 14 个域**。域 id 与工具名逐字取自 INTERFACE §8；`page.kind` 取 `scan | detail | report | info` 四值。

| MangoDisk 一级功能 | 域 id | MCP 工具名 | 工具类别(read/info) | 一句话职责 | CLI 命令 |
|---|---|---|---|---|---|
| —（磁盘，Core 无独立域） | `volumes` | `volumes_list` | read · info | 枚举全部卷的容量/可用空间 | `wsys volumes list` |
| —（同上） | `volumes` | `volumes_system` | read · info | 只取系统卷（扫描默认根） | `wsys volumes system` |
| 深度清理 | `cleanup` | `cleanup_scan` | read · scan | 跑 260 条规则 + 专用 cleaner 预览，产出按 `CleanupGroup` 分组的候选页 | `wsys cleanup scan` |
| 深度清理（规则目录） | `cleanup` | `cleanup_rules` | info · info | 列出最近一次扫描可见的规则元数据（名称/分类/风险/是否推荐） | `wsys cleanup rules` |
| 深度清理（预检） | `cleanup` | `cleanup_plan` | read · detail | 对选中 rule_ids 跑 `dry_run=true` 全量预检，产出可释放字节与阻塞原因 | `wsys cleanup plan --rules R1,R2` |
| 深度清理（会话态） | `cleanup` | `cleanup_status` | info · info | 返回当前域操作/取消/锁状态，供 agent 判 `BUSY` | `wsys cleanup status` |
| 大文件清理 | `large_files` | `large_files_scan` | read · scan | 按根 + 阈值扫大文件，发布 scan 会话（8 槽） | `wsys large-files scan --root C:\` |
| 大文件清理（阈值） | `large_files` | `large_files_filter` | read · scan | 复用会话候选只改阈值，**返回新 scan_id** | `wsys large-files filter --scan 3 --min-bytes 1073741824` |
| 重复文件清理 | `duplicates` | `duplicates_scan` | read · scan | 五阶段判重 + 目录聚合，**单槽会话**，首屏 40 组 | `wsys duplicates scan --root C:\Users` |
| 重复文件清理（分页） | `duplicates` | `duplicates_page` | info · detail | 按 `(scan_id, offset, limit≤100)` 取组 | `wsys duplicates page --scan 7 --offset 40` |
| 磁盘空间分析 | `analysis` | `analysis_scan` | read · scan | 目录树计量（分配/逻辑双口径）+ 覆盖度 + 6 层层级 | `wsys analysis scan --path C:\Users` |
| 磁盘空间分析（下钻） | `analysis` | `analysis_children` | read · scan | 以子目录为**新 root** 重新 analyze（新 scan_id） | `wsys analysis children --scan 12 --path C:\Users\me` |
| 磁盘空间分析（剩余项） | `analysis` | `analysis_remainder` | read · detail | 服务端快照分页，取被截断的直接子项 | `wsys analysis remainder --scan 12 --parent C:\Users` |
| 磁盘空间分析（导出） | `analysis` | `analysis_export` | read · report | 生成 JSON/Markdown 报告（深度 1–6，条目 0/200/500/1000/2000） | `wsys analysis export --scan 12 --format md --dest D:\a.md` |
| 应用卸载与残留 | `apps` | `apps_scan` | read · scan | 系统清单枚举 + 能力判定（5 值），带 `catalog_revision` | `wsys apps scan` |
| 应用卸载与残留 | `apps` | `apps_inspect` | read · detail | 单应用组件级检视（主组件必 1、≤32 组件） | `wsys apps inspect --id application-…` |
| 应用卸载与残留 | `apps` | `apps_uninstall_plan` | read · detail | `prepare_batch` 产出 batch plan + 干跑预览 | `wsys apps plan --id application-…` |
| 应用残留（macOS） | `leftovers` | `leftovers_scan` | read · scan | 扫描孤儿容器；**Windows 返回 `CAPABILITY_MISSING` 页** | `wsys leftovers scan` |
| 启动项管理 | `startup` | `startup_scan` | read · scan | 11 类来源并发扫描 + 归组 + 覆盖度 | `wsys startup scan` |
| 启动项管理（变更计划） | `startup` | `startup_plan` | read · detail | `prepare_change` 生成 5 分钟 TTL 计划与被跳过项 | `wsys startup plan --scan S --items I --desired disabled` |
| 系统优化 | `settings` | `settings_scan` | read · scan | 平台设置目录（Windows 153 项）+ 状态三值 | `wsys settings scan` |
| 系统优化（变更计划） | `settings` | `settings_plan` | read · detail | `prepare_change` 生成 5 分钟 TTL 计划 | `wsys settings plan --scan S --items X:optimized` |
| 系统维护 | `maintenance` | `maintenance_scan` | read · scan | 维护任务目录（Windows 11 项）+ 状态四值 | `wsys maintenance scan` |
| 系统维护（作业） | `maintenance` | `maintenance_job` | info · info | 读 `runtime_state()`：目录快照 + ≤64 条执行记录 | `wsys maintenance job --id EXEC` |
| 隐私清理 | `privacy` | `privacy_scan` | read · scan | 三层源扫描 + 能力 8 值 + 指纹入册 | `wsys privacy scan --range today` |
| 隐私清理（明细） | `privacy` | `privacy_details` | info · detail | 单 token 明细分页（≤200/页，offset≤100000） | `wsys privacy details --scan S --token T` |
| 隐私清理（计划） | `privacy` | `privacy_plan` | read · detail | `prepare` 产 plan（TTL 5 min，≤256 项） | `wsys privacy plan --scan S --tokens T1,T2` |
| 操作历史 | `history` | `history_list` | info · info | 列 ≤100 条 OperationRecord | `wsys history list` |
| 右键菜单 / Explorer | `explorer` | `explorer_status` | info · info | 读自有集成开关（`HKCU\…\ExplorerIntegration\Enabled`） | `wsys explorer status` |
| —（会话） | `session` | `session_status` | info · info | 进程/端口/token 摘要/忙碌域 | `wsys session status` |
| —（会话） | `session` | `page_list` | info · info | 列最近页面 `{pageId,title,domain,createdAt,itemCount}` | `wsys pages list` |
| —（会话） | `session` | `page_get` | info · info | 取已生成页面 JSON（不重建） | `wsys pages get --id pg_9f3c1a72` |

**读法三条**
1. `read` 类工具都可能返回 `BUSY`：Core 用 `OperationGuard`（跨进程 fs2 锁）+ 按 kind 的单例取消令牌，同域并发必须串行。
2. `cleanup_plan` / `startup_plan` / `settings_plan` / `privacy_plan` 只产出**计划**，不是执行；执行一律走 `actions::execute`（INTERFACE C2）。
3. 无 `apply` 形态的 tool —— 这是刻意的。CLI 的 `--apply` 对应 §6 下半张表的动作命令，不对应任何 tool。

---

## 2. 二级功能 → 页面映射

列含义：`主分区` 是页面上分区（section）的切法，`tier` 是该分区颜色档（`red/orange/blue/green/gray`）。条目 id 前缀严格取 INTERFACE §2.2 允许集（`rule: / file: / group: / app: / item: / setting: / task:`）。

### 2.1 深度清理（cleanup，14 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 1.1 标准扫描 | `cleanup_scan` | scan | 深度清理 | 按 `CleanupGroup`（11 值）分组；组内 `risk=safe→green`、`recoverable→orange`、`status=RequiresClose→blue`、`Limited/RequiresElevation→gray` | `rule:<ruleId>` | `cleanup_apply`、`reveal_path` |
| 1.2 扫描排除（路径/名称） | `cleanup_scan` | scan | 深度清理 | 被排除项不产出分区；摘要卡记 `excluded` 计数（orange） | `rule:<ruleId>` | 同上 |
| 1.3 深度项目发现 | `cleanup_scan`（`deepProjectDiscovery=true`） | scan | 深度清理 · 含项目发现 | 新增 `project` 分区（tier 按 risk） | `rule:project.*` | `cleanup_apply` |
| 1.4 指定项目根 | `cleanup_scan`（`projectRoots[]`） | scan | 深度清理 · 指定项目 | `project` 分区独大，其余组折叠 | `rule:project.*` | `cleanup_apply` |
| 1.5 卷范围扫描 | `cleanup_scan`（`volumeRoots[]`，自动开深度发现） | scan | 深度清理 · 指定卷 | 按卷 → 按 group 二级分区 | `rule:<ruleId>` | `cleanup_apply` |
| 1.6 自定义规则 | `cleanup_scan`（`customRules[]` + `includeStandardRules`） | scan | 深度清理 · 自定义规则 | `custom` 分区置顶（blue） | `rule:custom.*` | `cleanup_apply` |
| 1.7 特权补扫（Windows） | `cleanup_scan`（`privileged=true` → `scan_previous_installations_with_privileges`） | scan | 上一版本安装（需提权） | 单分区 `system`，tier gray（含 `RequiresElevation`） | `rule:special.windows-previous-installations` | `cleanup_apply` |
| 1.8 源级选择 | `cleanup_scan` 结果条目 + `cleanup_apply` 的 `sourceSelections[]` | scan | 深度清理 | 源不单独成条；作为 `items[].meta.sources[]`（≤256 行/规则）渲染子列表 | `rule:<ruleId>` | `cleanup_apply`（带 `mode:include/exclude`） |
| 1.9 智能推荐 | `cleanup_scan` | scan | 深度清理 | 只读字段 `recommendedSelected`；页面摘要卡给「推荐 N 项」 | `rule:<ruleId>` | `cleanup_apply` |
| 1.10 应用关闭工作流 | `cleanup_scan` 结果 → 动作 `cleanup_close_apps` | scan | 深度清理 · 需关闭应用 | 专属分区 `requiresClose`（blue），置顶 | `rule:<ruleId>` | `cleanup_close_apps`、`cleanup_apply` |
| 1.11 计划（自动化 profile） | **不接线**（`CleanupPlanService` 无消费者） | — | — | — | — | — |
| 1.12 预检 + dry-run | `cleanup_plan` | detail | 深度清理 · 预检 | 单分区按规则；tier 由 `actions[].status` 决定（ok→green、blocked→orange、failed→red） | `rule:<ruleId>` | `cleanup_apply`（`dryRun` 默认 true） |
| 1.13 执行 | 动作 `cleanup_apply` | detail | 清理结果 | 按阶段 `validating/cleaning/finalizing` 的进度页；结果按 status 分色 | `rule:<ruleId>` | 无（终态页） |
| 1.14 结果与历史 | 动作结果页 + `history_list` | detail | 清理结果 | 成功 green / 部分失败 orange / 失败 red；`history_saved=false` 单列 orange | `item:<operationId>` | `open_path` |

### 2.2 大文件清理（large_files，7 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 2.1 扫描 Quick/Complete | `large_files_scan` | scan | 大文件 | 按大小档：≥10 GiB red / ≥1 GiB orange / 其它 blue | `file:<path>` | `large_files_delete`、`open_path`、`reveal_path` |
| 2.2 阈值过滤（不重扫） | `large_files_filter` | scan | 大文件 · ≥N | 同上；摘要切为「当前可见子集」 | `file:<path>` | `large_files_delete` |
| 2.3 排序与截断 | （`large_files_scan` 自带 `bytes desc, path asc` + 2000 上限） | scan | 大文件 | 截断时置 `meta.truncated=true` + 页头 warning（orange） | `file:<path>` | 同上 |
| 2.4 分类过滤 | （页面内过滤，Core 无字段） | scan | 大文件 | 分区 = 视频/音频/文档/压缩包/图片/AI 模型/其他，由扩展名派生 | `file:<path>` | 同上 |
| 2.5 永久删除 | 动作 `large_files_delete` | detail | 删除结果 | 成功 green / `already_absent` gray / 失败 red | `file:<path>` | 无 |
| 2.6 删除后同步 | 动作结果内联（`synchronize_removed_paths`） | detail | 删除结果 | 就地扣减 `entries/totalBytes/truncated` 后重渲染同页 | `file:<path>` | 无 |
| 2.7 打开 / 显示 | 动作 `open_path` / `reveal_path` | scan | 大文件 | 无分区 | `file:<path>` | `open_path`、`reveal_path` |

### 2.3 重复文件清理（duplicates，10 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 3.1 多根扫描（Cleanable/Protected） | `duplicates_scan`（`DuplicateScanLocation{mode}`） | scan | 重复文件 | 按 `reclaimableBytes`：≥1 GiB red / ≥100 MiB orange / 其它 blue；保护根单列 gray 分区 | `group:<hash>` | `duplicates_delete`、`open_path` |
| 3.2 五阶段判重 | （`duplicates_scan` 内部） | scan | 重复文件 | 阶段文案 `校验候选/比对内容/聚合目录`，单分区 | `group:<hash>` | 同 3.1 |
| 3.3 全稀疏组捷径 | （同上，`DuplicateGroupKind`） | scan | 重复文件 | 稀疏组 tier gray（物理占用低） | `group:<hash>` | `duplicates_delete` |
| 3.4 目录级聚合 | （同上，`kind=directory`） | scan | 重复文件 | 目录组 tier orange（可回收但风险高，`fileCountPerEntry>1`） | `group:<hash>` | `duplicates_delete` |
| 3.5 哈希缓存 | `duplicates_scan`（`diagnostics`） | scan | 重复文件 | 摘要卡「缓存命中」green / 「重算」orange | — | — |
| 3.6 缓存有效性校验 | `duplicates_scan`（`changeStatus`） | scan | 重复文件 | 校验失败整条重跑 → 页头 warning（orange） | — | — |
| 3.7 流式结果（40 组 + 事件） | `duplicates_scan`（首屏 40 组） | scan | 重复文件 | 单分区，`meta.truncated=true` 提示取下一页 | `group:<hash>` | `duplicates_delete` |
| 3.8 分页取组 | `duplicates_page` | detail | 重复文件 · 第 N 页 | 同上，按组一分区或单分区多组 | `group:<hash>` | `duplicates_delete` |
| 3.9 智能保留（4 规则） | `duplicates_page` 返回 `suggestedKeep` + `keepRule` | detail | 重复文件 · 建议保留 | 组内：keep 项 gray 不可选（`selectable=false`），其余 green | `group:<hash>` + 组内 `file:<path>` | `duplicates_delete` |
| 3.10 永久删除 | 动作 `duplicates_delete` | detail | 删除结果 | 成功 green / `already_absent` gray / `partial` orange / 失败 red | `file:<path>` | 无 |

### 2.4 磁盘空间分析（analysis，11 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 4.1 目录分析扫描 | `analysis_scan` | scan | 空间分析 | 单根；tier 按子项占 root 比例：≥20% red / ≥5% orange / 其它 blue | `file:<childPath>` | `analysis_delete`、`open_path`、`reveal_path` |
| 4.2 缓存复用 | `analysis_scan`（`refresh=false`） | scan | 空间分析 · 缓存 | 摘要卡 `fastPath=cache`（blue） | `file:<childPath>` | 同上 |
| 4.3 并行遍历（Windows） | （`analysis_scan` 内部，≤16 worker） | scan | 空间分析 | 无分区 | — | — |
| 4.4 大小核算（压缩/稀疏/硬链接） | `analysis_scan` 的 `scanMode` + 条目 `sizeStatus` | scan | 空间分析 | 硬链接共享项 tier blue + tag「与其它路径共享」 | `file:<childPath>` | `open_path` |
| 4.5 覆盖度与遗漏 | `analysis_scan` 的 `coverage.omissions` | scan | 空间分析 | 分区 `warnings`（orange）：权限拒绝/读错/被排除/挂载点 计数 | — | — |
| 4.6 剩余项分页 | `analysis_remainder` | detail | 空间分析 · 剩余项 | 单分区；`snapshotId` 2 槽，过期返回 `RESULT_EXPIRED` | `file:<path>` | `analysis_delete` |
| 4.7 层级视图（6/64/2048） | `analysis_scan` 的 `directoryHierarchy` | scan | 空间分析 | 面包屑 + 树图；每层一分区，tier 按占比 | `file:<childPath>` | `analysis_children`→工具；`open_path` |
| 4.8 导出 JSON/Markdown | `analysis_export` | report | 空间分析报告 | 单分区：文件路径/条目数/字节/被挤出桶 | `item:<receiptPath>` | `open_path` |
| 4.9 条目永久删除 | 动作 `analysis_delete` | detail | 删除结果 | 成功 green / `failed` red / `notAttempted` gray | `file:<entryPath>` | 无 |
| 4.10 删除后会话对账 | 动作结果 `updatedResults` + `invalidatedScanIds` | detail | 删除结果 | 受影响会话列表（orange）+ 已失效会话（gray） | `item:<scanId>` | `open_path` |
| 4.11 空间变化对比（未实现） | **不注册**（Core 无 analysis diff，`reporting::comparison` 只支持 `deep-clean`） | — | — | — | — | — |

### 2.5 隐私清理（privacy，11 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 5.1 时间范围扫描 | `privacy_scan`（`timeRange`） | scan | 隐私清理 | 单分区，页头切换 4 档范围 | `item:<token>` | `privacy_apply` |
| 5.2 4 大类 / 37 种数据 | `privacy_scan`（`category`/`kind`） | scan | 隐私清理 | 分区 = `BrowserActivity/BrowserAccountState/ApplicationActivity/SystemActivity` | `item:<token>` | `privacy_apply` |
| 5.3 源覆盖三层模型 | `privacy_scan`（`coverage[]`） | scan | 隐私清理 · 源覆盖 | 单分区 `coverage`：每源一行（gray/blue） | `item:<sourceId>` | 无 |
| 5.4 能力状态 8 值 | `privacy_scan`（`capability`） | scan | 隐私清理 | `PermissionRequired/Unsupported/SchemaUnsupported→gray`；`BrowserRunning/ApplicationRunning→orange`；`Ready→green` | `item:<token>` | `privacy_close_browsers`（Running 时） |
| 5.5 明细分页 | `privacy_details` | detail | 隐私明细 | 单分区；`presentation=aggregateOnly` 时只给计数（gray） | `item:<token>` | 无 |
| 5.6 浏览器关闭工作流 | 动作 `privacy_close_browsers` | detail | 关闭浏览器 | 按源分区；优雅→强制两阶段（blue→orange） | `item:<sourceId>` | `privacy_close_browsers` |
| 5.7 计划（TTL 5 min） | `privacy_plan` | detail | 隐私清理 · 确认 | 单分区，按「来源+profile」二级切；`impact∈{signOut,crossDevice,dataLoss,unknown}→red` | `item:<token>` | `privacy_apply`、`privacy_close_browsers` |
| 5.8 指纹校验 | `privacy_scan`（只有 `fingerprint.isOk()` 的项入册） | scan | 隐私清理 | 无指纹项不下发（不出现在页面） | `item:<token>` | — |
| 5.9 浏览器库操作 | 动作 `privacy_apply` 内部 | detail | 清理结果 | `Cleared green / Unchanged gray / Failed red / Cancelled gray` | `item:<token>` | 无 |
| 5.10 保存密码（Firefox） | 动作 `privacy_apply`（`kind=browserAccountState`） | detail | 清理结果 | 该 kind 分区强制 red + 风险勾选 | `item:<token>` | 无 |
| 5.11 执行后对账 | 动作结果（新 `scanId`，不重扫） | detail | 清理结果 | 摘要卡「已换新扫描号」blue | — | — |

### 2.6 应用卸载与残留（apps / leftovers，14 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 6.1 应用目录扫描 | `apps_scan` | scan | 已安装应用 | 按 `capability`：`Ready→green`、`ApplicationRunning→blue`、`RequiresElevation→orange`、`ProtectedApplication/ViewOnly→gray` | `app:<applicationId>` | `apps_close`、`apps_uninstall`、`apps_remove_record` |
| 6.2 目录稳定性 | `apps_scan`（`inventoryComplete`） | scan | 已安装应用 | `inventoryComplete=false` → 页头 warning（orange）+ 禁用卸载 | `app:<applicationId>` | 仅 `open_path` |
| 6.3 能力检测 5 值 | `apps_scan` / `apps_inspect` | scan | 已安装应用 | 同上 | `app:<applicationId>` | 同上 |
| 6.4 系统项分类（Windows） | `apps_scan`（`systemKind`） | scan | 已安装应用 · 系统项 | 系统项单列 gray 分区（仅展示证据，不改权限） | `app:<applicationId>` | `open_path` |
| 6.5 组件模型（9 种） | `apps_inspect` | detail | 应用详情 · 组件 | 按 `kind` 分组；`risk=Required→blue`、`Rebuildable→green`、`UserData→orange` | `app:<applicationId>/<componentId>` | `apps_uninstall` |
| 6.6 组件风险与默认勾选 | `apps_inspect`（`defaultSelected`） | detail | 应用详情 · 组件 | 同上；`UserData` 分区默认不勾 | 同上 | `apps_uninstall` |
| 6.7 计划（plan_hash + preflight） | `apps_uninstall_plan` | detail | 卸载预检 | 单分区；`Previewed→green`、`ComponentChanged/Unavailable→orange` | `app:<applicationId>` | `apps_uninstall` |
| 6.8 批量准备（plan + preview） | `apps_uninstall_plan`（`prepareBatch`，≤128） | detail | 卸载预检 · 批量 | 按应用分区；串行执行顺序即分区顺序 | `app:<applicationId>` | `apps_uninstall` |
| 6.9 关应用工作流 | 动作 `apps_close` | detail | 关闭应用 | 优雅 blue / 强制 orange / 跳过 gray | `app:<applicationId>` | `apps_close` |
| 6.10 执行（批量，串行） | 动作 `apps_uninstall` | detail | 卸载结果 | 每应用一行：`pending gray / active blue / completed green / cancelled gray / failed red` | `app:<applicationId>` | 无 |
| 6.11 删除安装记录 | 动作 `apps_remove_record` | detail | 删除登记 | 单分区 orange（"不删文件"必须写在 `impact`） | `app:<applicationId>` | 无 |
| 6.12 应用残留（macOS 孤儿容器） | `leftovers_scan` | scan | 应用残留 | macOS：证据完整 green / 证据不全 gray；**Windows：整页 gray `CAPABILITY_MISSING`** | `item:<candidateId>` | macOS `leftovers_apply`；Windows 无 |
| 6.13 应用优化（macOS 削瘦） | **不注册** | — | — | — | — | — |
| 6.14 使用日期 | `apps_scan`（`dates`） | scan | 已安装应用 | 排序维度，不分区；Windows 仅 `installDate` 时 tag「安装日期」gray | `app:<applicationId>` | — |

### 2.7 启动项管理（startup，10 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 7.1 目录扫描（11 类来源） | `startup_scan` | scan | 启动项 | 按 `sourceKind` 分区；tier 由 `trust`：`Verified→green`、`Probable→orange`、`Unresolved→red` | `item:<itemId>`（64 hex blake3） | `startup_disable`、`startup_enable`、`startup_remove` |
| 7.2 平台源聚合 | `startup_scan`（Windows 6 源） | scan | 启动项 | 同上 | 同上 | 同上 |
| 7.3 状态语义（4 字段） | `startup_scan` | scan | 启动项 | `configuredState=enabled→blue`、`disabled→gray`、`runtimeState=running` 加 tag | 同上 | 同上 |
| 7.4 归组与摘要 | `startup_scan`（`groups[]`） | scan | 启动项 · 按应用 | 分区 = owner 组；组内条目按 item | `item:<itemId>` | 同上 |
| 7.5 覆盖度报告 | `startup_scan`（`coverage[]`） | scan | 启动项 | 单分区 `coverage`（不可用源 gray、`Partial` orange） | `item:<sourceId>` | 无 |
| 7.6 变更计划（TTL 5 min） | `startup_plan` | detail | 启动项 · 变更确认 | 单分区，每项「前态→后态」；`skipped` 单列 gray | `item:<itemId>` | `startup_disable`/`startup_enable`/`startup_remove` |
| 7.7 执行与读回 | 动作 `startup_*` | detail | 变更结果 | `Changed green / Unchanged gray / Failed red`；读回失败单列 warning | `item:<itemId>` | 无 |
| 7.8 跳过/警告语义（8+2+6） | `startup_plan`（`skippedItems`/`warnings`） | detail | 启动项 · 变更确认 | 分区 `skipped`（gray）；`AffectsOtherTriggers` 置 orange 警示条 | `item:<itemId>` | 同 7.6 |
| 7.9 移除（删除项） | 动作 `startup_remove`（`desiredState=removed`） | detail | 移除启动项 | 单分区 red；仅 `removalSupported=true` 可选 | `item:<itemId>` | `startup_remove` |
| 7.10 提权 | `startup_plan` / 动作（`controlCapability=ElevationRequired`） | detail | 启动项 · 需管理员 | 分区 `elevated`（orange），一次授权覆盖多项 | `item:<itemId>` | 需 `elevate` 步骤 |

### 2.8 系统优化（settings，10 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 8.1 目录扫描（153 项） | `settings_scan` | scan | 系统优化 | 按 `category`（Appearance/Gaming/Performance/Privacy/Productivity/Storage）分区；tier 由 `riskLevel`：`Standard→blue`、`Caution→orange`、`High→red` | `setting:<settingId>` | `settings_optimize`、`settings_restore` |
| 8.2 Win 六大类 | `settings_scan` | scan | 系统优化 | 同上 | 同上 | 同上 |
| 8.3 风险分级（3 值） | `settings_scan`（`riskLevel`） | scan | 系统优化 | High 6 项单列 red 分区「高风险」置顶 | 同上 | `settings_optimize`（需 typeConfirm） |
| 8.4 元数据（重启/提权/版本门槛） | `settings_scan`（`requiresRestart`/`requiresElevation`） | scan | 系统优化 | 不分区；`requiresElevation` 打盾牌 tag、`requiresRestart` 打问号 tag | 同上 | 同上 |
| 8.5 状态计算（3 值） | `settings_scan`（`status`） | scan | 系统优化 | `Optimized→green`、`Recommended→orange`、`Unavailable→gray`（叠加在 risk tier 之上时以 risk 为准，status 用 tag） | 同上 | `settings_optimize` |
| 8.6 预设模式（5 种） | `settings_plan`（`preset`） | detail | 系统优化 · 预设 | 单分区，按 preset 分组（performance/privacy/smart） | `setting:<settingId>` | `settings_optimize` |
| 8.7 计划 + 执行 | `settings_plan` | detail | 系统优化 · 变更确认 | 单分区；`skipped` 单列 gray | `setting:<settingId>` | `settings_optimize` |
| 8.8 恢复账本 | `settings_scan`（`recoveryAvailable`） | scan | 系统优化 · 可还原 | `restoreAvailable=true` 项置 green 分区「可还原」 | 同上 | `settings_restore` |
| 8.9 还原（Revert） | 动作 `settings_restore`（`target=default`） | detail | 还原结果 | 成功 green / `VerificationFailed` red | `setting:<settingId>` | 无 |
| 8.10 提权批 | `settings_plan`（`requiresElevation` 项） | detail | 系统优化 · 需管理员 | 单分区 orange；UAC 取消→整批 0 变更，页面必须显式告知 | `setting:<settingId>` | `settings_optimize` |

### 2.9 系统维护（maintenance，8 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 9.1 目录扫描（Windows 11 项） | `maintenance_scan` | scan | 系统维护 | 按 `category` 分区；tier：`Recommended→orange`、`Available→blue`、`Healthy→green`、`Unavailable→gray` | `task:<taskId>` | `maintenance_run` |
| 9.2 Win 11 项明细 | `maintenance_scan` | scan | 系统维护 | 同上 | `task:<taskId>` | `maintenance_run` |
| 9.3 状态 4 值 | `maintenance_scan`（`status`） | scan | 系统维护 | 同上（Available 与 Recommended 必须视觉可辨） | 同上 | 同上 |
| 9.4 异步 Job 模型 | `maintenance_job` | info | 维护作业 | 按 `status`：`queued gray / running blue / completed green / failed red` | `task:<taskId>` | 无 |
| 9.5 取消 | `maintenance_job`（`cancelable`） | info | 维护作业 | 不可取消项灰化并在 `readonlyReason` 说明 | `task:<taskId>` | 无（取消走动作通道） |
| 9.6 进度与验证 | `maintenance_job`（`progress`） | info | 维护作业 | 有 percent 定宽 / 无则不定态（blue） | `task:<taskId>` | 无 |
| 9.7 提权 helper | `maintenance_scan`（`requiresElevation`） | scan | 系统维护 · 需管理员 | 单分区 orange | `task:<taskId>` | `maintenance_run` |
| 9.8 失败语义（12+5） | `maintenance_job`（`failureReason`/`mutationState`） | info | 维护作业 | `MayHaveChanged` red 置顶；`NotChanged` 失败 gray | `task:<taskId>` | 无 |

### 2.10 右键菜单 / Explorer（explorer，10 项）

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 10.1 Shell 扩展命令（1 条） | `explorer_status` | info | 右键菜单集成 | 单分区 `item:explorer-integration`（enabled green / disabled gray） | `item:explorer-integration` | 见 10.5 |
| 10.2 生效范围（仅 Directory/1 项） | `explorer_status` | info | 右键菜单集成 | 说明字段，不分区 | 同上 | — |
| 10.3 Win11 通道（MSIX） | `explorer_status` | info | 右键菜单集成 | 说明字段（gray） | 同上 | — |
| 10.4 Win10 通道（per-user） | `explorer_status` | info | 右键菜单集成 | 说明字段（gray） | 同上 | — |
| 10.5 开关与状态 | `explorer_status` 只读；`explorer_menu_set` **不可实现**（需 DLL payload） | info | 右键菜单集成 | 单分区 | 同上 | 无（见 §7-D8） |
| 10.6 资源落盘 | `explorer_status`（只读） | info | 右键菜单集成 | 说明字段（gray） | 同上 | — |
| 10.7 标题本地化 | `explorer_status` | info | 右键菜单集成 | 说明字段（gray） | 同上 | — |
| 10.8 卸载钩子 | 不注册（`--remove-explorer-integration` 属 MangoDisk 自有 exe） | — | — | — | — | — |
| 10.9 菜单项管理（未实现） | 不注册 | — | — | — | — | — |
| 10.10 classic-context-menu | 归 `settings`（`windows.explorer.classic-context-menu`） | scan | 系统优化 | 按 settings 规则 | `setting:windows.explorer.classic-context-menu` | `settings_optimize` |

### 2.11 操作历史（history，5 项）与域外功能

| 二级功能 | 落到哪个 tool | page.kind | 页面 title 建议 | 主分区(tier 划分依据) | 条目 id 形态 | 可用动作 |
|---|---|---|---|---|---|---|
| 11.1 记录类别（7 值） | `history_list` | info | 操作历史 | 按 `category` 分区；tier 默认 blue | `item:<operationId>` | 无 |
| 11.2 记录内容 | `history_list` | info | 操作历史 | `dryRun=true` 灰化并标「预览」 | 同上 | — |
| 11.3 合并与上限（100） | `history_list` | info | 操作历史 | 超限时页头提示「仅保留最近 100 条」（gray） | 同上 | — |
| 11.4 写失败降级（`historySaved=false`） | 源域结果页字段 | detail | — | 源域页 warning（orange） | — | — |
| 11.5 清空 | 动作 `history_clear` | detail | 清空历史 | 单分区 red | `item:<operationId>` | `history_clear` |
| 12.x 运行状态与内存（6 项） | **域外，不注册** | — | — | — | — | — |
| 13.x AI 解读（4 项） | **域外，不注册**（模型能力由 MCP 宿主提供） | — | — | — | — | — |
| 14.x 设置与偏好（7 项） | 分发到各域参数，不单独成页 | — | — | — | — | — |

---

## 3. 动作级别裁定表

**21 个 actionId**（INTERFACE §6 表格 20 行、实际 21 个 id —— `startup_disable`/`startup_enable` 合同一行，见 §7-D2）。
`escalate` 阈值沿用契约：`PURGE_SMALL_BYTES=200 MiB`、`PURGE_SMALL_FILES=2000`。

| actionId | 基础级别 | 升档规则 | needsAdmin 判定依据 | irreversible | backup | parallelGroup | 依据的 Core API |
|---|---|---|---|---|---|---|---|
| `open_path` | L1 | 无 | false（`ShellExecute` 用户态） | false | false | `shell` | 平台 shell open（无 Core 调用） |
| `reveal_path` | L1 | 无 | false | false | false | `shell` | 无 |
| `cleanup_close_apps` | L3 | 无（关进程可重启） | false | false | false | `application` | `CleanupService::close_applications(CleanupApplicationCloseRequest{mode})` |
| `cleanup_apply` | L7 | Σ bytes ≥200 MiB **或** Σ files ≥2000 → L8；命中 `special.windows-*`（recycle-bin/system-logs/update-cleanup/previous-installations）不升 L9，仍 L8，但 `requires.typeConfirm=null` 保持 | 选中规则中任一 `status=RequiresElevation`（如 `special.windows-previous-installations`、`special.windows-system-logs`） | **true**（Core 全走 `delete_permanently`，无回收站） | false | `filesystem` | `CleanupService::execute_deep_cleanup_step_with_progress(CleanupRequest{rule_ids,dry_run,project_roots,source_selections}, operation_id)`；自定义规则走 `…_with_custom_rules_and_progress(custom_scan_id,…)` |
| `analysis_delete` | L7 | 同上字节/文件数升档 | false（Core 不提权，失败记 `PermissionDenied`）；`capability.elevated=false` 且目标在 `%ProgramFiles%`/`%SystemRoot%` → true 仅作提示，不阻塞 | **true** | false | `filesystem` | `AnalysisService::delete_entries_permanently(scan_id, paths)`（目标必须是 root 直接子项、类型一致、不含被排除内容） |
| `large_files_delete` | L7 | 同上升档 | false | **true** | false | `filesystem` | `LargeFileService::delete_files_permanently(scan_id, selected_paths)` |
| `duplicates_delete` | L7 | 同上升档 | false | **true** | false | `filesystem` | `DuplicateFileService::delete_files_permanently(scan_id, Vec<PermanentDeleteCandidate>)` —— 服务端硬拒「删光整组」 |
| `apps_close` | L3 | 无 | false | false | false | `application` | `ApplicationUninstallService::close_applications_from_catalog(request, &mut scan)` |
| `apps_uninstall` | L9 | 不升档（已最高常规档）；批量 >1 应用同 L9，`impact` 必须写明"逐个串行、原生卸载器可能弹窗" | `capability=RequiresElevation` 或 `installerKind∈{msi(machine), chocolatey}` | **true** | true（Core 执行前抓进程快照 + plan_hash 比对；我们额外落 plan 副本） | `application` | `ApplicationUninstallService::execute_batch_with_progress(batch_plan, dry_run, authorization_prompt, cb)` |
| `apps_remove_record` | L6 | 无（不删文件，`impact` 必须写清） | true（`windows/registration_removal/helper.rs` 走提权 helper 写 HKLM/HKCU 注册项） | false（可重装恢复登记） | true | `application` | `ApplicationUninstallService::remove_application_record(application_id, dry_run)` |
| `leftovers_apply` | L8 | 不按字节升档（容器整体删除） | false（仅 `~/Library/Containers`，属主=自己） | **true** | false | `filesystem` | `ApplicationLeftoverService::execute_reviewed(items, dry_run, deep_cleanup_operation_id)`（**仅 macOS 注册**） |
| `startup_disable` | L4 | 无 | `controlCapability=ElevationRequired` 或 `sourceKind∈{service, scheduledTask(system), registryRun(HKLM)}` | false（可再启用） | true | `registry` | `StartupService::prepare_change(StartupChangeSelection{scan_id,item_ids,desired_state=disabled})` → `execute_change(plan_id, prompt)` |
| `startup_enable` | L4 | 无 | 同上 | false | true | `registry` | 同上（`desired_state=enabled`） |
| `startup_remove` | L6 | 无 | 同上 + 目标位于 `%ProgramData%`/HKLM | **true**（删 plist/lnk/任务/注册表值，重建需人工） | true | `registry` | 同上（`desired_state=removed`） |
| `settings_optimize` | L4 | `riskLevel=High`（VBS/SMB2/Defender/SmartScreen/自动更新/系统还原，共 6 项）→ **L10**；`Caution` 保持 L4 | 项 `requiresElevation=true`（HKLM 65 项） | false（恢复账本可还原） | true（`system-settings-recovery.json` schema 2） | `registry` | `SystemSettingsService::prepare_change(SystemSettingsChangeSelection{scan_id,items[{setting_id,target:optimized}]})` → `execute_change(plan_id)` |
| `settings_restore` | L4 | 无（仅 `restoreAvailable=true` 项可提交） | 同项 `requiresElevation` | false | true | `registry` | 同上（`target=default`） |
| `maintenance_run` | L4 | 删数据型任务（`store-cache`/`print-queue`/`explorer-cache`/`system-disk`/`update-components`）→ L7 | 项 `requiresElevation=true` | 按任务：上述删数据型 **true**；`dns-cache`/`audio-service`/`performance-counters`/`search-index`/`time-sync` false | false | `maintenance` | `SystemMaintenanceService::start_execution(SystemMaintenanceExecutionRequest{scan_id,task_id,authorization_prompt})` |
| `privacy_apply` | L7 | Σ `estimatedBytes` ≥200 MiB 或 Σ `itemCount` ≥2000 → L8；`impact∈{signOut,crossDevice,dataLoss,unknown}` **不升档**，但强制 `acceptRisk=true` | false（DB 在用户目录；需关浏览器不影响级别） | **true** | false | `privacy` | `PrivacyService::prepare(PrivacyExecutionRequest{scan_id,tokens})` → `execute(PrivacyExecutionRunRequest{plan_id,…})` |
| `privacy_close_browsers` | L3 | 无 | false | false | false | `privacy` | `PrivacyService::close_browsers(PrivacyBrowserCloseRequest{plan_id,source_ids,mode})` |
| `history_clear` | L7 | 不参与字节升档（固定 L7） | false | **true** | false | `record` | `HistoryService::clear()` |
| `explorer_menu_set` | L4 | 无 | false（明确只写 HKCU，不提权） | false | true | `record` | `explorer_integration::set_enabled(enabled, title, Payload{dll,identity,logo})` —— **当前不可实现，见 §7-D8** |

**裁定原则（三条，均来自 Core 真实语义）**
1. `irreversible=true` 的唯一依据是「是否走 `filesystem::permanent_delete`」——本产品无回收站通道，`cleanup/analysis/large_files/duplicates/leftovers` 全部 true。
2. `needsAdmin` 只从**项级**字段读（`status=RequiresElevation`、`requiresElevation`、`controlCapability`、`capability`），绝不从 `level` 推导（契约硬规则）。
3. `backup=true` 只在「有机器可读的还原账本」时成立：`settings`（recovery.json）、`startup`（我们自建注册表/任务 XML 备份）、`apps_uninstall`/`apps_remove_record`（plan 副本）。`cleanup`/`analysis`/`large_files`/`duplicates`/`privacy`/`history` 无账本 → 一律 `backup=false`，页面必须写「不可恢复」。

---

## 4. Windows-only 取舍表

MangoDisk 的平台矩阵（01 §15）与本仓目标平台（Windows 10/11 x64）逐项对齐后的处置。

| 能力 | Windows 是否有实现 | 我们的处置 |
|---|---|---|
| 应用残留 `leftovers`（6.12） | **否**：`leftovers/mod.rs` 的 `macos` 模块 `#[cfg(target_os="macos")]`；非 macOS 分支返回 `supported=false, candidates=[]` | 注册 `leftovers_scan`，固定渲染 `capability` 页：`kind=info`、`tier=gray`、`items=[]`、`warnings=[{code:"CAPABILITY_MISSING"}]`；**不注册** `leftovers_apply` |
| 应用优化 / 削瘦（6.13 + `special.macos-universal-binaries`） | **否**：`applications/binary_optimization` 仅 macOS；Windows 规则库无该 cleaner id | **不注册任何工具**。`cleanup_scan` 的 group 枚举虽含 `applicationOptimization`，Windows 上永不出现该 group，页面无需处理空分区 |
| Explorer「菜单项管理」（10.9：查看/禁用第三方菜单、子菜单入口） | **否**：README 宣称，`command.cpp` 的 `EnumSubCommands` 返回 `E_NOTIMPL` | **不注册**。`explorer` 域只保留 `explorer_status`（只读自有开关），并在 `meta` 里注明"不提供第三方菜单管理" |
| Explorer 自有集成（10.1–10.8） | **是**（`PLAT::explorer_integration`） | 只读 `explorer_integration::status()` → `explorer_status`。写侧 `explorer_menu_set` 需要 shell 扩展 DLL/identity/logo 三份字节，本仓未 vendor `windows/explorer` → 默认不注册（§7-D8） |
| 隐私清理（5.x） | **是**，源集合为 Windows 版：browser profile + `windows/privacy/{media_history,office_history,packaged_app_history}` | 全量实现 `privacy_scan`/`privacy_details`/`privacy_plan` |
| 深度清理规则库（1.x） | **是**：Windows 99 条 + 8 个 `special.windows-*` | 全量实现；`privileged=true` 仅映射 `special.windows-previous-installations` |
| 系统优化（8.x） | **是**：Windows 153 项（macOS 71 项不适用） | 全量实现；预设模式按平台可用集裁剪 |
| 系统维护（9.x） | **是**：Windows 11 项 | 全量实现；`maintenance_job` 读 `runtime_state()` |
| 启动项（7.x） | **是**：Windows 6 源（macOS 的 launchd/BTM、Linux 的 xdg/systemd 不适用） | 全量实现；`sourceKind` 白名单按 Windows 集裁剪 |
| 应用卸载（6.x） | **是**：5 种安装器（MSI/AppX/Scoop/Choco/winget/exe/PS/批处理/rundll32） | 全量实现；`released_bytes` 是**估算**（`released_bytes_is_estimate=true`），页面必须写"估算" |
| 磁盘分析：硬链接合并（4.4） | **否**（仅 Unix 合并；Windows 未实现） | 实现但必须在 `warnings` 里给「硬链接可能重复计费」，条目 tag 不标"共享" |
| 磁盘分析：APFS 克隆计量（4.4） | **否**（无 clonefile/reflink 处理） | Windows 无 APFS，无需处置；仅在跨平台复用时提示 |
| 大文件 Quick 模式（2.1） | 存在（`windows/large_files.rs` + `indexed_scopes`），但索引可能不完整 | 实现，**始终以返回的 `scanMode` 为真值**（Fast→Complete 静默升级的同类行为不可假设） |
| CPU 温度 / 功耗 / 风扇（12.5） | **是**，但需安装 PawnIO 特权服务 | **域外，不注册**（本 MCP 14 域不含 `system_resources`） |
| 常驻监控 / 托盘 / 悬浮窗（12.4） | **是**（MangoDisk GUI） | 域外，不注册 |
| AI 解读（13.x） | **是**（需凭据 + 免费额度） | 不注册；页面解释文案由 MCP 宿主模型生成，不复用 Core 的 LLM 通道 |
| 空间变化对比（4.11） | **未实现**（`reporting::comparison` 只支持 `report_kind="deep-clean"`） | 不注册；`analysis` 域不出现该入口 |
| `--analyze-directory` CLI 入口（10.1 被调方） | **是**（MangoDisk.exe 自有） | 不实现、不抢注同名 verb；`explorer_menu_set` 若将来可用，`title` 必须与本产品名区分，避免与 MangoDisk 注册项冲突 |
| Linux 系列（`ViewOnly` 卸载、systemd、xdg） | 目标平台不适用 | 不注册；代码里保留 `CAPABILITY_MISSING` 分支以便未来移植 |

---

## 5. 每域页面构建规格

约定：`core::` = `mangodisk_core`；`plat::` = `mangodisk_platform`。所有 `read` 工具都必须经 `domains::<域>::build_page()` → `page::build`，**不得**在 tool handler 里直接拼 JSON。

### 5.1 volumes（2 个工具）

**volumes_list** · `plat::current_platform().volumes() -> Vec<VolumeInfo>` · kind=info
- 会话：无。分区：一卷一分区，`tier` 由 `available_bytes/total_bytes` 决定（<10% red、<25% orange、else green）。
- id `file:<mount_point>`；动作 `open_path`。
- 陷阱：`scan_concurrency` 是 `#[serde(skip)]`，序列化后拿不到设备档位，别在页面承诺"SSD/HDD"。

**volumes_system** · `plat::current_platform().system_volume()` · kind=info
- 单分区 `item:system`；`tier` 同上。这是 `cleanup_scan`/`large_files_scan` 的默认根来源。

### 5.2 cleanup（4 个工具）

**cleanup_scan** · `core::CleanupScanService` 的 7 个公开包装之一：`scan_with_progress` / `scan_with_exclusions` / `scan_with_deep_project_discovery` / `scan_with_project_roots` / `scan_with_selected_volumes[_and_exclusions]` / `scan_with_custom_rules[_and_exclusions]`（内部收敛到私有 `scan_cleanup_candidates_with_options`）· kind=scan
- 会话：**Core 不返回 scan_id**（只有 `custom_scan_id: Option<u64>`，8 槽）。我们必须在 `domains::cleanup` 自持 `CleanupScanResult` 快照，用**自己的** `pageId` 作为后续绑定点。
- 分区：按 `rules[].group`（`CleanupGroup` 11 值）分组，组内按 `bytes desc`；`tier` 由 `risk`+`status`（见 §2.1）。
- id `rule:<ruleId>`；动作 `cleanup_apply`（`selectable=true` 时）、`reveal_path`、`cleanup_close_apps`（`requires_app_close` 时）。
- 陷阱：`sources` 只是**有界摘要**（`sources_truncated`），源级选择必须回传路径且执行期重新发现；`access_limited`/`read_failure_count>0`/`status=Limited` 都要进 `warnings`，否则用户以为扫全了。

**cleanup_rules** · 派生自最近一次 `CleanupScanResult.rules`（+ `CleanupScanService::engine_info()`）· kind=info
- 分区：按 `category`（10 值）分区；`tier` 固定 blue。
- id `rule:<ruleId>`；动作：无。
- 陷阱：Core **没有**公开规则目录 API（`registry()` 是内部），所以"规则目录"只能是"最近扫描可见集"；无扫描时返回 `BUSY`/空页 + 提示先 `cleanup_scan`。

**cleanup_plan** · `core::CleanupService::execute_deep_cleanup_step_with_progress(CleanupRequest{rule_ids, dry_run:true, project_roots, source_selections}, operation_id)` · kind=detail
- 会话：dry-run 会返回 `plan_id`/`plan_hash`（`CleanupResult`），**但 Core 的 execute 不接受 plan 入参**，我们把它当"预检回执"，另存我们自己的 `planToken = blake3(pageId|ruleIds|sourceSelections|dryRun)`。
- 分区：单分区按规则；`tier` 由 `actions[].status`（ok green / blocked orange / failed red）。
- id `rule:<ruleId>`；动作 `cleanup_apply`（`dryRun` 默认 true）。
- 陷阱：dry-run 是**真测量**（`requires_preflight_measurement`），会遍历文件系统，可能几十秒；`source_selections` 变化会改变 `plan_hash`。

**cleanup_status** · 读 `shared::operation` 的锁态 + 本域 `CleanupService::cancel()` 的令牌态 · kind=info
- 单分区 `item:cleanup`；动作：无。陷阱：只能反映"本进程"状态，跨进程锁要读 fs2 锁文件。

### 5.3 large_files（2 个工具）✅ 已实现（CL-003）

**large_files_scan** · `core::LargeFileService::find_with_progress(roots, minimum_bytes, scan_mode, excluded_paths, sink)` · kind=scan
- 会话：返回 `scan_id`（8 槽，纯内存无 TTL）；超 8 次旧会话被顶掉 → `SESSION_EXPIRED`。
- 分区：按大小档（10 GiB/1 GiB）；`tier` red/orange/blue。id `file:<path>`；动作 `large_files_delete`、`open_path`、`reveal_path`。
- 陷阱：候选下限恒 50 MiB（`LARGE_FILE_CANDIDATE_FLOOR_BYTES`），阈值只影响视图；结果上限 2000 + `truncated`，**无 offset 分页**。

**large_files_filter** · `core::LargeFileService::filter(scan_id, minimum_bytes)` · kind=scan
- 会话：**发布新 `scan_id`**，调用方必须替换（否则下一次 delete 落在旧会话上）。
- 分区/ id / 动作同 `large_files_scan`。
- 陷阱：不重扫；旧 `scan_id` 仍在 8 槽里但内容不同，页面 `session.scanId` 只能填新的。

### 5.4 duplicates（2 个工具）

**duplicates_scan** · `core::DuplicateFileService::find_paged_with_locations_and_exclusions(locations, exclusions, minimum_bytes, progress, group_cb)` · kind=scan
- 会话：**单槽**（`clear_result_session()` 先清后发）；`scan_id` 一被新扫描顶掉，旧 `duplicates_page` 立即 `SESSION_EXPIRED`。
- 分区：按 `reclaimable_bytes`；目录组（`kind=directory`）单独 orange 分区并置顶风险提示。id `group:<hash>`；动作 `duplicates_delete`、`open_path`。
- 陷阱：首屏只有 40 组（`DUPLICATE_RESULT_PAGE_SIZE`），必须 `meta.truncated=true`；保护根在目录聚合**之后**应用，页面不能按"根"推断哪些不可删。

**duplicates_page** · `core::DuplicateFileService::page(scan_id, offset, limit≤100)` · kind=detail
- 分区：单分区多组；组内 keep 项 `selectable=false` + `readonlyReason="保留项"`。
- id `group:<hash>` + 组内 `file:<path>`；动作 `duplicates_delete`（只接受组内非 keep 的 file id）。
- 陷阱：Core 只强制"每组至少留 1"，「智能保留 4 规则」在前端 —— 我们必须**服务端算** `suggestedKeep` 回给页面，否则 agent 易触发整组删除错误（Core 会硬拒，用户体验为一次失败）。

### 5.5 analysis（4 个工具）⚠️ 3/4 已实现（CL-004），export 待做

**analysis_scan** · `core::AnalysisService::analyze_with_mode_progress(path, refresh, excluded_paths, scan_mode, sink)` · kind=scan
- 会话：`scan_id`（**80 槽**）；索引 root 缓存 2 槽、remainder 快照 2 槽 —— 都是硬上限。
- 分区：单根，子项按占比（20%/5%）；`tier` red/orange/blue。id `file:<childPath>`；动作 `analysis_delete`（仅 root 直接子项 + `deletionProtection=false`）、`open_path`、`reveal_path`。
- 陷阱：`Fast` 在非 Windows 被静默升级 → 以返回的 `scanMode` 为准；`entries` 顶部列表截断 500（`ANALYSIS_VISIBLE_ENTRY_LIMIT`），`coverage.omissions` 五类必须逐项进 `warnings`；批量删除一次最多 500 条（同常量），超出直接 `INVALID_INPUT`。

**analysis_children** · `core::AnalysisService::analyze_with_mode_progress(Some(child_path), refresh=true, ...)` · kind=scan
- 会话：**产生新 `scan_id`**（旧会话保留，占 80 槽之一）。
- 陷阱：Core **没有**"列某节点子项"API，下钻只能是"以子目录为新 root 重扫"；父节点被截断的兄弟行走 `analysis_remainder` 而不是这个工具。

**analysis_remainder** · `core::AnalysisService::list_remainder(AnalysisRemainderRequest{schema_version, scan_id, parent_path, visible_paths≤500, offset, snapshot_id})` · kind=detail
- 会话：`snapshot_id`（2 槽，`release_remainder` 释放）；`offset>0` 必须带 `snapshot_id`。
- id `file:<path>`；动作 `analysis_delete`。陷阱：`visible_paths` 超 500 直接 `INVALID_INPUT`；快照被顶掉返回 `RESULT_EXPIRED`（不可重试，需重扫）。

**analysis_export** · `core::AnalysisService::prepare_export(AnalysisExportRequest{scan_id, max_depth 1..=6, max_entries ∈{0,200,500,1000,2000}, include_full_paths, format})` → `AnalysisReport::save(&Path)` · kind=report
- 会话：绑定仍有效的 `scan_id` + 索引快照修订；不一致 → `AnalysisExportUnavailable`。
- 分区：单分区（路径/条目数/字节/`remaining` 四桶）。id `item:<receiptFilePath>`；动作 `open_path`。
- 陷阱：`save` 要求**绝对路径**，且原子写（temp→sync→persist）；报告 schema 5 是 write-only 证据，不可回灌。

### 5.6 apps（3 个工具）⚠️ 2/3 已实现（CL-006）：scan + inspect；uninstall_plan 待做

**apps_scan** · `core::ApplicationUninstallService::scan_with_progress(sink)` · kind=scan
- 会话：**Core 无 scan_id**，只有 `catalog_revision: Option<String>`；我们要自持快照并把 `catalogRevision` 放进 `session.revision`。
- 分区：按 `capability`（5 值，见 §2.6）；`tier` green/blue/orange/gray。id `app:<applicationId>`（`application-<24 hex>`）。
- 动作：`apps_close`（Running）、`apps_uninstall`（Ready/RequiresElevation）、`apps_remove_record`（`recordState=OrphanedRegistration`）。
- 陷阱：`inventory_complete=false` 或 `catalog_actionable=false` → 必须禁用一切执行类动作；`hidden_count>0` 要提示"系统项已隐藏"。

**apps_inspect** · `core::ApplicationUninstallService::inspect(application_id)` · kind=detail
- 会话：每次 inspect 会**重新枚举 inventory**（`CoordinatedOperationKind::ApplicationPreparation` 加锁），成本高、易 `BUSY`。
- 分区：按 `kind`（9 种）分组，`risk` 决定 tier（Required blue / Rebuildable green / UserData orange）；id `app:<applicationId>/<componentId>`；动作 `apps_uninstall`。
- 陷阱：必须恰好 1 个主组件（binary/nativeInstaller），否则 Core 强制 ViewOnly；组件数 ≤32。

**apps_uninstall_plan** · `core::ApplicationUninstallService::prepare_batch(selections)`（≤128，同 `catalog_revision`）或 `create_plan_for_application` · kind=detail
- 分区：按应用顺序（= 串行执行顺序）；id `app:<applicationId>`；动作 `apps_uninstall`。
- 陷阱：plan 含 `plan_hash`，执行时 Core 逐项比对 kind/bytes/file_count/fingerprint；`previewed_bytes` 只是预演值。

**leftovers_scan** · `core::ApplicationLeftoverService::scan()` · kind=scan
- Windows：`supported=false`、`inventory_complete=true`、`candidates=[]` → 直接渲染 `CAPABILITY_MISSING` 页（`kind=info`、`tier=gray`、无动作、`meta.totalItems=0`）。
- macOS：id `item:<candidateId>`，动作 `leftovers_apply`（`evidence` 完整才默认勾选）。

### 5.7 startup（2 个工具）✅ 已实现（CL-007，两段式 plan→execute）

**startup_scan** · `core::StartupService::scan()` · kind=scan
- 会话：`scan_id = "startup-{ms}-{rev[..16]}"`，**单槽 catalog 会话**（新扫描顶掉旧的，旧 `scan_id` 立即失效）。
- 分区：按 `sourceKind`（Windows 6 源）/ `groups[]`（owner 归组）；`tier` 由 `trust` + `configuredState`。id `item:<itemId>`（64 hex）。
- 动作：`startup_disable`/`startup_enable`（`controlCapability` 允许时）、`startup_remove`（`removal_supported`）。
- 陷阱：`provider_item_id` 永不外泄（我们只能回传 `item_id`）；`complete=false` 时 `coverage[]` 必须逐源展示。

**startup_plan** · `core::StartupService::prepare_change(StartupChangeSelection{scan_id, item_ids≤256, desired_state})` · kind=detail
- 会话：`plan_id`，**TTL 5 min**，单槽 pending（新 plan 顶掉旧的）；`execute_change` 一次性 take。
- 分区：单分区（前态→后态）；`skipped_items` 单列 gray。id `item:<itemId>`；动作同 `startup_scan`（按 `desiredState` 选一个）。
- 陷阱：`prepare_change` 会**重扫**（保留 managed 身份），所以 plan 的 item 集合可能比请求少（`ItemChanged`/`CatalogExpired`）；`requires_confirmation=false` 时仍要出确认页（我们的动作门不跳过）。

### 5.8 settings（2 个工具）✅ 已实现（CL-008，两段式 + 中文标签表）

**settings_scan** · `core::SystemSettingsService::scan()` · kind=scan
- 会话：`scan_id`，单槽 catalog；`recovery_available` 随扫描返回。
- 分区：按 `category`（6 类）× `riskLevel`；id `setting:<settingId>`；动作 `settings_optimize`、`settings_restore`（`restoreAvailable`）。
- 陷阱：`effective_value` 处理 Missing；平台返回未知/重复 setting 会整体 `Platform` 错误（页面给 INTERNAL + 重试建议）。

**settings_plan** · `core::SystemSettingsService::prepare_change(SystemSettingsChangeSelection{scan_id, items[{setting_id,target}]})` · kind=detail
- 会话：`plan_id`，TTL 5 min，≤256 项；`execute_change` 一次性 take + 乐观并发（`before != expected → ItemChanged`）。
- 分区：单分区；`skipped` 单列。id `setting:<settingId>`；动作 `settings_optimize` / `settings_restore`。
- 陷阱：**执行含 UAC、无超时上限**，且 UAC 取消 ⇒ 整批（含 HKCU）不执行 → 必须映射成 `ELEVATION_REQUIRED`（用户取消）而不是 INTERNAL；`High` 6 项要 typeConfirm。

### 5.9 maintenance（2 个工具）⚠️ 1/2 已实现（CL-009）：scan 已通；cancel 待接

**maintenance_scan** · `core::SystemMaintenanceService::scan()` · kind=scan
- 会话：`scan_id`，单槽；不可取消（Core 侧 scan 无 cancel 入口给 UI）。
- 分区：按 `category`；`tier` 由 `status` 四值。id `task:<taskId>`；动作 `maintenance_run`（`Unavailable` 除外）。
- 陷阱：`estimated_duration_seconds` 只是估算（`system-integrity` DISM+SFC 900s），不能作为超时依据。

**maintenance_job** · `core::SystemMaintenanceService::runtime_state()`（`catalog: Option<_>` + `executions: Vec<SystemMaintenanceJob>`）· kind=info
- 分区：按 `status`；`revision` 单调递增 → 页面必须**拒绝状态回退**（旧 revision 丢弃）。
- id `task:<taskId>`；动作：无（取消需另开动作通道，且只有 `cancelable=true`）。
- 陷阱：事件 sink 是 best-effort，必须靠轮询 `runtime_state()` 的 `revision` 兜底；同 `scan_id+task_id` 已在队列 → `OperationBusy`。

### 5.10 privacy（3 个工具）

**privacy_scan** · `core::PrivacyService::scan_with_progress(PrivacyScanRequest{time_range}, cb)` · kind=scan
- 会话：`scan_id: String` + `revision`；**新扫描立即作废旧 token**。
- 分区：按 `category`（4 类）→ 源 → profile；`tier` 由 `impact`（signOut/crossDevice/dataLoss/unknown → red）。id `item:<token>`；动作 `privacy_apply`、`privacy_close_browsers`。
- 陷阱：只有 `fingerprint.is_ok()` 的项进 `candidates`，所以页面项数可能少于 `coverage` 表面看到的；`estimated_bytes` 是估算。

**privacy_details** · `core::PrivacyService::details(PrivacyDetailsRequest{scan_id, token, offset, limit≤200})` · kind=detail
- 分区：单分区；`presentation=aggregateOnly` 时只给 `item_count`。id `item:<token>`；动作：无。
- 陷阱：`limit>200` 或 `offset>100000` 直接 `INVALID_INPUT`；`label` 是私密数据 → 默认 `includeLabels=false`，页面用派生标签（源+profile+kind）。

**privacy_plan** · `core::PrivacyService::prepare(PrivacyExecutionRequest{scan_id, tokens≤256})` · kind=detail
- 会话：`plan_id`，TTL 5 min，一次性消费；`browser_close_requirements` 决定是否展示关浏览器步骤。
- 分区：按「来源+profile」；id `item:<token>`；动作 `privacy_apply`、`privacy_close_browsers`（只能作用于 plan 内 source）。
- 陷阱：`ReviewOnly`/`Unsupported` 在 prepare 阶段就被 `invalid_input` 拒收；排除项只能来自 `browser_close_requirements`（只能减少授权，不能新增）。

### 5.11 history / explorer / session（6 个工具）

**history_list** · `core::HistoryService::list()` · kind=info
- 分区：按 `category`（7 值）；id `item:<operationId>`；动作：页面级 `history_clear`。
- 陷阱：保留 100 条、无过滤无分页 → 我们在页面层做 `category`/`limit` 过滤；`details` 按类别不同，渲染器不解释。

**explorer_status** · `plat::explorer_integration::status()` → `Status{enabled}` · kind=info
- 单分区 `item:explorer-integration`；动作：按 §7-D8 结论暂不提供 `explorer_menu_set`。
- 陷阱：`status()` 只读 HKCU 一个 DWORD，**不能**反映注册表里是否有残留 verb（禁用后 verb 已被删）。

**session_status** · 读本进程状态（端口/pid/token 摘要/各域 busy）+ `%LOCALAPPDATA%\win-systemmgr-mcp\server.json` · kind=info
**page_list** · 读页面存储索引 · kind=info（`{pageId,title,domain,createdAt,itemCount}`）
**page_get** · 读页面 JSON 原文（不重建、不重扫）· kind=info
- 陷阱：`page_get` 命中过期会话仍返回**旧 JSON**（快照语义），必须在 `session.expiresAt` 上标注，避免 agent 拿旧 `scanId` 去 apply（apply 侧二次校验会拒，返回 `PLAN_STALE`）。

---

## 6. 与 CLI 的对应

**命名规则（本文提案，契约未定义 CLI，见 §7-D14）**：`wsys <域短名> <动词> [--flags]`；域短名 = 域 id 把 `_` 换成 `-`（`large_files → large-files`）。默认输出 `json`（stdout，含 `schemaVersion`）；加 `--open` 时不打印 JSON，改为起/复用页面服务器并输出 URL。

| CLI 命令 | 等价 tool | 输出形态(默认 json / --open 打开页面) | 是否允许 --apply |
|---|---|---|---|
| `wsys volumes list` | `volumes_list` | json；`--open` → 卷概览页 | 否 |
| `wsys volumes system` | `volumes_system` | json；`--open` → 同上 | 否 |
| `wsys cleanup scan [--root P] [--volume V] [--deep-project] [--privileged]` | `cleanup_scan` | json；`--open` → 深度清理页 | 否 |
| `wsys cleanup rules [--scan pg_x]` | `cleanup_rules` | json；`--open` → 规则目录页 | 否 |
| `wsys cleanup plan --rules R1,R2 [--project-root P]` | `cleanup_plan` | json（含 `planId/planHash/expectedBytes`）；`--open` → 预检页 | 否 |
| `wsys cleanup status` | `cleanup_status` | json | 否 |
| `wsys large-files scan --root P [--min-bytes N] [--mode quick\|complete]` | `large_files_scan` | json（`scanId`）；`--open` → 大文件页 | 否 |
| `wsys large-files filter --scan ID --min-bytes N` | `large_files_filter` | json（**新 `scanId`**） | 否 |
| `wsys duplicates scan --root P[,P2] [--protect P] [--min-bytes N]` | `duplicates_scan` | json（首屏 40 组）；`--open` → 重复文件页 | 否 |
| `wsys duplicates page --scan ID [--offset N] [--limit M≤100]` | `duplicates_page` | json | 否 |
| `wsys analysis scan [--path P] [--refresh] [--mode standard\|fast]` | `analysis_scan` | json（`scanId`）；`--open` → 空间分析页 | 否 |
| `wsys analysis children --scan ID --path P` | `analysis_children` | json（新 `scanId`）；`--open` → 子目录页 | 否 |
| `wsys analysis remainder --scan ID --parent P [--offset N] [--snapshot ID]` | `analysis_remainder` | json | 否 |
| `wsys analysis export --scan ID [--format json\|md] [--depth 1..6] [--entries N] --dest FILE` | `analysis_export` | json（回执 `{path,entryCount,fileBytes}`） | 否 |
| `wsys apps scan` | `apps_scan` | json；`--open` → 已安装应用页 | 否 |
| `wsys apps inspect --id APP` | `apps_inspect` | json；`--open` → 组件页 | 否 |
| `wsys apps plan --id APP[,APP2] [--component C]` | `apps_uninstall_plan` | json（`planHash`）；`--open` → 卸载预检页 | 否 |
| `wsys leftovers scan` | `leftovers_scan` | json（Windows 恒 `CAPABILITY_MISSING`）；`--open` → 能力缺失页 | 否 |
| `wsys startup scan` | `startup_scan` | json；`--open` → 启动项页 | 否 |
| `wsys startup plan --scan ID --items I1,I2 --desired enabled\|disabled\|removed` | `startup_plan` | json（`planId`+`expiresAt`）；`--open` → 变更确认页 | 否 |
| `wsys settings scan` | `settings_scan` | json；`--open` → 系统优化页 | 否 |
| `wsys settings plan --scan ID --items ID:optimized,ID:default` | `settings_plan` | json（`planId`）；`--open` → 变更确认页 | 否 |
| `wsys maintenance scan` | `maintenance_scan` | json；`--open` → 系统维护页 | 否 |
| `wsys maintenance job [--id EXEC]` | `maintenance_job` | json（runtime 快照）；`--open` → 作业页 | 否 |
| `wsys privacy scan [--range lastHour\|today\|lastSevenDays\|allTime]` | `privacy_scan` | json；`--open` → 隐私清理页 | 否 |
| `wsys privacy details --scan S --token T [--offset N] [--limit M≤200] [--include-labels]` | `privacy_details` | json（默认不含 label） | 否 |
| `wsys privacy plan --scan S --tokens T1,T2` | `privacy_plan` | json（`planId`+TTL）；`--open` → 确认页 | 否 |
| `wsys history list [--category C] [--limit N]` | `history_list` | json；`--open` → 历史页 | 否 |
| `wsys explorer status` | `explorer_status` | json | 否 |
| `wsys session status` | `session_status` | json | 否 |
| `wsys pages list` | `page_list` | json | 否 |
| `wsys pages get --id pg_x` | `page_get` | json（页面原文） | 否 |

**动作命令（唯一执行入口 `actions::execute`，全部默认 `dryRun=true`，必须 `--apply` 才真执行）**

| CLI 命令 | 等价 tool | 输出形态 | 是否允许 --apply |
|---|---|---|---|
| `wsys cleanup apply --page pg_x --items rule:a[,rule:b] [--source rule:a:include=P] [--close-apps] [--apply]` | —（`cleanup_apply`） | json 结果页；`--open` → 结果页 | **是** |
| `wsys analysis delete --page pg_x --items file:P[,file:P2] [--apply]` | —（`analysis_delete`） | json | **是** |
| `wsys large-files delete --page pg_x --items file:P [--apply]` | —（`large_files_delete`） | json | **是** |
| `wsys duplicates delete --page pg_x --items file:P [--keep-rule shortestPath] [--apply]` | —（`duplicates_delete`） | json | **是** |
| `wsys apps close --page pg_x --items app:A[,app:B] [--force]` | —（`apps_close`） | json | 是（L3，无需审批单） |
| `wsys apps uninstall --page pg_x --items app:A --plan-id PLAN [--apply]` | —（`apps_uninstall`） | json（长任务，逐应用进度） | **是** |
| `wsys apps remove-record --page pg_x --items app:A [--apply]` | —（`apps_remove_record`） | json | **是** |
| `wsys startup set-state --page pg_x --items item:I --desired disabled\|enabled [--apply]` | —（`startup_disable`/`startup_enable`） | json | **是** |
| `wsys startup remove --page pg_x --items item:I [--apply]` | —（`startup_remove`） | json | **是** |
| `wsys settings optimize --page pg_x --items setting:S[,setting:S2] [--plan-id PLAN] [--apply]` | —（`settings_optimize`） | json（含 `requiresRestart`） | **是** |
| `wsys settings restore --page pg_x --items setting:S [--apply]` | —（`settings_restore`） | json | **是** |
| `wsys maintenance run --page pg_x --items task:T [--prompt "…"] [--apply]` | —（`maintenance_run`） | json（`executionId`）+ `wsys maintenance job --id` 轮询 | **是** |
| `wsys privacy apply --page pg_x --items item:T --plan-id PLAN [--accept-risk] [--apply]` | —（`privacy_apply`） | json | **是** |
| `wsys privacy close-browsers --page pg_x --items item:SRC --plan-id PLAN [--mode force]` | —（`privacy_close_browsers`） | json | 是（L3） |
| `wsys history clear [--apply]` | —（`history_clear`） | json | **是** |
| `wsys explorer set --enabled true [--title T] [--apply]` | —（`explorer_menu_set`） | json | 暂不可用（§7-D8） |

---

## 7. 与契约的偏差与待确认项

只列**核对 vendored core 后确认存在**的缺口，每条给建议解法。

**D1｜`cleanup` 无 scan 会话，`cleanup_plan` 无法用 Core 语义绑定**
`CleanupScanResult` 没有 `scan_id`（只有 `custom_scan_id: Option<u64>`，8 槽）；`CleanupService::execute*` 也**不接受** `plan_id/plan_hash` 入参，`plan_id/plan_hash` 是在 execute 内部生成并回传的（`cleanup/service.rs:668-675`、`CleanupResult`）。契约 §1/§3 要求"apply 必须回传 plan 标识"，Core 侧无法兑现。
→ 建议：`cleanup_plan` 产出**我们自己的** `planToken`（`blake3(pageId|ruleIds|sorted sourceSelections|dryRun)`）+ 保留 Core 的 `planId/planHash` 作为回执；`cleanup_apply` 校验 `planToken` 后重放同一 `CleanupRequest`（Core 会重新求值适用性/所有权，安全性不依赖我们）。契约补一句"cleanup 的 plan 绑定由适配器承担"。

**D2｜契约 §6 声称 20 个 actionId，实际列出 21 个**
`startup_disable`/`startup_enable` 合同一行、算两 id；`startup_remove`、`apps_remove_record` 各占一行。逐个数为 21。
→ 建议：把"20 个"改为"21 个 actionId / 20 个表格行"，或拆成 21 行便于 G4/G5 校验。

**D3｜`analysis_delete` 不写操作历史**
`storage/analysis/**` 内无任何 `HistoryService` 调用（对比 `large_files`/`duplicates` 都有 `file_cleanup_record`）。空间分析的删除在 `history_list` 里查不到，审计断链。
→ 建议：MCP 侧对 `analysis_delete` 双写 JSONL 审计（契约 §4 已有跨进程审计落点），并在动作 `impact` 里注明"Core 不记历史"。

**D4｜`maintenance_run` 不写历史，且 `OperationCategory` 缺 `SystemMaintenance` 值**
`system_maintenance/**` 无 history 调用；`history/models.rs` 的 `OperationCategory` 只有 7 值（`DeepCleanup/LargeFileCleanup/DuplicateFileCleanup/ApplicationUninstall/StartupManagement/SystemOptimization/PrivacyCleanup`），既无 `SystemMaintenance` 也无 01 文档 §11.1 写的 `ApplicationLeftover`（残留实际用 `upsert_deep_cleanup` 合并成 DeepCleanup）。
→ 建议：(a) MCP 侧对维护任务双写审计；(b) 把 01 文档 §11.1 的分类表按 vendor 实际 7 值修正，避免后续有人按文档实现枚举。

**D5｜`large_files` 无分页工具，agent 只能靠阈值收窄**
Core 刻意不提供 offset（`LARGE_FILE_RESULT_LIMIT=2000` + `truncated`），契约只给 `large_files_scan`/`large_files_filter`。
→ 建议：契约 §8 明确"大文件不支持分页"，或在 `large_files_filter` 的返回里补 `nextThresholdSuggestion`（把第 2000 条的 `bytes` 作为下一次 filter 的建议阈值），让 agent 有确定的收窄路径。

**D6｜`duplicates` 单槽会话未在契约标注**
`find_paged_with_*` 一开始就 `clear_result_session()`；任何新扫描让旧 `scan_id` 立即失效。契约 §2.1 的 `session` 结构未表达"单槽/被顶掉"。
→ 建议：契约补 `session.exclusive: true`（或 `sessionSlots: 1`）语义；`duplicates_page` 的错误明确用 `SESSION_EXPIRED`（已定义，补一句"需重扫"）。

**D7｜`apps_scan` 无 `scan_id`，`catalog_revision` 是唯一绑定物**
`ApplicationUninstallScanResult` 只有 `catalog_revision: Option<String>`；`prepare_batch` 要求同一 revision。
→ 建议：契约 §2.1 的 `session` 允许只有 `revision` 而无 `scanId`；`apps_uninstall` 的 plan 校验在 `planHash` 之外显式带 `catalogRevision`。

**D8｜`explorer_menu_set` 当前不可实现（缺 shell 扩展载荷）**
`explorer_integration::set_enabled(enabled, title, Payload{dll, identity, logo})` 需要三份二进制载荷；本仓 `vendor/` 未包含 `src-tauri/windows/explorer` 构建产物，`identity.msix`/`logo.png` 也无法凭空生成。
→ 建议：短期把 `explorer` 域降级为"只读 `explorer_status`"，`explorer_menu_set` 从 §6 动作目录**移出**或标注 `CAPABILITY_MISSING`；中期若需要写，vendor `windows/explorer` 的构建产物（或改为调用已安装 MangoDisk.exe 的注册流程）。

**D9｜`leftovers_scan` 在 Windows 的返回形态未定**
Core 在非 macOS 返回 `supported=false` 但**结构完整**（`inventoryComplete=true`、`candidates=[]`），不是错误。契约 §8 只写"Windows 返回 `CAPABILITY_MISSING` 页面"，没说这是 **error 还是 page**。
→ 建议：明确为"HTTP 200 + `page.kind=info` + `warnings[].code=CAPABILITY_MISSING`"，MCP 侧不返回 `isError`（否则 agent 会重试）。

**D10｜`privacy_details` 与页面 `items[].name` 必填冲突**
明细 `label` 是私密数据，契约 §2.2 要求每个 item 有 `name`。若默认不回 label，页面会出现空名条目。
→ 建议：契约补"隐私域 item.name 由适配器派生（源名+profile+kind），`label` 只在 `includeLabels=true` 时作为 `detail` 出现"。

**D11｜`settings_optimize` / `apps_uninstall` / `maintenance_run` 是同步长阻塞，与 §4 的 job+progress 不匹配**
Core：`execute_change(plan_id)` 同步阻塞（含 UAC 人工等待，**无超时上限**）；`execute_batch_with_progress` 也是同步（回调推进度）；只有 `maintenance` 有真正的 job。契约 §4 只有一个改 `/api/execute → jobId → progress` 通道。
→ 建议：契约补"同步长任务适配"条款：`/api/execute` 一律返回 `jobId`，服务端把同步 Core 调用放进工作线程，`progress` 由 Core 回调映射；并明确"UAC 用户取消 → job `failed` + `ELEVATION_REQUIRED`，**不重试**"。

**D12｜`analysis_children` 的语义与副作用未写清**
Core 没有"列节点子项"API；下钻只能是"以子目录为新 root 重扫"（新 `scan_id`，占 80 槽中的一格），或对已被截断的兄弟行走 `analysis_remainder`。
→ 建议：契约 §8 给 `analysis_children` 加一句"等价于以子目录为 root 的 `analysis_scan`，返回新 `scanId`；取被截断的子项请用 `analysis_remainder`"。

**D13｜`cleanup_rules` 无对应的 Core 目录 API**
`CleanupScanService` 只暴露 `engine_info()`（策略串），规则 `registry()` 是 crate 内部；`cleanup_rules` 只能从最近一次扫描结果派生。
→ 建议：契约写明"`cleanup_rules` 返回**最近一次 `cleanup_scan` 可见的规则集**（无扫描时返回空页 + 提示）"；若确实需要静态目录，让 vendor 暴露 `cleanup::rules::catalog()`（一条 pub fn 即可）。

**D14｜CLI 形态在契约中完全缺失**
INTERFACE 只提到 `--open`/`--apply` 两个 flag 名（§1 C2、§7 G7），没有命令语法、域短名规则、退出码约定。§6 的映射是本文提案。
→ 建议：契约新增 §10「CLI 规范」：`wsys <domain> <verb>`、`_`→`-`、默认 json、`--open` 起页面、`--apply` 才执行、退出码 `0/2(INVALID_INPUT)/3(BUSY)/4(APPROVAL_*)/5(其余)`。

**D15｜契约 §2.2 的 id 前缀表缺 `vol:`**
`volumes_list` 的条目要么借用 `file:<mountPoint>`（语义牵强），要么新增前缀。同类问题：`explorer` 的单条目也借 `item:`。
→ 建议：前缀集补 `vol:<mountPoint>`；`item:<...>` 明确为"域私有稳定 id 的兜底前缀"（history 的 `operationId`、privacy 的 `token`、maintenance 的 `taskId` 已有专属前缀，无需兜底）。