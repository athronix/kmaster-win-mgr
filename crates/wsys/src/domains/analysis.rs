//! `analysis` domain: disk space analysis with drill-down.
//!
//! Session model in `mangodisk-core`:
//! * up to **80** analysis sessions in memory, keyed by `scan_id`, no TTL;
//! * the displayed child list is bounded to **500** entries
//!   (`ANALYSIS_VISIBLE_ENTRY_LIMIT`); the rest is reachable through
//!   `analysis_remainder`, which itself keeps only **2** snapshots;
//! * drill-down has no dedicated API — it is "re-analyse with the child as root",
//!   which publishes a **new** `scan_id`.
//!
//! These limits are why the page must carry `session.scanId` and why deleting is
//! restricted to the root's direct children.

use mangodisk_core::{
    AnalysisRemainderRequest, AnalysisResult, AnalysisScanMode, AnalysisService,
};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef,
    SummaryCard, Tier, Warning,
};

/// Core refuses more than this many paths in one analysis delete.
const VISIBLE_ENTRY_LIMIT: usize = 500;

pub fn scan(args: &Value) -> WsysResult<Page> {
    // path 必须显式给出：省略会让 Core 默认扫**系统盘根**，跑几分钟并拖到
    // MCP 客户端超时。schema 标 required 只是客户端提示，这里要真拦。
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| WsysError::invalid("缺少 path：必须指定要分析的目录（不要省略）"))?;
    let path = resolve_root_link(&path)?;
    let refresh = args.get("refresh").and_then(|v| v.as_bool()).unwrap_or(false);
    let mode = match args.get("scanMode").and_then(|v| v.as_str()) {
        Some("fast") => AnalysisScanMode::Fast,
        _ => AnalysisScanMode::Standard,
    };
    let mut exclusions = crate::paths::protected_roots();
    if let Some(extra) = args.get("excludePaths").and_then(|v| v.as_array()) {
        for item in extra.iter().filter_map(|v| v.as_str()) {
            exclusions.push(item.to_string());
        }
    }

    let result = AnalysisService::analyze_with_mode_progress(Some(path), refresh, exclusions, mode, |_| {})
        .map_err(WsysError::from_core)?;
    build_page(&result, false)
}

/// 解析根路径上的 junction / 符号链接，把真实路径交给 Core。
///
/// Core 有一条硬规则：路径里出现 reparse point 就整个拒绝，报
/// `CAPABILITY_MISSING: path contains a link or reparse point`，
/// 还附带「内部诊断信息，可反馈给开发者」—— 对用户是纯噪音。
///
/// 但「路径本身是链接」在 Windows 上是**常见正常配置**：把「文档」「下载」
/// 挪到 D 盘后，`C:\Users\x\Documents` 就是个 Junction（实测本机即是）。
/// 用户想分析的正是它指向的内容，没理由拒绝。
///
/// 所以：只解析**根**这一层（内部子目录遇到链接仍由 Core 跳过并计入
/// 遗漏统计，那才是防循环该管的地方）。
fn resolve_root_link(path: &str) -> WsysResult<String> {
    let p = std::path::Path::new(path);
    if !p.exists() {
        return Err(WsysError::invalid(format!("目录不存在：{path}")));
    }
    // dunce 展开链接并去掉 Windows 的 `\\?\` 前缀（Core 不认那个前缀）。
    match dunce::canonicalize(p) {
        Ok(real) => Ok(real.to_string_lossy().into_owned()),
        // 展开失败就原样传，让 Core 给出它自己的错误（至少路径有效）。
        Err(_) => Ok(path.to_string()),
    }
}

