//! `cleanup` domain: deep-clean scan → approval page.
//!
//! The page is the decision surface. Items are rules (not files) because that is
//! the granularity Core validates, owns and executes; source-level selection is a
//! later capability and will arrive as a `detail` page per rule.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::domains::labels;
use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef, SummaryCard,
    Tier, Warning,
};

pub fn scan(args: &Value) -> WsysResult<Page> {
    let volumes = args
        .get("volumes")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    // Never let a rule sweep our own state directory: it holds approvals.json,
    // audit.jsonl and server.json, so deleting it would break every later
    // approval. Same failure mode the reference product hit once
    // (RESEARCH-winMgr-adoptions.md · 教训 故障 1).
    let mut exclusions = crate::paths::protected_roots();
    if let Some(extra) = args.get("excludePaths").and_then(|v| v.as_array()) {
        for path in extra.iter().filter_map(|v| v.as_str()) {
            exclusions.push(path.to_string());
        }
    }

    let result = if volumes.is_empty() {
        mangodisk_core::CleanupScanService::scan_with_exclusions(exclusions, |_| {})
    } else {
        mangodisk_core::CleanupScanService::scan_with_selected_volumes_and_exclusions(
            volumes,
            exclusions,
            |_| {},
        )
    }
    .map_err(WsysError::from_core)?;

    build_page(&result)
}

