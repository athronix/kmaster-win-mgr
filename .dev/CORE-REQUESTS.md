# 给 mangodisk-core 的需求清单

> 来源：win-systemmgr-mcp（`wsys`）的整改过程。这 5 条都是 **wsys 侧改不动**的 ——
> 数据要么拿不到、要么语义有歧义，只能在 Core 补。
>
> 每条都按 **现状 → 实测证据 → 为什么需要 → 建议怎么实现** 写。
> 代码路径都标了，实测数据都是本机真实跑出来的。

---

## 总览

| # | 需求 | 严重度 | 改动量 | 影响的功能 |
|---|---|---|---|---|
| 1 | `PrivacyItem` 的 `estimated_bytes` 按文件去重 | **高** | 中 | 隐私清理的"能释放多少"完全不准 |
| 2 | `PrivacyDetailEntry` 加时间戳 | **高** | 小 | 10,843 条浏览记录只能看到 URL，无法判断该不该删 |
| 3 | `AnalysisResult` 暴露 `index_snapshot` | 中 | 小 | `analysis_remainder` 工具存在但永远用不了 |
| 4 | `PrivacyItem` 加 `path` | 低 | 小 | 用户看不到痕迹存在哪个文件 |

**建议顺序**：2 → 1 → 3 → 4。
第 2 条改动最小、收益最直接；第 1 条最影响可信度。

> **原第 3 条「OperationDetails 里的失败项可读」已撤销** —— 那是 wsys 审计时的误判。
> Core 早就把逐项结果放在 `details` 里了（5 种操作类型全都有），是 wsys 一直没读。
> 已由 wsys 侧修复（CL-075），详见文末附录。**这条不用麻烦 Core。**

---

## 需求 1 · `PrivacyItem.estimated_bytes` 按文件去重

### 现状

```rust
// vendor/mangodisk-core/src/.../models.rs:139
pub struct PrivacyItem {
    pub token: String,
    pub source_id: String,
    pub source_name: String,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub category: PrivacyCategory,
    pub kind: PrivacyDataKind,
    pub sensitivity: PrivacySensitivity,
    pub impact: PrivacyImpact,
    pub recommendation: PrivacyRecommendation,
    pub capability: PrivacyCapabilityState,
    pub item_count: u64,
    pub estimated_bytes: u64,      // ← 没有说明这是什么的大小
    pub selected_by_default: bool,
    pub requires_browser_close: bool,
    pub synchronization_may_propagate: bool,
}
```

`estimated_bytes` 是 `u64`，没有注释说明粒度（是"这一类记录占的字节"还是"承载它的文件大小"）。

### 实测证据（本机）

`privacy_scan` 报 Chrome 的 12 个条目：

| 条目 | estimated_bytes |
|---|---|
| 浏览历史 · Google Chrome | **9.1 MB** |
| 下载记录 · Google Chrome | **9.1 MB** |
| 搜索历史 · Google Chrome | **9.1 MB** |
| 浏览器缓存 | 11.7 MB |
| 网站图标缓存 | 3.8 MB |
| 会话 | 2.1 MB |
| Cookie | 0.9 MB |
| 自动填充数据 | 0.5 MB |
| 已保存密码 | 0.3 MB |
| 地址栏快捷项 | 0.1 MB |
| 站点存储 | 0.1 MB |
| 常访问站点 | 0 MB |

Chrome `Default` 目录里的实际文件：

```
History                    9.1 MB      ← 和上面三个 9.1 MB 完全一致
Favicons                   3.8 MB      ← 网站图标缓存
Web Data                   0.5 MB      ← 自动填充
Login Data                 0.3 MB      ← 已保存密码
Network\Cookies            0.9 MB      ← Cookie
Shortcuts                  0.1 MB      ← 地址栏快捷项
History-journal            0 MB
```

Edge 同样：`History` = 6.1 MB，「浏览历史 / 下载记录 / 搜索历史」三项都是 6.1 MB。

**结论**：Chrome 把 `history`、`downloads`、`keyword_search_terms`（搜索词）三张表放在**同一个 `History` SQLite 文件**里。Core 为三类分别报告了**整个文件的大小**，于是 9.1 MB 被算了三次。

### 为什么需要

`privacy_scan` 的 summary 显示「59 类痕迹 · 52,732 条记录 · **约 187 MB**」。

把 187 MB 拆开看（按本机数据）：