/// Drill into one child directory by re-analysing it as a new root.
///
/// Core has no "list children of node" API, so this publishes a new session. The
/// caller must use the returned `scanId` for any follow-up action.
pub fn children(args: &Value) -> WsysResult<Page> {
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 path（要下钻的目录）"))?;
    if !std::path::Path::new(path).exists() {
        return Err(WsysError::invalid(format!("目录不存在：{path}")));
    }
    let mode = match args.get("scanMode").and_then(|v| v.as_str()) {
        Some("fast") => AnalysisScanMode::Fast,
        _ => AnalysisScanMode::Standard,
    };
    let exclusions = crate::paths::protected_roots();
    let path = resolve_root_link(&path)?;
    let result = AnalysisService::analyze_with_mode_progress(
        Some(path.to_string()),
        true,
        exclusions,
        mode,
        |_| {},
    )
    .map_err(WsysError::from_core)?;
    build_page(&result, true)
}

/// Page through the siblings that the bounded child list omitted.
pub fn remainder(args: &Value) -> WsysResult<Page> {
    let scan_id = args
        .get("scanId")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| WsysError::invalid("缺少 scanId"))?;
    let parent_path = args
        .get("parentPath")
        .and_then(|v| v.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 parentPath"))?;
    let parent_path = resolve_root_link(parent_path)?;
    let visible_paths: Vec<String> = args
        .get("visiblePaths")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if visible_paths.len() > VISIBLE_ENTRY_LIMIT {
        return Err(WsysError::invalid(format!(
            "visiblePaths 最多 {VISIBLE_ENTRY_LIMIT} 条（当前 {}）",
            visible_paths.len()
        )));
    }
    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0);
    let snapshot_id = args.get("snapshotId").and_then(|v| v.as_u64());

    let request = AnalysisRemainderRequest {
        schema_version: AnalysisRemainderRequest::SCHEMA_VERSION,
        scan_id,
        parent_path: parent_path.to_string(),
        visible_paths: visible_paths.clone(),
        // Diagnostics only: Core uses it to detect "the live view changed".
        expected_bytes: args.get("expectedBytes").and_then(|v| v.as_u64()).unwrap_or(0),
        offset: offset as usize,
        snapshot_id,
    };
    let page = AnalysisService::list_remainder(request).map_err(WsysError::from_core)?;
    build_remainder_page(scan_id, &parent_path, &visible_paths, &page)
}

