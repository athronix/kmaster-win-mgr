# win-systemmgr-mcp 功能全景清单与验证状态

> 生成时间：2026-12-15
> 基于：`crates/wsys/src` 全量代码扫描 + 34 个 MCP 工具 + 28 个动作目录实测
> 用途：后续逐功能验证、修复、完善的工作基线

---

## 一、总览

| 维度 | 数量 | 说明 |
|---|---|---|
| MCP 工具 | **34** | 全部只读（readOnlyHint=true），产出结果页 |
| 功能域 | **17** | volumes / cleanup / privacy / session / apps / export / explorer / leftovers / duplicates / maintenance / settings / startup / analysis / large_files / conformance / history / browser |
| 动作目录 | **28** | 页面上可执行的操作（L0–L9） |
| 已接 runner | **19** | 真正能跑的动作 |
| 未接 runner | **9** | 声明了但执行层空壳 |
| 契约测试 | **14** | conformance_run 全绿 |
| 回归测试 | **4** | .dev/regression.ps1 全绿 |

**核心约束（不可协商）**：MCP 工具永不修改系统；真实执行必须由**人在结果页面上**勾选确认。命令行只有「演练」和「申请审批」两种能力。

---

## 二、功能域详细清单

### 1. volumes — 磁盘卷

| 项目 | 内容 |
|---|---|
| **功能** | 列出本机所有磁盘卷的容量与可用空间；单独看系统盘占用 |
| **逻辑** | 调用 Core 的 `VolumeService`，读 `Win32_LogicalDisk` + `Win32_DiskDrive`，生成只读页面 |
| **工具** | `volumes_list`（全部卷）、`volumes_system`（仅 C:） |
| **状态** | ✅ 已验证通过 |
| **实测结果** | C: 246GB/250GB（可用 3.54 GB）、D: 225GB/169GB |
| **缺陷** | 无。系统盘 250GB 只剩 3.54 GB 属于磁盘本身情况，不是工具问题 |
| **完善检验** | 无待办 |

### 2. cleanup — 深度清理

| 项目 | 内容 |
|---|---|
| **功能** | 扫描可清理的缓存/日志/构建产物，生成审批页；用户勾选后执行清理 |
| **逻辑** | `cleanup_scan` → 扫描 37 个清理项（系统垃圾/浏览器/应用缓存）→ 页面勾选 → `cleanup_apply` 执行（L7，不可逆） |
| **工具** | `cleanup_scan`（只读） |
| **动作** | `cleanup_apply`（L7）、`cleanup_close_apps`（L3，先关应用再清理） |
| **状态** | ✅ 扫描已验证；执行链路待用户审批验证 |
| **实测结果** | 37 项 / 18.9 GB，耗时 135s。默认只勾选安全项 |
| **缺陷** | 无扫描侧缺陷。`cleanup_close_apps` 已声明但 runner 未接（见第六节） |
| **完善检验** | ① 用户点「清理」执行端到端验证；② `cleanup_close_apps` 补 runner |

### 3. privacy — 隐私痕迹

| 项目 | 内容 |
|---|---|
| **功能** | 扫描浏览器/应用/系统的使用痕迹（历史、缓存、登录态等），支持查看明细、生成清除计划 |
| **逻辑** | `privacy_scan` → 59 类痕迹 → 可翻页看明细（`privacy_details`）→ `privacy_plan` 生成计划 → `privacy_apply` 清除（L7） |
| **工具** | `privacy_scan`、`privacy_details`、`privacy_plan`（全部只读） |
| **动作** | `privacy_apply`（L7）、`privacy_close_browsers`（L3，先关浏览器） |
| **状态** | ✅ 全部工具已验证通过 |
| **实测结果** | 59 类 / 53,525 条 / 222 MB。明细翻页 50/页。清除计划正确标注「需关浏览器」 |
| **缺陷** | 无功能缺陷。`{{WALLET_KEY_...}}` 是宿主脱敏占位符，真实值在服务端内存，不影响功能 |
| **完善检验** | ① 用户点「清除」端到端验证；② 注意：浏览器运行中时数据库被锁，必须先关浏览器 |

### 4. session — 页面管理

