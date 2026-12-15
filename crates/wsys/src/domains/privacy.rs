//! `privacy` domain: browsing/activity traces, with the browser-close choreography.
//!
//! This is the only domain with a **conditional extra human step**:
//!
//! ```text
//! privacy_scan   → items (token, capability, requiresBrowserClose)
//! privacy_plan   → prepare(scan_id, tokens) → plan_id + browser_close_requirements
//!   └─ if requiresBrowserClose:
//!        privacy_close_browsers(plan_id)      ← the user must approve closing browsers
//! privacy_apply  → execute(plan_id)           ← one-shot, plan consumed
//! ```
//!
//! Why the extra step exists: browser databases (history, cookies) are locked while
//! the browser runs, so Core refuses to clean them. Closing a browser can lose
//! unsaved form data — that is a *separate* consent, not a detail hidden inside
//! "clean traces". So it gets its own action, its own approval, and its own
//! warning text.

use mangodisk_core::{
    ApplicationCloseMode, PrivacyBrowserCloseRequest, PrivacyCapabilityState, PrivacyCategory,
PrivacyExecutionPlan, PrivacyExecutionRequest, PrivacyExecutionRunRequest,
    PrivacyItem, PrivacyScanRequest, PrivacyScanResult, PrivacyService,
    PrivacyTimeRange,
};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef, SummaryCard,
    Tier, Warning,
};

const SCAN_HANDLE: &str = "privacyScanId";

pub fn scan(args: &Value) -> WsysResult<Page> {
    let time_range = match args.get("timeRange").and_then(|v| v.as_str()) {
        Some("lastHour") => PrivacyTimeRange::LastHour,
        Some("today") => PrivacyTimeRange::Today,
        Some("lastSevenDays") => PrivacyTimeRange::LastSevenDays,
        Some("allTime") | None => PrivacyTimeRange::AllTime,
        Some(other) => {
            return Err(WsysError::invalid(format!(
                "timeRange 必须是 lastHour/today/lastSevenDays/allTime（收到 {other}）"
            )))
        }
    };
    let result = PrivacyService::scan(PrivacyScanRequest { time_range }).map_err(WsysError::from_core)?;
    build_scan_page(&result)
}

/// Build the execution plan for the selected tokens.
pub fn plan(args: &Value) -> WsysResult<Page> {
    let scan_id = args
        .get("scanId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 scanId（取 privacy_scan 页面的 session.extra.privacyScanId）"))?
        .to_string();
    let tokens: Vec<String> = args
        .get("tokens")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if tokens.is_empty() {
        return Err(WsysError::invalid("tokens 不能为空"));
    }

    let plan = PrivacyService::prepare(PrivacyExecutionRequest { scan_id, tokens })
        .map_err(WsysError::from_core)?;
    build_plan_page(&plan)
}

