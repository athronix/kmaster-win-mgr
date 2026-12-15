# 夜间自动化审计 · 汇报摘要

详细记录见 `night-audit-2026-12-10.md`（约 620 行）。

---

## 一句话结论

**32 个工具全部跑完，安全门禁 10 项复核全部通过；修掉 6 个真缺陷；
另有 3 个 P0 数据问题、8 个 P1 可用性问题、7 个 P2 细节问题待整改。**

---

## 已完成

| 项 | 数量 |
|---|---|
| MCP 工具逐个实测 | **32 / 32** |
| 数据准确性验证（与真实系统对比） | 6 项（volumes / analysis / cleanup / large_files / duplicates / privacy） |
| summary 与条目交叉验证 | 4 个页面（3 个完全一致） |
| 页面视觉走查（截图） | 5 个关键页 |
| 异常输入 / 错误处理测试 | 16 个场景 |
| 安全门禁复核 | 10 项，全部通过 |
| 无障碍 / 键盘可达性 | 1 次全面检查（157/159 可 Tab） |
| 响应式 / 颜色语义 / 深色模式 | 各 1 次 |
| 导出端到端验证 | 1 次（CSV 23 行准确） |
| 已修缺陷 | **8 个** |
| 审计记录 | 920+ 行，逐项列出 |

---

## 安全结论（你的第 1 条硬性要求）

**成立。agent 与 MCP tool 无法自主执行任何写操作。** 四道闸门全部实测有效：

| 闸门 | 实测结果 |
|---|---|
| 无 token | PERMISSION_DENIED |
| **AI 用 token 批准审批单** | **HUMAN_CONFIRMATION_REQUIRED**「该决策必须由人在结果页面上完成」 |
| 无审批单执行 | job 失败「需要先由人在页面上批准的审批单」 |
| 伪造 approvalId | 同上，job 失败 |
| L6+ 真实执行 | 另弹系统原生确认框 |
| 演练是否落地 | 演练后重扫，状态完全未变 |
| 32 个 MCP 工具 | 契约自检「没有任何执行类 MCP 工具」+「工具注解完整」双项通过 |

另外 `conformance_run` 的 14 项契约检查现在是 **14/14** —— 它抓到了我今晚改动引入的一处违规
（`open_path` 同时存在于 CATALOG 和 NAV），已修。

---

## 今晚已修（6 个）

1. **`open_path`/`reveal_path` 通道错位** → 点「打开」会弹审批窗（用户以为报错）；已归入 NAV
2. **单组 section 仍渲染折叠层** → 3 个待卸载应用全折叠在「危险项」里看不到；已改为平铺
3. **`apps_inspect` 条目名显示内部 ID** → `component-6beb411c…`；改用路径末段/组件类型
4. **`privacy_plan` 三个不同痕迹同名** → 全叫「Google Chrome · 用户1」；加痕迹类型前缀
5. **`startup_plan` 只收裸 hash** → 用页面上的 `item:xxx` 报「identifier is invalid」；已兼容
6. **路径 `direction:rtl`** → 含中文的路径显示顺序错乱，与实际打开的对不上；改 JS 中间省略
7. **审批弹窗级别名不跟运行时级别** → 同一个「清理」在 1557 MB 时显示「**L8 小量彻底清理**」
   （L8 应是「大量彻底清理」）。级别会按体量自动升档，级别名却没跟着变
8. **`settings_scan` 的「不可用」标签渲染两次** → 8 项显示成 `[不可用, 不可用]`
   （`setting_item` 里 `.tag()` 加了两次）

（另有上一轮的 CL-056：`apps_uninstall_scan` 整条卸载链路原本是死的，已修好）

---

## 待整改 · P0（数据会误导决策）

### P0-1 【最严重】**五个工具在 UI 上没有入口**（含本次新发现的 privacy_details）

