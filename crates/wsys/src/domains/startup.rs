//! `startup` domain: start-up entries, with the two-stage **plan → execute** flow.
//!
//! Unlike the other domains, changing a startup entry cannot be done from the
//! page's item set alone: `mangodisk-core` requires a *plan*.
//!
//! ```text
//! startup_scan  → catalog (scan_id is a STRING, single-slot)
//! startup_plan  → prepare_change(selection) → plan_id, TTL 5 min, single pending slot
//! page approval → execute_change(plan_id)  ← one-shot take, Core re-validates
//! ```
//!
//! Consequences we must respect:
//! * `scan_id` is `startup-<ms>-<rev>`, **not** a number, so it cannot live in
//!   `session.scanId`; it goes into `session.extra.startupScanId`.
//! * A new plan replaces the previous pending plan, and `prepare_change`
//!   re-scans: the planned item set may be **smaller** than requested
//!   (`ItemChanged` / `CatalogExpired` land in `skippedItems`).
//! * Core takes the plan when executing, so a second execute fails — exactly the
//!   one-shot semantics our approval ticket has.

use mangodisk_core::{
    StartupArtifact, StartupCatalog, StartupChangePlan, StartupChangeSelection,
    StartupConfiguredState, StartupControlCapability, StartupDesiredState, StartupService,
    StartupSourceKind, StartupTrustState,
};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef, SummaryCard, Tier, Warning,
};

/// The `scanId` handle for Core (string), kept next to the numeric session id slot.
const SCAN_HANDLE: &str = "startupScanId";

pub fn scan(args: &Value) -> WsysResult<Page> {
    let _ = args;
    let catalog = StartupService::scan().map_err(WsysError::from_core)?;
    build_scan_page(&catalog)
}

/// Build a change plan for the selected items and render it for approval.
pub fn plan(args: &Value) -> WsysResult<Page> {
    let scan_id = args
        .get("scanId")
        .or_else(|| args.get("startupScanId"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 scanId（取 startup_scan 页面的 session.startupScanId）"))?
        .to_string();
    let desired = match args.get("desiredState").and_then(|v| v.as_str()) {
        Some("enabled") => StartupDesiredState::Enabled,
        Some("disabled") => StartupDesiredState::Disabled,
        Some("removed") => StartupDesiredState::Removed,
        other => {
            return Err(WsysError::invalid(format!(
                "desiredState 必须是 enabled/disabled/removed（收到 {other:?}）"
            )))
        }
    };
    // 页面上的 `item.id` 是 `item:<hash>`，而这里要的是裸 hash。
    // 早先只收裸 hash，用户把页面上的 id 原样贴进来会得到
    // 「startup item identifier is invalid」——两种写法都该收。
    let item_ids: Vec<String> = args
        .get("itemIds")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str())
                .map(|value| value.strip_prefix("item:").unwrap_or(value).to_string())
                .collect()
        })
        .unwrap_or_default();
    if item_ids.is_empty() {
        return Err(WsysError::invalid("itemIds 不能为空"));
    }
    if item_ids.len() > 256 {
        return Err(WsysError::invalid(format!(
            "一次最多 256 个条目（当前 {}），请分批",
            item_ids.len()
        )));
    }

    let plan = StartupService::prepare_change(StartupChangeSelection {
        scan_id,
        item_ids,
        desired_state: desired,
    })
    .map_err(WsysError::from_core)?;

    build_plan_page(&plan)
}

/// 把 `windows.registry.run` 这类来源 id 缩成中文短名。
///
/// 来源覆盖那句话要塞下 7 个来源，写全 id 会超长且难读。
fn short_source_name(source_id: &str) -> &str {
    match source_id {
        "windows.registry.run" => "注册表 Run",
        "windows.scheduled_tasks" => "计划任务",
        "windows.services" => "服务",
        "windows.startup_folder.user" => "用户启动夹",
        "windows.startup_folder.common" => "公共启动夹",
        "windows.packaged_startup_tasks" => "商店应用",
        "windows.advanced_autoruns" => "高级自启",
        other => other,
    }
}

