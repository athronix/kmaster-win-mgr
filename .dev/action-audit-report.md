# 动作逻辑与风险分级审计报告

> 生成时间：2026-12-15
> 审计范围：工具逻辑、页面动作、动作逻辑、风险分级、Runner 实现、参数、用户点击流程、不同风险级别的处置逻辑
> 审计依据：`crates/wsys/src/actions/` 全量代码 + `assets/report.html` 前端逻辑 + 实测结果

---

## 一、总体架构

### 1.1 三层结构

```
┌─────────────────────────────────────────────────┐
│  MCP 工具层（34 个，全部只读）                    │
│  只做扫描/分析/生成计划/生成结果页                  │
│  永不修改系统                                      │
└────────────────────┬────────────────────────────┘
                     │ 产出 Page JSON
                     ▼
┌─────────────────────────────────────────────────┐
│  页面渲染层（report.html）                        │
│  展示结果 → 用户勾选 → 点击执行按钮                  │
│  弹审批窗 → 用户确认 → 提交审批                     │
└────────────────────┬────────────────────────────┘
                     │ POST /api/approval + /api/approval/{id}/decide
                     ▼
┌─────────────────────────────────────────────────┐
│  执行层（actions/）                               │
│  目录 → 审批闸 → 提权 → 前置校验 → Runner → 结果    │
└─────────────────────────────────────────────────┘
```

### 1.2 风险分级体系（L0–L10）

| 级别 | 名称 | Dialog | 双重确认 | 类型确认 | 备份 | 提权 | 适用场景 |
|---|---|---|---|---|---|---|---|
| **L0** | 只读 | ❌ | ❌ | — | ❌ | ❌ | 查看、分析、扫描（不进执行目录） |
| **L1** | 打开·定位 | ❌ | ❌ | — | ❌ | ❌ | 导航动作（open_path / reveal_path，走 /api/inspect） |
| **L2** | 轻微修改 | ✅ | ❌ | — | ✅ | ❌ | 备份后标记（当前无动作使用） |
| **L3** | 可逆修改 | ✅ | ❌ | — | ❌ | 视动作 | 关应用、导出、组策略、合并硬链接 |
| **L4** | 可逆修改 | ✅ | ❌ | — | ✅ | 视动作 | 禁用/启用启动项、应用优化、执行维护 |
| **L5** | 可逆修改 | ✅ | ❌ | — | ✅ | 视动作 | （预留，当前无动作使用） |
| **L6** | 删除配置 | ✅ | ❌ | — | ✅ | 视动作 | 删安装记录、移除启动项 |
| **L7** | 彻底删除 | ✅ | ✅ | — | ✅ | 视动作 | 清理、删大文件、删重复、清历史、清痕迹 |
| **L8** | 彻底删除 | ✅ | ✅ | — | ✅ | 视动作 | 删残留（已声明，平台不支持） |
| **L9** | 不可逆卸载 | ✅ | ✅ | 输入「确认」 | ✅ | ✅ | 卸载应用 |
| **L10** | 不可逆删除 | ✅ | ✅ | 输入「删除」 | ✅ | ✅ | （预留，当前无动作使用） |

**核心设计原则**：
- 提权不从级别推导，由动作的 `needs_admin` 决定（L9/L10 自动带）
- 备份 OR 动作自声明 + 级别默认（L2+ 一律有恢复路径）
- 破坏性动作（L6+）自动标记 `irreversible`

### 1.3 执行流程（5 步）

```
execute(params)
  │
  ├─ 0. 提权委托（needs_admin 且未提权 且非演练）
  │     ShellExecuteExW("runas") → 子进程带同一 approval_id 重走 execute
  │     ⚠ 审批单在提权之前**不消费**，否则子进程拿到废票
  │
  ├─ 1. 人工闸
  │     dry_run=true → 不消费审批单，agent 可自由预览
  │     dry_run=false → 消费一次性审批单（page+action+items+TTL）
  │
  ├─ 2. 重算级别
  │     按当前选中项的体量/路径 escalate（如 172MB→L7，1557MB→L8）
  │     若重算级别 > 审批级别 → 拒绝（PlanStale），要求重新审批
  │
  ├─ 3. 规模上限
  │     破坏性动作超过 max_action_bytes() → 拒绝，要求分批
  │
  ├─ 4. 前置校验（6 项）
  │     ① 目标存在  ② 动作支持  ③ 可操作  ④ 未重复执行
  │     ⑤ 路径存在（导航动作）  ⑥ 域阻止原因
  │
  └─ 5. Runner 执行
        按 action_id 匹配 → 调用对应函数 → 返回逐项结果
```