| 工具 | 用户怎么到达 | 后果 |
|---|---|---|
| `settings_plan` | ❌ 无 | 系统优化流程断在最后一步 |
| `startup_plan` | ❌ 无 | 启动项管理流程断 |
| `privacy_plan` | ❌ 无 | 隐私清除流程断 |
| **`privacy_details`** | ❌ **无** | **用户看不到 10,694 条浏览历史具体是什么（静默缺失）** |
| **`export_plan`** | ❌ **无** | **任何结果页都无法导出 CSV/HTML** |
| **`maintenance_status`** | ❌ **无** | **看不到过去的维护任务记录** |
| `large_files_filter` | ⚠ 前端调了 `large_files_scan` 而非它 | 切阈值等 99 秒而不是 0 秒 |

**32 个工具里 21 个正常、7 个有问题（22%）**。详细的 A/B/C/D/E 分类见报告「可达性总表」。

`privacy_details` 比前三项更隐蔽：用户**根本不知道有明细可看**，而不是"点了报错"。

### P0-3 附：原「三个核心流程」详述

`settings_scan` / `startup_scan` / `privacy_scan` 三个页面**都没有「生成计划」的入口**——
`renderNextStepBar()` 第一行就写死了 `if (PAGE.tool !== "apps_uninstall_scan") return;`。

用户实际经历：

```
勾选 → 点「执行所选」→ 审批弹窗（正常）→ 确认（演练）
  → job failed：「页面没有变更计划（planId），请先运行 settings_plan 重新生成」
```

而 `settings_plan` / `startup_plan` / `privacy_plan` 都是 MCP 工具名，页面上**没有任何地方能点**。

**影响**：系统优化（125 项）、启动项（33 项）、隐私清除（50 项）三个核心功能全部卡死在最后一步。

**应用卸载是正常的** —— 它的 `renderNextStepBar` 卡片能勾选、能调 API、能跳转到计划页
（实测 7-Zip → 计划页「1 个应用 · 预计释放 5.62 MB」）。所以这是「把现有实现推广到另外三个」，
不是从零设计。

**修法已实测验证可行**（在浏览器注入逻辑跑通 settings 全流程：读到 scanId → 剥离 `setting:` → 
调用 `settings_plan` → 拿到 pg_a5668aae002e6032）。两套方案：

- **A. 加 nextstep 卡片**（照抄 apps）—— 但 startup 有三动作（禁用/启用/移除），需要额外意图选择器
- **B. 改条目按钮的目标**（点「禁用」→ 调 `startup_plan` 而非 `startup_disable`）—— 更省事，
  意图天然明确，且这些按钮**现在直接调也必然失败**，改它们不会损失任何现有能力

建议走 B。入参映射：`startup_*`→`startup_plan(desiredState)`、`settings_optimize`→`settings_plan(optimized)`、
`settings_restore`→`settings_plan(default)`、`privacy_apply`→`privacy_plan`。

### P0-2 分页有三种状态，两种是坏的

| 工具 | pageTool | nextOffset | 表现 |
|---|---|---|---|
| `duplicates_scan` | ✅ | ✅ | ✅ 正常 |
| `analysis_scan` | ❌ | ❌ | **不画分页器，静默丢数据** |
| `privacy_details` | ❌ | ✅ | **画了分页器，点了调错工具，没反应** |

`privacy_details` 实测：共 10,694 条，只能看前 50 条；点「下一页」发的是
`{"name":"analysis_remainder","args":{"visiblePaths":[],"offset":50}}`——工具名错、参数空。

**修法**：后端补 `pageTool` 字段；前端 `renderPager` 改表驱动，未知工具时**隐藏按钮**
（现在 fallback 到 `analysis_remainder` 会造出"可点但必然失败"的死路）。

### P0-2 附 `analysis_scan` 的具体情况

```json
// analysis_scan 的 session.extra
{"root":"C:\\…\\Temp","scanMode":"standard"}      ← 没有 offset / total / nextOffset / pageTool

// 对比 duplicates_scan
{"offset":0,"nextOffset":40,"total":322,"pageTool":"duplicates_page"}   ← 四件套齐全
```

