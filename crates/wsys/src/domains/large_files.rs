//! `large_files` domain: files above a size threshold, with an approval page.
//!
//! Session model: `mangodisk-core` keeps up to 8 large-file scan sessions in
//! memory, keyed by `scan_id`, no TTL. A 9th scan evicts the oldest, after which a
//! stale `scan_id` yields `SESSION_EXPIRED` — so the page must carry the id it was
//! built from, and `large_files_filter` must hand back its **new** id.

use mangodisk_core::{LargeFileEntry, LargeFileScanMode, LargeFileService, LargeFilesResult};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef, SummaryCard,
    Tier, Warning,
};

const DEFAULT_MIN_BYTES: u64 = 1024 * 1024 * 1024;
/// Core never reports candidates below 50 MiB; the threshold only filters the view.
const CANDIDATE_FLOOR_BYTES: u64 = 50 * 1024 * 1024;

pub fn scan(args: &Value) -> WsysResult<Page> {
    let roots = match args.get("roots").and_then(|v| v.as_array()) {
        Some(list) => list
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect::<Vec<_>>(),
        None => default_roots(),
    };
    if roots.is_empty() {
        return Err(WsysError::invalid("没有可扫描的根目录"));
    }
    // 合并式设计：阈值卡**就在结果页头部**，所以这里用默认阈值（1 GB）直接扫，
    // 用户想换阈值在页面上换即可（前端原地重扫，不跳页）。
    // agent 传了合法数值就按它的来；传非法值明确拒绝。
    let minimum_bytes =
        maybe_minimum_bytes(args)?.unwrap_or(DEFAULT_MIN_BYTES.max(CANDIDATE_FLOOR_BYTES));

    let mut exclusions = crate::paths::protected_roots();
    if let Some(extra) = args.get("excludePaths").and_then(|v| v.as_array()) {
        for path in extra.iter().filter_map(|v| v.as_str()) {
            exclusions.push(path.to_string());
        }
    }

    let result = LargeFileService::find_with_progress(
        roots,
        minimum_bytes,
        LargeFileScanMode::Complete,
        exclusions,
        |_| {},
    )
    .map_err(WsysError::from_core)?;

    build_page(&result)
}

pub fn filter(args: &Value) -> WsysResult<Page> {
    let scan_id = args
        .get("scanId")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| WsysError::invalid("缺少 scanId（取上一次 large_files_scan 的返回）"))?;
    let minimum_bytes =
        maybe_minimum_bytes(args)?.unwrap_or(DEFAULT_MIN_BYTES.max(CANDIDATE_FLOOR_BYTES));
    // Core publishes a NEW session for the filtered view; the caller must use it.
    let result = LargeFileService::filter(scan_id, minimum_bytes).map_err(WsysError::from_core)?;
    build_page(&result)
}

/// 解析 `minimumBytes`：`Ok(None)` 表示"用户还没选阈值"。
///
/// 早先用 `and_then(|v| v.as_u64()).unwrap_or(默认)`：传 `-1`、`"big"`、`null`
/// 都会**静默退回默认阈值** —— 用户以为设了 5 GB，实际还在用 100 MB。
/// 现在：没给 → `None`（出选择卡）；给了但不合法 → 明确拒绝。
fn maybe_minimum_bytes(args: &Value) -> WsysResult<Option<u64>> {
    let Some(raw) = args.get("minimumBytes") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let value = raw.as_u64().ok_or_else(|| {
        WsysError::invalid(format!(
            "minimumBytes 必须是非负整数（字节）；收到 {raw}。例如 1 GiB 写 1073741824"
        ))
    })?;
    Ok(Some(value.max(CANDIDATE_FLOOR_BYTES)))
}