/// 看清某个隐私项到底包含什么（**只读**，翻页）。
///
/// 清除前最该看的就是这个：Core 的扫描结果只给聚合计数，细节另走一条只读通道。
/// `label` 可能含私密数据（浏览标题、账号名），因此只在本页展示、不落任何日志。
pub fn details(args: &Value) -> WsysResult<Page> {
    let scan_id = args
        .get("scanId")
        .and_then(|value| value.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 scanId（取 privacy_scan 页面的 session.extra.privacyScanId）"))?
        .to_string();
    let token = args
        .get("token")
        .and_then(|value| value.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 token（隐私项条目上的 token）"))?
        .to_string();
    let offset = args.get("offset").and_then(|value| value.as_u64()).unwrap_or(0);
    let limit = args
        .get("limit")
        .and_then(|value| value.as_u64())
        .unwrap_or(50)
        .clamp(1, 200) as u32;
    // 隐私门：默认不返回 label（URL/域名等私密数据）。
    // 需要明细时显式传 includeLabels=true，并在审计日志中标记"敏感读取"。
    let include_labels = args
        .get("includeLabels")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

    let page = PrivacyService::details(mangodisk_core::PrivacyDetailsRequest {
        scan_id: scan_id.clone(),
        token: token.clone(),
        offset,
        limit,
    })
    .map_err(WsysError::from_core)?;

    let mut builder = PageBuilder::new(
        "privacy",
        "privacy_details",
        PageKind::Detail,
        "隐私项明细",
    )
    .subtitle(format!(
        "共 {} 条 · 本页 {} 条{}{}{}",
        format_count(page.total_item_count),
        page.entries.len(),
        if offset > 0 { format!(" · 从第 {offset} 条起") } else { String::new() },
        if page.next_offset.is_some() { " · 还有更多" } else { "" },
        if !include_labels { " · 标签已隐藏" } else { "" }
    ))
    .summary(SummaryCard::new("total", "总条目", page.total_item_count, Tier::Blue))
    .session(SessionRef {
        scan_id: None,
        revision: None,
        plan_id: None,
        expires_at: None,
        extra: std::collections::BTreeMap::from([
            (SCAN_HANDLE.to_string(), json!(scan_id)),
            ("token".to_string(), json!(token)),
            ("offset".to_string(), json!(offset)),
            (
                "nextOffset".to_string(),
                json!(page.next_offset),
            ),
            ("includeLabels".to_string(), json!(include_labels)),
            // 前端 renderPager 靠这个字段决定调哪个工具、传什么参数。
            // 缺了它，分页器会 fallback 到 analysis_remainder（工具名错、参数空），
            // 表现为"按钮能点但永远没反应"——用户只能看到前 50 条。
            ("pageTool".to_string(), json!("privacy_details")),
        ]),
    })
    // 明细含私密内容：只在本页显示，不写日志、不进导出的默认字段。
    .note("这些内容属于私密数据：只在本页显示，不写日志。翻页请带 offset。");

    let mut section = Section::new("entries", "条目", Tier::Blue);
    // id 用序号而不是 label：label 可能重复（同一 URL 访问多次），
    // 而页面要求 item id 唯一 —— 否则整页构建失败。
    for (index, entry) in page.entries.iter().enumerate() {
        // 隐私门：默认不返回 label，只显示条数。
        let display_label = if include_labels {
            entry.label.as_str()
        } else {
            "（标签已隐藏）"
        };
        section = section.item(
            Item::new(
                format!("detail:{offset}:{index}"),
                display_label,
            )
            .detail(format!("{} 条", format_count(entry.item_count)))
            .tag("只读", Tier::Gray)
            .readonly("明细仅供查看"),
        );
    }
    if page.entries.is_empty() {
        section = section.item(
            Item::new("privacy:no-details", "没有明细")
                .tag("空", Tier::Gray)
                .readonly("该隐私项在当前时间范围内没有可列出的条目"),
        );
    }
    builder = builder.section(section);

    builder.build().map_err(WsysError::internal)
}

fn build_scan_page(result: &PrivacyScanResult) -> WsysResult<Page> {
    let total_bytes: u64 = result.items.iter().map(|item| item.estimated_bytes).sum();
    let total_items: u64 = result.items.iter().map(|item| item.item_count).sum();
    let running = result
        .items
        .iter()
        .filter(|item| item.capability == PrivacyCapabilityState::BrowserRunning)
        .count();

    let mut builder = PageBuilder::new("privacy", "privacy_scan", PageKind::Scan, "隐私痕迹")
        .subtitle(format!(
            "{} 类痕迹 · {} 条记录 · 约 {}{}",
            format_count(result.items.len() as u64),
            format_count(total_items),
            format_bytes(total_bytes),
            if running > 0 { " · 有浏览器正在运行" } else { "" }
        ))
        .summary(SummaryCard::new("kinds", "痕迹类型", result.items.len() as u64, Tier::Blue))
        .summary(SummaryCard::new("records", "记录数", total_items, Tier::Blue))
        .summary(SummaryCard::new("bytes", "约", format_bytes(total_bytes), Tier::Orange))
        .session(SessionRef {
            scan_id: None,
            revision: Some(result.revision.clone()),
            plan_id: None,
            expires_at: None,
            extra: std::collections::BTreeMap::from([
                (SCAN_HANDLE.to_string(), json!(result.scan_id)),
                (
                    "timeRange".to_string(),
                    json!(format!("{:?}", result.time_range)),
                ),
            ]),
        })
        .note("清除是永久的、不进回收站。选中后先生成计划，再由你在计划页确认执行。");

    if running > 0 {
        builder = builder.warning(Warning::new(
            "browser-running",
            "有浏览器正在运行：相关数据库被占用，必须先关闭浏览器才能清除（这是单独一步，会另行确认）",
        ));
    }

    let buckets = [
        (PrivacyCategory::BrowserActivity, "浏览器活动", Tier::Orange),
        (PrivacyCategory::BrowserAccountState, "浏览器账号状态", Tier::Red),
        (PrivacyCategory::ApplicationActivity, "应用活动", Tier::Orange),
        (PrivacyCategory::SystemActivity, "系统活动", Tier::Blue),
    ];

    for (category, title, tier) in buckets {
        let entries: Vec<&PrivacyItem> = result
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
            section = section.item(privacy_item(item, &result.scan_id));
        }
        builder = builder.section(section);
    }

    if result.items.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("privacy:none", "没有发现可清除的痕迹")
                    .tag("干净", Tier::Green)
                    .readonly("无需操作"),
            ),
        );
    }

    builder.build().map_err(WsysError::internal)
}