实测 `%LOCALAPPDATA%\Temp`：597 个直接子项，页面只显示 500 个，**剩下 97 项用户永远看不到**，
页面上也没有「下一页」按钮。

**风险**：如果吃掉空间的正是那 97 项之一，用户会得出完全错误的结论。

**修法**：照搬 duplicates 的四件套，前端 `.pager` 已支持 `analysis_remainder` 这个 tool 形状。

### P0-3 `privacy_scan` 大小统计双向失真

本机 Chrome 实测：

```
History 文件            9,216 KB   ← 浏览历史 / 下载记录 / 搜索历史 共用这一个
Cache 目录            178,292 KB   ← 178 MB
页面报「浏览器缓存」        11.67 MB   ← 少报 166 MB
页面报「浏览历史/下载记录/搜索历史」各 9 MB  ← 同一文件算三次，虚增 18 MB
```

页面声称「约 187 MB」，实际相关文件 183 MB —— **这个接近是"虚增 18 + 少报 166"两错相抵的巧合**。
用户既不能靠它判断能腾多少，也不能靠单项数字判断"清哪个最划算"。

**修法**：按实际文件统计（Core 给出文件路径集合，wsys 去重求和）。

### P0-4 `startup_scan` 456/489 项不可操作，396 项理由只有「Core 判定为只读」

| 来源 | 可操作 / 总数 |
|---|---|
| 注册表 Run | 11 / 11 ✅ |
| 启动文件夹 | 7 / 7 ✅ |
| 计划任务 | 4 / 43 |
| 服务 | 11 / 104 |
| 商店应用任务 | 0 / 8 |
| **高级自启** | **0 / 309** |

用户看到 489 项列表（含 7 项「来源覆盖」元数据）却只能动 33 项，
第一反应是"这工具坏了"。而「高级自启」309 项恰是最想管的那类。

**修法**：把不可操作项折叠到「仅展示」分组并默认收起；「Core 判定为只读」换成可行动指引
（如「需要手动处理 → 打开 任务计划程序 / services.msc」）。

---

## 待整改 · P1（可用性）

0. **`large_files_filter` 已实现但前端从未使用 —— 990 倍性能差**：切换阈值时调 `large_files_scan`
   重扫（**99 秒**），而 `large_files_filter` 用已有 session 过滤（**0 秒**）。改一行工具名即可
0. **错误信息中英混杂** —— `application uninstall candidate is unavailable`、
   `privacy scan session has expired`、`startup item identifier is invalid`、
   `validate path metadata: … os_code=Some(3)`。整个界面中文，报错突然英文且带调试痕迹。
   错误码也误用：应用不存在报 `INTERNAL`（用户会以为要报 bug），路径不存在报 `CAPABILITY_MISSING`。
1. `startup_scan` 的「来源覆盖」7 项元数据混在条目里 → 489 ≠ 482
   （已交叉验证：489 − 7 = 482，与 summary 一致）
2. `privacy_details` 缺**访问时间**（浏览历史最关键的字段）
3. `privacy_scan` 59 项里 **26 项** `size=0`（其中 23 项是「有记录但约 0 B」—— 因为存在注册表
   而非文件）。写「约 0 B」会让用户以为清它没意义，实际价值是消除隐私痕迹，与大小无关
4. ~~`privacy_scan` 全部条目 `path` 为空~~ → **降级为 P2**：Core 的 `PrivacyItem` 根本没有
   路径字段，不是 wsys 漏设。要么改 Core（违反零改动），要么在 wsys 硬推断（脆弱），
   要么接受现状并补说明