---

## 二、动作审计明细

### A-01 · open_path / reveal_path（导航动作）

| 项目 | 内容 |
|---|---|
| **项 ID** | nav-01 |
| **名称** | 打开路径 / 定位路径 |
| **项目说明** | 在资源管理器中打开或定位到指定路径，纯导航，不产生审批 |
| **核心逻辑** | `shell_open` → `ShellExecuteW` 打开路径或 `ShellExecuteExW` 定位 |
| **所属模块** | `actions/runners.rs` `shell_open()`；`page/nav.rs`（导航目录） |
| **引用情况** | 页面中「查看」「打开」按钮引用；不进执行动作目录 |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ✅ 通过（导航动作与执行动作分离的契约检查） |
| **优点** | ① 与执行动作分离，不弹审批窗，用户体感流畅；② 走 `/api/inspect` 通道，不需要页面会话 |
| **缺点** | 无 |
| **完善建议** | 无 |
| **优先级** | — |

### A-02 · cleanup_apply（清理）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-02 |
| **名称** | 清理 |
| **项目说明** | 永久删除所选缓存/日志/构建产物，不可逆 |
| **核心逻辑** | `cleanup_apply` runner → 调用 Core `CleanupService::apply` → 逐项删除 → 汇总释放量 |
| **所属模块** | `actions/runners.rs` L332；`domains/cleanup.rs` |
| **引用情况** | cleanup_scan 页面的「执行」按钮 |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 扫描已验证；执行链路待用户审批验证 |
| **优点** | ① 支持 dry_run 演练；② 逐项返回结果（成功/失败/跳过）；③ 规模上限保护 |
| **缺点** | ① 清理项无细粒度选择（整条规则一起清）；② 浏览器缓存清理时如果浏览器在运行会跳过（但页面已警告） |
| **完善建议** | ① 用户端到端点击验证；② 考虑支持按文件级选择而非整条规则 |
| **优先级** | P1 |

### A-03 · cleanup_close_apps（关闭相关应用后清理）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-03 |
| **名称** | 关闭相关应用 |
| **项目说明** | 先关闭与清理项关联的应用，再执行清理 |
| **核心逻辑** | 目录已声明（L3）；**Runner 未接** |
| **所属模块** | `actions/catalog.rs` L55；**runner 缺失** |
| **引用情况** | cleanup_scan 页面可能引用 |
| **实现进度** | ❌ Runner 未接 |
| **测试验证** | ❌ 未测（页面点了没反应） |
| **优点** | 目录声明完整，级别合理 |
| **缺点** | **Runner 完全缺失**，页面上若出现该动作按钮，点击无效 |
| **完善建议** | 补 runner：先调 `apps_close` 逻辑关进程，再调 `cleanup_apply` |
| **优先级** | **P0** |