/// 数据种类的中文名。Core 只给枚举，展示必须在客户端。
fn kind_label(kind: mangodisk_core::PrivacyDataKind) -> &'static str {
    use mangodisk_core::PrivacyDataKind as K;
    match kind {
        K::BrowsingHistory => "浏览历史",
        K::DownloadHistory => "下载记录",
        K::Cookies => "Cookie",
        K::SiteStorage => "站点存储",
        K::SitePermissions => "站点权限",
        K::Sessions => "会话",
        K::BrowserCache => "浏览器缓存",
        K::SearchHistory => "搜索历史",
        K::WebsiteIcons => "网站图标缓存",
        K::FrequentlyVisitedSites => "常访问站点",
        K::AddressBarShortcuts => "地址栏快捷项",
        K::SavedPasswords => "已保存密码",
        K::AutofillData => "自动填充数据",
        K::CurrentClipboard => "当前剪贴板",
        K::ClipboardHistory => "剪贴板历史",
        K::RecentItems => "最近打开的文件",
        K::RecentApplications => "最近使用的应用",
        K::ApplicationUsageHistory => "应用使用历史",
        K::NetworkConnectionHistory => "网络连接历史",
        K::FolderViewHistory => "文件夹浏览历史",
        K::PrinterHistory => "打印历史",
        K::ShellHistory => "资源管理器历史",
        K::JumpLists => "跳转列表",
        K::RunDialogHistory => "运行对话框历史",        K::FileDialogHistory => "文件对话框历史",
        K::SystemSearchHistory => "系统搜索历史",
        K::ExplorerPathHistory => "资源管理器路径历史",
        K::ApplicationCache => "应用缓存",
        K::ApplicationLogs => "应用日志",
        K::ApplicationSessions => "应用会话",
        K::EditorLocalHistory => "编辑器本地历史",
        K::RecentDocuments => "最近文档",
        K::RecentProjects => "最近项目",
        K::RecentConnections => "最近连接",
        K::PlaybackHistory => "播放历史",
        K::RecentPaths => "最近路径",
        K::RecentSearches => "最近搜索",    }
}