| 项目 | 内容 |
|---|---|
| **功能** | 管理内存中的结果页（最多 64 个 LRU），查看运行状态 |
| **逻辑** | `page_list` 列出所有页、`page_get` 取单页 JSON、`page_close` 关闭释放槽位、`session_status` 看运行时信息 |
| **工具** | `page_list`、`page_get`、`page_close`、`session_status` |
| **状态** | ✅ 全部已验证通过 |
| **实测结果** | 14 页正常管理；取页返回完整 JSON；关页后槽位回收；状态显示 34 工具 / 普通权限 |
| **缺陷** | 无 |
| **完善检验** | 无待办 |

### 5. apps — 应用管理

| 项目 | 内容 |
|---|---|
| **功能** | 枚举已安装应用，查看应用组成明细，生成卸载计划 |
| **逻辑** | `apps_scan` → 147 个应用 → `apps_inspect` 看单应用组成 → `apps_uninstall_scan` 看可卸载性 → `apps_uninstall_plan` 生成计划 |
| **工具** | `apps_scan`、`apps_inspect`、`apps_uninstall_scan`、`apps_uninstall_plan` |
| **动作** | `apps_uninstall`（L9）、`apps_close`（L4）、`apps_remove_record`（L6） |
| **状态** | ✅ 全部工具已验证通过；执行链路待用户审批 |
| **实测结果** | 147 应用 / 131 可卸载 / 16 受阻。7-Zip 组成明细：1 个组件 5.62 MB。卸载计划正确 |
| **缺陷** | `apps_inspect` 的 applicationId 需去掉页面上的 `app:` 前缀，工具描述已注明但文档可更明确 |
| **完善检验** | ① 用户点「卸载」端到端验证；② `apps_close` runner 已接但需在页面上验证 |

### 6. export — 导出报告

| 项目 | 内容 |
|---|---|
| **功能** | 把任意结果页导出为 CSV 或 HTML 文件 |
| **逻辑** | `export_plan` → 生成导出计划页 → 用户确认 → `export_report` 写文件到 `%LOCALAPPDATA%\win-systemmgr-mcp\exports` |
| **工具** | `export_plan`（只读） |
| **动作** | `export_report`（L3） |
| **状态** | ✅ 已验证通过 |
| **实测结果** | CSV 147 行成功写入导出目录 |
| **缺陷** | 无 |
| **完善检验** | HTML 格式未实测，需验证 |

### 7. explorer — 外观与资源管理器

| 项目 | 内容 |
|---|---|
| **功能** | 扫描资源管理器相关设置（扩展名、隐藏文件、紧凑模式等），生成变更计划 |
| **逻辑** | `explorer_scan` → 22 项 → 用户勾选 → `explorer_menu_set` 执行 |
| **工具** | `explorer_scan`（只读） |
| **动作** | `explorer_menu_set`（L4，切换右键菜单项） |
| **状态** | ✅ 扫描已验证；执行链路待用户审批 |
| **实测结果** | 22 项 / 建议优化 17 / 已优化 4 |
| **缺陷** | `explorer_menu_set` 已声明但 **runner 未接**（见第六节） |
| **完善检验** | ① 补 `explorer_menu_set` runner；② 用户端到端验证 |

### 8. leftovers — 应用残留

| 项目 | 内容 |
|---|---|
| **功能** | 扫描已卸载程序留下的残留文件和注册表项 |
| **逻辑** | `leftovers_scan` → Windows 平台不支持，返回能力说明 + 替代路径建议 |
| **工具** | `leftovers_scan`（只读） |
| **动作** | `leftovers_apply`（L8，删除残留） |
| **状态** | ✅ 已验证（平台不支持，设计取舍） |
| **实测结果** | 正确返回「当前平台不支持」+ 3 条替代方案（应用管理清理登记项 / 磁盘分析逐目录确认） |
| **缺陷** | `leftovers_apply` 已声明但 **runner 未接**；平台不支持，实际不会用到 |
| **完善检验** | ① 补 `leftovers_apply` runner（或在 catalog 里标注不可用）；② 无其他待办 |

### 9. duplicates — 重复文件