fn build_scan_page(catalog: &StartupCatalog) -> WsysResult<Page> {
    let summary = &catalog.summary;
    let mut builder = PageBuilder::new("startup", "startup_scan", PageKind::Scan, "启动项")
        // subtitle 里必须把「状态未知」也说清楚：
        // 否则 enabled + disabled 加起来对不上 item_count，看的人会以为算错了。
        .subtitle(format!(
            "{} 个启动项 · 启用 {} · 禁用 {}{} · 需管理员 {}",
            format_count(summary.item_count),
            format_count(summary.enabled_count),
            format_count(summary.disabled_count),
            if summary.unknown_state_count > 0 {
                format!(" · 状态未知 {}", format_count(summary.unknown_state_count))
            } else {
                String::new()
            },
            format_count(summary.elevation_required_count)
        ))
        .summary(SummaryCard::new("items", "启动项", summary.item_count, Tier::Blue))
        .summary(SummaryCard::new("enabled", "已启用", summary.enabled_count, Tier::Orange))
        .summary(SummaryCard::new("disabled", "已禁用", summary.disabled_count, Tier::Gray))
        .summary(SummaryCard::new(
            "unknown",
            "状态未知",
            summary.unknown_state_count,
            Tier::Gray,
        ))
        .session(SessionRef {
            scan_id: None,
            revision: Some(catalog.catalog_revision.clone()),
            plan_id: None,
            expires_at: None,
            extra: std::collections::BTreeMap::from([
                (SCAN_HANDLE.to_string(), json!(catalog.scan_id)),
                (
                    "complete".to_string(),
                    json!(catalog.complete),
                ),
            ]),
        })
        .note("改动是两段式的：先选条目生成计划（5 分钟内有效），再由你在本页确认后执行。");

    // Warning 的第一个参数会作为加粗前缀显示在页面上（`⚠ 前缀 · 正文`），
    // 所以写给人看的中文，不是内部 code。
    if !catalog.complete {
        builder = builder.warning(Warning::new(
            "扫描不完整",
            "有来源没读全（服务、商店应用、高级自启最常见），逐个来源的条目数与完整度见上方「来源覆盖」",
        ));
    }
    if summary.unknown_state_count > 0 {
        builder = builder.warning(Warning::with_count(
            "状态未知",
            "有些条目查不到启用状态（可能被策略接管，或配置不可读）",
            summary.unknown_state_count,
        ));
    }
    if summary.system_item_count > 0 {
        builder = builder.note(format!(
            "其中 {} 个是系统项：可能只能移除、不能禁用",
            summary.system_item_count
        ));
    }

    // Group by source kind — the Windows start-up surface is what a user thinks in.
    let buckets = [
        (StartupSourceKind::RegistryRun, "注册表 Run", Tier::Blue),
        (StartupSourceKind::StartupFolder, "启动文件夹", Tier::Blue),
        (StartupSourceKind::ScheduledTask, "计划任务", Tier::Blue),
        (StartupSourceKind::Service, "服务", Tier::Blue),
        (StartupSourceKind::PackagedStartupTask, "商店应用任务", Tier::Gray),
        (StartupSourceKind::AdvancedAutoRun, "高级自启", Tier::Gray),
        (StartupSourceKind::BackgroundTask, "后台任务", Tier::Gray),
        (StartupSourceKind::EmbeddedItem, "嵌入项", Tier::Gray),
        (StartupSourceKind::LaunchAgent, "LaunchAgent", Tier::Gray),
        (StartupSourceKind::LaunchDaemon, "LaunchDaemon", Tier::Gray),
        (StartupSourceKind::LoginItem, "登录项", Tier::Gray),
    ];

    for (kind, title, tier) in buckets {
        let entries: Vec<&StartupArtifact> = catalog
            .artifacts
            .iter()
            .filter(|artifact| artifact.source_kind == kind)
            .collect();
        if entries.is_empty() {
            continue;
        }
        let mut section = Section::new(
            format!("source:{:?}", kind),
            // 标题里直接说清"这些里有多少能操作"：489 项里 456 项不可操作，
            // 用户点开一个分区看到一片灰会很困惑。先说清比例，预期就对了。
            {
                let actionable = entries
                    .iter()
                    .filter(|a| {
                        matches!(
                            a.control_capability,
                            StartupControlCapability::Toggleable
                                | StartupControlCapability::ElevationRequired
                                | StartupControlCapability::RemoveOnly
                        )
                    })
                    .count();
                if actionable < entries.len() {
                    format!(
                        "{title}（{} 项 · 可操作 {actionable}）",
                        entries.len()
                    )
                } else {
                    format!("{title}（{}）", entries.len())
                }
            },
            tier,
        );
        for artifact in entries {
            section = section.item(artifact_item(artifact, &catalog.scan_id));
        }
        builder = builder.section(section);
    }

    // 来源覆盖：做成一句 note，不占条目。
    //
    // 早先它是 7 个 readonly item 组成的一个 section，结果页面上
    // 「483 个启动项」和「共 490 项」同时出现 —— 差的 7 条就是这些
    // 扫描元信息（服务读不全、商店任务读不全…），被算成了启动项。
    // 它们不是可操作对象，进计数只会让人以为漏了/多了东西。
    if !catalog.complete && !catalog.coverage.is_empty() {
        let parts: Vec<String> = catalog
            .coverage
            .iter()
            .map(|source| {
                let status = match source.status {
                    mangodisk_core::StartupCoverageStatus::Complete => "完整",
                    mangodisk_core::StartupCoverageStatus::Partial => "部分",
                    _ => "未知",
                };
                format!(
                    "{} {} 项/{}",
                    short_source_name(&source.source_id),
                    source.item_count,
                    status
                )
            })
            .collect();
        builder = builder.note(format!("来源覆盖：{}", parts.join("｜")));
    }

    if catalog.artifacts.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("startup:none", "没有发现启动项")
                    .tag("干净", Tier::Green)
                    .readonly("无需操作"),
            ),
        );
    }

    builder.build().map_err(WsysError::internal)
}