### A-04 · large_files_delete（删除大文件）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-04 |
| **名称** | 永久删除 / 删除大文件 |
| **项目说明** | 永久删除所选大文件，不进回收站 |
| **核心逻辑** | `large_files_delete` runner → Core `LargeFilesService::delete` → 逐文件删除 |
| **所属模块** | `actions/runners.rs` L1128；`domains/large_files.rs` |
| **引用情况** | large_files_scan/filter 页面的「执行」按钮 |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 扫描/过滤已验证；执行待用户审批 |
| **优点** | ① 逐文件返回结果；② 正在使用的文件自动跳过；③ 规模上限保护 |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-05 · duplicates_delete（删除重复副本）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-05 |
| **名称** | 删除重复副本 |
| **核心逻辑** | `duplicates_delete` runner → Core `DuplicatesService::delete` → 逐组删除副本，每组至少保留一份 |
| **所属模块** | `actions/runners.rs` L1040；`domains/duplicates.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 扫描/翻页已验证；执行待用户审批 |
| **优点** | ① 每组至少保留一份（防止误删全部）；② 支持分组选择 |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-06 · duplicates_hardlink（合并为硬链接）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-06 |
| **名称** | 合并为硬链接 |
| **核心逻辑** | `duplicates_hardlink` runner → 用 `CreateHardLink` 替换副本 → 不删数据 |
| **所属模块** | `actions/runners.rs` L1380；`domains/duplicates.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 扫描已验证；执行待用户审批 |
| **优点** | ① 级别定 L3 而非 L6/L7——不丢数据，只改目录项；② impact 文案准确说明「不可逆之处是共享内容」；③ level_name 显式覆盖为「文件系统结构变更」 |
| **缺点** | ① 跨卷副本无法硬链接，会被跳过（已在 impact 说明） |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-07 · leftovers_apply（删除残留）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-07 |
| **名称** | 删除残留 |
| **核心逻辑** | 目录已声明（L8）；**Runner 未接**；平台不支持 |
| **所属模块** | `actions/catalog.rs` L125；**runner 缺失** |
| **实现进度** | ❌ Runner 未接；平台不支持 |
| **测试验证** | ❌ 不适用（Windows 不支持残留扫描） |
| **优点** | 级别合理（L8，彻底删除） |
| **缺点** | ① Runner 缺失；② Windows 平台根本不支持，动作永远不会被用到 |
| **完善建议** | 补 runner 返回 `unsupported`，或从 catalog 移除并标注不可用 |
| **优先级** | P2 |

### A-08 · history_clear（清空历史）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-08 |
| **名称** | 清空历史 |
| **核心逻辑** | `history_clear` runner → Core `HistoryService::clear` → 清空操作记录 |
| **所属模块** | `actions/runners.rs` L1520；`domains/history.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 列表已验证；执行待用户审批 |
| **优点** | ① 只清本产品记录，不影响系统；② impact 文案明确 |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-09 · privacy_apply（清除痕迹）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-09 |
| **名称** | 清除痕迹 |
| **核心逻辑** | `privacy_apply` runner → Core `PrivacyService::apply` → 逐项清除数据库/文件 |
| **所属模块** | `actions/runners.rs` L1050；`domains/privacy.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 扫描/明细/计划已验证；执行待用户审批 |
| **优点** | ① 支持先关浏览器再清除的两步流程；② 浏览器运行中时数据库被锁，前置校验会阻止 |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-10 · privacy_close_browsers（关闭浏览器）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-10 |
| **名称** | 关闭浏览器 |
| **核心逻辑** | `privacy_close_browsers` runner → 按进程名结束浏览器 → 确认进程数归零 |
| **所属模块** | `actions/runners.rs` L433；`domains/privacy.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 计划页正确标注「需要先关闭浏览器」 |
| **优点** | ① 级别 L3，不需要双重确认；② 与 privacy_apply 形成两步流程 |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-11 · apps_uninstall（卸载应用）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-11 |
| **名称** | 卸载 / 卸载应用 |
| **核心逻辑** | `apps_uninstall` runner → 调用官方卸载器（`ShellExecuteExW`）→ 等待完成 → 汇总结果 |
| **所属模块** | `actions/runners.rs` L550；`domains/apps_uninstall.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 扫描/计划已验证；执行待用户审批 |
| **优点** | ① L9 最高风险，类型确认需输入「确认」；② 官方卸载器自己弹 UAC，不强制本进程提权（注释说明了这个设计决策） |
| **缺点** | ① 卸载器可能弹各种对话框，无人值守时可能卡住；② 卸载后数据不可恢复 |
| **完善建议** | 用户端到端点击验证；考虑超时机制 |
| **优先级** | P1 |