| 项目 | 内容 |
|---|---|
| **功能** | 查找内容完全相同的文件组，支持翻页浏览 |
| **逻辑** | `duplicates_scan` → 计算哈希分组 → `duplicates_page` 翻页 → `duplicates_delete` 删除副本 / `duplicates_hardlink` 合并为硬链接 |
| **工具** | `duplicates_scan`、`duplicates_page`（只读） |
| **动作** | `duplicates_delete`（L7）、`duplicates_hardlink`（L3） |
| **状态** | ✅ 扫描/翻页已验证；执行链路待用户审批 |
| **实测结果** | 扫 8,795 个文件，0 组重复（本机确实干净） |
| **缺陷** | 无扫描缺陷。空结果时页面正确显示「没有找到内容完全相同的文件」 |
| **完善检验** | ① 用户点「删除重复副本」端到端验证；② 用户点「合并为硬链接」端到端验证 |

### 10. maintenance — 系统维护

| 项目 | 内容 |
|---|---|
| **功能** | 列出系统维护任务（DNS 刷新、时间同步、SFC/DISM、搜索索引重建等），可执行和取消 |
| **逻辑** | `maintenance_scan` → 11 项 → `maintenance_status` 看运行中任务 → `maintenance_run` 执行 / `maintenance_cancel` 取消 |
| **工具** | `maintenance_scan`、`maintenance_status`（只读） |
| **动作** | `maintenance_run`（L4）、`maintenance_cancel`（L3） |
| **状态** | ✅ 扫描/状态已验证；执行链路待用户审批 |
| **实测结果** | 11 项（网络 2 / 搜索界面 2 / 系统修复 7），0 运行中 |
| **缺陷** | 无 |
| **完善检验** | ① 用户点「执行维护」端到端验证（SFC/DISM 约 900 秒）；② 取消功能需实际触发一个长任务后验证 |

### 11. settings — 系统设置

| 项目 | 内容 |
|---|---|
| **功能** | 扫描 153 项系统优化设置（性能/效率/隐私/存储/游戏/外观），生成变更计划，应用优化或还原默认 |
| **逻辑** | `settings_scan` → 153 项 → `settings_plan` 生成计划（5 分钟有效）→ `settings_optimize` 应用 / `settings_restore` 还原 |
| **工具** | `settings_scan`、`settings_plan`（只读） |
| **动作** | `settings_optimize`（L4）、`settings_restore`（L4） |
| **状态** | ✅ 扫描/计划已验证；**2 个动作 runner 未接** |
| **实测结果** | 153 项 / 建议优化 125 / 已优化 20 / 不可用 8。变更计划正确（2 项将变更）。skip 原因已翻译为中文 |
| **已修复缺陷** | ① `settingIds` 接收页面 id（`setting:xxx`）报 SettingMissing → 已加 `strip_prefix("setting:")`；② skip 原因英文枚举 → 已翻译；③ 空变更计划仍显示「将变更」分组 → 已修复；④ Warning 英文 code → 已改中文 |
| **完善检验** | ① **补 `settings_optimize` / `settings_restore` 的 runner**；② 用户端到端验证 |

### 12. startup — 启动项

| 项目 | 内容 |
|---|---|
| **功能** | 扫描全部开机自启项（注册表 Run / 启动文件夹 / 计划任务 / 服务 / 商店应用 / 高级自启），支持禁用/启用/移除 |
| **逻辑** | `startup_scan` → 483 项 → `startup_plan` 生成计划 → `startup_disable` / `startup_enable` / `startup_remove` 执行 |
| **工具** | `startup_scan`、`startup_plan`（只读） |
| **动作** | `startup_disable`（L4）、`startup_enable`（L4）、`startup_remove`（L6） |
| **状态** | ✅ 扫描/计划已验证；**3 个动作 runner 未接** |
| **实测结果** | 483 项 / 启用 455 / 禁用 20 / 状态未知 8 / 需管理员 20。变更计划正确（1 项 Enabled→禁用） |
| **已修复缺陷** | ① subtitle 缺「状态未知」计数 → 已补；② 来源覆盖 7 个条目污染总数 → 已改为 note；③ Warning 英文 code → 已改中文 |
| **完善检验** | ① **补 `startup_disable` / `startup_enable` / `startup_remove` 的 runner**；② 用户端到端验证 |

### 13. analysis — 空间分析