fn artifact_item(artifact: &StartupArtifact, scan_id: &str) -> Item {
    let state_label = match artifact.configured_state {
        StartupConfiguredState::Enabled => "已启用",
        StartupConfiguredState::Disabled => "已禁用",
        StartupConfiguredState::Unknown => "状态未知",
        StartupConfiguredState::NotApplicable => "不适用",
    };
    let tier = match artifact.configured_state {
        StartupConfiguredState::Enabled => match artifact.trust {
            StartupTrustState::System => Tier::Blue,
            StartupTrustState::Verified => Tier::Green,
            StartupTrustState::Unsigned => Tier::Orange,
            StartupTrustState::Invalid => Tier::Red,
            StartupTrustState::Unknown => Tier::Gray,
        },
        StartupConfiguredState::Disabled => Tier::Gray,
        _ => Tier::Gray,
    };

    let mut item = Item::new(format!("item:{}", artifact.item_id), &artifact.display_name)
        .detail(format!(
            "{state_label} · {:?}{}{}",
            artifact.source_kind,
            artifact
                .owner_name
                .as_deref()
                .map(|owner| format!(" · {owner}"))
                .unwrap_or_default(),
            artifact
                .version
                .as_deref()
                .map(|version| format!(" · {version}"))
                .unwrap_or_default(),
        ))
        .tag(state_label, tier)
        .selected_by_default(false)
        .meta("itemId", json!(artifact.item_id))
        .meta("startupScanId", json!(scan_id))
        .meta("sourceKind", json!(format!("{:?}", artifact.source_kind)));

    if let Some(path) = &artifact.configuration_path {
        item = item.path(path.clone());
    }
    if let Some(path) = &artifact.icon_path {
        item = item.meta("iconPath", json!(path));
    }

    // The control matrix comes from Core, not from us: `controlCapability`
    // already encodes what is allowed for this particular entry.
    match artifact.control_capability {
        StartupControlCapability::Toggleable => {
            item = match artifact.configured_state {
                StartupConfiguredState::Enabled => item.action("startup_disable"),
                StartupConfiguredState::Disabled => item.action("startup_enable"),
                _ => item,
            };
        }
        StartupControlCapability::ElevationRequired => {
            item = match artifact.configured_state {
                StartupConfiguredState::Enabled => item.action("startup_disable"),
                StartupConfiguredState::Disabled => item.action("startup_enable"),
                _ => item,
            }
            .tag("需管理员", Tier::Orange);
        }
        StartupControlCapability::RemoveOnly => {
            item = item.tag("仅可移除", Tier::Orange);
        }
        StartupControlCapability::SystemManaged => {
            item = item
                .tag("系统管理", Tier::Gray)
                .readonly("由系统管理，本工具不提供改动");
        }
        StartupControlCapability::PolicyManaged => {
            item = item
                .tag("策略接管", Tier::Gray)
                .readonly("由组策略/管理端接管，改动会被策略覆盖");
        }
        StartupControlCapability::ViewOnly => {
            // 原来只写「Core 判定为只读」—— 那是内部术语，用户看了只会更困惑：
            // 489 项里有 396 项是这个理由，等于什么都没说。
            // 用 artifact 里已有的信息给出具体原因。
            let reason = match artifact.trust {
                mangodisk_core::StartupTrustState::System => {
                    "系统自带组件：本工具只展示，不提供改动"
                }
                mangodisk_core::StartupTrustState::Invalid => {
                    "该启动项指向的文件已损坏或丢失，只能查看"
                }
                mangodisk_core::StartupTrustState::Unsigned => {
                    "该程序未签名，为避免误伤保持只读"
                }
                _ => {
                    if !artifact.removal_supported {
                        "该启动项没有提供安全的禁用/移除方式，只能查看"
                    } else {
                        "由系统或其它程序保护，本工具只做展示"
                    }
                }
            };
            item = item.tag("仅查看", Tier::Gray).readonly(reason);
        }
    }

    if artifact.removal_supported
        && matches!(
            artifact.control_capability,
            StartupControlCapability::RemoveOnly
                | StartupControlCapability::ElevationRequired
                | StartupControlCapability::Toggleable
        )
    {
        item = item.action("startup_remove");
    }
    if artifact.removable_orphan {
        item = item.tag("残留项", Tier::Blue);
    }
    if !artifact.diagnostics.is_empty() {
        item = item.meta(
            "diagnostics",
            json!(artifact
                .diagnostics
                .iter()
                .map(|code| format!("{code:?}"))
                .collect::<Vec<_>>()),
        );
    }
    if let Some(path) = &artifact.configuration_path {
        if crate::paths::is_self_path(path) {
            item = item
                .tag("受保护", Tier::Gray)
                .action_clear()
                .readonly("该配置属于本产品自身，禁止改动")
                .meta("blockReason", json!("selfProtected"));
        }
    }
    item
}