fn privacy_item(item: &PrivacyItem, scan_id: &str) -> Item {
    let source = match (&item.profile_name, &item.source_name) {
        (Some(profile), source) => format!("{source} · {profile}"),
        (None, source) => source.clone(),
    };
    let mut detail = format!(
        "{} · {} 条 · 约 {}",
        source,
        format_count(item.item_count),
        format_bytes(item.estimated_bytes)
    );
    if item.synchronization_may_propagate {
        detail.push_str(" · 同步后可能从云端重新拉回");
    }
    let impact = format!("{:?}", item.impact);
    if impact != "Low" {
        detail.push_str(&format!(" · ⚠ {impact}"));
    }

    let tier = match impact.as_str() {
        "DataLoss" => Tier::Red,
        "SignOut" | "CrossDevice" => Tier::Orange,
        "Workflow" => Tier::Orange,
        _ => Tier::Blue,
    };

    // 59 项都来自几个浏览器，只显示 sourceName 会全叫 "Google Chrome"；
    // 真正区分它们的是 kind，所以标题用「种类 · 来源」。
    let title = format!("{} · {}", kind_label(item.kind), item.source_name);
    let mut page_item = Item::new(format!("privacy:{}", item.token), title)
        .detail(detail)
        .bytes(item.estimated_bytes)
        .files(item.item_count)
        .tag(&format!("{:?}", item.kind), tier)
        .selected_by_default(item.selected_by_default)
        .meta("token", json!(item.token))
        .meta("privacyScanId", json!(scan_id))
        .meta("sourceId", json!(item.source_id))
        .meta("requiresBrowserClose", json!(item.requires_browser_close))
        .meta("impact", json!(impact));
    // 注：「查看明细」不在后端挂动作 —— `privacy_details` 会生成新页面，
    // 而 NAV 的 view 只能返回弹窗/打开程序（ViewOutcome），表达不了"跳转"。
    // 前端按 `PAGE.tool === "privacy_scan"` 给每项渲染一个按钮，直接调工具。
    // 需要的数据都在下面两个 meta 里：token（本条）+ privacyScanId（页面级）。

    match item.capability {
        PrivacyCapabilityState::Ready => {
            page_item = page_item.action("privacy_apply");
        }
        PrivacyCapabilityState::Empty => {
            page_item = page_item
                .tag("无数据", Tier::Gray)
                .readonly("该类痕迹当前为空");
        }
        PrivacyCapabilityState::BrowserRunning => {
            // Still selectable: closing the browser is the next step, not a blocker.
            page_item = page_item
                .tag("需先关闭浏览器", Tier::Orange)
                .action("privacy_apply")
                .meta("needsBrowserClose", json!(true));
        }
        PrivacyCapabilityState::ApplicationRunning => {
            page_item = page_item
                .tag("应用运行中", Tier::Orange)
                .readonly("请先退出该应用再重新扫描");
        }
        PrivacyCapabilityState::PermissionRequired => {
            page_item = page_item
                .tag("需要授权", Tier::Gray)
                .readonly("需要额外的系统权限");
        }
        PrivacyCapabilityState::Unsupported
        | PrivacyCapabilityState::SchemaUnsupported
        | PrivacyCapabilityState::Unavailable => {
            page_item = page_item
                .tag("不可用", Tier::Gray)
                .readonly("当前环境不支持清除该类痕迹");
        }
    }
    page_item
}