fn build_page(result: &AnalysisResult, drilled: bool) -> WsysResult<Page> {
    let root_name = std::path::Path::new(&result.root)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| result.root.clone());

    let title = if drilled { format!("空间分析 · {root_name}") } else { "空间分析".to_string() };
    let mut builder = PageBuilder::new("analysis", if drilled { "analysis_children" } else { "analysis_scan" }, PageKind::Scan, title)
        .subtitle({
            // `total_entry_count` counts direct children before the bounded
            // projection; `entries` may additionally carry shared-allocation rows,
            // so the two numbers can differ and both are reported.
            let shown = result.entries.len();
            let counted = result.total_entry_count as u64;
            let detail = if shown as u64 == counted {
                format!("直接子项 {counted}")
            } else {
                format!("直接子项 {counted} · 本页 {shown} 项（含共享占用行）")
            };
            format!("{} · 共 {} · {}", result.root, format_bytes(result.total_bytes), detail)
        })
        .summary(SummaryCard::new("total", "合计", format_bytes(result.total_bytes), Tier::Blue))
        .summary(SummaryCard::new(
            "entries",
            "直接子项",
            result.total_entry_count as u64,
            Tier::Blue,
        ))
        .session(SessionRef {
            scan_id: Some(result.scan_id),
            revision: Some(format!("analysis-{}", result.scanned_at_ms)),
            plan_id: None,
            expires_at: None,
            extra: std::collections::BTreeMap::from([(
                "root".to_string(),
                json!(result.root),
            ), (
                "scanMode".to_string(),
                json!(match result.scan_mode {
                    AnalysisScanMode::Standard => "standard",
                    AnalysisScanMode::Fast => "fast",
                }),
            )]),
        });

    if result.truncated {
        let omitted = result.total_entry_count.saturating_sub(result.entries.len());
        builder = builder.warning(Warning::with_count(
            "truncated",
            // 不能说"用 analysis_remainder 翻页" —— Core 的 `index_snapshot` 是
            // pub(crate) 且 #[serde(skip)]，wsys 拿不到，调 remainder 必然报
            // 「a remainder page requires a snapshot」。实测 635 个直接子项只能看到 500 个。
            // 与其指一条走不通的路，不如直接告诉用户可行的做法。
            format!(
                "直接子项太多：共 {} 个，本页只显示占比最大的 {} 个。要看到其余 {} 个，\
                 请对子目录逐个分析，或换一个更小的范围重扫",
                format_count(result.total_entry_count as u64),
                result.entries.len(),
                omitted
            ),
            omitted as u64,
        ));
    }
    if result.skipped_count > 0 {
        builder = builder.warning(Warning::with_count(
            "skipped",
            "扫描中有条目被跳过（无权限或读取失败），大小可能偏小",
            result.skipped_count,
        ));
    }
    let omissions = &result.coverage.omissions;
    let omitted_total = omissions.total();
    if omitted_total > 0 {
        builder = builder.note(format!(
            "覆盖不完整：权限拒绝 {} · 读取错误 {} · 其它 {} —— 显示值可能小于真实占用{}",
            omissions.permission_denied,
            omissions.read_errors,
            omissions.other,
            match result.coverage.elevated {
                Some(false) => "（未提权，系统目录会大量被拒）",
                _ => "",
            }
        ));
    }

    // Sections by share of the root, mirroring the reference product's 20%/5% bands.
    let total = result.total_bytes.max(1);
    let mut dominant = Vec::new();
    let mut medium = Vec::new();
    let mut small = Vec::new();
    for entry in &result.entries {
        let share = entry.bytes as f64 / total as f64;
        if share >= 0.20 {
            dominant.push(entry);
        } else if share >= 0.05 {
            medium.push(entry);
        } else {
            small.push(entry);
        }
    }

    for (id, title, tier, entries, desc) in [
        ("dominant", "占比 ≥20%", Tier::Red, dominant, "少量目录占掉大部分空间，优先看这里"),
        ("medium", "占比 5–20%", Tier::Orange, medium, ""),
        ("small", "占比 <5%", Tier::Blue, small, ""),
    ] {
        if entries.is_empty() {
            continue;
        }
        // 磁盘分析是**只读**视图：不给任何破坏性动作。
        // 规范（winMgr 18-查看动作规范 / 破坏性操作闸门规范）：
        // 分析页只呈现「哪里占空间」，删不删由用户在别的域（如清理）里决定。
        let mut section = Section::new(id, title, tier).desc(desc);
        for entry in entries {
            section = section.item(entry_item(result.scan_id, entry));
        }
        builder = builder.section(section);
    }

    if result.entries.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("analysis:none", "该目录没有可统计的子项")
                    .detail(&result.root)
                    .tag("空", Tier::Gray)
                    .readonly("无需操作"),
            ),
        );
    }

    builder.build().map_err(WsysError::internal)
}

/// 路径风险分级的返回：(级别, 给用户看的一句话)
///
/// `level` 会写进 `meta.criticalLevel`，前端据此决定红色/橙色标签。
type PathRisk = (&'static str, &'static str);

