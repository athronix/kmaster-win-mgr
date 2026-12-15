# 接口定义：结果页 JSON v1 / 动作目录 / 审批协议 / HTTP 端点

> 状态：**基线（Phase 2.2.5 产物）**。本文件是 MCP 适配器、页面服务器、CLI、渲染页四者之间唯一的契约来源。
> 任何实现与本文件冲突时，**先改本文件再改代码**（DDD 原则 7）。

---

## 1. 设计立场（三条不可协商的约束）

| # | 约束 | 落地方式 |
|---|---|---|
| C1 | **MCP tool 绝不执行破坏性动作** | MCP 层只调用 `domains::*` 的只读扫描 + `page::build`；编译期保证：`mcp` 模块不 `use` 任何 `mangodisk_core` 的 execute/delete 符号（见 §7 检查项 G1） |
| C2 | **所有破坏性动作只有一个执行入口** | `actions::execute(req, &ApprovalStore)`。页面服务器与 CLI 都经此入口；入口内部强制走 11 级风控步骤 |
| C3 | **单一服务器、单一结果结构、单一渲染** | 一个进程同时提供 MCP(stdio) 与页面(HTTP)；所有域产出同一个 `page-json/v1`；只有一个 `assets/report.html` |

---

## 2. 结果页 JSON（`page-json/v1`）

### 2.1 顶层结构

```jsonc
{
  "schema": "page-json/v1",
  "pageId": "pg_9f3c1a72",            // 服务端生成，全局唯一
  "createdAt": "2026-12-07T15:02:11+08:00",
  "domain": "cleanup",                 // 域 id（见 §5）
  "tool": "cleanup_scan",              // 产生本页的 MCP tool / CLI 命令
  "kind": "scan",                      // scan | detail | report | info
  "title": "深度清理",
  "subtitle": "发现 42 项候选，预计可释放 8.4 GB",
  "summary": [                          // 概览卡片，可按需为空数组
    { "key": "items", "label": "候选项", "value": "42", "tier": "blue" },
    { "key": "bytes", "label": "预计释放", "value": "8.4 GB", "tier": "green" },
    { "key": "limited", "label": "测量受限", "value": "2", "tier": "orange" }
  ],
  "session": {                          // 可选；域内会话标识（供二次调用）
    "scanId": 17,
    "revision": "b31f…",
    "planId": null,
    "expiresAt": null
  },
  "capability": {
    "platform": "windows",
    "elevated": false,
    "notes": ["未以管理员运行：HKLM 类系统优化项将标记 requiresElevation"]
  },
  "sections": [ /* §2.2 */ ],
  "actions": { /* §2.3 动作定义表（只含本页出现的动作） */ },
  "warnings": [ { "code": "readFailure", "message": "12 个目录读取失败", "count": 12 } ],
  "meta": {
    "totalItems": 42,
    "truncated": false,
    "renderHints": { "groupBy": ["risk","state","action"], "defaultCollapsed": true }
  }
}
```

### 2.2 分区与条目

```jsonc
{
  "id": "system",                       // 分区唯一 id
  "title": "系统缓存",
  "tier": "green",                      // red | orange | blue | green | gray
  "desc": "可安全删除的可重建缓存",
  "actions": ["cleanup_apply"],         // 分区级批量动作（可选）
  "items": [
    {
      "id": "rule:system.user-temp",    // **全局唯一**；动作回传用它
      "name": "用户临时文件",
      "detail": "1,204 个文件 · 3.0 GB",
      "size": 3221225472,               // 字节，可选（触发规模升档）
      "fileCount": 1204,                // 可选
      "path": null,                     // 可选；有值时渲染「打开/定位」
      "tags": [ { "text": "安全", "tier": "green" } ],
      "dims": { /* §2.4 */ },
      "actions": ["cleanup_apply", "reveal_path"],
      "selectable": true,                // false → 复选框禁用
      "readonlyReason": null,            // selectable=false 时给人读原因
      "status": null,                    // 执行后回填：success|warn|fail|error
      "meta": {                          // 域私有，渲染不解释，供动作执行器消费
        "ruleId": "system.user-temp",
        "category": "system",
        "requiresClose": false,
        "runningProcesses": [],
        "blockReason": null
      }
    }
  ]
}
```

**硬规则**
- `items[].id` 全局唯一（同一页面内）。域必须用稳定语义 id：`rule:<ruleId>`、`file:<path>`、`group:<hash>`、`app:<applicationId>`、`item:<itemId>`、`setting:<settingId>`、`task:<taskId>`。
- `items[].actions` 必须是 `actions{}` 的键的子集，否则页面报「悬空引用」并拒绝渲染该条目。
- 空分区不输出。
- 单分区条目数建议 ≤ 200；超出时域负责分页或截断并置 `meta.truncated=true`。

### 2.3 动作定义（页面内）

```jsonc
"cleanup_apply": {
  "label": "清理",
  "level": "L7",
  "levelName": "小量彻底清理",
  "impact": "删除所选缓存与日志，不可恢复；不影响已安装程序",
  "needsAdmin": false,
  "irreversible": true,
  "backup": false,
  "parallelGroup": "filesystem",
  "requires": { "dialog": true, "doubleConfirm": true, "typeConfirm": null, "elevate": false },
  "steps": ["approval", "double_confirm", "execute"]   // 服务端派生的执行步骤序列
}
```

`steps` 由 `actions::controls_for(level)` **唯一派生**，域与页面都不得自造。

### 2.4 三层维度 `dims`