- Chrome 12 项之和 = 46.8 MB，其中 **18.2 MB 是重复计算的**（9.1 × 2）
- Edge 12 项之和 = 24.3 MB，其中 **12.2 MB 是重复计算的**（6.1 × 2）
- 合计虚高约 **30 MB（16%）**

而且这个数会误导用户做决定：

1. **承诺了拿不到的空间**。用户看到「187 MB」以为是能释放的量，
   实际执行完 `releasedBytes` 远小于这个（删除 SQLite 里的行不会缩小文件，
   要 `VACUUM` 才回收，而 Core 目前不做）。
2. **优先级判断错误**。WPS 的「应用缓存 103 MB」看起来最大，但如果它也按目录重复报告，
   真实可释放量可能完全不同。
3. **审计价值下降**。wsys 的夜间审计里，我一开始以为「浏览历史 9.1 MB」和
   「下载记录 9.1 MB」是两个独立的 9.1 MB，差点把结论写错。

### 建议怎么实现

**方案 A（推荐）：加一个字段说明粒度**

```rust
pub struct PrivacyItem {
    // ...
    pub estimated_bytes: u64,
    /// 这个数字代表什么。前端据此决定措辞和是否参与汇总。
    pub estimated_bytes_basis: PrivacyBytesBasis,
}

pub enum PrivacyBytesBasis {
    /// 这一类别**独占**的字节数，可以相加
    Exclusive,
    /// 这个数字是**整个承载文件**的大小，同一文件下的多个类别会重复
    SharedFile { file: String },
    /// 量不到（权限不足 / 格式未知）
    Unknown,
}
```

wsys 侧拿到 `SharedFile { file }` 后：
- 汇总时**按 file 去重**（同一个 file 只算一次）
- 每个条目上标「与「下载记录」共用同一个文件」
- `Unknown` 的显示「大小未知」而不是 0

**方案 B（最小改动）：`estimated_bytes` 改为 `Option<u64>`**

量不到或语义不明时给 `None`，wsys 显示「大小未知」。
但这不解决重复计算，只是不再撒谎。

**方案 C：额外给一个 `PrivacySourceFootprint`**

```rust
pub struct PrivacySourceFootprint {
    pub source_id: String,
    pub profile_id: Option<String>,
    /// 这个 source 的数据总占用（各文件之和，去重后）
    pub total_bytes: u64,
    /// 按类别拆分的独占字节；没拆出来的进 `unattributed_bytes`
    pub by_kind: BTreeMap<PrivacyDataKind, u64>,
    pub unattributed_bytes: u64,
}
```

`PrivacyScanResult` 里带一份，wsys 用它做 summary，条目的 `estimated_bytes` 保留作参考。

**我倾向 A**：改动最小、语义最清楚，而且以后加别的"共用文件"场景（比如多 profile 共用缓存）也能用。

---

## 需求 2 · `PrivacyDetailEntry` 加时间戳

### 现状

```rust
// models.rs:198
pub struct PrivacyDetailEntry {
    pub label: String,
    pub item_count: u64,      // 其实这个字段对单条明细总是 1
}
```

只有 `label`（对浏览历史是完整 URL）和 `item_count`。

### 实测证据（本机）

`privacy_details` 查 Chrome 浏览历史：

```
共 10,843 条 · 本页 50 条 · 还有更多

https://rustwiki.org/zh-CN/book/ch07-04-bringing-paths-into-scope-with-the-use-keyword.html
https://rustwiki.org/zh-CN/book/ch07-03-paths-for-referring-to-an-item-in-the-module-tree.html
https://rustwiki.org/zh-CN/book/ch07-02-defining-modules-to-control-scope-and-privacy.html
...
```

**10,843 条记录，每一条只有 URL，没有任何时间信息。**

### 为什么需要

这是**整个隐私功能里最影响可用性的一条**。用户面对这个页面的真实问题是：

> "我要不要清掉浏览历史？"

而只有 URL 列表的话，他无法回答，因为：

1. **看不出新旧**。三年前的 rustwiki 页面和昨天访问的页面长得一样。
   如果用户想「只清三个月前的」，现在的数据完全做不到。
2. **看不出频率**。同一个 URL 出现多次会被合并成一条（`item_count`），
   但不知道这几次是什么时候。
3. **看不出敏感度**。深夜访问的某些页面和上班时访问的技术文档，
   在纯 URL 列表里没有区别 —— 而用户恰恰是靠"时间"来回忆上下文的。