/// 系统路径怎么警告 —— **必须分级**。
///
/// 早先"只要在 `C:\Windows\` 下就警告"的做法，让 WinSxS、System32、Temp、Prefetch
/// 全部显示同一句"删除后系统无法启动"，110 项里 110 项都是红标签 —— 警告变成噪音，
/// 用户反而不会去看。现在分三档：
///
/// * `normal`（不警告）：本来就是垃圾的系统目录（Temp / Logs / Prefetch …）；
/// * `caution`：系统目录，删了可能影响功能；
/// * `critical`：删了系统起不来（Windows 根、System32、WinSxS 本体 …）。
///
/// 依然**不做拦截**：用户是机器的主人，这里只负责把后果说清楚。
fn path_risk(path: &str) -> Option<PathRisk> {
    let lower = path.to_ascii_lowercase();
    let trimmed = lower.trim_end_matches('\\');
    let system_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let sys = format!("{}\\windows", system_drive.to_ascii_lowercase());
    let pf = format!("{}\\program files", system_drive.to_ascii_lowercase());
    let pf86 = format!("{}\\program files (x86)", system_drive.to_ascii_lowercase());
    let pd = std::env::var("ProgramData")
        .unwrap_or_else(|_| format!("{system_drive}\\ProgramData"))
        .to_ascii_lowercase();

    // ── ① 本身就是垃圾的系统目录：不警告（清理它们才是正事）──
    const DISPOSABLE: &[&str] = &[
        "\\temp",
        "\\logs",
        "\\prefetch",
        "\\softwaredistribution\\download",
        "\\winsxs\\temp",
        "\\system32\\logfiles",
        "\\minidump",
        "\\livekernelreports",
        "\\deliveryoptimization",
    ];
    if DISPOSABLE
        .iter()
        .any(|suffix| trimmed.ends_with(suffix) || lower.contains(&format!("{suffix}\\")))
    {
        return None;
    }

    // ── ② 极危：删掉系统就起不来 ──
    const DOOMED: &[&str] = &[
        "\\windows",
        "\\windows\\system32",
        "\\windows\\syswow64",
        "\\windows\\winsxs",
        "\\windows\\installer",
        "\\windows\\assembly",
        "\\windows\\boot",
        "\\windows\\fonts",
        "\\windows\\systemapps",
        "\\windows\\servicing",
        "\\windows\\microsoft.net",
    ];
    // 用 `ends_with` 而不是全等：`trimmed` 带盘符（`c:\windows\system32`），
    // 而清单里写的是不带盘符的后缀。全等比较会让每一条都落空 —— 早先就是这样，
    // critical 档永远是 0 项，System32 只拿到一句无关痛痒的"谨慎"。
    if DOOMED
        .iter()
        .any(|suffix| trimmed.ends_with(suffix))
    {
        return Some((
            "critical",
            "这是 Windows 核心目录，删除后系统无法启动或功能严重缺失",
        ));
    }

    // ── ③ 整卷 ──
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        return Some(("critical", "这是整个磁盘卷，删除会清空该盘全部内容"));
    }

    // ── ④ 系统目录/程序目录：谨慎 ──
    if trimmed == sys {
        return Some(("critical", "这是 Windows 系统目录，删除后系统无法启动"));
    }
    if lower.starts_with(&format!("{sys}\\")) {
        return Some((
            "caution",
            "位于 Windows 系统目录内，删除可能影响系统功能或已装软件",
        ));
    }
    if trimmed == pf || trimmed == pf86 {
        return Some(("caution", "这是已安装程序目录，删除会导致对应软件无法使用"));
    }
    if lower.starts_with(&format!("{pf}\\") ) || lower.starts_with(&format!("{pf86}\\")) {
        return Some(("caution", "位于程序安装目录内，删除会影响对应软件"));
    }
    if trimmed == pd || lower.starts_with(&format!("{pd}\\")) {
        return Some(("caution", "系统共享数据目录，删除可能影响多个程序"));
    }
    None
}