| 项目 | 内容 |
|---|---|
| **功能** | 分析目录空间占用（按占比分档），支持逐级下钻和翻页浏览余下条目 |
| **逻辑** | `analysis_scan` → 目录树 → `analysis_children` 下钻子目录 → `analysis_remainder` 翻余下条目 → `analysis_delete` 删除目录 |
| **工具** | `analysis_scan`、`analysis_children`、`analysis_remainder`（只读） |
| **动作** | `analysis_delete`（L7，删除目录） |
| **状态** | ✅ 全部工具已验证通过；执行链路待用户审批 |
| **实测结果** | Documents 38.1 GB / 34 子项；Projects 下钻 32.6 GB / 169 子项；翻页 169 项到末尾 |
| **已修复缺陷** | ① 根路径是 Junction 时直接 `CAPABILITY_MISSING` → 新增 `resolve_root_link` 用 `dunce::canonicalize` 展开；② `analysis_remainder` 的 scanId 取错字段 → 已修正 |
| **完善检验** | ① 用户点「删除目录」端到端验证；② 大目录扫描耗时较长（50MB 阈值 339 秒），可考虑加 fast 模式提示 |

### 14. large_files — 大文件

| 项目 | 内容 |
|---|---|
| **功能** | 找出超过阈值的大文件，支持在线切换阈值（不重扫） |
| **逻辑** | `large_files_scan` → 阈值扫描 → `large_files_filter` 换阈值 → `large_files_delete` 删除 |
| **工具** | `large_files_scan`、`large_files_filter`（只读） |
| **动作** | `large_files_delete`（L7，永久删除） |
| **状态** | ✅ 扫描/过滤已验证；执行链路待用户审批 |
| **实测结果** | 50MB 阈值：191 文件 / 109 GB（339s）；1GB 阈值：1 文件 / 81.5 GB（秒级，不重扫） |
| **缺陷** | 无 |
| **完善检验** | ① 用户点「删除大文件」端到端验证；② 扫描耗时长（50MB 339s），可在页面加进度提示 |

### 15. conformance — 契约自检

| 项目 | 内容 |
|---|---|
| **功能** | 运行 14 项契约检查（工具命名、动作元数据、级别矩阵、风控词表、自保护等） |
| **逻辑** | `conformance_run` → 逐项检查 → 生成结果页 |
| **工具** | `conformance_run`（只读） |
| **状态** | ✅ 已验证通过 |
| **实测结果** | 14/14 全绿 |
| **缺陷** | 无 |
| **完善检验** | 无待办 |

### 16. history — 操作历史

| 项目 | 内容 |
|---|---|
| **功能** | 查看本产品记录的操作历史（执行记录、释放量、影响项数） |
| **逻辑** | `history_list` → 最近记录列表 → `history_clear` 清空历史 |
| **工具** | `history_list`（只读） |
| **动作** | `history_clear`（L7，清空历史） |
| **状态** | ✅ 列表已验证；清空待用户审批 |
| **实测结果** | 57 条记录，正确显示完成/有告警状态、释放量、影响项数 |
| **缺陷** | 无 |
| **完善检验** | ① 用户点「清空历史」端到端验证 |

### 17. browser — 浏览器首页

| 项目 | 内容 |
|---|---|
| **功能** | 读取各浏览器首页配置；通过 UI Automation 模拟用户设置启动页 |
| **逻辑** | `browser_homepage_scan` → 读 Secure Preferences → `browser_homepage_uia` → 生成审批页 → `browser_homepage_uia_apply` 执行（关浏览器 → UIA 操作 → 验证） |
| **工具** | `browser_homepage_scan`、`browser_homepage_uia`（只读） |
| **动作** | `browser_homepage_uia_apply`（L4）、`browser_homepage_set`（L4，改配置文件）、`browser_homepage_policy`（L3，组策略）、`browser_homepage_policy_clear`（L3，撤销策略） |
| **状态** | ✅ 扫描已验证；UIA 脚本实测成功；**执行链路待用户审批** |
| **实测结果** | Edge：`restore=4 urls=[https://www.baidu.com/]`。UIA 脚本 33-41 秒完成清空+添加+验证 |
| **已修复缺陷** | ① `browser_homepage_set_apply` 命名冲突 → 改为 `browser_homepage_uia_apply`；② Chrome tag「需手动」被归到「无需操作」→ 改为「建议手动」；③ Warning 英文 code → 已改中文 |
| **已知限制** | ① Chrome 设置页不暴露 UIA，只能手动操作；② 组策略对 MSA 账户被微软排除；③ 直接改 Secure Preferences 被三层 MAC 保护；④ Edge 界面改版后脚本可能失效 |
| **完善检验** | ① 用户点「模拟操作设置启动页」端到端验证；② Chrome 手动操作路径文档化 |