/// 阈值卡上的预设档位。与结果同页渲染：用户点一下就在原地按该阈值重扫。
const THRESHOLD_PRESETS: &[(u64, &str, &str)] = &[
    (100 * 1024 * 1024, "100 MB", "连安装包一起列出来，结果最多"),
    (500 * 1024 * 1024, "500 MB", "跳过常见的安装包体积"),
    (1024 * 1024 * 1024, "1 GB", "只看视频、镜像、虚拟机"),
    (5 * 1024 * 1024 * 1024, "5 GB", "只看超大文件"),
    (10 * 1024 * 1024 * 1024, "10 GB", "只看虚拟机磁盘与备份"),
];

/// 默认扫描根：用户目录；拿不到就退回整个 C 盘。
fn default_roots() -> Vec<String> {
    std::env::var("USERPROFILE")
        .ok()
        .map(|profile| vec![profile])
        .filter(|roots| !roots.is_empty() && std::path::Path::new(&roots[0]).exists())
        .unwrap_or_else(|| vec!["C:\\".to_string()])
}

fn build_page(result: &LargeFilesResult) -> WsysResult<Page> {
    let session = SessionRef {
        scan_id: Some(result.scan_id),
        revision: Some(format!("large-files-{}", result.scanned_at_ms)),
        plan_id: None,
        expires_at: None,
        extra: std::collections::BTreeMap::from([
            (
                "scanMode".to_string(),
                json!(match result.scan_mode {
                    LargeFileScanMode::Quick => "quick",
                    LargeFileScanMode::Complete => "complete",
                }),
            ),
            // 阈值卡与结果在**同一页**：头部渲染阈值选择，点一下原地重扫。
            ("currentThreshold".to_string(), json!(result.minimum_bytes)),
            (
                "thresholds".to_string(),
                json!(THRESHOLD_PRESETS
                    .iter()
                    .map(|(bytes, label, desc)| json!({
                        "minimumBytes": bytes,
                        "label": label,
                        "desc": desc,
                    }))
                    .collect::<Vec<_>>()),
            ),
        ]),
    };

    let mut builder = PageBuilder::new("large_files", "large_files_scan", PageKind::Scan, "大文件")
        .subtitle(format!(
            "{} 个文件 · 合计 {} · 阈值 {}",
            format_count(result.returned_count),
            format_bytes(result.total_bytes),
            format_bytes(result.minimum_bytes)
        ))
        .summary(SummaryCard::new("count", "文件数", result.returned_count, Tier::Blue))
        .summary(SummaryCard::new("bytes", "合计", format_bytes(result.total_bytes), Tier::Orange))
        .session(session);

    if result.truncated {
        builder = builder.warning(Warning::new(
            "truncated",
            "结果已截断（单次最多返回固定条数）；调高阈值再次扫描可以看到更精确的清单",
        ));
    }
    if result.skipped_count > 0 {
        builder = builder.warning(Warning::with_count(
            "skipped",
            "部分文件在扫描过程中被跳过（正在使用或无权限）",
            result.skipped_count,
        ));
    }
    if !crate::paths::is_elevated() {
        builder = builder.note("未以管理员身份运行：系统目录中的大文件可能扫不到或删不掉");
    }

    // Buckets keep the page readable: 10 GiB+, 1 GiB+, rest.
    const HUGE: u64 = 10 * 1024 * 1024 * 1024;
    const BIG: u64 = 1024 * 1024 * 1024;
    let mut huge = Vec::new();
    let mut big = Vec::new();
    let mut rest = Vec::new();
    for entry in &result.entries {
        if entry.bytes >= HUGE {
            huge.push(entry);
        } else if entry.bytes >= BIG {
            big.push(entry);
        } else {
            rest.push(entry);
        }
    }

    // 分档标题要写清**实际区间**：阈值可被用户改（默认 100 MB），
    // 写死"1 GB 以下"会让 100 MB~1 GB 的文件像是"其它杂项"。
    let rest_title = format!(
        "{} – 1 GB",
        format_bytes(result.minimum_bytes),
    );
    let rest_desc = "本次命中阈值、但不到 1 GB 的文件".to_string();
    for (id, title, tier, entries, desc) in [
        ("huge", "10 GB 以上".to_string(), Tier::Red, huge, "通常是虚拟机镜像、备份或视频文件".to_string()),
        ("big", "1–10 GB".to_string(), Tier::Orange, big, "安装包、素材、数据库".to_string()),
        ("rest", rest_title, Tier::Blue, rest, rest_desc),
    ] {
        if entries.is_empty() {
            continue;
        }
        let mut section = Section::new(id, &title, tier).desc(&desc);
        if entries.len() > 1 {
            section = section.action("large_files_delete");
        }
        for entry in entries {
            section = section.item(entry_item(entry));
        }
        builder = builder.section(section);
    }

    if result.entries.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("large_files:none", "没有超过阈值的大文件")
                    .detail(format!("阈值：{}", format_bytes(result.minimum_bytes)))
                    .tag("干净", Tier::Green)
                    .readonly("无需操作"),
            ),
        );
    }

    builder.build().map_err(WsysError::internal)
}