### A-12 · apps_close（关闭应用）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-12 |
| **名称** | 关闭应用 |
| **核心逻辑** | `apps_close` runner → `Stop-Process` 结束进程 → 等待退出 |
| **所属模块** | `actions/runners.rs` L495；`domains/apps.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 卸载计划页正确引用 |
| **优点** | ① 级别 L4，一次确认 + 备份；② 用于卸载前关闭运行中的应用 |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-13 · apps_remove_record（仅删除安装记录）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-13 |
| **名称** | 仅删除安装记录 |
| **核心逻辑** | `apps_remove_record` runner → 删注册表卸载登记项 → 不动文件 |
| **所属模块** | `actions/runners.rs` L620；`domains/apps.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 应用管理页面已验证 |
| **优点** | ① L6，备份 + 一次确认；② 与卸载（L9）分开，用户可只删登记不删程序 |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-14 · export_report（导出报告）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-14 |
| **名称** | 导出报告 |
| **核心逻辑** | `export_report` runner → 渲染 CSV/HTML → 写文件到 exports 目录 |
| **所属模块** | `actions/runners.rs` L680；`domains/export.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ CSV 已验证（147 行）；HTML 未实测 |
| **优点** | ① 级别 L3，轻量可逆；② 列为可重复执行动作（第二次导出不挡） |
| **缺点** | HTML 格式未端到端验证 |
| **完善建议** | ① 用户端到端点击验证 HTML；② 确认导出目录权限 |
| **优先级** | P1 |

### A-15 · maintenance_run（执行维护）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-15 |
| **名称** | 执行维护 |
| **核心逻辑** | `maintenance_run` runner → 执行系统命令（DISM/SFC/服务重启等）→ 异步任务 → 进度反馈 |
| **所属模块** | `actions/runners.rs` L750；`domains/maintenance.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 扫描已验证；执行待用户审批 |
| **优点** | ① 支持异步任务，进度可查；② 可取消 |
| **缺点** | ① SFC/DISM 可能耗时 15 分钟，需要进度显示；② 部分任务需要管理员 |
| **完善建议** | 用户端到端点击验证；确认进度显示和取消功能 |
| **优先级** | P1 |

### A-16 · maintenance_cancel（取消维护任务）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-16 |
| **名称** | 取消维护任务 |
| **核心逻辑** | `maintenance_cancel` runner → 请求取消运行中的任务 → 已完成的部分不回滚 |
| **所属模块** | `actions/runners.rs` L800；`domains/maintenance.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 状态页可查运行中任务 |
| **优点** | ① L3，轻量；② impact 明确说明「已完成的部分不会回滚」 |
| **缺点** | 取消能力依赖任务本身支持中断，部分命令可能无法中途停止 |
| **完善建议** | 用户端到端触发长任务后验证取消 |
| **优先级** | P2 |

### A-17 · browser_homepage_set（设为首页-改配置文件）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-17 |
| **名称** | 设为首页 |
| **核心逻辑** | `browser_homepage_set` runner → 改 Secure Preferences / prefs.js → 浏览器下次启动生效 |
| **所属模块** | `actions/runners.rs` L1360；`domains/browser_homepage.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 脚本已验证；对 Edge/Chrome 因 HMAC 保护会被拒 |
| **优点** | ① Firefox 可直接生效；② Chrome/Edge 会被拒并提示改用其他方式 |
| **缺点** | ① 对 Chromium 系浏览器实际无效（HMAC 保护），只是保留接口 |
| **完善建议** | 文档中说明该动作对 Chromium 系的实际限制 |
| **优先级** | P2 |