```jsonc
"dims": {
  "risk":   { "key": "danger", "label": "危险项", "order": 10 },
  "state":  { "key": "enabled","label": "已启用", "order": 10 },
  "action": { "key": "should_disable", "label": "建议禁用", "order": 15 }
}
```
- 缺省由 `page::dims::fill()` 按 tags/severity/分区 tier 推断（与 winMgr 规范一致）。
- 层顺序固定 `risk → state → action`；整层缺失则跳过该层。

---

## 3. 风险分级与风控步骤（11 级，继承 winMgr 规范并适配）

| 级别 | 名称 | requires.dialog | doubleConfirm | typeConfirm | elevate | backup |
|---|---|---|---|---|---|---|
| L0 | 只读 | ✗ | ✗ | — | ✗ | ✗ |
| L1 | 打开/定位 | ✗ | ✗ | — | ✗ | ✗ |
| L2 | 轻微修改（可自动恢复） | ✗ | ✗ | — | ✗ | ✗ |
| L3 | 可逆修改（运行态） | ✓ | ✗ | — | 视 | ✗ |
| L4 | 备份后修改（配置/设置/启动项） | ✓ | ✗ | — | 视 | ✓ |
| L5 | 归档 | ✓ | ✗ | — | ✗ | ✓ |
| L6 | 删除配置/登记项 | ✓ | ✓ | — | 视 | ✓ |
| L7 | 小量彻底清理 | ✓ | ✓ | — | 视 | ✗ |
| L8 | 大量彻底清理 | ✓ | ✓ | — | 视 | ✗ |
| L9 | 卸载 / 外部安装器 | ✓ | ✓ | 「确认」 | ✓ | ✓ |
| L10 | 系统级不可逆 | ✓ | ✓ | 「删除」 | ✓ | ✓ |

**派生步骤序列（固定顺序）**：`approval → type_confirm → double_confirm → elevate → backup → execute`

**规模升档**（`actions::escalate`）
```
PURGE_SMALL_BYTES = 200 MiB
PURGE_SMALL_FILES = 2000
删除类动作：size < 200MiB 且 files < 2000 → L7；否则 L8
清理类动作：同上规则（同为 L7/L8）
```

**两条硬规则（继承）**
- `needsAdmin` **独立于** `level`，绝不从级别推导。
- 所有删除类动作 `irreversible: true`（本产品全部为永久删除，无回收站通道）。

---

## 4. 审批协议

```
① POST /api/approval  {pageId, actionId, itemIds[]}
   ← {approvalId, action, level, requires, itemCount, totalBytes, needsTyping}
② 页面按 requires 渲染：影响说明 → 勾选确认 → 打字确认
③ POST /api/approval/{approvalId}/decide {decision:"approve"|"reject", typedText?}
   ← {ok:true, approvedAt}
④ POST /api/execute   {pageId, actionId, itemIds[], approvalId, dryRun?}
   ← {jobId} → GET /api/progress/{jobId} → {state:"running|done|failed", done, total, results[]}
```

**审批单生命周期**：`pending → approved | rejected → consumed`（一次性；`consumed` 后不可复用）。
**TTL**：10 分钟；过期返回 `APPROVAL_EXPIRED`。
**跨进程持久化**：`%LOCALAPPDATA%\win-systemmgr-mcp\approvals.json`（原子替换），使 CLI 也可消费页面产生的审批。

**拒绝路径**：`decision:"reject"` → 审批单标记 `rejected`，任何 `execute` 调用返回 `APPROVAL_REJECTED`。

---

## 5. HTTP 端点（单服务器）

| 方法 | 路径 | 用途 | 鉴权 |
|---|---|---|---|
| GET | `/` | 页面索引（列出最近页面） | token |
| GET | `/view/{pageId}` | 渲染页面（HTML，注入 pageId + token） | token |
| GET | `/api/page/{pageId}` | 页面 JSON | token |
| GET | `/api/actions` | 全量动作目录 + 11 级表 | token |
| GET | `/api/pages` | `[{pageId,title,domain,createdAt,itemCount}]` | token |
| POST | `/api/approval` | 建审批单 | token |
| POST | `/api/approval/{id}/decide` | 批/拒 | token |
| POST | `/api/execute` | 执行（唯一入口） | token |
| GET | `/api/progress/{jobId}` | 长任务进度 | token |
| GET | `/api/health` | 健康检查（无需 token，仅返回 pid/version） | — |
| POST | `/api/shutdown` | 关闭本进程（测试用） | token + loopback |

**鉴权**：进程启动生成 32 hex 随机 token；`/view/*` 把它注入 HTML 的 `window.__WSYS__`；所有 `/api/*`（除 health）要求请求头 `X-WSYS-Token`。
**绑定**：仅 `127.0.0.1`，端口从 7711 起探测，写入 `%LOCALAPPDATA%\win-systemmgr-mcp\server.json`（含 port/pid/token 摘要）。

---

## 6. 动作目录（全局，`actions::catalog()`）