fn build_plan_page(plan: &PrivacyExecutionPlan) -> WsysResult<Page> {
    let mut builder = PageBuilder::new(
        "privacy",
        "privacy_plan",
        PageKind::Detail,
        "隐私清除计划",
    )
    .subtitle(format!(
        "{} 项将清除 · 约 {}{}",
        plan.items.len(),
        format_bytes(plan.items.iter().map(|item| item.estimated_bytes).sum::<u64>()),
        if plan.requires_browser_close {
            " · 需要先关闭浏览器"
        } else {
            ""
        }
    ))
    .summary(SummaryCard::new("items", "待清除", plan.items.len() as u64, Tier::Orange))
    .session(SessionRef {
        scan_id: None,
        revision: Some(plan.scan_id.clone()),
        plan_id: Some(plan.plan_id.clone()),
        expires_at: chrono::DateTime::from_timestamp_millis(plan.expires_at_ms as i64)
            .map(|dt| dt.to_rfc3339()),
        extra: std::collections::BTreeMap::from([
            (SCAN_HANDLE.to_string(), json!(plan.scan_id)),
            (
                "requiresBrowserClose".to_string(),
                json!(plan.requires_browser_close),
            ),
            (
                "browserSourceIds".to_string(),
                json!(plan
                    .browser_close_requirements
                    .iter()
                    .map(|req| req.source_id.clone())
                    .collect::<Vec<_>>()),
            ),
        ]),
    })
    .note("计划 5 分钟内有效。真实执行一次后作废；演练不消耗计划，可反复预演。");

    if plan.requires_browser_close {
        let sources: Vec<String> = plan
            .browser_close_requirements
            .iter()
            .map(|req| req.source_name.clone())
            .collect();
        builder = builder.warning(Warning::new(
            "close-browsers",
            format!(
                "需要先关闭这些浏览器才能清除：{}。关闭会丢失未保存的表单内容 —— 这是单独一步，请先执行「关闭浏览器」",
                sources.join("、")
            ),
        ));
    }

    let mut changes = Section::new("changes", "将清除", Tier::Orange);
    for item in &plan.items {
        let extra = match (item.requires_browser_close, item.synchronization_may_propagate) {
            (true, true) => " · 需关浏览器 · 可能被云同步拉回",
            (true, false) => " · 需关浏览器",
            (false, true) => " · 可能被云同步拉回",
            (false, false) => "",
        };
        changes = changes.item(
            Item::new(
                format!("token:{}", item.token),
                // 计划页必须带上「痕迹类型」，否则同一个浏览器的
                // 浏览历史 / 下载记录 / 会话全叫「Google Chrome · 用户1」，
                // 用户根本无法核对要清掉的是哪一项。
                {
                    let base = match &item.profile_name {
                        Some(profile) => format!("{} · {profile}", item.source_name),
                        None => item.source_name.clone(),
                    };
                    format!("{} · {base}", kind_label(item.kind))
                },
            )
            .detail(format!(
                "{} 条 · 约 {} · {:?}{extra}",
                format_count(item.item_count),
                format_bytes(item.estimated_bytes),
                item.impact
            ))
            .bytes(item.estimated_bytes)
            .files(item.item_count)
            .selected_by_default(true)
            .action("privacy_apply")
            .meta("token", json!(item.token))
            .meta("sourceId", json!(item.source_id))
            .meta("requiresBrowserClose", json!(item.requires_browser_close)),
        );
    }
    builder = builder.section(changes);

    if plan.requires_browser_close {
        let mut section = Section::new(
            "browser-close",
            "第一步：关闭浏览器",
            Tier::Orange,
        )
        .desc("这一步单独确认；浏览器关闭后，才能执行上一步的清除")
        .action("privacy_close_browsers");
        for requirement in &plan.browser_close_requirements {
            section = section.item(
                Item::new(
                    format!("browser:{}", requirement.source_id),
                    &requirement.source_name,
                )
                .detail(format!("{} 个进程在运行", requirement.processes.len()))
                .tag("运行中", Tier::Orange)
                .selected_by_default(true)
                .action("privacy_close_browsers")
                .meta("sourceId", json!(requirement.source_id))
                .meta("planId", json!(plan.plan_id)),
            );
        }
        builder = builder.section(section);
    }

    builder.build().map_err(WsysError::internal)
}

/// Close the browsers the plan says are locking their databases.
pub(crate) fn close_browsers(plan_id: &str, source_ids: &[String], force: bool) -> WsysResult<String> {
    let result = PrivacyService::close_browsers(PrivacyBrowserCloseRequest {
        plan_id: plan_id.to_string(),
        source_ids: source_ids.to_vec(),
        mode: if force {
            ApplicationCloseMode::Force
        } else {
            ApplicationCloseMode::Graceful
        },
    })
    .map_err(WsysError::from_core)?;

    Ok(format!(
        "已请求关闭 {} 个目标，其中 {} 个完成{}",
        result.targets.len(),
        result.targets.iter().filter(|t| format!("{:?}", t.status).contains("Completed")).count(),
        if result.remaining_process_count > 0 {
            format!(" · 仍有 {} 个进程存活，可能需要强制关闭", result.remaining_process_count)
        } else {
            String::new()
        }
    ))
}

/// Run the prepared plan. `excluded_source_ids` lets the caller drop a source that
/// turned out to be unavailable, without rebuilding the plan.
pub(crate) fn apply(plan_id: &str, excluded_source_ids: &[String]) -> WsysResult<String> {
    let result = PrivacyService::execute(PrivacyExecutionRunRequest {
        plan_id: plan_id.to_string(),
        excluded_source_ids: excluded_source_ids.to_vec(),
    })
    .map_err(WsysError::from_core)?;

    // `failed_item_count` matters: a partial clean must not read as success.
    Ok(if result.failed_item_count > 0 {
        format!(
            "已清除 {} 项，{} 项失败（可能被占用）",
            format_count(result.affected_item_count),
            format_count(result.failed_item_count)
        )
    } else {
        format!("已清除 {} 项", format_count(result.affected_item_count))
    })
}

