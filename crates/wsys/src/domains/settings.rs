//! `settings` domain: system preferences (registry writes), via the two-stage flow.
//!
//! Same shape as `startup`: `scan → prepare_change → plan_id → execute_change`.
//! Differences that matter:
//! * the catalog gives only `settingId`, no display name — labels come from
//!   `data/zh-CN.settings.json` (derived, with a fallback to the raw id);
//! * every item has a `riskLevel` and a `restoreAvailable` flag, and the plan is
//!   the only place where "optimize" vs "restore to default" is decided;
//! * `requiresRestart` is a property of the *plan*, so the page must say so
//!   before the user approves.

use mangodisk_core::{
    SystemSettingCategory, SystemSettingChangeSelectionItem, SystemSettingChangeSkipReason,
    SystemSettingItem, SystemSettingSelectionKind, SystemSettingStatus, SystemSettingTargetState,
    SystemSettingsCatalog, SystemSettingsChangePlan, SystemSettingsChangeSelection,
    SystemSettingsService,
};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef, SummaryCard, Tier, Warning,
};

const SCAN_HANDLE: &str = "settingsScanId";

/// `id → 中文名`，构建期内嵌，未知 id 回退为 id 本身。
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
    let _ = args;
    let catalog = SystemSettingsService::scan().map_err(WsysError::from_core)?;
    build_scan_page(&catalog)
}

pub fn plan(args: &Value) -> WsysResult<Page> {
    let scan_id = args
        .get("scanId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 scanId（取 settings_scan 页面的 session.extra.settingsScanId）"))?
        .to_string();
    let target = match args.get("target").and_then(|v| v.as_str()) {
        Some("optimized") | None => SystemSettingTargetState::Optimized,
        Some("default") => SystemSettingTargetState::Default,
        Some(other) => {
            return Err(WsysError::invalid(format!(
                "target 必须是 optimized 或 default（收到 {other}）"
            )))
        }
    };
    let setting_ids: Vec<String> = args
        .get("settingIds")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                // 页面上的 `data-id` / `data-row` 是 `Item::id`，形如
                // `setting:windows.explorer.separate-process`；而 Core 认的是
                // `meta.settingId`，也就是不带前缀的裸 id。
                //
                // 这两个口径不一致会造成：人从页面复制的 id 喂回这里必然
                // `SettingMissing`。同项目的 `startup_plan` 早就用
                // `strip_prefix("item:")` 兼容了两种写法（见 .dev/regression.ps1
                // 的「startup_plan 收 item:id」那条），这里补齐，保持一致。
                .filter_map(|v| {
                    v.as_str()
                        .map(|s| s.strip_prefix("setting:").unwrap_or(s).to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    if setting_ids.is_empty() {
        return Err(WsysError::invalid("settingIds 不能为空"));
    }

    let plan = SystemSettingsService::prepare_change(SystemSettingsChangeSelection {
        scan_id,
        items: setting_ids
            .into_iter()
            .map(|setting_id| SystemSettingChangeSelectionItem { setting_id, target })
            .collect(),
    })
    .map_err(WsysError::from_core)?;

    build_plan_page(&plan)
}

fn build_scan_page(catalog: &SystemSettingsCatalog) -> WsysResult<Page> {
    let summary = &catalog.summary;
    let mut builder = PageBuilder::new("settings", "settings_scan", PageKind::Scan, "系统优化")
        .subtitle(format!(
            "{} 项 · 建议优化 {} · 已优化 {} · 不可用 {}",
            format_count(summary.item_count),
            format_count(summary.recommended_count),
            format_count(summary.optimized_count),
            format_count(summary.unavailable_count)
        ))
        .summary(SummaryCard::new("items", "总项", summary.item_count, Tier::Blue))
        .summary(SummaryCard::new("recommended", "建议优化", summary.recommended_count, Tier::Orange))
        .summary(SummaryCard::new("optimized", "已优化", summary.optimized_count, Tier::Green))
        .summary(SummaryCard::new("unavailable", "不可用", summary.unavailable_count, Tier::Gray))
        .session(SessionRef {
            scan_id: None,
            revision: Some(catalog.catalog_revision.clone()),
            plan_id: None,
            expires_at: None,
            extra: std::collections::BTreeMap::from([
                (SCAN_HANDLE.to_string(), json!(catalog.scan_id)),
                (
                    "recoveryAvailable".to_string(),
                    json!(catalog.recovery_available),
                ),
            ]),
        })
        .note(if catalog.recovery_available {
            "改动会写入系统设置；原始值已记入恢复账本，可在本页用「还原」写回。"
        } else {
            "改动会写入系统设置；注意：本机未提供恢复账本，改动后可能无法一键还原。"
        });

    if !catalog.recovery_available {
        // Warning 的第一个参数会作为加粗前缀显示在页面上（`⚠ 前缀 · 正文`），
        // 所以写给人看的中文，不是内部 code。
        builder = builder.warning(Warning::new(
            "无法自动还原",
            "本机没有恢复账本，写进去的原值没地方存，改完不能一键还原，请逐项确认再动",
        ));
    }

    // Group by category, most user-relevant first.
    let buckets = [
        (SystemSettingCategory::Performance, "性能", Tier::Orange),
        (SystemSettingCategory::Productivity, "效率", Tier::Blue),
        (SystemSettingCategory::Privacy, "隐私", Tier::Orange),
        (SystemSettingCategory::Storage, "存储", Tier::Blue),
        (SystemSettingCategory::Gaming, "游戏", Tier::Blue),
        (SystemSettingCategory::Appearance, "外观", Tier::Gray),
    ];

    for (category, title, tier) in buckets {
        let entries: Vec<&SystemSettingItem> = catalog
            .items
            .iter()
            .filter(|item| item.category == category)
            .collect();
        if entries.is_empty() {
            continue;
        }
        let mut section = Section::new(
            format!("category:{category:?}"),
            format!("{title}（{}）", entries.len()),
            tier,
        );
        for item in entries {
            section = section.item(setting_item(item, &catalog.scan_id));
        }
        builder = builder.section(section);
    }

    if catalog.items.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("settings:none", "没有可显示的设置项")
                    .tag("空", Tier::Gray)
                    .readonly("无需操作"),
            ),
        );
    }

    builder.build().map_err(WsysError::internal)
}