wsys 侧现在的做法是**什么都不做**（因为没数据），页面只有 URL 列表。
用户点进来想确认"这些是什么"，看完还是不知道。

### 建议怎么实现

**方案 A（推荐）：加可选时间字段**

```rust
pub struct PrivacyDetailEntry {
    pub label: String,
    pub item_count: u64,
    /// 最近一次出现的时间。取不到就是 None（有些源只存聚合值）。
    pub last_seen_at_ms: Option<u64>,
    /// 最早一次出现的时间。只有聚合类记录才有。
    pub first_seen_at_ms: Option<u64>,
}
```

**SQLite 源怎么取**（以 Chrome History 为例）：

```sql
-- 浏览历史
SELECT url AS label, COUNT(*) AS item_count,
       MAX(last_visit_time) AS last_seen, MIN(last_visit_time) AS first_seen
FROM urls GROUP BY url ORDER BY last_visit_time DESC;

-- 下载记录
SELECT target_path AS label, COUNT(*) AS item_count,
       MAX(start_time) AS last_seen, MIN(start_time) AS first_seen
FROM downloads GROUP BY target_path;

-- 搜索词
SELECT term AS label, COUNT(*) AS item_count,
       MAX(url_id) AS last_seen      -- 没有直接时间，需要 join urls
FROM keyword_search_terms GROUP BY term;
```

**注意 Chrome 的时间格式**：`last_visit_time` 是 WebKit 时间
（1601-01-01 起的**微秒**），转换：

```rust
fn webkit_to_unix_ms(webkit: i64) -> u64 {
    // 1601-01-01 到 1970-01-01 是 11644473600 秒
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    let secs = webkit / 1_000_000 - EPOCH_DIFF_SECS;
    (secs.max(0) as u64) * 1000 + ((webkit % 1_000_000) as u64 / 1000)
}
```

**Firefox 怎么取**：`moz_places.last_visit_date` 是 Unix 微秒（不是 WebKit 时间）。

**方案 B：只给 `last_seen_at_ms`**

先解决"看不出新旧"这个最痛的点。改动更小。

**我倾向 A**，但 B 也能接受 —— 有 `last_seen` 就能排序，用户至少能删"最近这段时间的"或者"三个月前的"。

---

## 撤销的条目 · `OperationDetails` 里的失败项可读（wsys 自己能做）

> **这一条是我审计时的误判。** Core 早就把逐项结果放在 `details` 里了，
> 是 wsys 的 `history.rs` 一直没读。已由 CL-075 修复，不需要 Core 改动。
>
> 保留这一节是为了记录"当时为什么判断错了"，也给以后审计提个醒：
> **说"Core 缺数据"之前，先把 `details` / `meta` 这类嵌套结构翻到底。**

### 当时的判断（错的）

我看到 `OperationRecord` 只有 `failed_item_count: u64`（失败数），
而 `DeepCleanupOperationDetails` 里看起来只有一个 `cleanup: Option<CleanupOperationDetails>`，
就以为"没有逐项数据"。实测 history_list 也显示「3 项失败」但看不到是哪 3 项，
就下了"需要 Core 补"的结论。

### 实际情况

```rust
// src/cleanup/models.rs:530
pub struct CleanupActionResult {
    pub rule_id: String,
    pub action_kind: CleanupActionKind,
    pub status: CleanupActionStatus,           // Blocked/Previewed/Completed/Partial/Failed
    #[serde(default)]
    pub reason_code: Option<CleanupActionReason>,   // ← 失败原因枚举，9 个变体
    pub bytes_expected: u64,
    pub released_bytes: u64,
    pub affected_item_count: u64,
    pub failed_item_count: u64,
    #[serde(default)]
    pub running_processes: Vec<String>,
}

// src/history/models.rs:54
pub struct CleanupOperationDetails {
    pub selected_rule_ids: Vec<String>,
    pub expected_bytes: u64,
    pub actions: Vec<CleanupActionResult>,   // ← 逐项结果一直在这儿
}
```

而且 `CleanupActionReason` 的注释明确写了
「Stable diagnostic reason **rendered by the UI in the current locale**」——
Core 负责给稳定码，翻译是调用方的责任。wsys 什么都没做。

**而且不止深度清理** —— 五种操作类型全都有逐项结果：