| actionId | 级别 | 目标 | 执行器 | 说明 |
|---|---|---|---|---|
| `open_path` | L1 | 任意有 path 的条目 | shell open | 只读 |
| `reveal_path` | L1 | 同上 | shell reveal | 只读 |
| `cleanup_close_apps` | L3 | cleanup 规则 | core `close_applications` | 优雅→强制 |
| `cleanup_apply` | L7/L8 | cleanup 规则 | core `execute_deep_cleanup_step*` | 支持源级选择 |
| `analysis_delete` | L7/L8 | 分析条目 | core `delete_entries_permanently` | 目标必须是被扫描 root 的直接子项 |
| `large_files_delete` | L7/L8 | 大文件条目 | core `delete_files_permanently` | |
| `duplicates_delete` | L7/L8 | 重复组条目 | core `delete_files_permanently` | 服务端强制「每组留一」 |
| `apps_close` | L3 | 应用 | core `close_application_uninstall_*` | |
| `apps_uninstall` | L9 | 应用 | core `execute_batch_with_progress` | 需 plan |
| `apps_remove_record` | L6 | 应用 | core `remove_application_record` | 只删登记 |
| `leftovers_apply` | L8 | 残留候选 | core `execute_reviewed` | 仅 macOS，Windows 上不注册 |
| `startup_disable` / `startup_enable` | L4 | 启动项 | core `prepare/execute_change` | |
| `startup_remove` | L6 | 启动项 | core `execute_change(desired=removed)` | |
| `settings_optimize` | L4/L7/L10 | 设置项 | core `execute_change` | 按项风险升档 |
| `settings_restore` | L4 | 有基线的设置项 | core `execute_change(target=default)` | |
| `maintenance_run` | L4/L7 | 维护任务 | core `start_execution` | 按项风险升档 |
| `privacy_apply` | L7/L8 | 隐私项 | core `execute`（plan） | 需先 `privacy_plan` |
| `privacy_close_browsers` | L3 | 浏览器源 | core `close_browsers` | |
| `history_clear` | L7 | — | core `clear_history` | |
| `explorer_menu_set` | L4 | — | platform explorer_integration | |

> 动作目录是**唯一真相源**：页面不写任何 `if level == …`；风险、步骤、按钮色全部从 `/api/actions` 读。

---

## 7. 一致性检查项（Phase 4 质量门）

| # | 检查 | 方式 |
|---|---|---|
| G1 | `mcp` 模块不引用任何 mutation 符号 | `xtask`/脚本 grep `crates/wsys/src/mcp/**` 中 `execute_|delete_|apply_|remove_` 的 core 调用 |
| G2 | 每个 `tools/list` 项都有 `_meta.risk` 且 `risk=="L0"`、`readOnlyHint=true` | 单测 |
| G3 | 页面所有 `items[].actions ⊂ actions{}` | 单测 + 运行时校验（渲染前拒绝） |
| G4 | 每个 action 都有 `label/level/impact/requires` | `catalog()` 注册期断言 |
| G5 | 动作级 level ≥ 其所属域的声明级别 | 注册期断言 |
| G6 | `execute` 无 `approvalId` 一律拒绝 | 接口测试 |
| G7 | 所有写动作默认 `dryRun:true`（CLI 与页面都要显式关） | 接口测试 |
| G8 | 页面 `/api/*` 无 token 一律 401 | 接口测试 |

---

## 8. 域清单与工具命名

| 域 id | 中文 | MCP 工具（全部只读，全部产出页面） |
|---|---|---|
`volumes` | 磁盘 | `volumes_list`、`volumes_system`
`cleanup` | 深度清理 | `cleanup_scan`、`cleanup_rules`、`cleanup_plan`、`cleanup_status`
`analysis` | 空间分析 | `analysis_scan`、`analysis_children`、`analysis_remainder`、`analysis_export`
`large_files` | 大文件 | `large_files_scan`、`large_files_filter`
`duplicates` | 重复文件 | `duplicates_scan`、`duplicates_page`
`apps` | 应用卸载 | `apps_scan`、`apps_inspect`、`apps_uninstall_plan`
`leftovers` | 应用残留 | `leftovers_scan`（Windows 返回 `CAPABILITY_MISSING` 页面）
`startup` | 启动项 | `startup_scan`、`startup_plan`
`settings` | 系统优化 | `settings_scan`、`settings_plan`
`maintenance` | 系统维护 | `maintenance_scan`、`maintenance_job`
`privacy` | 隐私清理 | `privacy_scan`、`privacy_details`、`privacy_plan`
`history` | 操作历史 | `history_list`
`explorer` | 右键菜单 | `explorer_status`
`session` | 会话 | `session_status`、`page_list`、`page_get`

命名规则：`<domain>_<verb>`；动词表固定 `list / system / get / scan / inspect / plan / status / filter / page / children / remainder / export / details / job`。

---

## 9. 错误码（对外稳定）

| code | 含义 | retryable |
|---|---|---|
| `INVALID_INPUT` | 参数形态错 | false |
| `BUSY` | 域内已有操作 / 跨进程锁 | true（`retryAfterMs`） |
| `CANCELLED` | 被取消 | false |
| `PLAN_EXPIRED` / `PLAN_STALE` | 计划过期/失效 | false（需重扫） |
| `RESULT_EXPIRED` / `SESSION_EXPIRED` | 会话被顶掉 | false |
| `CAPABILITY_MISSING` | 平台不支持 / ViewOnly | false |
| `ELEVATION_REQUIRED` | 需管理员 | false（需人操作） |
| `PERMISSION_DENIED` | 权限不足 | 视情况 |
| `APPROVAL_REQUIRED` / `APPROVAL_REJECTED` / `APPROVAL_EXPIRED` | 审批门 | false |
| `PARTIAL` | 部分失败（结果非错误） | false |
| `INTERNAL` | 其它 | false |
---

## 11. 变更记录

### v1.1（2026-12-07 · CL-002 参考实现对齐）