### A-18 · browser_homepage_policy（设为首页-组策略）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-18 |
| **名称** | 设为首页（组策略） |
| **核心逻辑** | `browser_homepage_policy` runner → 写 HKLM 组策略 → UAC 提权 |
| **所属模块** | `actions/runners.rs` L1228；`domains/browser_homepage.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ✅ 脚本已验证；对 MSA 账户被微软排除 |
| **优点** | ① L3 定级准确（可撤销）；② 配套有撤销动作；③ 注释详细说明定级理由 |
| **缺点** | ① 对 MSA 账户无效（微软明确排除）；② 会让浏览器显示「由组织管理」 |
| **完善建议** | 文档中说明对 MSA 账户的限制 |
| **优先级** | P2 |

### A-19 · browser_homepage_policy_clear（撤销首页组策略）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-19 |
| **名称** | 撤销首页组策略 |
| **核心逻辑** | `browser_homepage_policy_clear` runner → 删 HKLM 三个值 → UAC 提权 |
| **所属模块** | `actions/runners.rs` L1307；`domains/browser_homepage.rs` |
| **实现进度** | ✅ Runner 已接 |
| **测试验证** | ❌ 未端到端验证 |
| **优点** | ① 与组策略动作配套，形成可逆闭环；② L3 定级准确 |
| **缺点** | 未端到端验证 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P2 |

### A-20 · browser_homepage_uia_apply（模拟操作设置启动页）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-20 |
| **名称** | 模拟操作设置启动页 |
| **核心逻辑** | `browser_homepage_uia_apply` runner → 写 PS1 到临时目录 → `powershell -File` 执行 → 解析 JSON 结果 → 逐项返回 |
| **所属模块** | `actions/runners.rs` L1359；`assets/browser_homepage_uia.ps1` |
| **实现进度** | ✅ Runner 已接；脚本实测成功 |
| **测试验证** | ✅ 脚本 33-41 秒完成；执行链路待用户审批 |
| **优点** | ① 不写配置、不写注册表、不碰组策略，全部通过 UIA 模拟点击；② 脚本内嵌，不依赖外部文件；③ 支持 Edge（全自动）和 Chrome（只读）差异化处理 |
| **缺点** | ① 需重启浏览器，焦点被抢；② 依赖控件 name 匹配，Edge 改版后可能失效 |
| **完善建议** | 用户端到端点击验证 |
| **优先级** | P1 |

### A-21 · startup_disable（禁用启动项）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-21 |
| **名称** | 禁用 |
| **核心逻辑** | 目录已声明（L4，备份）；**Runner 未接** |
| **所属模块** | `actions/catalog.rs` L167；**runner 缺失** |
| **实现进度** | ❌ Runner 未接 |
| **测试验证** | ❌ 计划页已验证，执行未接 |
| **优点** | ① 级别合理（L4，可逆）；② 备份=true |
| **缺点** | **Runner 完全缺失**，页面点了没反应 |
| **完善建议** | 补 runner：调用 Core `StartupService::disable` |
| **优先级** | **P0** |

### A-22 · startup_enable（启用启动项）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-22 |
| **名称** | 启用 |
| **核心逻辑** | 目录已声明（L4，备份）；**Runner 未接** |
| **所属模块** | `actions/catalog.rs` L172；**runner 缺失** |
| **实现进度** | ❌ Runner 未接 |
| **测试验证** | ❌ 未测 |
| **优点** | ① 级别合理；② 与 disable 形成可逆闭环 |
| **缺点** | **Runner 完全缺失** |
| **完善建议** | 补 runner：调用 Core `StartupService::enable` |
| **优先级** | **P0** |

### A-23 · startup_remove（移除启动项）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-23 |
| **名称** | 移除启动项 |
| **核心逻辑** | 目录已声明（L6，备份）；**Runner 未接** |
| **所属模块** | `actions/catalog.rs` L176；**runner 缺失** |
| **实现进度** | ❌ Runner 未接 |
| **测试验证** | ❌ 未测 |
| **优点** | ① L6 级别准确（删除配置，可备份恢复） |
| **缺点** | **Runner 完全缺失** |
| **完善建议** | 补 runner：调用 Core `StartupService::remove` |
| **优先级** | **P0** |

### A-24 · settings_optimize（应用优化）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-24 |
| **名称** | 应用优化 |
| **核心逻辑** | 目录已声明（L4，备份）；**Runner 未接** |
| **所属模块** | `actions/catalog.rs` L181；**runner 缺失** |
| **实现进度** | ❌ Runner 未接 |
| **测试验证** | ❌ 计划页已验证，执行未接 |
| **优点** | ① 级别合理（L4，可逆）；② 备份=true，可一键还原 |
| **缺点** | **Runner 完全缺失** |
| **完善建议** | 补 runner：调用 Core `SystemSettingsService::execute_change` |
| **优先级** | **P0** |

### A-25 · settings_restore（还原设置）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-25 |
| **名称** | 还原 |
| **核心逻辑** | 目录已声明（L4，备份）；**Runner 未接** |
| **所属模块** | `actions/catalog.rs` L192；**runner 缺失** |
| **实现进度** | ❌ Runner 未接 |
| **测试验证** | ❌ 未测 |
| **优点** | ① 与 optimize 形成可逆闭环 |
| **缺点** | **Runner 完全缺失** |
| **完善建议** | 补 runner：调用 Core `SystemSettingsService::restore_change` |
| **优先级** | **P0** |

### A-26 · explorer_menu_set（切换右键菜单）

| 项目 | 内容 |
|---|---|
| **项 ID** | act-26 |
| **名称** | 切换右键菜单 |
| **核心逻辑** | 目录已声明（L4，备份）；**Runner 未接** |
| **所属模块** | `actions/catalog.rs` L161；**runner 缺失** |
| **实现进度** | ❌ Runner 未接 |
| **测试验证** | ❌ 扫描已验证，执行未接 |
| **优点** | ① 级别合理（L4，可逆）；② 备份=true |
| **缺点** | **Runner 完全缺失** |
| **完善建议** | 补 runner：改注册表 Shell 扩展注册项 |
| **优先级** | **P0** |

---

## 三、页面动作交互审计

### P-01 · 勾选交互

| 项目 | 内容 |
|---|---|
| **项 ID** | ui-01 |
| **名称** | 单选勾选 / 全选 / 取消全选 |
| **核心逻辑** | `report.html` `selectIds()` → 勾选单个或批量 → `syncSelectAllSwitch()` → 更新「已选 N / 可执行 M」 |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ✅ 实测通过 |
| **优点** | ① 原生 checkbox，支持 indeterminate 半选状态；② 全选/取消全选一键操作；③ 分区级全选开关（`SEC_SWITCHES`） |
| **缺点** | 无 |
| **完善建议** | 无 |

### P-02 · 动作按钮交互

| 项目 | 内容 |
|---|---|
| **项 ID** | ui-02 |
| **名称** | 执行动作按钮 |
| **核心逻辑** | `btnRun` 按钮 → 收集选中 id → 调 `submit()` → 创建审批单或直接执行 |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ✅ 实测通过 |
| **优点** | ① 按钮禁用状态联动（无选中时禁用）；② 支持「执行所选」和「执行本组」两种粒度 |
| **缺点** | 无 |
| **完善建议** | 无 |

### P-03 · 审批弹窗

| 项目 | 内容 |
|---|---|
| **项 ID** | ui-03 |
| **名称** | 审批警示弹窗 |
| **核心逻辑** | `showApprovalModal()` → 显示级别/impact/requires/steps → 用户点「确认」或「取消」 |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ✅ 实测通过（preview 演练） |
| **优点** | ① 显示动作级别、影响说明、确认步骤预览；② L7+ 显示双重确认要求；③ L9 显示类型确认输入框 |
| **缺点** | 无 |
| **完善建议** | 无 |

### P-04 · 双重确认

| 项目 | 内容 |
|---|---|
| **项 ID** | ui-04 |
| **名称** | 二次风险警示 |
| **核心逻辑** | L7+ 动作 → 审批弹窗后再次弹窗确认 → `decideApproval(apv, "approve")` |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ✅ 代码路径存在；待用户端到端验证 |
| **优点** | ① 破坏性动作双重确认，降低误操作；② 第二次确认时再次显示 impact |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 L7 动作的双重确认流程 |

### P-05 · 类型确认

| 项目 | 内容 |
|---|---|
| **项 ID** | ui-05 |
| **名称** | 输入文字确认 |
| **核心逻辑** | L9 动作 → 要求输入「确认」；L10 → 要求输入「删除」 |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ❌ 未端到端验证（需 L9 动作） |
| **优点** | ① 最高风险动作要求手动输入，防误触 |
| **缺点** | 无 |
| **完善建议** | 用户端到端点击验证 apps_uninstall 的类型确认 |

### P-06 · UAC 提权确认

| 项目 | 内容 |
|---|---|
| **项 ID** | ui-06 |
| **名称** | UAC 提权 |
| **核心逻辑** | `needs_admin=true` 且未提权 → `elevated::delegate()` → `ShellExecuteExW("runas")` → UAC 弹窗 → 用户点是 → 子进程执行 |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ❌ 未端到端验证 |
| **优点** | ① 提权委托正确：审批单在提权前不消费，子进程带同一 approval_id 重走；② 演练不提权 |
| **缺点** | ① 提权进程的输出需要写结果文件，主进程从文件读取；② 提权超时需要明确提示 |
| **完善建议** | 用户端到端点击验证提权流程 |

### P-07 · 执行进度显示

| 项目 | 内容 |
|---|---|
| **项 ID** | ui-07 |
| **名称** | 执行进度条 + 日志 |
| **核心逻辑** | `startExecute()` → POST /api/execute → 返回 jobId → 轮询 `/api/progress/{jobId}` → 更新进度条 + 执行日志 |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ✅ preview 演练返回 jobId + results |
| **优点** | ① 异步执行，页面不卡；② 进度条 + 日志实时更新；③ 完成后显示逐项结果 |
| **缺点** | ① 长任务（SFC/DISM）的进度粒度取决于 Core；② 无取消按钮（维护任务有独立取消动作） |
| **完善建议** | 用户端到端点击验证进度显示 |

### P-08 · 异步结果反馈

| 项目 | 内容 |
|---|---|
| **项 ID** | ui-08 |
| **名称** | 执行结果回填 |
| **核心逻辑** | Runner 返回 `Vec<ActionItemResult>` → 逐项显示成功/失败/跳过 → 汇总释放量/影响项数 |
| **实现进度** | ✅ 已完成 |
| **测试验证** | ✅ preview 返回 `results` 数组 |
| **优点** | ① 逐项返回，用户能看到哪些成功哪些失败；② 失败项有明确原因 |
| **缺点** | 无 |
| **完善建议** | 无 |

---

## 四、风险级别处置逻辑汇总

| 级别 | 处置流程 | 涉及动作 | 处置逻辑 |
|---|---|---|---|
| **L0** | 无确认 → 直接执行 | 无（导航动作走 /api/inspect） | 不产生审批单，不进执行目录 |
| **L1** | 无确认 → 直接执行 | open_path, reveal_path | 导航通道，不弹审批窗 |
| **L2** | 弹窗确认 → 备份 → 执行 | （当前无动作） | 一次确认 + 备份 |
| **L3** | 弹窗确认 → 执行 | cleanup_close_apps, apps_close, privacy_close_browsers, duplicates_hardlink, export_report, maintenance_cancel, browser_homepage_policy, browser_homepage_policy_clear | 一次确认，无备份，可逆 |
| **L4** | 弹窗确认 → 备份 → 执行 | startup_disable, startup_enable, settings_optimize, settings_restore, explorer_menu_set, maintenance_run, apps_close(应用), browser_homepage_set, browser_homepage_uia_apply | 一次确认 + 备份 |
| **L5** | 弹窗确认 → 备份 → 执行 | （预留） | 与 L4 相同 |
| **L6** | 弹窗确认 → 备份 → 执行 | apps_remove_record, startup_remove | 一次确认 + 备份 |
| **L7** | 弹窗确认 → **二次确认** → 备份 → 执行 | cleanup_apply, large_files_delete, duplicates_delete, history_clear, privacy_apply | 双重确认 + 备份，不可逆 |
| **L8** | 弹窗确认 → **二次确认** → 备份 → 执行 | leftovers_apply | 双重确认 + 备份，不可逆 |
| **L9** | 弹窗确认 → **二次确认** → **输入「确认」** → 备份 → 提权 → 执行 | apps_uninstall | 最高确认，类型输入 + 提权 |
| **L10** | 弹窗确认 → **二次确认** → **输入「删除」** → 备份 → 提权 → 执行 | （预留） | 最高确认，类型输入 + 提权 |

### 运行时级别升级

```
审批时级别 = 目录级别（如 L7）
执行时级别 = escalate(bytes, files)