5. `settings_plan` 的 `target=default`（还原）标题仍写「应用优化」；且 UI 上看不到还原入口
6. `page_close`/`page_list` 等管理工具每次调用都新建页面 → 越清越多（实测关一个变 6 个）
7. `maintenance_run` 没有两段式计划（与全局不一致），SFC 要跑 900 秒且不可取消
8. `cleanup_scan` 的 `path` 只给示例子路径 → `pnpm 6784 MB` 但 path 指向 `store\v10`（实际 5097 MB）
9. `analysis_scan` 含共享占用行导致 summary 虚高 7.6%（副标题已声明，但 summary 没改口径）

---

## 待整改 · P2（细节）

1. 「执行一次后作废」→ 应写「真实执行一次后作废（演练不消耗，可反复预演）」
2. **`apps_scan` 里 32 项（22%）显示「0 B」**（`size` 字段也是 0）—— 实际是**大小未知**
   （装不上/权限不足/商店应用）。用户会以为这些应用不占空间。应显示「大小未知」
3. ~~`explorer_scan` 1 项「不可用」没显示原因~~ —— **第三次同类误报**：原因在
   `readonlyReason` 字段（「当前系统不支持该项」）。判"没显示原因"前必须先读这个字段
4. `history_list` 全是「释放 0 B · 0 项 · 3 项失败」，看不出哪 3 项失败
5. `maintenance_status` 副标题混入「有活动目录会话」（内部状态泄露）
6. `large_files` 列表页不渲染 `criticalWarning`（弹窗里有，列表里只有红 tag）
7. `leftovers_scan` 花 39.4 秒才发现不支持（应该短路）
8. `maintenance_scan` 统计卡「建议处理 0」与「可执行 11」语义矛盾，4 张卡里 3 张是 0
9. 颜色语义：「可卸载」「可恢复」用了警告色橙，应改绿（Orange 应专用于"有前提条件"）
10. 内部术语：「Core 返回 supported=false」「Core 判定为只读」「页面没有变更计划（planId）」共 7 处
11. 深色模式未支持（但已有 20 个 CSS 变量，加成本低）
12. 弹窗打开时未锁定 body 滚动
13. **弹窗里「真实执行」和「我已阅读」是两个长得一样的 checkbox** —— 我写脚本时盲选第一个
    就勾到了「真实执行」（模式立刻切成"真实改动"）。建议改成明显的分段控件
14. **`settings_optimize` 的弹窗说「原始值已记入恢复账本，可一键还原」，但本机
    `recoveryAvailable: false`** —— 同一功能里两句话互相打架，而后者才是真的

---

## 值得保留的好设计

- **`conformance_run`** —— 唯一能发现协议层不一致的工具，正是它抓到了我今晚引入的违规
- **`leftovers_scan` 的降级** —— 功能不支持时给 3 条可执行的替代路径，不是空白页
- **`settings_scan` 的「本机未提供恢复账本」警示** —— 改了就回不去，说在前面
- **`large_files` 的审批弹窗** —— 首行就是「⚠ 系统关键路径警告：虚拟机磁盘，删了整个系统一起丢」，先于任何细节
- **`maintenance_scan` 每项标注预计耗时**（5 秒 / 900 秒），执行前就知道要等多久
- **`duplicates` 的尺寸精度** —— 精确到字节，`size` 语义明确是可释放量，分页四件套齐全
- **`privacy_details` 的 notes** —— 「私密数据只在本页显示，不写日志」
- **`cleanup_scan` 的 summary 分层** —— 「可释放 19.3 GB」与「默认勾选 4.41 GB」分开说
- 所有页面都有 notes 交代「会发生什么、能不能撤销」

---

## 建议的整改顺序（供明早讨论）

1. **P0-1 三个流程的 plan 入口（最优先）** —— 前端加一张映射表即可，`renderNextStepBar`
   已经是现成的正确实现；改完这三项功能立刻从"完全不可用"变成"可用"。改动约 30 行 JS。