依据 `docs/02-设计/RESEARCH-winMgr-adoptions.md`。**向后兼容**：新增字段均为可选，语义未收紧的项不动。

| # | 变更 | 位置 | 兼容性 |
|---|---|---|---|
| 1 | `requires` 新增 `kinds: string[]`（8 类风控词汇）与 `iconHints: {icon,label,desc}[]` | §2.3 动作定义 | 新增可选，读取方可忽略 |
| 2 | `kinds` 取值固定为：`readonly` / `backup_required` / `reversible` / `irreversible_delete` / `elevate` / `approval_required` / `double_confirm` / `type_confirm` | 同上 | 新增 |
| 3 | 11 级表中的 **L2 / L5 / L6** 收紧对齐：L2 `dialog=true, backup=true`；L5 `backup=true`；L6 `doubleConfirm=false, backup=true` | §3 风险分级 | 行为变更（更严/更贴语义） |
| 4 | **`elevate` 由动作声明决定**（`needs_admin || L9/L10`），不由级别硬编码。理由：Core 按实际目标判定权限，硬编码会让用户级清理强制提权；且参考规范自身硬规则「绝不从 risk 推导 need_admin」优先 | §3 | 行为变更（更宽松但更准确） |
| 5 | 删除类动作的风控类别用 `irreversible_delete`（**不用** `trash_first`）：本产品无回收站通道 | §3 | 新增 |
| 6 | 新错误码 **`NEED_UI_CONFIRM`**（共 16 个），负载带 `blocked:true` / `howTo` / `callerShould[]` | §9 错误码 | 新增 |
| 7 | 工具元数据新增 `destructive: boolean` 与 `pageTool: string`；破坏性工具在 `dryRun:false` 时被 `domains::gate` 拒绝 | §8 域/工具 | 新增 |
| 8 | 新端点 **`GET /status`**（public，不含 token）：`{ok,app,version,pid,port,pages,uptimeSecs}`，用于单例复用判定 | §5 端点 | 新增 |
| 9 | 执行结果新增 `via: string`（`core:CleanupService/Delete`、`shell:explorer`…），对应「结果反馈五要素」 | §6 结果 | 新增可选 |
| 10 | 结果类别固定四类：`success` / `warn` / `fail` / `error`（与渲染页 `STATUS_META` 一致）。部分跳过 = `warn`，全部跳过 = `fail` | §6 | 收紧（原代码曾产出 `partial`/`failed`/`skipped`） |
| 11 | 演练模式的消息必须给**预期量**（`bytes_expected`），不得给 0 | §6 | 修正 |
| 12 | 条目若命中本产品自身状态目录/可执行目录 → `meta.blockReason="selfProtected"`，清空动作 | §7 一致性门 | 新增 |

### 与参考实现的已知差异（有意保留）

| 项 | 参考实现 | 本产品 | 理由 |
|---|---|---|---|
| 审批 TTL | 5 分钟 | **10 分钟** | 扫描 35–60 s，过期重来代价高；一次性 + 三元绑定已足够 |
| 审批消费时机 | 执行前 check、执行后 consume | **派发前原子消费** | 消除 check→consume 之间的重放窗口 |
| 结果类别判定 | `classify()` + `EXPECTED_FAIL` 词表 | 由 Core 的 `status`/计数推导 | 暂不移植词表（见 backlog G5） |
| 页面 id | 内容寻址（md5 前 12 位） | 自增 `pg_<8hex>` | 未做内容寻址（见 backlog G10） |

### v1.2（2026-12-07 · CL-003）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 动作目录 21 → **22**：新增 `large_files_delete`（L7 基线，按规模升 L8，`irreversible`，无备份） | 永久删除单个大文件；会话绑定 `scan_id` |
| 2 | 工具 7 → **10**：新增 `large_files_scan` / `large_files_filter` / `conformance_run` | 全部只读 |
| 3 | **`large_files_filter` 会发布新 `scan_id`**，页面 `session.scanId` 必须跟随新值；旧 id 之后的删除会落在旧会话 | Core 契约，不是我们的选择 |
| 4 | 大文件页面按 **10 GB / 1–10 GB / <1 GB** 三档分区，`selectedByDefault=false` | 大文件默认不勾选：误删代价高 |
| 5 | 单次动作规模上限 **50 GiB**（`WSYS_MAX_ACTION_BYTES` 可调），超限直接拒绝并提示分批 | 87 GB 的 WSL 磁盘正是被这条拦住 |
| 6 | 新增自检工具 `conformance_run`（12 项）——**发布前必跑**，同时作为单测守护 | 见 §7 一致性门的机器化执行 |

### v1.3（2026-12-07 · CL-004）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 10 → **13**：新增 `analysis_scan` / `analysis_children` / `analysis_remainder` | 全部只读；`analysis_export` 仍未实现（在规划清单里） |
| 2 | **下钻是工具不是动作**：Core 无「列子项」API，`analysis_children` = 以子目录为新根重扫，**发布新 `scanId`** | 页面只暴露 `analysis_delete` / `reveal_path` |
| 3 | `analysis_remainder` 的 `visiblePaths` 上限 **500**（Core 常量 `ANALYSIS_VISIBLE_ENTRY_LIMIT`），超出直接 `INVALID_INPUT` | 快照只保留 2 份，翻页必须回传 `snapshotId` |
| 4 | `analysis_delete` 一次最多 **500** 条路径，且只接受根的**直接子项** | 超过即拒绝，提示分批 |
| 5 | `size_status=Unavailable` 的条目（无权限）标「无法测量」并只读——Core 也不允许把它作为删除目标 | 防止"看不见的目录被删" |
| 6 | 直接子项计数（`totalEntryCount`）可能小于展示条数（共享占用行） | 副标题同时报两个数，避免用户以为漏项 |
| 7 | 真实删除已验证：`releasedBytes` 精确反映删除量（fixture 4 MiB → 4194304） | delete 无回滚通道，文案必须写「不可恢复」 |