fn entry_item(scan_id: u64, entry: &mangodisk_core::DirectoryEntryInfo) -> Item {
    let kind_label = if entry.is_directory { "目录" } else { "文件" };
    let mut item = Item::new(format!("file:{}", entry.path), &entry.name)
        .detail(format!(
            "{kind_label} · {} · {} 个文件{}",
            format_bytes(entry.bytes),
            format_count(entry.file_count),
            match entry.modified_at_ms {
                Some(ms) => chrono::DateTime::from_timestamp_millis(ms as i64)
                    .map(|dt| format!(
                        " · 修改于 {}",
                        dt.with_timezone(&chrono::Local).format("%Y-%m-%d")
                    ))
                    .unwrap_or_default(),
                None => String::new(),
            }
        ))
        .bytes(entry.bytes)
        .files(entry.file_count)
        .path(entry.path.clone())
        .tag(kind_label, if entry.is_directory { Tier::Blue } else { Tier::Gray })
        .selected_by_default(false)
        // 空间分析是**查看页，不是操作台**：这里不允许出现任何删除/清理动作。
        //
        // 「这个目录占了多少」和「要不要删它」是两件事。前者用眼睛看，
        // 后者必须在清理页那种把后果、进程占用、可恢复性都讲清楚的地方做。
        // 分析页给删除按钮，等于让用户在最缺乏上下文的地方执行最不可逆的操作。
        //
        // 保留的只有两个导航：`view`（查看，前端固定渲染）与 `inspect`（分析此目录）。
        .action_maybe(entry.is_directory, "inspect")
        .meta("path", json!(entry.path))
        .meta("scanId", json!(scan_id));

    // Drill-down is a *tool* (`analysis_children` with this path), not an action:
    // it produces a new page instead of changing the system, and Core implements it
    // as "re-analyse this directory as a root".
    // 系统关键路径：给出明确后果声明（不拦截，但绝不让它看起来像普通清理）。
    if let Some((level, warning)) = path_risk(&entry.path) {
        item = match level {
            "critical" => item.tag("系统关键", Tier::Red),
            _ => item.tag("系统目录", Tier::Orange),
        };
        item = item
            .meta("criticalWarning", json!(warning))
            .meta("criticalLevel", json!(level));
    }

    match entry.size_status {
        mangodisk_core::AnalysisEntrySizeStatus::Partial => {
            item = item.tag("大小不完整", Tier::Orange);
        }
        mangodisk_core::AnalysisEntrySizeStatus::Unavailable => {
            // 只说明"量不出来"，不因此禁止查看：
            // 无权限的目录照样能在资源管理器里打开（必要时由用户审批提权），
            // 早先写"不能作为删除目标"既吓人又和这个页面的职责无关。
            item = item.tag("无法测量", Tier::Gray);
        }
        mangodisk_core::AnalysisEntrySizeStatus::Complete => {}
    }
    // 本产品自己的数据目录：标注一下即可。分析页不提供删除动作，
    // 所以这里不需要"禁止删除"的只读理由（那是清理页的语义）。
    item
}

fn build_remainder_page(
    scan_id: u64,
    parent_path: &str,
    visible_paths: &[String],
    page: &mangodisk_core::AnalysisRemainderPage,
) -> WsysResult<Page> {
    let mut builder = PageBuilder::new(
        "analysis",
        "analysis_remainder",
        PageKind::Detail,
        format!("其余子项 · {parent_path}"),
    )
    .subtitle(format!(
        "共 {} 项 · 本页 {} 项{}",
        page.total_count,
        page.entries.len(),
        match page.next_offset {
            Some(next) => format!(" · 下一页从第 {next} 条开始"),
            None => " · 已到末尾".to_string(),
        }
    ))
    .session(SessionRef {
        scan_id: Some(scan_id),
        revision: None,
        plan_id: None,
        expires_at: None,
        extra: std::collections::BTreeMap::from([
            ("parentPath".to_string(), json!(parent_path)),
            ("snapshotId".to_string(), json!(page.snapshot_id)),
            ("nextOffset".to_string(), json!(page.next_offset)),
            // total 供前端翻页控件显示「已显示到第 N 条 / 共 M 条」。
            ("total".to_string(), json!(page.total_count)),
            // Core 用 visiblePaths 校验"快照作用域是否还是同一个视图"。
            // 每次翻页必须回传**最初那批**路径，而不是当前页的 200 条，
            // 否则报 `the remainder snapshot scope does not match`。
            ("visiblePaths".to_string(), json!(visible_paths)),
        ]),
    });

    let mut section = Section::new("entries", "子项", Tier::Blue);
    for entry in &page.entries {
        section = section.item(entry_item(scan_id, entry));
    }
    if section.is_empty() {
        section = Section::new("empty", "结果", Tier::Green).item(
            Item::new("analysis:none", "没有更多子项")
                .tag("空", Tier::Gray)
                .readonly("无需操作"),
        );
    }
    builder.section(section).build().map_err(WsysError::internal)
}