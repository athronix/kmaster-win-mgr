//! `duplicates` domain: byte-identical groups, with server-side "keep one" advice.
//!
//! Hard constraints from `mangodisk-core`:
//! * the result session is **single-slot** — a new scan replaces the previous one,
//!   and an old `scan_id` immediately becomes `SESSION_EXPIRED`;
//! * the first result page carries at most **40** groups (`truncated=true` after
//!   that) — the rest must be paged with `page(scan_id, offset, limit)`;
//! * Core only enforces "keep at least one per group" at delete time. **Which one**
//!   to keep is product policy, so it must be computed here and shown as a locked
//!   row. Otherwise a user (or an agent) happily ticks the whole group and the
//!   delete fails late — or worse, keeps the wrong copy.
//!
//! Keep rule (ours, documented): prefer the **oldest** copy (most likely the
//! original), then the shortest path (less likely a stray copy in a temp folder),
//! then the first by name. `Protected` entries are never offered for deletion.

use mangodisk_core::{
    DuplicateEntryDeletePolicy, DuplicateFileEntry, DuplicateFileService, DuplicateGroup,
    DuplicateGroupPage, DuplicateScanLocation, DuplicateScanLocationMode,
};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef,
    SummaryCard, Tier, Warning,
};

const SCAN_HANDLE: &str = "duplicatesScanId";
const PAGE_SIZE: u64 = 40;
const DEFAULT_MIN_BYTES: u64 = 1024;
/// Core's own first-page cap; mirrored so the page can say the same number.
const FIRST_PAGE_GROUPS: usize = 40;

pub fn scan(args: &Value) -> WsysResult<Page> {
    let locations = match args.get("paths").and_then(|v| v.as_array()) {
        Some(list) => list
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .map(|path| DuplicateScanLocation {
                path,
                mode: DuplicateScanLocationMode::Cleanable,
            })
            .collect::<Vec<_>>(),
        None => default_locations(),
    };
    if locations.is_empty() {
        return Err(WsysError::invalid("没有可扫描的位置"));
    }
    let minimum_bytes = args
        .get("minimumBytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_MIN_BYTES);

    let mut exclusions = crate::paths::protected_roots();
    if let Some(extra) = args.get("excludePaths").and_then(|v| v.as_array()) {
        for path in extra.iter().filter_map(|v| v.as_str()) {
            exclusions.push(path.to_string());
        }
    }

    let result = DuplicateFileService::find_paged_with_locations_and_exclusions(
        locations,
        exclusions,
        minimum_bytes,
        |_| {},
        |_batch| {},
    )
    .map_err(WsysError::from_core)?;

    // 首屏只渲染前 FIRST_PAGE_GROUPS 组（Core 可能一次返回全部 322 组）。
    // 下一页起点按"本页实际显示了几组"算 —— 看 Core 的 truncated 会得出 null，
    // 结果 322 组里用户只能看到 40 组且没有翻页入口。
    let groups = &result.groups[..result.groups.len().min(FIRST_PAGE_GROUPS)];
    let total_count = result.total_group_count;
    let first_next = if (total_count as usize) > groups.len() {
        Some(groups.len() as u64)
    } else {
        None
    };
    build_page(
        result.scan_id,
        groups,
        0,
        total_count,
        first_next,
        result.reclaimable_bytes,
        first_next.is_some(),
        Some(&result),
    )
}

pub fn page(args: &Value) -> WsysResult<Page> {
    let scan_id = args
        .get("scanId")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| WsysError::invalid("缺少 scanId（取 duplicates_scan 页面的 session.extra.duplicatesScanId）"))?;
    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0);
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(PAGE_SIZE)
        .clamp(1, 100);

    let page: DuplicateGroupPage = DuplicateFileService::page(scan_id, offset, limit)
        .map_err(|message| {
            // Core returns a plain string here; a stale session is the usual cause.
            if message.contains("expired") || message.contains("not found") {
                WsysError::new(
                    crate::error::ErrorCode::SessionExpired,
                    "重复文件会话已失效（单槽：新扫描会顶掉旧的），请重新扫描",
                )
            } else {
                WsysError::internal(format!("读取重复文件分页失败: {message}"))
            }
        })?;

    let reclaimable: u64 = page.groups.iter().map(|group| group.reclaimable_bytes).sum();
    build_page(
        page.scan_id,
        &page.groups,
        page.offset,
        page.total_count,
        page.next_offset,
        reclaimable,
        page.next_offset.is_some(),
        None,
    )
}