### v1.4（2026-12-07 · CL-005 人必须在环）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 新错误码 **`HUMAN_CONFIRMATION_REQUIRED`**（共 17 个） | 决策/执行来自非页面调用方时返回，带 `howTo` / `callerShould` |
| 2 | **批准审批单需要页面会话 cookie**：`GET /view/{id}` 渲染时签发 `wsys_page`（HttpOnly、SameSite=Strict、绑定 pageId、TTL 30 min） | API token 不是审批凭据：它在 `server.json` 里，本地任意进程可读 |
| 3 | **真实执行必须在页面审批之后**：演练（默认）不需要审批单；真实执行消费一次性票据 | 演练是唯一允许 agent 自主触发的形态 |
| 4 | **L6+ 真实执行额外要求原生确认框**（本进程弹出的 Win32 模态，默认按钮为「否」） | 弹窗在 job 线程内，不阻塞 HTTP；未确认 → job failed + 审计 `execute.refused` |
| 5 | CLI 只剩 `preview`（演练）与 `request`（申请审批并打印页面 URL） | `apply --yes` 已删除：命令行不能替人批准 |
| 6 | 规模上限（默认 50 GiB，`WSYS_MAX_ACTION_BYTES`）**只对破坏性级别**生效 | 238 GB 的卷仍可被"打开/定位" |
| 7 | 演练不得有可观测副作用：`open_path`/`reveal_path` 在演练时只返回文案 | 以前会真的拉起资源管理器 |
| 8 | 自检新增第 13 项：**没有任何执行类 MCP 工具** | 静态拦截 `execute`/`apply`/`mutate` 之类命名，防止悄悄长出执行能力 |

**不变式（可对外承诺）**

1. MCP 工具永远不修改系统 —— 它们只产出页面。
2. 页面上的一次批准只对「这一页 + 这一动作 + 这一条目集合」有效，一次性、有 TTL。
3. 破坏性动作真实执行时，除了页面批准，还要有人在原生确认框上点「是」。
4. 没有审批单的真实执行一律失败，错误码 `APPROVAL_REQUIRED`。

### v1.5（2026-12-07 · CL-006 apps 域）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 13 → **15**：新增 `apps_scan` / `apps_inspect` | 只读 |
| 2 | **信任闸门**：`inventoryComplete=false` 或 `catalogActionable=false` ⇒ 该页所有执行类动作被清除，条目 `readonly` + `meta.blockReason="catalogUntrusted"` | 清单不可信时宁可什么都不给点 |
| 3 | **应用无 `scanId`**：Core 只给 `catalogRevision`，放在 `session.revision`；相关工具回传它 | 与 analysis/large_files 的 `session.scanId` 不同，读取方不可假设 |
| 4 | 动作 `apps_remove_record` 接入（L6）：仅对 `recordState=orphanedRegistration` 的条目可见 | 程序已不在，只剩注册表登记项 |
| 5 | **卸载通道未接入**：`Ready`/`RequiresElevation` 条目为 `readonly` 并给出原因 | 不给"按了会失败"的按钮；L9 外部安装器需要 plan+打字确认，属下一变更 |
| 6 | 所有 POST 端点的畸形请求体现在返回 **400 + `INVALID_INPUT`** | 之前会逃出处理器变成传输层 500 空体 |

### v1.6（2026-12-07 · CL-007 startup 域，两段式 plan→execute）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 15 → **17**：新增 `startup_scan` / `startup_plan` | 只读；计划页进审批 |
| 2 | 引入**第二个执行模型**：`plan_id` 两段式。`startup_plan` 先让 Core 生成计划（TTL **5 分钟**、单槽 pending），页面批准后再 `execute_change(plan_id)` | 与「一次审批直接执行」并存；判断依据是 Core 是否要求 plan |
| 3 | **`scanId` 可能是字符串**：startup 的 `scan_id` 形如 `startup-<ms>-<rev>`，放在 `session.extra.startupScanId`；`session.scanId`（u64）只用于 analysis/large_files | 读取方不能假设 `scanId` 一定是数字 |
| 4 | 计划页**必须**有「已跳过」分区：`prepare_change` 会重扫，`ItemChanged`/`CatalogExpired` 的条目进 `skippedItems` | 否则用户以为全部生效 |
| 5 | 演练**不得**调用 `execute_change`（Core 取走计划即作废） | 演练分支在调用前返回 |
| 6 | `ControlCapability` 是唯一权威：`Toggleable`/`ElevationRequired` → 禁用启用；`RemoveOnly` → 移除；`SystemManaged`/`PolicyManaged`/`ViewOnly` → 只读 | 不自行推断可改性 |
| 7 | 结果判定要求 `verified=true` 才算 `success`；`Changed` 但未验证 → `warn` | 对应「不验证就报成功」教训 |

