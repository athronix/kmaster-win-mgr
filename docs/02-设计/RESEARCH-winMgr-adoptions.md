# winMgr 规范参考与差距分析（CL-002）

> 输入：`D:\Users\towyq\Documents\Projects\winMgr-mcp-server`（只读参考，51 篇文档 + 实现代码）
> 输出：本产品的**采纳清单**（本轮已落地）、**延后清单**、**明确不采纳清单**（含理由）
> 日期：2026-12-07

---

## 0. 先说结论

winMgr 与本产品是同一架构家族的两个独立实现（一份 Python + 一页 HTML，一份 Rust + MangoDisk Core）。
它的价值不在代码，在**踩过的坑已经写成规范**。本轮读完 8 篇核心文档 + 3 个关键源文件后，
发现 **6 处真实缺陷**（3 处安全类），已全部修掉并加测试；另有 9 项能力差距进入 backlog。

```
读文档 → 对差异 → 修缺陷 → 记 backlog
```

### 0.1 阅读清单（本轮）

| 文档 | 价值 | 关键结论 |
|---|---|---|
| `02-技术设计/单例服务与母脚本.md` | ★★★★★ | 单例复用 + PID 自愈 + 原子写状态文件；**CREATE_NO_WINDOW 会被父进程带走** |
| `05-规范要求/破坏性操作闸门规范.md` | ★★★★★ | 协议层单一闸门 + `need_ui_confirm` + `caller_should`（阻止 AI 反复重试） |
| `02-技术设计/权限与审批设计.md` | ★★★★☆ | 三层防线；审批状态必须落盘（跨提权进程）；提权侧二次校验 |
| `05-规范要求/15-破坏性操作教训总结.md` | ★★★★★ | 五条硬规则；**工具删掉自己**（故障 1）；不验证就报成功（14 处） |
| `05-规范要求/统一结果反馈规范.md` | ★★★★★ | 数据契约 + 9 步链路 + 11 级矩阵 + 12 项合规检查 |
| `05-规范要求/18-查看动作规范.md` | ★★★★☆ | `__view` / `__open` / `__open_finder` 三保留动作；可明文判定三关 |
| `02-技术设计/结果页面三层目录规范.md` | ★★★★☆ | 三层 `<details>`，框架推断 + 域可覆盖 |
| `02-技术设计/MCP接口设计.md` | ★★★☆☆ | scan / execute 分离；三个保留动作自动注入 |
| `src/lib/ux.py` `action_framework.py` `server.py` | ★★★★★ | **权威实现**：`RISK_LEVELS`、`controls_for`、`RESULT_KINDS`、`classify` |

### 0.2 两个「文档 vs 代码」冲突（以代码为准）

| 冲突 | 文档说法 | 代码实际 | 采信 |
|---|---|---|---|
| 11 级风险表 | `风险分级规范.md` §一：L5=移入回收站、L8=输入确认、L9=软件卸载、L10=输入「确认关闭」 | `action_framework.RISK_LEVELS`：L5=归档、L6=删除到回收站、L7/L8 双重确认、L9=`确认`、L10=`删除`、L2..L10 全部 backup=True | **代码**（`RISK_LEVELS` 才是渲染与审批的真实输入） |
| 规模升档阈值 | `统一结果反馈规范.md` §3.2：200 MB / 2000 文件 | `ux.py`：`PURGE_SMALL_MB = 500`、`PURGE_SMALL_FILES = 5000` | **两者都记下**；我们取更严的 200/2000（提前升档 = 更保守） |

> 教训：参考产品的规范文档会滞后于代码。**跨项目抄规范时，必须找到它对应的代码常量**。

---

## 1. 本轮修掉的 6 处缺陷（安全类 3 处）

### D1 · 风险控制表与权威实现不一致（安全）

我们原来的 `controls_for` 表：