fn setting_item(item: &SystemSettingItem, scan_id: &str) -> Item {
    let status_label = match item.status {
        SystemSettingStatus::Recommended => "建议优化",
        SystemSettingStatus::Optimized => "已优化",
        SystemSettingStatus::Unavailable => "不可用",
    };
    let risk = format!("{:?}", item.risk_level);
    let tier = match item.status {
        SystemSettingStatus::Recommended => match risk.as_str() {
            "Standard" => Tier::Green,
            "Caution" => Tier::Orange,
            "High" => Tier::Red,
            _ => Tier::Green,
        },
        SystemSettingStatus::Optimized => Tier::Green,
        SystemSettingStatus::Unavailable => Tier::Gray,
    };

    let mut detail = status_label.to_string();
    if item.selection_kind == SystemSettingSelectionKind::Custom {
        detail.push_str(" · 可逐项调整");
    }
    if item.requires_restart {
        detail.push_str(" · 需重启或注销");
    }
    if item.requires_elevation {
        detail.push_str(" · 需管理员");
    }
    if item.restore_available {
        detail.push_str(" · 可还原");
    }
    match risk.as_str() {
        "Caution" => detail.push_str(" · ⚠ 谨慎"),
        "High" => detail.push_str(" · ⚠ 高风险"),
        _ => {}
    }

    let mut page_item = Item::new(format!("setting:{}", item.setting_id), label_for(&item.setting_id))
        .detail(detail)
        .tag(status_label, tier)
        .selected_by_default(item.selected_by_default && item.status != SystemSettingStatus::Unavailable)
        .meta("settingId", json!(item.setting_id))
        .meta("settingsScanId", json!(scan_id))
        .meta("riskLevel", json!(risk.clone()))
        .meta("restoreAvailable", json!(item.restore_available));

    match item.status {
        SystemSettingStatus::Unavailable => {
            // 状态标签在上面的 `.tag(status_label, tier)` 里已经加过了
            // （Unavailable 时 status_label 就是"不可用"）。这里再加一次会在页面上
            // 渲染成「不可用 不可用」两个一模一样的灰标 —— 实测 153 项里有 8 项如此。
            page_item = page_item.readonly(
                    item.diagnostic
                        .as_ref()
                        .map(|code| format!("系统不支持或被策略锁定（{code:?}）"))
                        .unwrap_or_else(|| "系统不支持该项".to_string()),
                );
        }
        SystemSettingStatus::Recommended => {
            page_item = page_item.action("settings_optimize");
        }
        SystemSettingStatus::Optimized => {
            if item.restore_available {
                page_item = page_item.action("settings_restore");
            } else {
                page_item = page_item.readonly("已优化，但本机没有原始值记录，无法还原");
            }
        }
    }
    page_item
}