---

## 三、动作目录总表（28 个）

| # | 动作 ID | 等级 | 说明 | Runner | 状态 |
|---|---|---|---|---|---|
| 1 | `open_path` | L0 | 打开路径 | ✅ | 可用 |
| 2 | `reveal_path` | L0 | 定位路径 | ✅ | 可用 |
| 3 | `cleanup_apply` | L7 | 清理（不可逆） | ✅ | 可用 |
| 4 | `cleanup_close_apps` | L3 | 关闭相关应用后清理 | ❌ | **未接** |
| 5 | `duplicates_delete` | L7 | 删除重复副本 | ✅ | 可用 |
| 6 | `duplicates_hardlink` | L3 | 合并为硬链接 | ✅ | 可用 |
| 7 | `privacy_apply` | L7 | 清除痕迹（不可逆） | ✅ | 可用 |
| 8 | `privacy_close_browsers` | L3 | 关闭浏览器 | ✅ | 可用 |
| 9 | `apps_uninstall` | L9 | 卸载应用 | ✅ | 可用 |
| 10 | `apps_close` | L4 | 关闭应用 | ✅ | 可用 |
| 11 | `apps_remove_record` | L6 | 仅删除安装记录 | ✅ | 可用 |
| 12 | `export_report` | L3 | 导出报告 | ✅ | 可用 |
| 13 | `maintenance_cancel` | L3 | 取消维护任务 | ✅ | 可用 |
| 14 | `maintenance_run` | L4 | 执行维护 | ✅ | 可用 |
| 15 | `large_files_delete` | L7 | 永久删除大文件 | ✅ | 可用 |
| 16 | `history_clear` | L7 | 清空历史 | ✅ | 可用 |
| 17 | `browser_homepage_uia_apply` | L4 | 模拟操作设置启动页 | ✅ | 可用 |
| 18 | `browser_homepage_set` | L4 | 改配置文件设首页 | ✅ | 可用（对 Edge/Chrome 会被 HMAC 拒） |
| 19 | `browser_homepage_policy` | L3 | 组策略设首页 | ✅ | 可用（对 MSA 账户被微软排除） |
| 20 | `browser_homepage_policy_clear` | L3 | 撤销组策略 | ✅ | 可用 |
| 21 | `explorer_menu_set` | L4 | 切换右键菜单项 | ❌ | **未接** |
| 22 | `startup_disable` | L4 | 禁用启动项 | ❌ | **未接** |
| 23 | `startup_enable` | L4 | 启用启动项 | ❌ | **未接** |
| 24 | `startup_remove` | L6 | 移除启动项 | ❌ | **未接** |
| 25 | `settings_optimize` | L4 | 应用优化设置 | ❌ | **未接** |
| 26 | `settings_restore` | L4 | 还原设置默认值 | ❌ | **未接** |
| 27 | `leftovers_apply` | L8 | 删除残留 | ❌ | **未接**（平台不支持） |
| 28 | `delete` | L7 | 通用删除（大文件/历史共用） | ✅ | 可用（由 large_files_delete / history_clear 复用） |

**统计**：已接 runner 19 个，未接 9 个。

---

## 四、已知缺陷汇总

### 已修复（本轮）

| # | 缺陷 | 影响域 | 修复内容 |
|---|---|---|---|
| 1 | `settings_plan` 收页面 id 报 SettingMissing | settings | 加 `strip_prefix("setting:")` |
| 2 | `analysis_scan` Junction 路径报 CAPABILITY_MISSING | analysis | 新增 `resolve_root_link`，`dunce::canonicalize` 展开 |
| 3 | `startup_scan` subtitle 缺状态未知计数 | startup | 补「状态未知 N」+ 第 4 个 SummaryCard |
| 4 | `Warning` 第一参数英文 code 直接渲染 | 全局 | `report.html` 改为只显示 message，code 移到 title/data |
| 5 | skip 原因英文枚举 | settings | 翻成中文 |
| 6 | 空变更计划仍显示「将变更」分组 | settings | 空时不输出该分组 |
| 7 | startup 来源覆盖 7 条目污染总数 | startup | 改为一行 note |
| 8 | Chrome tag「需手动」被归到「无需操作」 | browser | 改为「建议手动」 |