### v1.7（2026-12-07 · CL-008 settings 域）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 17 → **19**：新增 `settings_scan` / `settings_plan` | 只读；计划页进审批 |
| 2 | **显示名必须由我们提供**：Core 的 `SystemSettingItem` 只有 `settingId` | 标签表 `data/zh-CN.settings.json`（153 条，`include_str!` 内嵌）；未知 id 回退原 id |
| 3 | 计划有 **`target`** 语义：`optimized`（应用优化）/ `default`（还原默认），对应动作 `settings_optimize` / `settings_restore` | 同一 plan 只含一种目标 |
| 4 | **`requiresRestart` 是计划级属性**，计划页在批准前必须警告 | 否则用户以为立即生效 |
| 5 | **`recoveryAvailable=false` 必须在页面警告**「改动后可能无法一键还原」 | 本机实测为 false；不能假装有回滚 |
| 6 | 每项带 `riskLevel`（Standard/Caution/High）与 `restoreAvailable`；`restoreAvailable=false` 的已优化项不给还原按钮 | 没有原始值就不可还原，不能给假按钮 |

### v1.8（2026-12-07 · CL-009 maintenance 域）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 19 → **20**：新增 `maintenance_scan` | 只读 |
| 2 | 引入**第三套执行模型**：**异步 job**。`start_execution` 返回 `SystemMaintenanceJob` + progress sink，无 plan 对象 | runner 必须订阅 sink 并等到 `Finished` 才回报 |
| 3 | job 状态只有 `Queued/Running/Cancelling/Finished`；**成功与否看 `result.status`** | 不要假设 `Completed`/`Failed` 变体存在 |
| 4 | `authorizationPrompt`（≤240 字符）记录"用户批准了什么" | 审计留原因，不只留结果 |
| 5 | 维护任务时长差异极大（5 秒 ~ 900 秒），页面必须显示 `estimatedDurationSeconds` | 否则用户以为卡死 |
| 6 | 三套执行模型并存，判断依据：有 plan 对象（startup/settings）→ 两段式；有 job+sink（maintenance）→ 异步；都没有（cleanup/analysis/large_files/apps）→ 一次审批直接执行 | 契约按 Core 的能力分派，不强行统一 |

### v1.9（2026-12-07 · CL-010 privacy 域）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 20 → **22**：新增 `privacy_scan` / `privacy_plan` | 只读 |
| 2 | **条件的第四步**：计划里 `requiresBrowserClose=true` 时，页面必须多出一个「第一步：关闭浏览器」分区，动作 `privacy_close_browsers` 需**单独审批** | 关闭浏览器会丢未保存表单 → 另一份同意 |
| 3 | 条目显示名 = **数据种类 · 来源**（`PrivacyDataKind` 有 37 个变体，需本地中文映射） | 否则 59 项全叫浏览器名 |
| 4 | `PrivacyExecutionResult` 只有聚合计数（`affected_item_count` / `failed_item_count`），**没有逐条回执** | 结果文案必须如实说明"按来源聚合"，不能假装逐条核对 |
| 5 | 升档不只看字节：记录数 ≥ 2000 同样升到 L8（实测 9,696 条 Cookie 已触发） | 大量小文件同样要双重确认 |

### v1.10（2026-12-07 · CL-011 duplicates 域）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 22 → **24**：新增 `duplicates_scan` / `duplicates_page` | 只读 |
| 2 | **单槽会话**：新扫描顶掉旧会话，旧 `scanId` 立即 `SESSION_EXPIRED`；页面必须带 `session.scanId` | 与 analysis（80 槽）/ large_files（8 槽）都不同 |
| 3 | 首屏最多 **40 组**，`truncated=true` 时必须提示并给出翻页方式 | Core 上限，不可绕过 |
| 4 | **服务端必须给出「建议保留」**（`meta.keepPath` + 每条 `entries[].role/selectable`） | Core 只强制"每组留 1"，留哪份是产品策略 |
| 5 | 保留项与 `Protected` 项在页面上不可勾选；组内可删副本 ≤1 时整组不给删除动作 | 防"整组删到失败"和"删掉原件" |
| 6 | 删除候选必须带 `path + expectedBytes + expectedModifiedAtMs`（来自页面记录，不是新扫描） | Core 用它拒绝过期选择 |

### v1.11（2026-12-07 · CL-012 explorer 视图 + leftovers 能力页，14/14 域）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 24 → **26**：新增 `explorer_scan` / `leftovers_scan` | 只读 |
| 2 | **`explorer` 是视图不是能力**：Core 无独立模块，全部来自 `system_settings` 的 `windows.explorer.*` / `windows.taskbar.*` | 页面必须自我声明"改动走系统优化通道" |
| 3 | **`leftovers` 在 Windows 上是能力缺失页**：必须写清「设计取舍而非故障」+ 至少一条替代路径 | 空列表会被误读为"机器很干净" |
| 4 | 「故意不支持」的功能也要有工具：用户问得到，才解释得清 | 缺工具 ≠ 缺功能，而是缺解释 |

### v1.12（2026-12-07 · CL-014 G1 `inspect` 导航动作）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 新增**导航动作**概念（首个是 `inspect`「查看内容」） | 页面可下钻，但不属于执行动作 |
| 2 | 导航动作**不在 `actions::catalog`**，只登记在 `/api/actions` 的 `nav` 数组里 | 渲染器据此画成链接，不画成审批按钮 |
| 3 | 独立通道 **`POST /api/inspect`**：无审批、无 job、无 ticket | 一个只有"读"的通道不持有任何执行能力 |
| 4 | `/api/execute` 收到导航动作 → **同步 HTTP 400** + `howTo` 指向 `/api/inspect` | 不能让它变成一个稍后才失败的 job（调用方会以为通道没问题） |
| 5 | 下钻目标路径**只取页面记录**，从不取调用方参数 | 伪造请求无法把分析器指向别处 |
| 6 | 只读条目（受保护/无法测量）**不可下钻** | 否则"只读"标记会被绕过 |
| 7 | 下钻产生**新页面**，不携带 `planId` | 导航不继承执行授权 |
| 8 | 契约 §7 新增自检 `nav-actions-not-executable`（14 项） | 双向校验：导航不在执行目录、执行目录不混导航 |