| 类型 | 逐项字段 | 失败标志 | 原因字段 |
|---|---|---|---|
| 深度清理 | `cleanup.actions` | `Failed/Partial/Blocked` | `reason_code` 枚举（9 变体） |
| 大文件 / 重复文件 | `items` | `Failed` | 无（只有 `path`） |
| 隐私清理 | `items` | `Failed/Cancelled` | `failure_reason: Option<String>` |
| 系统优化 | `items` | `Failed` | `failure_reason` 枚举（6 变体） |
| 启动项 | `items` | `Failed` | `failure_reason: Option<String>` |
| 应用卸载 | `applications[].actions[]` | — | 本机无样本，暂未展开 |

### wsys 的修复（CL-075）

`history.rs` 加 `failed_summary()`，按类型摊平失败项，取前 3 条 + "另有 N 项"：

```
改前：完成（有告警） · 释放 0 B · 影响 0 项 · 3 项失败
改后：完成（有告警） · 释放 0 B · 影响 0 项 ·
      未完成：app.wechat-diagnostic-cache（相关程序正在运行）、
              app.wechat-rendering-cache（相关程序正在运行）、
              app.wecom-diagnostic-cache（相关程序正在运行）
```

现在用户一看就知道"是微信/企业微信在跑，关掉再清一次"。

---
## 需求 3 · `AnalysisResult` 暴露 `index_snapshot`

### 现状

```rust
// models.rs
pub struct AnalysisResult {
    /// Binds descendant reads to the index revision that produced this list.
    #[serde(skip)]
    pub(crate) index_snapshot: Option<AnalysisIndexSnapshot>,   // ← pub(crate) + skip
    pub scan_id: u64,
    pub root: String,
    pub truncated: bool,
    pub total_entry_count: usize,
    pub entries: Vec<DirectoryEntryInfo>,
    // ...
}

pub struct AnalysisRemainderRequest {
    pub schema_version: u8,      // = 2
    pub scan_id: u64,
    pub parent_path: String,
    pub visible_paths: Vec<String>,
    pub expected_bytes: u64,
    pub offset: usize,
    pub snapshot_id: Option<u64>,   // ← 需要这个
}
```

### 实测证据（本机）

扫 `%LOCALAPPDATA%\Temp`：

```
635 个直接子项 · 本页只显示 500 个
```

手工调 `analysis_remainder` 补齐剩下的 135 个：

```
INVALID_INPUT · a remainder page requires a snapshot
```

因为 `snapshot_id` 传不进去 —— wsys 拿不到 `index_snapshot`（`pub(crate)` + `#[serde(skip)]`）。

wsys 侧现在的处理（CL-067）：warning 里**不再承诺"可以翻页"**，改成
「要看到其余 135 个，请对子目录逐个分析，或换一个更小的范围重扫」。
这是诚实的，但等于承认 `analysis_remainder` 这个工具**永远用不了**。

### 为什么需要

**大目录的空间分析会静默丢数据。**

`analysis_scan` 的上限是 500 个直接子项。一个目录有 635 个子项时：

- 用户看到 500 项，以为看全了
- 剩下 135 项**没有任何入口**
- 如果那 135 项里有最大的那个目录，用户的分析结论就完全错了

这个不是"体验问题"，是**正确性问题**。

而且 wsys 的 `analysis_remainder` 已经完整实现了（参数校验、分页、页面构建都有），
只差 Core 给一个 `snapshot_id`。

### 建议怎么实现

**方案 A（推荐）：`AnalysisResult` 加一个公开的 `snapshot_id`**

```rust
pub struct AnalysisResult {
    #[serde(skip)]
    pub(crate) index_snapshot: Option<AnalysisIndexSnapshot>,
    /// 这个索引快照的公开标识。拿去填 AnalysisRemainderRequest.snapshot_id。
    /// 快照被回收后这个 id 失效，remainder 会返回明确的错误。
    pub snapshot_id: Option<u64>,
    // ...
}
```

实现上就是 `index_snapshot.as_ref().map(|s| s.id())`。字段本身不用 `pub`，
只暴露 id —— 外部拿不到内部结构，只能做"引用"。

**方案 B：`remainder` 允许省略 `snapshot_id`**

如果 `snapshot_id: None`，Core 自己找当前 `scan_id` 对应的最新快照。
风险：如果快照已经被新的扫描顶掉，可能拿到不一致的数据。

**方案 C：给 `analysis_scan` 加 `offset`/`limit`**

不走快照，直接在扫描时就分页。
但 `AnalysisService::analyze_with_mode_progress` 返回的是一次性的完整结果，
改成流式取数改动很大。

