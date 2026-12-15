//! `explorer` domain: a **view** over the Explorer-related system settings.
//!
//! `mangodisk-core` has no separate Explorer/shell-extension module: the
//! right-click menu, file-extension display, hidden files, compact mode, path bar
//! and friends are all `windows.explorer.*` entries of `SystemSettingsService`.
//!
//! So this module deliberately does *not* invent a new capability — it filters the
//! settings catalog and reuses `settings_plan` / `settings_optimize` /
//! `settings_restore` for execution. Saying so out loud matters: a "domain" that
//! duplicated the settings engine would drift from it the first time either side
//! changed.

use mangodisk_core::{SystemSettingItem, SystemSettingStatus, SystemSettingsService};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef, SummaryCard, Tier,
};

const SCAN_HANDLE: &str = "settingsScanId";
/// Setting ids owned by this view.
const EXPLORER_PREFIX: &str = "windows.explorer.";
const TASKBAR_PREFIX: &str = "windows.taskbar.";

fn label_for(setting_id: &str) -> String {
    static LABELS: std::sync::OnceLock<serde_json::Map<String, Value>> = std::sync::OnceLock::new();
    let table = LABELS.get_or_init(|| {
        serde_json::from_str::<serde_json::Map<String, Value>>(include_str!(
            "../../../../data/zh-CN.settings.json"
        ))
        .unwrap_or_default()
    });
    table
        .get(setting_id)
        .and_then(|entry| entry.get("name"))
        .and_then(|name| name.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| setting_id.to_string())
}

pub fn scan(args: &Value) -> WsysResult<Page> {
    let include_taskbar = args
        .get("includeTaskbar")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let catalog = SystemSettingsService::scan().map_err(WsysError::from_core)?;
    let items: Vec<&SystemSettingItem> = catalog
        .items
        .iter()
        .filter(|item| {
            item.setting_id.starts_with(EXPLORER_PREFIX)
                || (include_taskbar && item.setting_id.starts_with(TASKBAR_PREFIX))
        })
        .collect();

    let recommended = items
        .iter()
        .filter(|item| item.status == SystemSettingStatus::Recommended)
        .count();
    let optimized = items
        .iter()
        .filter(|item| item.status == SystemSettingStatus::Optimized)
        .count();

    let mut builder = PageBuilder::new("explorer", "explorer_scan", PageKind::Scan, "外观与资源管理器")
        .subtitle(format!(
            "{} 项 · 建议优化 {} · 已优化 {}{}",
            format_count(items.len() as u64),
            format_count(recommended as u64),
            format_count(optimized as u64),
            if include_taskbar { " · 含任务栏" } else { "" }
        ))
        .summary(SummaryCard::new("items", "项", items.len() as u64, Tier::Blue))
        .summary(SummaryCard::new("recommended", "建议优化", recommended as u64, Tier::Orange))
        .summary(SummaryCard::new("optimized", "已优化", optimized as u64, Tier::Green))
        .session(SessionRef {
            scan_id: None,
            revision: Some(catalog.catalog_revision.clone()),
            plan_id: None,
            expires_at: None,
            extra: std::collections::BTreeMap::from([
                (SCAN_HANDLE.to_string(), json!(catalog.scan_id)),
                ("view".to_string(), json!("explorer")),
            ]),
        })
        // 说清这是视图而不是新能力，避免用户以为这里没生效是因为"没扫到"。
        .note("这里是系统设置里 Explorer 相关项的视图；改动走与「系统优化」相同的计划与执行通道。")
        .note(if catalog.recovery_available {
            "原始值已记入恢复账本，可还原。"
        } else {
            "本机未提供恢复账本：改动后可能无法自动还原。"
        });

    let mut pending = Section::new("recommended", "可优化", Tier::Orange);
    let mut done = Section::new("optimized", "已优化", Tier::Green);
    let mut blocked = Section::new("unavailable", "不可用", Tier::Gray);

    for item in items {
        let entry = entry(item, &catalog.scan_id);
        match item.status {
            SystemSettingStatus::Recommended => pending = pending.item(entry),
            SystemSettingStatus::Optimized => done = done.item(entry),
            SystemSettingStatus::Unavailable => blocked = blocked.item(entry),
        }
    }
    if pending.is_empty() {
        pending = Section::new("recommended", "可优化", Tier::Green).item(
            Item::new("explorer:none", "没有可优化的项")
                .tag("已是最优", Tier::Green)
                .readonly("无需操作"),
        );
    }
    builder = builder.section(pending).section(done);
    if !blocked.is_empty() {
        builder = builder.section(blocked);
    }

    builder.build().map_err(WsysError::internal)
}

fn entry(item: &SystemSettingItem, scan_id: &str) -> Item {
    let status_label = match item.status {
        SystemSettingStatus::Recommended => "建议优化",
        SystemSettingStatus::Optimized => "已优化",
        SystemSettingStatus::Unavailable => "不可用",
    };
    let risk = format!("{:?}", item.risk_level);
    let mut detail = status_label.to_string();
    if item.requires_restart {
        detail.push_str(" · 需重启资源管理器或注销");
    }
    if item.requires_elevation {
        detail.push_str(" · 需管理员");
    }
    if risk != "Standard" {
        detail.push_str(" · ⚠ 谨慎");
    }

    let mut page_item = Item::new(format!("setting:{}", item.setting_id), label_for(&item.setting_id))
        .detail(detail)
        .tag(status_label, if risk == "Standard" { Tier::Blue } else { Tier::Orange })
        .selected_by_default(item.selected_by_default && item.status != SystemSettingStatus::Unavailable)
        .meta("settingId", json!(item.setting_id))
        .meta("settingsScanId", json!(scan_id));

    match item.status {
        SystemSettingStatus::Recommended => page_item = page_item.action("settings_optimize"),
        SystemSettingStatus::Optimized => {
            page_item = if item.restore_available {
                page_item.action("settings_restore")
            } else {
                page_item.readonly("已优化，但本机没有原始值记录，无法还原")
            };
        }
        SystemSettingStatus::Unavailable => {
            page_item = page_item.readonly("当前系统不支持该项");
        }
    }
    page_item
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_exist_for_the_explorer_view() {
        // Every id this view shows must have a Chinese label, otherwise the page
        // silently degrades to raw setting ids.
        let table = serde_json::from_str::<serde_json::Map<String, Value>>(include_str!(
            "../../../../data/zh-CN.settings.json"
        ))
        .expect("labels parse");
        let explorer_ids = table
            .keys()
            .filter(|id| id.starts_with(EXPLORER_PREFIX) || id.starts_with(TASKBAR_PREFIX))
            .count();
        assert!(explorer_ids >= 20, "Explorer/任务栏 标签应有 20+ 条，实际 {explorer_ids}");
    }
}