fn default_locations() -> Vec<DuplicateScanLocation> {
    std::env::var("USERPROFILE")
        .ok()
        .map(|profile| {
            vec![DuplicateScanLocation {
                path: profile,
                mode: DuplicateScanLocationMode::Cleanable,
            }]
        })
        .filter(|locations| !locations.is_empty())
        .unwrap_or_else(|| {
            vec![DuplicateScanLocation {
                path: "C:\\".to_string(),
                mode: DuplicateScanLocationMode::Cleanable,
            }]
        })
}

/// Which entry to keep. Oldest wins; then shortest path; then lexicographic name.
fn choose_keep(entries: &[DuplicateFileEntry]) -> Option<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.delete_policy == DuplicateEntryDeletePolicy::Cleanable)
        .min_by(|(_, left), (_, right)| {
            left.modified_at_ms
                .unwrap_or(u64::MAX)
                .cmp(&right.modified_at_ms.unwrap_or(u64::MAX))
                .then(left.path.len().cmp(&right.path.len()))
                .then(left.path.cmp(&right.path))
        })
        .map(|(index, _)| index)
}

#[allow(clippy::too_many_arguments)]
fn build_page(
    scan_id: u64,
    groups: &[DuplicateGroup],
    offset: u64,
    total_count: u64,
    next_offset: Option<u64>,
    reclaimable_bytes: u64,
    truncated: bool,
    full: Option<&mangodisk_core::DuplicateFilesResult>,
) -> WsysResult<Page> {
    let mut builder = PageBuilder::new(
        "duplicates",
        if offset == 0 { "duplicates_scan" } else { "duplicates_page" },
        PageKind::Scan,
        "重复文件",
    )
    .subtitle(match full {
        Some(result) => format!(
            "{} 组重复 · 可释放 {} · 扫过 {} 个文件",
            format_count(result.total_group_count),
            format_bytes(result.reclaimable_bytes),
            format_count(result.scanned_file_count)
        ),
        None => format!(
            "第 {} 组起 · 共 {} 组 · 本页可释放 {}",
            offset,
            format_count(total_count),
            format_bytes(reclaimable_bytes)
        ),
    })
    .summary(SummaryCard::new("groups", "重复组", total_count, Tier::Orange))
    .summary(SummaryCard::new("reclaimable", "可释放", format_bytes(reclaimable_bytes), Tier::Orange))
    .session(SessionRef {
        scan_id: Some(scan_id),
        revision: None,
        plan_id: None,
        expires_at: None,
        extra: std::collections::BTreeMap::from([
            (SCAN_HANDLE.to_string(), json!(scan_id)),
            ("offset".to_string(), json!(offset)),
            ("total".to_string(), json!(total_count)),
            // 前端 `.pager` 靠 nextOffset 决定是否显示「下一页」。
            // 早先只给了 offset，322 组里用户只能看到前 40 组，没有任何翻页入口。
            ("nextOffset".to_string(), json!(next_offset)),
            // 分页工具的形态与分析翻页不同：duplicates_page 只要 scanId + offset。
            ("pageTool".to_string(), json!("duplicates_page")),
        ]),
    })
    .note("每组已锁定一份「保留项」，其余可勾选删除；保留项的挑选规则：最旧优先 → 路径最短 → 名称序。");

    if let Some(result) = full {
        if result.skipped_count > 0 {
            builder = builder.warning(Warning::with_count(
                "skipped",
                "扫描中有文件被跳过（无权限或正在使用）",
                result.skipped_count,
            ));
        }
        if !result.protected_roots.is_empty() {
            builder = builder.note(format!(
                "{} 个位置被标记为受保护（只作为保留方，不会被删）",
                result.protected_roots.len()
            ));
        }
    }
    if truncated {
        builder = builder.warning(Warning::new(
            "truncated",
            format!(
                "只显示前 {} 组（首屏上限）；用 duplicates_page 带 offset 继续翻页",
                FIRST_PAGE_GROUPS
            ),
        ));
    }

    // Directory groups first: they are the ones people misjudge.
    let (dirs, files): (Vec<&DuplicateGroup>, Vec<&DuplicateGroup>) = groups
        .iter()
        .partition(|group| is_directory_group(group));

    for (id, title, tier, list, desc) in [
        (
            "directory",
            "重复目录组",
            Tier::Red,
            dirs,
            "整目录内容相同：删除前请确认里面没有你还要的东西",
        ),
        ("file", "重复文件组", Tier::Orange, files, ""),
    ] {
        if list.is_empty() {
            continue;
        }
        let mut section = Section::new(id, format!("{title}（{}）", list.len()), tier).desc(desc);
        if list.len() > 1 {
            section = section.action("duplicates_delete");
        }
        for group in list {
            section = section.item(group_item(group));
        }
        builder = builder.section(section);
    }

    if groups.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("duplicates:none", "没有找到内容完全相同的文件")
                    .tag("干净", Tier::Green)
                    .readonly("无需操作"),
            ),
        );
    }

    builder.build().map_err(WsysError::internal)
}