/// 把 Core 的跳过原因翻成人话。
///
/// 直接 `{:?}` 会打出 `SettingMissing` / `AlreadyOptimized` 这种调试名，
/// 页面上就是一行英文枚举 —— 用户看不出「是为什么没变」。
fn skip_reason_label(reason: &SystemSettingChangeSkipReason) -> &'static str {
    match reason {
        SystemSettingChangeSkipReason::AlreadyOptimized => "已是最优状态，无需改动",
        SystemSettingChangeSkipReason::AlreadyDefault => "已是默认值，无需还原",
        SystemSettingChangeSkipReason::CatalogExpired => "扫描结果已过期，请重新扫描",
        SystemSettingChangeSkipReason::SettingChanged => "扫描后该项已被改过，请重新扫描",
        SystemSettingChangeSkipReason::SettingMissing => "系统里查不到该项（可能被移除或改名）",
        SystemSettingChangeSkipReason::StateUnavailable => "当前状态读不到，无法判断是否需要改",
        SystemSettingChangeSkipReason::Unsupported => "系统不支持该项",
    }
}

fn build_plan_page(plan: &SystemSettingsChangePlan) -> WsysResult<Page> {    let target_label = match plan.items.first().map(|item| item.target) {
        Some(SystemSettingTargetState::Default) => "还原为默认",
        _ => "应用优化",
    };
    let action_id = match plan.items.first().map(|item| item.target) {
        Some(SystemSettingTargetState::Default) => "settings_restore",
        _ => "settings_optimize",
    };

    let mut builder = PageBuilder::new(
        "settings",
        "settings_plan",
        PageKind::Detail,
        format!("系统设置变更计划 · {target_label}"),
    )
    .subtitle(format!(
        "{} 项将变更 · {} 项被跳过{}",
        plan.items.len(),
        plan.skipped_items.len(),
        if plan.requires_restart { " · 需要重启" } else { "" }
    ))
    .summary(SummaryCard::new(
        "changes",
        "待变更",
        plan.items.len() as u64,
        Tier::Orange,
    ))
    .summary(SummaryCard::new(
        "skipped",
        "已跳过",
        plan.skipped_items.len() as u64,
        Tier::Gray,
    ))
    .session(SessionRef {
        scan_id: None,
        revision: Some(plan.catalog_revision.clone()),
        plan_id: Some(plan.plan_id.clone()),
        expires_at: chrono::DateTime::from_timestamp_millis(plan.expires_at_ms as i64)
            .map(|dt| dt.to_rfc3339()),
        extra: std::collections::BTreeMap::from([
            (SCAN_HANDLE.to_string(), json!(plan.scan_id)),
            ("requiresRestart".to_string(), json!(plan.requires_restart)),
        ]),
    })
    .note(format!(
        "计划 5 分钟内有效（到 {}）。真实执行一次后作废；演练不消耗计划，可反复预演。",
        chrono::DateTime::from_timestamp_millis(plan.expires_at_ms as i64)
            .map(|dt| dt.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
            .unwrap_or_default()
    ));

    if plan.requires_restart {
        builder = builder.warning(Warning::new(
            "restart",
            "本次变更中有项需要重启或注销后才会完全生效",
        ));
    }

    // 只有当真有东西要改时才出「将变更」分组。
    //
    // 早先 items 为空也硬塞一个「没有需要变更的设置项」条目进「将变更」里 ——
    // 标题说"将变更"、内容说"没有需要变更"，而且 subtitle 已经写了
    // 「0 项将变更」，三处打架。空就是空，不出这个分组。
    if !plan.items.is_empty() {
        let mut changes = Section::new("changes", "将变更", Tier::Orange);
        for planned in &plan.items {
            let extra = match (planned.requires_restart, planned.requires_elevation) {
                (true, true) => " · 需重启 · 需管理员",
                (true, false) => " · 需重启",
                (false, true) => " · 需管理员",
                (false, false) => "",
            };
            changes = changes.item(
                Item::new(
                    format!("setting:{}", planned.setting_id),
                    label_for(&planned.setting_id),
                )
                .detail(format!("{target_label}{extra}"))
                .selected_by_default(true)
                .action(action_id)
                .meta("settingId", json!(planned.setting_id))
                .meta("requiresRestart", json!(planned.requires_restart))
                .meta("requiresElevation", json!(planned.requires_elevation)),
            );
        }
        builder = builder.section(changes);
    }

    if !plan.skipped_items.is_empty() {
        let mut skipped = Section::new("skipped", "已跳过", Tier::Gray)
            .desc("生成计划时被跳过（已符合目标、已变或不可用）");
        for entry in &plan.skipped_items {
            skipped = skipped.item(
                Item::new(
                    format!("setting:{}", entry.setting_id),
                    label_for(&entry.setting_id),
                )
                .detail(skip_reason_label(&entry.reason))
                .tag("跳过", Tier::Gray)
                .readonly("不参与本次变更"),
            );
        }
        builder = builder.section(skipped);
    }

    builder.build().map_err(WsysError::internal)
}