### v1.13（2026-12-07 · CL-015 G2 保留动作自动注入）

| # | 变更 | 说明 |
|---|---|---|
| 1 | `PageBuilder::build()` 新增第 4 步：**保留动作自动注入** | 把「只读不破坏」从"各域自己记得"变成构建期强制 |
| 2 | 不变量 a：条目有 `path` 且路径不是本产品自身 → **自动追加 `reveal_path`** | 定位是唯一不改变系统的快捷操作；缺了它用户只能自己翻目录 |
| 3 | 不变量 b：`readonlyReason` 存在 **或** `meta.blockReason` 存在 → **剥掉所有非 L0 动作**，并置 `selectable=false` | 域里忘了 `action_clear()` 也不会漏出删除按钮 |
| 4 | 剥除保留导航动作（`inspect`）与 L0 动作 | 锁定 ≠ 不可查看；只禁止"改变系统"的动作 |
| 5 | 本产品自身路径**不注入** `reveal_path` | 让用户"定位"我们自己的数据目录没有意义 |

### v1.14（2026-12-07 · CL-016 G3 requireView 的落地取舍）

**原计划**：读 `/api/page/{id}` 就必须有页面会话（cookie）。
**实测否决**：CLI/MCP 读页面**走的是同一条 HTTP 通道**（不是进程内 store），加闸会直接打断
`wsys page_get` 和所有工具的 `--summary`。
**而且它挡不住真正的威胁**：token 持有者本来就能建页面，给"读"多一道 cookie 挡不住本地 token 泄漏。

**改成有意义的闸**：真实执行额外要求页面会话。

| 层 | 要求 | 何时生效 |
|---|---|---|
| L1 协议闸 | 工具层面 `NEED_UI_CONFIRM` | 任何工具调用 |
| L2 决策闸 | 页面 cookie 才能 `/decide` | 需要审批时 |
| **L3 执行闸（新）** | **真实执行除审批票据外，还要求页面会话** | `dryRun=false` |
| L4 原生闸 | L6+ 需 Win32 确认框点击 | L6 及以上 |

| # | 变更 |
|---|---|
| 1 | 新增错误码 **`PAGE_VIEW_REQUIRED`**（与 `HUMAN_CONFIRMATION_REQUIRED` 区分：前者"先打开页面"，后者"须由人决策"） |
| 2 | `POST /api/execute` 且 `dryRun=false` → 校验页面会话，缺失返回 **403** + `howTo: GET /view/{id}` |
| 3 | **演练不需要页面会话**：MCP/CLI 唯一能触发的执行形态保持可用 |
| 4 | 页面读取保持 token 授权（不做 requireView），并在代码注释里写明原因 |
| 5 | 效果：即使 `approvals.json` 票据泄漏，也只有真正打开过的浏览器页面能把它兑现 |

### v1.15（2026-12-07 · CL-017 G10 内容寻址页面 id）

| # | 变更 | 说明 |
|---|---|---|
| 1 | `pageId` 由**内容摘要**决定：`pg_` + blake3(内容)[..16] | 同一份数据 → 同一个链接 |
| 2 | 摘要**只含用户看到的东西**：域/工具/标题/摘要卡/会话句柄/分区与条目的可见属性/动作列表 | 排除 `pageId`、`createdAt`（否则每次扫描都是新 id） |
| 3 | `publish()` 遇到相同摘要 → **复用**，不重复登记顺序 | 否则同一 id 会吃掉两个槽位 |
| 4 | 内容不同 → 新 id，**旧页面保留** | 用户可能还在看旧页面 |
| 5 | 64 位前缀碰撞 → 自动加 `-2`/`-3` 后缀 | 两个不同内容绝不能共用一个链接（会让审批票据对错页面生效） |
| 6 | 页面被挤出 64 个槽位时，**同时清除**绑在它上面的审批与任务 | 之前只清任务，审批会变成孤儿 |

**重要限制（实测发现）**：内容寻址只在数据稳定时才有去重效果。
`volumes_list` 这类带实时指标（可用空间）的工具，每次扫描数值都在变 → 每次都是新页面。
确定性工具（如 `conformance_run`）实测两次完全复用同一个 id。
这不是缺陷，是"内容变了就该是新页面"的直接后果 —— 不能为了"看起来在去重"而把易变字段排出摘要。

### v1.16（2026-12-07 · CL-018 打包安装 T6.4）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 新增 CLI：`mcp-config [--raw]` / `install [--dry-run] [--no-path]` / `uninstall [--yes]` | 安装只是"放一个 exe + 方便调用"，不写注册表、不建服务 |
| 2 | `mcp-config` 用**当前 exe 的真实绝对路径**生成配置 | 抄文档示例路径是安装后最常见的失败 |
| 3 | 服务进程 stdio 全部 `Stdio::null()` | 否则服务持有调用方的输出管道，命令会挂住不返回 |
| 4 | **不**使用 `CREATE_BREAKAWAY_FROM_JOB` | 实测会让调用方挂住，比"服务寿命短"更糟 |
| 5 | 首次冷启动慢、被杀扫描留下 Core 锁 → 写进 `docs/03-交付/INSTALL.md` 已知限制 | 不把环境问题伪装成"已解决" |