### 待修复

| # | 缺陷 | 影响域 | 优先级 | 说明 |
|---|---|---|---|---|
| 1 | 9 个动作未接 runner | settings / startup / explorer / leftovers / cleanup | **P0** | 页面上能生成计划但点了没反应 |
| 2 | `browser_homepage_uia_apply` 执行链路未端到端验证 | browser | P1 | 需用户在页面点「模拟操作设置启动页」 |
| 3 | `export_report` HTML 格式未实测 | export | P1 | 只测了 CSV |
| 4 | `analysis_delete` 执行链路未端到端验证 | analysis | P1 | 需用户在页面点「删除目录」 |
| 5 | 大目录扫描耗时长 | analysis / large_files | P2 | 50MB 阈值 339s，可在页面加进度提示 |
| 6 | 多个执行动作未端到端验证 | 全部 | P2 | 需用户在页面逐个点确认 |

---

## 五、验证状态总表

| 状态 | 数量 | 说明 |
|---|---|---|
| ✅ 工具层已验证 | **34** | 全部 34 个 MCP 工具实测通过 |
| ✅ 契约测试 | **14/14** | conformance_run 全绿 |
| ✅ 回归测试 | **4/4** | .dev/regression.ps1 全绿 |
| ⏳ 执行链路待用户审批 | **全部** | 所有写操作（L3+）需用户在页面点击确认，AI 不能代点 |
| ❌ 动作 runner 缺失 | **9** | 见第三节 |

---

## 六、后续验证与完善计划（按优先级）

### P0：补 9 个动作的 runner

| 动作 | 涉及域 | 工作量 |
|---|---|---|
| `startup_disable` / `startup_enable` / `startup_remove` | startup | 中（Core 已有 API，需写 runner 适配） |
| `settings_optimize` / `settings_restore` | settings | 中（Core 已有 API） |
| `explorer_menu_set` | explorer | 小（改注册表值） |
| `cleanup_close_apps` | cleanup | 小（关进程后调 cleanup_apply） |
| `leftovers_apply` | leftovers | 小（平台不支持，runner 可返回 unsupported） |

### P1：端到端执行验证

用户在页面上逐个点击确认，验证：
- cleanup_apply（清理）
- privacy_apply（清除痕迹）
- apps_uninstall（卸载）
- duplicates_delete / duplicates_hardlink
- large_files_delete
- analysis_delete
- history_clear
- maintenance_run / maintenance_cancel
- browser_homepage_uia_apply
- export_report（HTML 格式）

### P2：体验优化

- 大目录扫描加进度提示
- settings 变更计划页面展示更多 skip 原因细节
- browser 域补 Chrome 手动操作的文档指引
- startup 页「状态未知」项的展开说明

---

## 七、文件索引

| 文件 | 路径 | 说明 |
|---|---|---|
| 域实现 | `crates/wsys/src/domains/*.rs` | 17 个功能域 |
| 动作目录 | `crates/wsys/src/actions/catalog.rs` | 28 个动作声明 |
| 动作执行 | `crates/wsys/src/actions/runners.rs` | 19 个已接 runner |
| 页面模型 | `crates/wsys/src/page/model.rs` | Page/Item/Section/Tier 等 |
| 页面渲染 | `crates/wsys/src/page/http.rs` | HTTP API + 审批流 |
| 前端模板 | `assets/report.html` | 结果页 HTML（include_str! 内嵌） |
| UIA 脚本 | `assets/browser_homepage_uia.ps1` | 浏览器启动页自动化 |
| 契约测试 | `crates/wsys/src/domains/conformance.rs` | 14 项自检 |
| 回归测试 | `.dev/regression.ps1` | 4 项回归 |
| 变更日志 | `.dev/changed-log.md` | CL-001 至 CL-084 |
| 项目状态 | `.dev/project-dev-status.md` | 总体状态与限制 |