fn build_page(result: &mangodisk_core::CleanupScanResult) -> WsysResult<Page> {
    let labels = labels::labels();

    // group → section, preserving a deterministic order.
    let mut groups: BTreeMap<i32, (String, &'static str, Vec<&mangodisk_core::ScanRuleResult>)> =
        BTreeMap::new();
    let mut available_total = 0u64;
    let mut selected_bytes = 0u64;
    let mut requires_close = 0usize;
    let mut limited = 0usize;

    for rule in &result.rules {
        if rule.bytes == 0 && !rule.available {
            continue;
        }
        let group_debug = format!("{:?}", rule.group);
        let (id, label, order) = labels::group_label(&group_debug);
        groups
            .entry(order)
            .or_insert_with(|| (id.to_string(), label, Vec::new()))
            .2
            .push(rule);
        available_total += rule.bytes;
        if rule.recommended_selected {
            selected_bytes += rule.bytes;
        }
        if rule.requires_app_close {
            requires_close += 1;
        }
        if matches!(format!("{:?}", rule.status).as_str(), "Limited") {
            limited += 1;
        }
    }

    if groups.is_empty() {
        return empty_page();
    }

    // 先把所有分区建出来，再统计**真正会上屏的项数**做副标题。
    // 早先用 Core 的规则总数：副标题写"80 个"，页面只有 38 行 —— 用户只会怀疑漏了。
    let mut built_sections: Vec<Section> = Vec::new();
    let mut shown_bytes = 0u64;


    for (_order, (id, label, rules)) in groups {
        let all_safe = rules
            .iter()
            .all(|r| matches!(format!("{:?}", r.risk).as_str(), "Safe"));
        let tier = if all_safe { Tier::Green } else { Tier::Orange };
        let mut section = Section::new(id, label, tier);
        if rules.len() > 1 {
            section = section.action("cleanup_apply");
        }

        for rule in rules {
            let name = labels.rule_name(&rule.rule_id);
            let mut detail_parts = vec![format_count(rule.file_count) + " 个文件"];
            if let Some(description) = labels.rule_description(&rule.rule_id) {
                detail_parts.push(description);
            }
            // 多个来源位置时必须说清：下面的 `path` 只是**第一个**位置，
            // 而 `bytes` 是全部位置的总和。实测 pnpm 的「存储缓存 6784 MB」
            // 配的 path 只是 store\v10（5097 MB），差 1687 MB 藏在别的子目录里 ——
            // 不说这一句，用户会以为数字算错了。
            if rule.source_count > 1 {
                detail_parts.push(format!("共 {} 个位置", rule.source_count));
            }
            let risk_debug = format!("{:?}", rule.risk);
            let status_debug = format!("{:?}", rule.status);

            let tier_risk = if risk_debug == "Safe" { Tier::Green } else { Tier::Orange };
            let mut item = Item::new(format!("rule:{}", rule.rule_id), name)
                .detail(detail_parts.join(" · "))
                .bytes(rule.bytes)
                .files(rule.file_count)
                .tag(if risk_debug == "Safe" { "安全" } else { "可恢复" }, tier_risk)
                .selected_by_default(rule.recommended_selected)
                .meta("ruleId", json!(rule.rule_id))
                .meta("category", json!(format!("{:?}", rule.category)))
                .meta("group", json!(format!("{:?}", rule.group)))
                .meta("requiresClose", json!(rule.requires_app_close))
                .meta("sourceCount", json!(rule.source_count));

            if let Some(impact) = labels.rule_impact(&rule.rule_id) {
                item = item.meta("impact", json!(impact));
            }
            if !rule.running_processes.is_empty() {
                item = item
                    .tag("需关闭应用", Tier::Orange)
                    .meta("runningProcesses", json!(rule.running_processes));
            }
            match status_debug.as_str() {
                "RequiresClose" => {
                    item = item.action("cleanup_close_apps");
                }
                "Limited" => {
                    item = item.tag("测量受限", Tier::Gray);
                }
                "RequiresElevation" => {
                    // 不再锁死：执行时会用 UAC 提权（`actions::elevated`）。
                    // 这里只**标注**，让用户知道点下去会弹一次 UAC。
                    // 注意：**不能**插入 blockReason —— model.rs 用 contains_key 判锁定，
                    // 哪怕值是 null 也会把条目锁掉。
                    item = item
                        .tag("需管理员", Tier::Orange)
                        .meta("requiresElevation", json!(true));
                }
                _ => {}
            }

            // 空项直接不展示：bytes==0 表示这台机器上没有这类垃圾，
            // 列出来只会让用户对着一堆勾不动的灰框猜。
            if rule.bytes == 0 && rule.file_count == 0 {
                continue;
            }

            // 「需要提权」不是一个不可选理由：Core 把它标成 selectable=false，
            // 但我们已经能在执行那一刻用 UAC 提权（actions::elevated），
            // 所以这里照样给 cleanup_apply，让用户在页面上先审批。
            let needs_elevation = status_debug == "RequiresElevation";
            if needs_elevation && rule.bytes > 0 {
                item = item.action("cleanup_apply");
            } else if rule.selectable && rule.bytes > 0 {
                item = item.action("cleanup_apply");
            } else if !rule.selectable {
                item = item.readonly("该清理项当前不可安全执行");
            }

            // Second line of defence: even if a rule resolved a path inside our
            // own state/binary directory, refuse it here.
            if rule
                .sources
                .iter()
                .any(|source| crate::paths::is_self_path(&source.path))
            {
                item = item
                    .tag("受保护", Tier::Gray)
                    .action_clear()
                    .readonly("该路径属于本产品自身的数据目录，禁止清理")
                    .meta("blockReason", json!("selfProtected"));
            }

            if let Some(source) = rule.sources.first() {
                item = item.path(source.path.clone());
            } else if let Some(target) = special_view_target(&rule.rule_id) {
                // 虚拟清理项（回收站、系统日志、Docker 缓存……）没有文件系统 sources，
                // 但仍应能"查看"。给它一个小小落点，避免点了只弹属性窗。
                item = item.meta("viewPath", json!(target));
            }

            section = section.item(item);
        }

        // 整块都动不了的分区（Core 判定不可安全执行 / 需要管理员且无动作）
        // 对用户没有任何操作价值，列出来只是一片灰 —— 直接不展示。
        let any_actionable = section.items.iter().any(|item| {
            item.selectable && item.actions.iter().any(|a| a == "cleanup_apply")
        });
        if !any_actionable {
            continue;
        }
        shown_bytes += section
            .items
            .iter()
            .map(|item| item.size.unwrap_or(0))
            .sum::<u64>();
        built_sections.push(section);
    }

    let shown_items: usize = built_sections.iter().map(|s| s.items.len()).sum();

    let mut builder = PageBuilder::new("cleanup", "cleanup_scan", PageKind::Scan, "深度清理")
        .subtitle(format!(
            "{} 个可清理项，预计可释放 {}；默认只勾选安全项",
            shown_items,
            format_bytes(shown_bytes.max(available_total.min(shown_bytes)))
        ))
        .summary(SummaryCard::new("candidates", "候选项", shown_items, Tier::Blue))
        .summary(SummaryCard::new("available", "可释放", format_bytes(available_total), Tier::Green))
        .summary(SummaryCard::new("recommended", "默认勾选", format_bytes(selected_bytes), Tier::Green))
        .session(SessionRef {
            scan_id: None,
            revision: Some(format!("cleanup-{}", result.scanned_at_ms)),
            plan_id: None,
            expires_at: None,
            extra: BTreeMap::from([("cleanupScannedAtMs".to_string(), json!(result.scanned_at_ms))]),
        });

    if requires_close > 0 {
        builder = builder.warning(Warning::with_count(
            "requiresClose",
            "部分清理项需要先关闭相关应用；请在该项上使用「关闭相关应用」",
            requires_close as u64,
        ));
    }
    if limited > 0 {
        builder = builder.warning(Warning::with_count(
            "limited",
            "部分清理项测量不完整（存在被占用或无权限的文件），已按可用部分展示",
            limited as u64,
        ));
    }
    if !crate::paths::is_elevated() {
        builder = builder.note("未以管理员身份运行：需要 SYSTEM 权限的清理项会被跳过");
    }

    for section in built_sections {
        builder = builder.section(section);
    }

    builder.build().map_err(WsysError::internal)
}

/// 虚拟清理项（`special.*`）的「查看」落点。
///
/// 这些规则由 Core 用系统 API 统计（回收站、事件日志……），没有真实 sources 路径。
/// 映射到用户能看懂、能打开的位置；没有合适落点的返回 `None`（前端会退回属性窗）。
fn special_view_target(rule_id: &str) -> Option<String> {
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    match rule_id {
        // 回收站没有文件系统路径，用 shell 命名空间直接打开回收站视图。
        "special.windows-recycle-bin" => Some("shell:RecycleBinFolder".to_string()),
        // 事件日志打开实际的 .evtx 目录比拉起事件查看器更直观：
        // 用户能直接看到、复制、甚至预览这些文件。
        "special.windows-system-logs" => {
            let path = format!("{system_root}\\System32\\winevt\\Logs");
            std::path::Path::new(&path).is_dir().then_some(path)
        }
        "special.windows-internet-cache" => std::env::var("LOCALAPPDATA").ok().map(|base| {
            format!("{base}\\Microsoft\\Windows\\INetCache")
        }).filter(|p| std::path::Path::new(p).is_dir()),
        "special.windows-delivery-optimization" => {
            let path = format!("{system_root}\\SoftwareDistribution\\DeliveryOptimization");
            std::path::Path::new(&path).is_dir().then_some(path)
        }
        _ => None,
    }
}

fn empty_page() -> WsysResult<Page> {
    PageBuilder::new("cleanup", "cleanup_scan", PageKind::Scan, "深度清理")
        .subtitle("没有发现可清理项，系统已经很干净")
        .section(Section::new("empty", "结果", Tier::Green).item(
            Item::new("cleanup:none", "无可清理项")
                .detail("扫描完成，未发现需要清理的缓存或日志")
                .tag("干净", Tier::Green)
                .readonly("无需操作"),
        ))
        .build()
        .map_err(WsysError::internal)
}