| 级别 | 我们（旧） | 参考实现 | 后果 |
|---|---|---|---|
| L2 备份后标记 | dialog=F, backup=F | **dialog=T, backup=T** | 备份类操作不确认、不备份 |
| L6 | double=T, backup=按动作 | **double=F, backup=T** | 过度二次确认，用户体验摩擦 |
| L5 | backup=按动作 | **backup=T** | 归档类没有回滚路径 |

**修复**：`actions/controls.rs` 重写为对齐表，并新增 `kinds`（8 类风控词汇）与
`icon_hints`（🔒♻⏱）。测试 `requires_table_matches_reference_product`、
`risk_control_kinds_use_the_shared_vocabulary`。

**保留的偏差（有理由）**：`elevate` 由**动作**决定而非级别。
参考表按「这类级别通常需要管理员」硬编码；我们的数据是「这个动作在这个目标上是否需要管理员」，
由 MangoDisk Core 精确判定。若按参考表把 L7 一律设为需提权，普通用户缓存清理会变成必须管理员操作。
参考自己的硬规则 §4.1「**绝不从 risk 推导 need_admin**」是更强的约束，我们服从它。

### D2 · 结果类别词汇与渲染器不一致（功能）

渲染页 `STATUS_META` 只认 `success | warn | fail | error`（✓ ⚠ ✗ ☠）；
我们的 runner 曾经会产出 `partial` / `failed` / `skipped`，落到页面上是**空白状态**。

**修复**：`runners.rs` 统一四类；部分文件被跳过 = `warn`（动作完成但有副作用），
全部被跳过 = `fail`。并补 `via` 字段（`core:CleanupService/Delete` / `shell:explorer`），
对应参考规范 ⑨ 结果反馈五要素 `id / ok / msg / backup / via`。

### D3 · 清理可能删掉自己的状态目录（安全）

参考产品的真实事故（教训 故障 1）：

```
清空 %TEMP% → 把 %TEMP%\diskclean_result.json 和 handler .py 一起删了
→ 之后所有提权动作报「找不到结果文件」
```

我们同构：状态目录 `%LOCALAPPDATA%\win-systemmgr-mcp` 里放着
`approvals.json`（审批单）/ `audit.jsonl`（审计）/ `server.json`（服务发现）。
若某条规则（例如「用户临时文件」「应用缓存」）扫到它，清理会摧毁审批能力。

**修复**（两道）：
1. 扫描期：`cleanup_scan` 恒定把 `protected_roots()`（状态目录 + 可执行文件目录）作为
   `ScanExclusionOptions` 传给 Core；
2. 执行前：条目若命中 `paths::is_self_path()` → 打「受保护」标签、清空动作、标
   `meta.blockReason = selfProtected`，`prechecks` 直接拒绝。

测试 `own_state_directory_is_protected_from_cleanup`。

### D4 · 破坏性动作缺少协议层闸门（安全 / 前瞻）

参考实现在 `registry.call` 单一入口拦截，返回 `need_ui_confirm` + `how_to` + `caller_should`。
我们当前 7 个工具全是只读，所以「没有可拦的东西」——但 T5 阶段一旦加入
`startup_disable` / `apps_uninstall` 这类工具，就会重演这个问题。

**修复**（前置投入）：
- `error::ErrorCode::NeedUiConfirm`，`to_json()` 带 `blocked: true` / `howTo` / `callerShould`；
- `ToolSpec.destructive` + `ToolSpec.page_tool`；
- `domains::gate()` 在 `dispatch()` 里强制检查：`destructive && dryRun == false` → 拒绝并指向扫描工具。

这样「每个二级功能一个 mcp-tool」（需求 2）与「AI 永不执行」（需求 3）可以同时成立：
工具存在、可预览，但**执行权只在页面**。

### D5 · 单例服务只校验 pid（健壮性）

参考实现是 **pid 存活 + `GET /status` 探活**；我们原来只 `OpenProcess` 判活。
pid 会被复用，崩溃重启后陈旧 `server.json` 可能指向一个无关进程。