**我倾向 A**：语义最清楚（"这是哪个快照"），而且 `snapshot_id: Option<u64>`
在 request 里已经是可选的，说明设计上本来就打算让调用方传。

---

## 需求 4 · `PrivacyItem` 加 `path`

### 现状

```rust
pub struct PrivacyItem {
    pub token: String,
    pub source_id: String,
    pub source_name: String,
    // ...没有 path
}
```

### 实测证据（本机）

`privacy_scan` 的条目：

```
浏览历史 · Google Chrome · 9.1 MB
```

点「查看」只能看到属性（token、来源、类别），**看不到它存在哪个文件**。
而实际上它存在：

```
C:\Users\towyq\AppData\Local\Google\Chrome\User Data\Default\History
```

### 为什么需要

隐私清理的信任成本比别处高 —— 用户要删的是自己的浏览记录、密码、Cookie。
"我要删的东西在哪"是基本诉求：

1. **可以自己先备份**。Cookie / 已保存密码这类东西，用户可能想先导出一份。
2. **可以自己动手**。有些用户更愿意关掉浏览器、手动删文件，而不是让工具代劳。
3. **可以验证**。"我删完了，去看看文件还在不在" —— 没有路径就做不到。

对比一下别的域：`cleanup_scan` 的每条都给 `path`（虽然只给第一个位置），
`large_files` 给完整路径，`duplicates` 给所有副本的路径。
只有 privacy 完全没有。

### 建议怎么实现

**方案 A（推荐）：加 `paths: Vec<String>`**

```rust
pub struct PrivacyItem {
    // ...
    /// 承载这类痕迹的文件/目录。可能多个（多 profile、多分区）。
    /// 为空表示这类记录不落在文件系统上（如注册表项）。
    pub paths: Vec<String>,
}
```

用 `Vec` 而不是单个 `String`，因为：
- Chrome 有多 profile
- 有些痕迹跨多个文件（History + History-journal）
- 未来可能跨分区

**方案 B：单个 `Option<String>`**

只给主路径。够用，但多 profile 时表达不了。

**我倾向 A**，但 B 也能接受 —— wsys 现在对 `cleanup` 也是只显示第一个路径。

**注意隐私**：路径本身可能包含用户名（`C:\Users\towyq\...`）。
如果 Core 有日志脱敏逻辑，要确保 `paths` 不进日志、不进持久化记录。
（`PrivacySourceCoverage.icon_path` 的注释就是这么说的，对齐它即可。）

---

## 附：不需要 Core 改的部分（仅供参考）

这几条 wsys 自己处理了，不用麻烦 Core：

| 问题 | wsys 的处理 |
|---|---|
| Core 英文诊断直接抛给用户 | `error.rs` 加 `humanize_core_message()` 翻译（CL-066） |
| 「0 B」其实是量不到 | `apps_scan` 显示「大小未知」（CL-072 P2-2） |
| 「Core 判定为只读」是内部术语 | 改成具体原因（CL-068） |
| `supported=false` 要等 40 秒 | Windows 上短路，`probe=true` 才真扫（CL-073） |
| 计划"执行一次后作废"没区分演练 | 补「演练不消耗」说明（CL-072 P2-1） |
| **历史记录只说"3 项失败"** | **读 `details` 展开失败项和原因（CL-075）—— 这条原本被我误判成需要 Core** |

---

## 附：验证这些需求是否实现的方法

每条都给了一个能在本机复现的最小验证步骤。

**需求 1（字节去重）**

```powershell
# Chrome 的 History 文件实际大小
(Get-Item "$env:LOCALAPPDATA\Google\Chrome\User Data\Default\History").Length
# 期望：privacy_scan 里「浏览历史」「下载记录」「搜索历史」三项的
#       estimated_bytes 不再都等于这个数
```

**需求 2（时间戳）**

```powershell
# 调 privacy_details，检查 entries 里有没有 last_seen_at_ms
# 期望：能看到类似 "2026-12-10 14:23" 的时间，而不是只有 URL
```


**需求 3（snapshot_id）**

```powershell
# 1. analysis_scan 一个 >500 子项的目录（%LOCALAPPDATA%\Temp 通常够）
# 2. 从结果里读 snapshot_id
# 3. analysis_remainder 带上它
# 期望：不再报 "a remainder page requires a snapshot"
```

**需求 4（路径）**

```powershell
# 调 privacy_scan，检查条目里有没有 paths
# 期望：Chrome 的浏览历史给出 ...\Default\History
```