fn build_plan_page(plan: &StartupChangePlan) -> WsysResult<Page> {
    let desired = match plan.desired_state {
        StartupDesiredState::Enabled => "启用",
        StartupDesiredState::Disabled => "禁用",
        StartupDesiredState::Removed => "移除",
    };
    let action_id = match plan.desired_state {
        StartupDesiredState::Enabled => "startup_enable",
        StartupDesiredState::Disabled => "startup_disable",
        StartupDesiredState::Removed => "startup_remove",
    };

    let mut builder = PageBuilder::new(
        "startup",
        "startup_plan",
        PageKind::Detail,
        format!("启动项变更计划 · {desired}"),
    )
    .subtitle(format!(
        "{} 项将变更 · {} 项被跳过",
        plan.items.len(),
        plan.skipped_items.len()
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
            ("desiredState".to_string(), json!(format!("{:?}", plan.desired_state))),
        ]),
    })
    .note(format!(
        "计划 5 分钟内有效（到 {}）。真实执行一次后作废；演练不消耗计划，可反复预演。确认前请核对每一项。",
        chrono::DateTime::from_timestamp_millis(plan.expires_at_ms as i64)
            .map(|dt| dt.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
            .unwrap_or_default()
    ));

    let mut changes = Section::new("changes", "将变更", Tier::Orange);
    for planned in &plan.items {
        let mut item = Item::new(format!("item:{}", planned.item_id), &planned.display_name)
            .detail(format!(
                "{:?} → {desired}{}",
                planned.previous_state,
                if planned.requires_elevation { " · 需管理员" } else { "" }
            ))
            .selected_by_default(true)
            .action(action_id)
            .meta("itemId", json!(planned.item_id))
            .meta("requiresElevation", json!(planned.requires_elevation));
        for warning in &planned.warnings {
            item = item.tag(&format!("{warning:?}"), Tier::Orange);
        }
        changes = changes.item(item);
    }
    if changes.is_empty() {
        changes = Section::new("changes", "将变更", Tier::Green).item(
            Item::new("startup:none", "没有需要变更的条目")
                .tag("无变化", Tier::Gray)
                .readonly("所有选中项都已是目标状态，无需改动"),
        );
    }
    builder = builder.section(changes);

    if !plan.skipped_items.is_empty() {
        let mut skipped = Section::new("skipped", "已跳过", Tier::Gray)
            .desc("这些条目在生成计划时被跳过（已变、已过期或已符合目标）");
        for entry in &plan.skipped_items {
            skipped = skipped.item(
                Item::new(format!("item:{}", entry.item_id), &entry.display_name)
                    .detail(format!("{:?}", entry.reason))
                    .tag("跳过", Tier::Gray)
                    .readonly("不参与本次变更"),
            );
        }
        builder = builder.section(skipped);
    }

    if plan.items.is_empty() && plan.skipped_items.is_empty() {
        builder = builder.warning(Warning::new(
            "计划为空",
            "没有可执行的条目：请回到扫描页重新选，或这些项本来就已是目标状态",
        ));
    }

    builder.build().map_err(WsysError::internal)
}