/// "重复"不等于"多余的副本"。
///
/// 实测扫出 `shim.exe` 151 份（scoop 的 shims 目录）—— 那是给每个应用建的
/// 命令入口，删掉 150 个等于把 scoop 装的命令全废了。同类还有
/// `node_modules`、`site-packages`、`.git`、`WinSxS` 硬链接。
///
/// 返回 (级别, 给用户看的一句话)，级别进 `meta.criticalLevel`。
fn structural_duplicate(path: &str, copies: usize) -> Option<(&'static str, &'static str)> {
    let lower = path.to_ascii_lowercase();
    let has = |needle: &str| lower.contains(needle);

    if has("\\windows\\winsxs\\") || has("\\winsxs\\") {
        return Some((
            "critical",
            "WinSxS 里大量文件是硬链接，删了会破坏系统组件（且几乎不释放空间）",
        ));
    }
    if has("\\scoop\\") && has("\\shims\\") {
        return Some((
            "critical",
            "scoop 的 shims 目录：每个应用一个命令入口，删除后对应命令立即失效",
        ));
    }
    if has("\\node_modules\\") {
        return Some((
            "caution",
            "node_modules：由 package.json 决定，删了需重新 npm install；不同包的依赖不能互删",
        ));
    }
    if has("\\site-packages\\") || has("\\dist-packages\\") {
        return Some((
            "caution",
            "Python 包目录：不同环境的依赖各自独立，交叉删除会让某一侧导入失败",
        ));
    }
    if has("\\.git\\") || has("\\.hg\\") || has("\\.svn\\") {
        return Some((
            "critical",
            "版本库内部对象：删除会损坏仓库，且这些对象通常是必需的",
        ));
    }
    if has("\\python3") && has("\\scripts\\") {
        return Some((
            "caution",
            "Python Scripts 目录：每个环境各有一套入口脚本，删了对应环境无法直接调用命令",
        ));
    }
    if has("\\appdata\\local\\packages\\") {
        return Some((
            "caution",
            "应用私有数据（UWP/MSIX 包）：同名文件常是同款应用的隔离副本，删除会导致应用异常",
        ));
    }
    // 同一个文件名出现 50 份以上，几乎必然是"结构性复制"而不是"用户攒出来的垃圾"。
    if copies >= 50 {
        return Some((
            "caution",
            "同名文件出现 50 份以上：通常由某个工具批量生成，批量删除前请先确认它的用途",
        ));
    }
    None
}

