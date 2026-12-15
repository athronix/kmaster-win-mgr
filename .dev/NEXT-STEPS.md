# 下一步（2026-12-11 更新）

> 上一版是夜间审计后的清单。这一版反映 CL-064…CL-073 的整改结果。

## 已完成（CL-064 → CL-073，10 条）

| CL | 内容 |
|---|---|
| 064 | 三个补法：导出按钮 / 隐私明细 / 切阈值 99s→0s |
| 065 | 三条流程的 plan 入口（settings / startup / privacy） |
| 066 | Core 英文诊断中文化 + 错误码语义修正 |
| 067 | `analysis_scan` 截断提示不再承诺做不到的翻页 |
| 068 | `startup_scan` 只读原因从 1 种→4 种 + 分区标可操作数 |
| 069 | `settings_optimize` 弹窗「可一键还原」→「本机无账本」 |
| 070 | **新功能：浏览器默认首页**（6 个浏览器） |
| 071 | `page_close` 越清越多（瞬态页面）验证通过 |
| 072 | P2 批量 9 项（文案 / 颜色 / 锁滚动 / checkbox 区分 …） |
| 073 | `leftovers_scan` 39s→0.3s + 深色模式 |

**当前状态**：33 个工具、契约自检 14/14、回归 4/4。

---

## 剩下的事

### A. 需要 Core 配合（wsys 侧改不了）

| 项 | 缺什么 |
|---|---|
| **`privacy_scan` 大小重复/低估** | `PrivacyItem` 没有文件级标识，无法去重；`estimated_bytes` 语义不明 |
| **`privacy_details` 缺时间戳** | `PrivacyDetailEntry` 只有 `{label, item_count}` |
| **`privacy_scan` 条目没有 path** | `PrivacyItem` 无路径字段 |
| **`history_list` 看不出哪 3 项失败** | 需要 Core 返回逐项失败原因 |
| **`analysis_remainder` 用不了** | `AnalysisResult.index_snapshot` 是 `pub(crate)` + `#[serde(skip)]` |

前三条如果 Core 加了字段，wsys 这边都是小改动（加 meta + 渲染）。
最后一条：前端 `renderPager` 已经支持 `analysis_remainder`（见 CL-064），
Core 开放 `snapshot_id` 后只需在 `build_page` 的 `session.extra` 补三个字段。

### B. 不需要 Core，但工作量不小

| 项 | 说明 |
|---|---|
| **深色模式的收尾** | 已覆盖 23 个变量 + 抽了 4 个新变量，但还有约 70 处零散硬编码色（tag 边框、hover 底色）在深色下轻微偏亮。要彻底干净需把剩余 100 处全抽成变量 |
| **`renderNextStepBar` 的通用化** | 现在只有 `apps_uninstall_scan` 有"下一步"入口。三个 plan 入口是用 `PLAN_STEPS` 映射实现的（CL-065），两条路径可以合并 |

### C. 待你验证

这一轮改动较多，建议按这个顺序过一遍：

1. **浏览器首页**（新功能）
   - `browser_homepage_scan({})` → 只读，条目无按钮
   - `browser_homepage_scan({url:"https://example.com"})` → 条目出现「设为首页」
   - 点它 → 审批弹窗 → 先演练一次（文件 SHA256 应不变）
   - 关掉浏览器后真实执行 → 检查 `Preferences` 的 `homepage` 字段 + 备份文件

2. **三条流程**（settings / startup / privacy）
   - 勾选 → 「生成…计划」→ 计划页 → 执行按钮（不再是"生成计划"）

3. **深色模式**
   - 你的机器本来就是深色（`prefers-color-scheme: dark`），页面应该直接是深色
   - 重点看：tag 边框、hover 效果、审批弹窗

4. **`leftovers_scan`**
   - 默认应该秒回（0.3s）
   - `probe=true` 才会真扫（约 1.5 分钟）

---

## 我自己踩过的坑（留给下次）

1. **API 可用 ≠ 用户可达** —— 前 10 轮我一直逐个调 API 测，看到数据正常就记"可用"，
   完全没意识到 `privacy_details` 页面上根本没入口。改成"照用户路径走一遍"才发现 7 个断链。

2. **`$args` / `$pid` 是 PowerShell 只读自动变量** —— 写成 `function Call($name, $args)` 时
   调用方传的参数被吞掉，工具收到空对象。表现是报"缺少参数"，让我一度怀疑后端。

3. **验证"数量有没有变多"时要确认自己读的就是那个数量** —— 我用 `CountRows(结果页)`
   当页面总数，但 `page_close` 的结果页只有 1 个条目。

4. **改前端后必须走完整流程验证** —— `PLAN_STEPS` 第一版对**所有页面**生效，
   结果计划页的执行按钮也被换成了「生成变更计划」。光看 scan 页会以为改对了。

5. **区分"注释里的内部术语"和"用户看到的内部术语"** —— `Core` 出现在 `mod.rs` 的
   工具 description 里是合理的（给开发者说明实现边界），出现在页面上就不合理。