**修复**：`live_server()` 在读文件后**必须 ping `/status`**；新增 `GET /status`
（public，只暴露 pid/port/页面数/uptime，不暴露 token 与页面 id）。
`client.rs` 与 `http.rs` 同步。

### D6 · 失败声明不严谨（质量）

参考规则 3：宣称成功前必须验证；规则 4：外部命令返回码不可靠。
我们的映射原来只看 `failed_item_count == 0`。现在区分三态（全成功 / 部分跳过 / 全失败），
并把 `Core` 的 `bytes_expected`（演练）与 `released_bytes`（实际）分开显示 —— 演练不再报「将删除 0 B」。

---

## 2. 能力差距 backlog（按优先级）

| # | 差距 | 参考实现做法 | 我们的计划 | 优先级 |
|---|---|---|---|---|
| G1 | **查看动作 `inspect`** | `__view`（L0）按目标类型给属性表 + 文本预览；`SHLoadIndirectString` 解 MUI；PE 版本/签名 | 新增动作 `inspect`（L0）+ 端点 `POST /api/inspect`，返回 `props[]` + 可选 `preview{text,encoding,truncated}`；目录统计限时 3 s | **P0** |
| G2 | **三个保留动作自动注入** | `__view` / `__open` / `__open_finder` 由框架注入所有条目 | 把 `open_path` / `reveal_path` 改为 `PageBuilder` 自动注入（有 `path` 即注入），域不再手写 | **P0** |
| G3 | **`require_view` 门槛** | 条目可声明必须先「查看」才解锁执行按钮 | `Item.requireView`：L8+ 或不可逆删除类默认 true；页面据此禁用执行按钮直到查看过 | P1 |
| G4 | **合规自检工具** | `test/tools/check_conformance.py` 对 17 域 12 项检查 | `wsys conformance`：跑全部只读工具，校验 tier 合法 / id 唯一 / 动作引用完整 / 每条有 impact / dryRun 默认，输出表格 | **P0** |
| G5 | **四级结果 + `EXPECTED_FAIL` 词表** | 关键字表区分「可预期失败」与「异常」 | 词表移植到 `runners`，用于 `fail` vs `error` 判定 | P1 |
| G6 | **批量执行策略** | 打字确认只做一次；单项失败不中断；并行锁按 `parallelGroup` | 已有 `parallelGroup` 与 `steps`；需补「L9/L10 批量只打一次字」的服务端实现 | P1 |
| G7 | **提权 worker 二次校验** | `ShellExecuteW(runas)` 子进程读 `req.json` 后**再 check 一次审批** | 我们当前直接拒绝非提权执行。若引入提权 helper（MangoDisk 已有 privileged 服务），必须同样二次校验 | P2 |
| G8 | **图标体系** | 🔒 需备份 / ♻ 可恢复 / ⏱ 耗时 / 📁 可定位 | 服务端已产出前三个（`iconHints`）；📁 由条目 `path` 在前端推导 | 已部分落地 |
| G9 | **`no_batch`** | 某些分区禁止批量（危险区） | `Section.noBatch`，页面隐藏全选 | P2 |

---

## 3. 明确不采纳（附理由）