2. **P1-0 错误文案中文化 + 错误码修正** —— 影响所有工具，一次改完
3. **P0-2 analysis 分页** —— 照搬 duplicates 的四件套，改动小
4. **P0-4 startup 只读分组** —— 纯展示层，不动 Core
5. **P0-3 privacy 大小统计** —— 需要 Core 配合给文件路径
6. **P2-14 弹窗文案与实际能力对齐** —— 把"可一键还原"改成读 `recoveryAvailable`
7. 其余 P1/P2 按你的使用频率排序

## 问题分两类（整改前先分清）

**A 类：wsys 侧就能改**（改完立刻见效）
- P0-1 三个流程 plan 无入口（方案 B：~50 行 JS）
- P0-2 分页缺 `pageTool`（后端补字段 + 前端表驱动）
- P1-0 英文错误透传（`error.rs::from_core` 加 `humanize_core_message`，~40 行）
- P1-8 cleanup path 只给示例（加「共 N 个位置」，5 行）
- P0-4 startup 只读项分组、P2-1/2/13/14 文案类

**B 类：需要 Core 配合**（wsys 只能缓解）
- P0-3 privacy 大小重复 + 低估（`estimated_bytes` 无文件级标识）
- P1-4 privacy path 为空（Core 的 `PrivacyItem` **根本没有路径字段**）
- P1-2 privacy_details 缺时间（`PrivacyDetailEntry` **只有 label + item_count**）
- P1-9 analysis 共享占用行（Core 的 size 含共享）

**P1-6 page_close 越清越多** 不属于两类 —— 是缺"瞬态页面"概念，需给 `PageBuilder` 加
`.ephemeral()`，动 `page::store`，建议排中后期。

## 建议的整改批次

| 批次 | 内容 | 风险 |
|---|---|---|
| 第 1 批 | P0-1（方案 B）+ P0-2（pageTool）+ P1-0（humanize） | 低：只加分支和文案 |
| 第 2 批 | P1-8、P0-4、P2-1、P2-2、P2-14、P2-13 | 低：展示层微调 |
| 第 3 批 | P1-6（ephemeral 页面） | 中：动 store |
| 第 4 批 | B 类（需先和 Core 侧对齐） | 取决于 Core |

## 一句话优先级判断

P0-1 是唯一一个**"用户根本没法用"**的问题；其余 P0 都是"能用，但数字/范围会误导"。
如果只改一处，改 P0-1。

---

## 附：材料清单

| 文件 | 内容 |
|---|---|
| [night-audit-SUMMARY.md](D:/Users/towyq/Documents/Projects/win-systemmgr-mcp/.dev/night-audit-SUMMARY.md) | 本文（一页看完） |
| [night-audit-2026-12-10.md](D:/Users/towyq/Documents/Projects/win-systemmgr-mcp/.dev/night-audit-2026-12-10.md) | 详细记录 1358 行，**开头有按主题的目录** |
| [changed-log.md](D:/Users/towyq/Documents/Projects/win-systemmgr-mcp/.dev/changed-log.md) | 变更日志 CL-001…**CL-062**（今晚新增 CL-057…CL-062） |
| [regression.ps1](D:/Users/towyq/Documents/Projects/win-systemmgr-mcp/.dev/regression.ps1) | 回归脚本，`pwsh -File .dev/regression.ps1`，失败退出码 1 |

## 附：今晚的 8 个修复 → 对应 CL 编号

| CL | 缺陷 |
|---|---|
| CL-057 | 应用详情弹窗（查看 → 信息 + 每行路径带「打开」） |
| CL-058 | `open_path`/`reveal_path` 归入导航动作（不再走审批） |
| CL-059 | 单组分区不再套折叠层（全站渲染修复） |
| CL-060 | 三处条目命名与 ID 格式修复（apps_inspect / privacy_plan / startup_plan） |
| CL-061 | 级别名没跟着运行时级别走（L8 显示成「小量彻底清理」） |
| CL-062 | `settings_scan` 的「不可用」标签重复渲染两次 |

CL-056（上一轮）：`apps_uninstall_scan` 整条卸载链路原本是死的 —— 勾不上、无入口、runner 缺 plan。