### v1.17（2026-12-07 · CL-019 并发服务 + 失败可诊断）

**根因（本轮实测确定）**：页面服务此前**串行处理请求**（`for request in incoming_requests()`）。
一个长扫描（读上百万文件、几十秒）会把后续所有请求堵在队列里，
客户端等到 600 秒超时 —— 表现是「服务活着、`server.json` 在、就是不回话」。
这也解释了 CL-018 里那个无法复现的 613 秒：它是一次被中断扫描留下的长请求堵住了循环。

| # | 变更 | 说明 |
|---|---|---|
| 1 | 每个请求一个线程（`thread::spawn`） | 共享状态都在 `store` 的 Mutex 里，天然可并发 |
| 2 | 实测：长扫描期间 `/status` **0.145 s**、`volumes_list` **0.07 s** 正常返回 | 修复前为 600 s+ |
| 3 | `bind` 失败写 `server-error.txt`，客户端轮询时**读到即返回** | 端口全占时 **4.0 s** 给出 `os error 10048` 与排障指引，而不是干等 |
| 4 | 超时报错带 `howTo`（查 7711-7730 占用 / 手动 `wsys serve` 看完整输出） | 错误必须能指导下一步 |

### v1.18（2026-12-07 · CL-020 maintenance 收口：状态 + 取消）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 26 → **27**：新增 `maintenance_status` | 用 `runtime_state()` 展示运行中/已结束任务 |
| 2 | 新动作 **`maintenance_cancel`**（L3，`steps=[approval, execute]`，`kinds=[reversible, approval_required]`） | 取消是低风险但非"无痕"操作 |
| 3 | 取消文案必须写明「已经完成的部分不会回滚」 | L3 叫"可逆修改"，但取消维护并不是真的回滚——不能靠级别名糊过去 |
| 4 | 只有 `cancelable && !Finished` 的任务带取消动作，其余 `readonly` | 不给点了没用的按钮 |

### v1.19（2026-12-07 · CL-021 导出域 + 可重复动作）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 27 → **28**：`export_plan`（导出确认页） | 只读；导出本身是 action |
| 2 | 新动作 **`export_report`**（L3，`steps=[approval, execute]`） | 写文件也是修改：新增文件、可能覆盖同名 |
| 3 | 导出源只取**页面存储里的页面**（`meta.sourcePageId`） | 调用方不能塞一份"看起来像结果"的假数据 |
| 4 | **引入"可重复动作"概念**：`export_report` / `reveal_path` / `open_path` 跳过 `not_already_done` 预检 | 之前第二次导出会被"已执行成功，无需重复执行"挡住 —— 那规则只适用于不可重复的动作 |
| 5 | 行数按**来源页面**计算，不数文件物理行 | HTML 的"行"没有意义（首版显示"已导出 0 行"） |
| 6 | CSV 字段含逗号/引号/换行时加引号并翻倍内部引号 | 否则表格错列 |

### v1.20（2026-12-07 · CL-022 apps 卸载通道）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 28 → **30**：`apps_uninstall_scan` / `apps_uninstall_plan` | 只读；**单槽会话**（新扫描顶掉旧的） |
| 2 | 新动作 `apps_uninstall`（**L9**，`steps=approval>type_confirm>double_confirm>elevate>backup>execute`）、`apps_close`（L4） | 卸载不可逆；关闭进程会丢未保存内容 |
| 3 | 本域 Core 要求**扫描结果常驻内存**：`prepare_batch_from_catalog(selections, &scan)` 才有计划，`close_applications_from_catalog(&mut scan)` 又要可变借用 | 我们自己维护单槽会话，语义与 Core 其它域一致 |
| 4 | **执行器的提权判据从 `requires.elevate` 改为 `needs_admin`** | `requires.elevate` 是给用户看的（L9/L10 自动带）；真要本进程提权的只有"自己写 HKLM/改服务"。卸载交给官方安装器，它自己弹 UAC |
| 5 | 演练时用 `previewed_*` 计数，不用 `affected_*` | 后者演练时为 0，会显示"0 个应用" |
| 6 | `ProtectedApplication` / `ViewOnly` / `RequiresElevation` 一律不给卸载动作，只给原因 | 不给点了没用的按钮 |

### v1.21（2026-12-07 · CL-023 工具到 32：privacy_details + page_close）

| # | 变更 | 说明 |
|---|---|---|
| 1 | 工具 30 → **32**（达成目标）：`privacy_details`、`page_close` | |
| 2 | `privacy_details`：调 `PrivacyService::details`，只读翻页 | 清除前最该做的事是"看清里面是什么"；Core 扫描只给聚合计数，明细另走通道 |
| 3 | 明细条目 id 用 **`offset`+序号**，不用 label | label 会重复（同一 URL 访问多次），而页面要求 item id 唯一，重复会让整页构建失败 |
| 4 | 明细页明确标注内容属私密数据、只在本页显示、不写日志 | |
| 5 | `page_close`：关页面、回收 64 槽，同时失效绑定其上的审批与任务 | 关闭顺序：pages → page_order → approvals → jobs（反过来会留下"页面没了审批还在"的中间态） |
| 6 | `page_close` 是 **tool 而非 action** | 页面是我们自己的内存缓存，不是用户数据；关闭它不修改系统，为此拉审批是形式主义 |