若 执行级别 > 审批级别 → 拒绝（PlanStale）
  示例：审批时 172MB → L7，执行时数据涨到 1557MB → L8
  → 拒绝，要求重新审批
```

### 规模上限

```
破坏性动作（L6+）的选中项总字节数 > max_action_bytes() → 拒绝
默认上限：可通过 WSYS_MAX_ACTION_BYTES 环境变量配置
防止误操作「全选」导致大规模删除
```

---

## 五、审计总结

### 5.1 已接 Runner 的动作（19 个）

| 动作 | 级别 | Runner | 状态 |
|---|---|---|---|
| open_path / reveal_path | L0/L1 | shell_open | ✅ |
| cleanup_apply | L7 | cleanup_apply | ✅ |
| large_files_delete | L7 | large_files_delete | ✅ |
| duplicates_delete | L7 | duplicates_delete | ✅ |
| duplicates_hardlink | L3 | duplicates_hardlink | ✅ |
| history_clear | L7 | history_clear | ✅ |
| privacy_apply | L7 | privacy_apply | ✅ |
| privacy_close_browsers | L3 | privacy_close_browsers | ✅ |
| apps_uninstall | L9 | apps_uninstall | ✅ |
| apps_close | L3/L4 | apps_close | ✅ |
| apps_remove_record | L6 | apps_remove_record | ✅ |
| export_report | L3 | export_report | ✅ |
| maintenance_run | L4 | maintenance_run | ✅ |
| maintenance_cancel | L3 | maintenance_cancel | ✅ |
| browser_homepage_set | L4 | browser_homepage_set | ✅ |
| browser_homepage_policy | L3 | browser_homepage_policy | ✅ |
| browser_homepage_policy_clear | L3 | browser_homepage_policy_clear | ✅ |
| browser_homepage_uia_apply | L4 | browser_homepage_uia_apply | ✅ |

### 5.2 未接 Runner 的动作（9 个）

| 动作 | 级别 | 涉及域 | 优先级 |
|---|---|---|---|
| `startup_disable` | L4 | startup | **P0** |
| `startup_enable` | L4 | startup | **P0** |
| `startup_remove` | L6 | startup | **P0** |
| `settings_optimize` | L4 | settings | **P0** |
| `settings_restore` | L4 | settings | **P0** |
| `explorer_menu_set` | L4 | explorer | **P0** |
| `cleanup_close_apps` | L3 | cleanup | **P0** |
| `leftovers_apply` | L8 | leftovers | P2（平台不支持） |

### 5.3 整体评价

**优点**：
1. **风险分级体系完整**：L0–L10 覆盖从只读到不可逆卸载，每个级别有明确的确认要求
2. **三重安全闸**：页面 cookie → 审批单一次性消费 → 前置校验，AI 无法代点审批
3. **提权委托设计正确**：审批单在提权前不消费，子进程带同一 ID 重走，避免废票
4. **运行时级别升级**：防止审批后数据增长导致影响超出用户预期
5. **规模上限保护**：防止误操作全选导致大规模删除
6. **前置校验 6 项**：存在性、动作支持、可操作、幂等、路径、域阻止
7. **导航动作与执行动作分离**：查看/打开不弹审批窗，体感流畅

**缺点**：
1. **9 个动作 Runner 缺失**：页面上能生成计划但点了没反应（P0 待办）
2. **执行链路未端到端验证**：所有写操作需用户在页面点击，AI 不能代验
3. **类型确认（L9/L10）未实测**：需用户输入文字，未验证输入校验
4. **UAC 提权未端到端验证**：ShellExecuteExW 流程未实测
5. **进度显示粒度**：长任务的进度取决于 Core，可能不够细

### 5.4 完善优先级

| 优先级 | 事项 | 数量 |
|---|---|---|
| **P0** | 补 9 个动作的 Runner | 9 |
| **P1** | 用户端到端点击验证所有已接 Runner 的动作 | 19 |
| **P2** | 补 leftovers_apply runner（或标注不可用） | 1 |
| **P2** | 文档化各动作的限制（HMAC 保护、MSA 排除等） | 若干 |