| # | 参考做法 | 为什么不采纳 |
|---|---|---|
| N1 | 回收站优先（`SHFileOperationW + FOF_ALLOWUNDO`），L6 = 删除到回收站 | MangoDisk Core 没有回收站通道，删除即永久。**不许把 L6 命名为「删除到回收站」**——那会误导用户。我们 L6 叫「删除配置/登记项」，且控件形状沿用（一次确认 + 备份）。真做回收站要另立能力，不在本次范围 |
| N2 | `dryRun=false` 直接拒绝（连工具都没有） | 我们要求「每个二级功能都有独立 mcp-tool」（用户需求 2）。采用**闸门**而非**缺失工具**：工具在、能预览、执行权在页面 |
| N3 | 母脚本 16 种 `action` 类型 + 名字翻译表 | 我们是强类型 `actions::catalog` + `runners` 分派，没有字符串翻译层。参考的翻译表是为了兼容旧页面格式，我们没有历史包袱 |
| N4 | 页面模板进程启动时读入内存（改 HTML 要重启） | 我们 `include_str!` 编译期内嵌，改 HTML 必须**重新编译**。更严格，不存在「改了没生效」 |
| N5 | 审批 TTL 5 分钟 | 我们 10 分钟：页面可能被用户放着思考，5 分钟太容易过期且过期后要重新扫描（扫描 35–60 s）。10 分钟 + 一次性消费 + 三元绑定已经足够 |
| N6 | `gate.check()` 执行前 + `gate.consume()` 执行后 | 我们 `consume_approval()` **在派发前**原子消费，杜绝 check→consume 之间的重放窗口 |

---

## 4. 结构对照表（两套框架的同构关系）

| 概念 | winMgr | 本产品 | 状态 |
|---|---|---|---|
| 结果结构 | `normalize_result_json` → `{title,subtitle,summary,sections,actions}` | `PageBuilder::build()` → `page-json/v1` | ✅ 同构（我们字段更严，含 schema/pageId/meta） |
| 级别定义 | `RISK_LEVELS`（6 元组） | `controls::requires_for` | ✅ 已对齐 |
| 动作→级别 | `ACTION_LEVEL` + `_level_for` | `catalog::ActionDef.level` + `Level::escalate` | ✅ 同构 |
| 风控流程 | `controls_for()` → `kinds/steps/icon_hints` | `Requires{kinds,steps,icon_hints}` | ✅ 本轮补齐 |
| 结果四类 | `RESULT_KINDS` + `classify()` | `ActionItemResult.kind` | ✅ 本轮对齐（未移植 `classify` 词表，见 G5） |
| 三层目录 | `fill_dims()` + `renderDim()` | `page::dims::fill()` + 渲染页 | ✅ 同构 |
| 单一执行入口 | `ACTION_RUNNERS[type]` | `actions::execute` → `runners::run` | ✅ 同构（我们有审批单强绑定） |
| 协议闸门 | `registry.call` | `domains::gate` | ✅ 本轮补齐 |
| 单例服务 | `ux_server.json` + ping | `server.json` + `/status` ping | ✅ 本轮补齐 |
| 审批门 | `gate.request/check/consume` | `store::create_approval/decide/consume_approval` | ✅ 同构（消费时机更早） |
| 页面注册 | `POST /api/register`（内容寻址 md5） | `POST /api/tool` → `store::publish` | ⚠️ 未做内容寻址（同一扫描生成两个页面）→ 见 G10 |
| 查看动作 | `__view` 三态呈现 | 无 | ❌ G1 |
| 合规自检 | `check_conformance.py` | 无 | ❌ G4 |

补 G10：页面 id 采用内容寻址（`blake3(canonical_json)[..8]`），同一结果重复生成只占一个槽位；
当前是自增 `pg_<8hex>`，64 槽容易被重复扫描挤满。

---

## 5. 本轮验收

| 项 | 命令 | 结果 |
|---|---|---|
| 编译 | `cargo build -p wsys` | ✅ |
| 单测 | `cargo test -p wsys` | ✅ 16 |
| 契约 | 同上（`tests/contracts.rs`） | ✅ 17（新增 5 条） |
| 静态检查 | `cargo clippy --all-targets -- -D warnings` | ✅ |
| 真机 | `wsys status` / `curl /status` / 清理扫描仍出 78 项 | 待本轮复测 |

## 6. 下一步（CL-003 建议）

按 G4 → G1 → G2 → G3 → G10 顺序：先把**自检**做出来（它保护后面每一次改动），
再做**查看动作**（用户批准前最重要的一块信息），再统一注入保留动作，最后补 `requireView` 与内容寻址。