/// 「大」不等于「该删」。虚拟机磁盘、数据库、邮件存档这类文件一旦删掉，
/// 丢的不是"可以再下的安装包"，而是**唯一一份数据**。
///
/// 返回 (级别, 给用户看的一句话)，级别进 `meta.criticalLevel`，前端据此决定
/// 是否强制打字确认。
fn dangerous_large_file(path: &str) -> Option<(&'static str, &'static str)> {
    let lower = path.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    match ext {
        "vhdx" | "vhd" | "vmdk" | "qcow2" | "vdi" | "hds" => Some((
            "critical",
            "虚拟机磁盘：删除后虚拟机里的整个系统和数据一起丢失",
        )),
        "iso" | "img" | "dmg" => Some((
            "caution",
            "磁盘镜像：删除后需要重新下载或重新制作",
        )),
        "bak" | "backup" | "old" | "orig" => Some((
            "caution",
            "备份文件：删除后失去这份还原点",
        )),
        "mdf" | "ldf" | "ibd" | "sqlite" | "sqlite3" | "db" | "accdb" => Some((
            "critical",
            "数据库文件：删除后其中的数据无法恢复",
        )),
        "pst" | "ost" | "mbox" => Some((
            "critical",
            "邮件存档：删除后其中的邮件无法恢复",
        )),
        "tc" | "vera" | "hc" => Some((
            "critical",
            "加密容器：删除后容器内的内容无法恢复",
        )),
        "psd" | "ai" | "prproj" | "aep" | "blend" | "max" => Some((
            "caution",
            "工程源文件：删除后无法再编辑，只能重做",
        )),
        _ => None,
    }
}

fn entry_item(entry: &LargeFileEntry) -> Item {
    let mut item = Item::new(format!("file:{}", entry.path), &entry.name)
        .detail(format!(
            "{}{}",
            entry.parent_path,
            entry
                .modified_at_ms
                .and_then(|ms| chrono::DateTime::from_timestamp_millis(ms as i64))
                .map(|dt| format!(" · 修改于 {}", dt.with_timezone(&chrono::Local).format("%Y-%m-%d")))
                .unwrap_or_default()
        ))
        .bytes(entry.bytes)
        .files(1)
        .path(entry.path.clone())
        .tag(&format_bytes(entry.bytes), Tier::Blue)
        .selected_by_default(false)
        .action("large_files_delete")
        .meta("path", json!(entry.path))
        .meta("bytes", json!(entry.bytes));

    if let Some((level, warning)) = dangerous_large_file(&entry.path) {
        item = match level {
            "critical" => item.tag("数据类", Tier::Red),
            _ => item.tag("谨慎", Tier::Orange),
        };
        item = item
            .meta("criticalWarning", json!(warning))
            .meta("criticalLevel", json!(level));
    }

    if crate::paths::is_self_path(&entry.path) {
        item = item
            .tag("受保护", Tier::Gray)
            .action_clear()
            .readonly("该文件属于本产品自身的数据目录，禁止删除")
            .meta("blockReason", json!("selfProtected"));
    }
    item
}