fn group_item(group: &DuplicateGroup) -> Item {
    let keep = choose_keep(&group.entries);
    let keep_name = keep
        .and_then(|index| group.entries.get(index))
        .map(|entry| entry.path.clone())
        .unwrap_or_else(|| "（无可保留项）".to_string());

    let mut item = Item::new(format!("group:{}", group.id), group_title(group))
        .detail(format!(
            "{} 份副本 · 每份 {} · 可释放 {}",
            group.entries.len(),
            format_bytes(group.bytes_per_file),
            format_bytes(group.reclaimable_bytes)
        ))
        .bytes(group.reclaimable_bytes)
        .files(group.file_count_per_entry * group.entries.len() as u64)
        .tag(
            if is_directory_group(group) { "目录组" } else { "文件组" },
            if is_directory_group(group) { Tier::Red } else { Tier::Orange },
        )
        .selected_by_default(false)
        .meta("groupId", json!(group.id))
        .meta("keepPath", json!(keep_name))
        ;

    // 位置：重复组本身没有单一 path，但用户必须知道"这些文件在哪"。
    // 取第一份**可删除副本**的路径（没有则用保留项），
    // 页面据此显示位置行，「查看」也能定位过去。
    let sample_path = group
        .entries
        .iter()
        .find(|entry| entry.delete_policy == DuplicateEntryDeletePolicy::Cleanable)
        .map(|entry| entry.path.clone())
        .or_else(|| {
            group
                .entries
                .first()
                .map(|entry| entry.path.clone())
        });
    if let Some(sample) = sample_path.clone() {
        item = item.path(sample);
    }
    // 结构性命中：先打标签，再决定是否保留删除动作。
    let structural = sample_path
        .as_deref()
        .or_else(|| group.entries.first().map(|e| e.path.as_str()))
        .and_then(|path| structural_duplicate(path, group.entries.len()));
    if let Some((level, warning)) = structural {
        item = match level {
            "critical" => item.tag("会坏功能", Tier::Red),
            _ => item.tag("谨慎", Tier::Orange),
        };
        item = item
            .meta("criticalWarning", json!(warning))
            .meta("criticalLevel", json!(level));
    }

    if group.entries.len() > 1 {
        // 两个动作语义不同，都该给：
        //   删除   —— 副本消失，腾出空间；
        //   硬链接 —— 所有路径都还在，数据只留一份，删哪个路径都不影响别的。
        item = item
            .action("duplicates_hardlink")
            .action("duplicates_delete");
    }

    // Entry rows let a human see exactly which copy is kept.
    let mut extra_entries = Vec::new();
    for (index, entry) in group.entries.iter().enumerate() {
        let is_keep = keep == Some(index);
        let protected = entry.delete_policy == DuplicateEntryDeletePolicy::Protected;
        let label = if is_keep {
            "保留项"
        } else if protected {
            "受保护"
        } else {
            "副本"
        };
        extra_entries.push(json!({
            "path": entry.path,
            "bytes": entry.allocated_bytes,
            "modifiedAtMs": entry.modified_at_ms,
            "role": label,
            "selectable": !is_keep && !protected,
        }));
    }
    item = item.meta("entries", json!(extra_entries));

    // Nothing selectable in the group → the group itself must not offer a delete.
    if group
        .entries
        .iter()
        .filter(|entry| entry.delete_policy == DuplicateEntryDeletePolicy::Cleanable)
        .count()
        <= 1
    {
        item = item
            .action_clear()
            .readonly("该组只剩一份可删副本或全部受保护，无法安全释放空间")
            ;
    }
    item
}

/// `DuplicateGroupKind` is not re-exported, so classify from its Debug form.
fn is_directory_group(group: &DuplicateGroup) -> bool {
    format!("{:?}", group.kind).contains("Directory")
}

fn group_title(group: &DuplicateGroup) -> String {
    let first = group
        .entries
        .first()
        .map(|entry| entry.name.clone())
        .unwrap_or_else(|| group.id.clone());
    if is_directory_group(group) {
        format!("{first}（目录）")
    } else {
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, modified: Option<u64>, policy: DuplicateEntryDeletePolicy) -> DuplicateFileEntry {
        DuplicateFileEntry {
            name: path.rsplit('\\').next().unwrap_or(path).to_string(),
            path: path.to_string(),
            parent_path: String::new(),
            bytes: 10,
            allocated_bytes: 10,
            modified_at_ms: modified,
            delete_policy: policy,
        }
    }

    #[test]
    fn keep_prefers_the_oldest_copy() {
        let entries = vec![
            entry("C:\\b\\same.txt", Some(200), DuplicateEntryDeletePolicy::Cleanable),
            entry("C:\\a\\same.txt", Some(100), DuplicateEntryDeletePolicy::Cleanable),
        ];
        assert_eq!(choose_keep(&entries), Some(1), "应保留更旧的一份");
    }

    #[test]
    fn keep_never_picks_a_protected_entry() {
        let entries = vec![
            entry("C:\\a\\same.txt", Some(100), DuplicateEntryDeletePolicy::Protected),
            entry("C:\\bb\\same.txt", Some(200), DuplicateEntryDeletePolicy::Cleanable),
        ];
        assert_eq!(choose_keep(&entries), Some(1));
    }

    #[test]
    fn keep_falls_back_to_shortest_path_when_time_is_unknown() {
        let entries = vec![
            entry("C:\\very\\long\\path\\same.txt", None, DuplicateEntryDeletePolicy::Cleanable),
            entry("C:\\same.txt", None, DuplicateEntryDeletePolicy::Cleanable),
        ];
        assert_eq!(choose_keep(&entries), Some(1));
    }
}