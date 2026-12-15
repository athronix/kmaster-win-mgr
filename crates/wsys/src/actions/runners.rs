//! Action runners: the only code that touches a mutating Core API.
//!
//! Each runner receives already-validated items (existence, action support,
//! selectability, idempotency and domain blocks were checked by
//! [`crate::actions::prechecks`]) plus a consumed approval ticket, and returns
//! one [`ActionItemResult`] per item.
//!
//! Unimplemented actions return `CAPABILITY_MISSING` instead of pretending to
//! succeed, so `tools/list` and the page never advertise a capability the build
//! cannot honour.

use crate::error::{WsysError, WsysResult};
use crate::page::model::{format_bytes, Item, Level, Page};
use crate::page::store::{self, ActionItemResult, JobState};

pub struct RunContext<'a> {
    pub page: &'a Page,
    pub action_id: &'a str,
    pub items: &'a [Item],
    pub dry_run: bool,
    pub level: Level,
    pub job_id: &'a str,
    pub progress: Option<&'a crate::actions::ProgressCallback>,
}

pub struct RunOutcome {
    pub results: Vec<ActionItemResult>,
    pub released_bytes: u64,
}

pub fn run(ctx: RunContext<'_>) -> WsysResult<RunOutcome> {
    match ctx.action_id {
        "open_path" => shell_open(&ctx, false),
        "reveal_path" => shell_open(&ctx, true),
        "cleanup_apply" => cleanup_apply(&ctx),
        "duplicates_delete" => duplicates_delete(&ctx),
        "duplicates_hardlink" => duplicates_hardlink(&ctx),
        "privacy_apply" => privacy_apply(&ctx),
        "privacy_close_browsers" => privacy_close_browsers(&ctx),
        "apps_uninstall" => apps_uninstall(&ctx),
        "apps_close" => apps_close(&ctx),
        "export_report" => export_report(&ctx),
        "maintenance_cancel" => maintenance_cancel(&ctx),
        "maintenance_run" => maintenance_run(&ctx),
        "settings_optimize" | "settings_restore" => settings_change(&ctx),
        "startup_disable" | "startup_enable" | "startup_remove" => startup_change(&ctx),
        "apps_remove_record" => apps_remove_record(&ctx),
        "large_files_delete" => large_files_delete(&ctx),
        "history_clear" => history_clear(&ctx),
        "browser_homepage_uia_apply" => browser_homepage_uia_apply(&ctx),
        "browser_homepage_set" => browser_homepage_set(&ctx),
        "browser_homepage_policy" => browser_homepage_policy(&ctx),
        "browser_homepage_policy_clear" => browser_homepage_policy_clear(&ctx),
        "explorer_menu_set" => explorer_menu_set(&ctx),
        "cleanup_close_apps" => cleanup_close_apps(&ctx),
        "leftovers_apply" => leftovers_apply(&ctx),
        other => Err(WsysError::capability(format!(
            // 不列举"当前实现了哪些" —— 那份清单从 5 个动作涨到 20 多个，
            // 每次加动作都会忘更新，最后变成一句误导人的假话。
            "动作 {other} 在这个构建里没有执行实现（可能是导航动作，或该功能仅支持查看）"
        ))),
    }
}

fn report(ctx: &RunContext<'_>, done: usize, total: usize, message: &str) {
    if let Some(callback) = ctx.progress {
        callback(done, total, message);
    }
    store::global().update_job(ctx.job_id, |job| {
        job.done = done;
        job.total = total.max(1);
        job.message = message.to_string();
        job.state = JobState::Running;
    });
}

// ── shell ───────────────────────────────────────────────────────────────────

fn shell_open(ctx: &RunContext<'_>, reveal: bool) -> WsysResult<RunOutcome> {
    let total = ctx.items.len();
    let mut results = Vec::with_capacity(total);
    for (index, item) in ctx.items.iter().enumerate() {
        let path = item.path.clone().unwrap_or_default();
        report(ctx, index, total, &format!("打开 {}", item.name));
        if path.is_empty() {
            results.push(failure(item, "没有可打开的路径"));
            continue;
        }
        // A rehearsal must not have observable effects: opening Explorer is one.
        if ctx.dry_run {
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: if reveal {
                    format!("演练：将在文件管理器中定位 {path}")
                } else {
                    format!("演练：将打开 {path}")
                },
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:shell/preview".to_string()),
            });
            continue;
        }
        match shell_open_path(&path, reveal) {
            Ok(()) => results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: if reveal { "已在文件管理器中定位".into() } else { "已打开".into() },
                released_bytes: None,
                backup: None,
                via: Some(if reveal { "shell:explorer/select".into() } else { "shell:explorer".into() }),
            }),
            Err(error) => results.push(failure(item, &error.message)),
        }
    }
    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

fn shell_open_path(path: &str, reveal: bool) -> WsysResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = std::process::Command::new("explorer.exe");
        if reveal {
            // `explorer /select,"path"` expects the raw argument; Command handles quoting.
            command.arg(format!("/select,{path}"));
        } else {
            command.arg(path);
        }
        command.creation_flags(CREATE_NO_WINDOW);
        command
            .spawn()
            .map(|_| ())
            .map_err(|e| WsysError::internal(format!("调用资源管理器失败: {e}")))
    }
    #[cfg(not(windows))]
    {
        let _ = (path, reveal);
        Err(WsysError::capability("当前平台不支持打开路径"))
    }
}

// ── cleanup ─────────────────────────────────────────────────────────────────

fn cleanup_apply(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    use mangodisk_core::{CleanupRequest, CleanupService};

    // Group the selected page items back into Core rule ids.
    let mut rule_ids: Vec<String> = Vec::new();
    for item in ctx.items {
        let rule_id = item
            .meta
            .get("ruleId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WsysError::internal(format!("条目 {} 缺少 ruleId", item.id)))?;
        if !rule_ids.iter().any(|existing| existing == rule_id) {
            rule_ids.push(rule_id.to_string());
        }
    }
    if rule_ids.is_empty() {
        return Err(WsysError::invalid("没有可清理的规则"));
    }

    let total = ctx.items.len();
    report(ctx, 0, total, "校验清理计划");
    let operation_id = format!("wsys-cleanup-{}", &crate::paths::random_token()[..8]);
    let request = CleanupRequest {
        rule_ids: rule_ids.clone(),
        dry_run: ctx.dry_run,
        project_roots: Vec::new(),
        source_selections: Vec::new(),
    };

    let mut seen_rules = 0usize;
    let outcome = CleanupService::execute_deep_cleanup_step_with_progress(
        request,
        operation_id,
        |progress| {
            let completed = progress.completed_rule_count as usize;
            if completed != seen_rules {
                seen_rules = completed;
                report(ctx, completed.min(total), total, "清理中");
            }
        },
    )
    .map_err(WsysError::from_core)?;

    // Map per-rule outcomes back onto page items.
    let mut results = Vec::with_capacity(total);
    for item in ctx.items {
        let rule_id = item.meta.get("ruleId").and_then(|v| v.as_str()).unwrap_or_default();
        match outcome.actions.iter().find(|action| action.rule_id == rule_id) {
            Some(action) => {
                // 四类结果：success / warn / fail / error（与渲染页 STATUS_META 一致）。
                // 部分文件被跳过 = warn（动作完成但有副作用），不是整体失败。
                // 判定依据是 Core 的 `status`，不是计数猜。
                //   * `Blocked`——被运行中的进程挡住，**演练路径也会返回它**
                //     （Core 在 dry_run 判定之前就拦下了），必须如实说出来是哪个进程；
                //   * `Previewed`——演练的正常结果：没有删除，只有预计释放量。
                //
                // 早先只看 `failed_item_count`/`affected_item_count`：演练时后者恒为 0，
                // 于是每条演练都被标成 [失败]，消息却写着「演练：将删除 480 MB」。
                let blocked = matches!(
                    action.status,
                    mangodisk_core::CleanupActionStatus::Blocked
                );
                let skipped = action.failed_item_count > 0 && action.affected_item_count > 0;
                let all_failed = action.failed_item_count > 0 && action.affected_item_count == 0;

                let processes = action.running_processes.join("、");
                let kind = if blocked {
                    "warn"
                } else if ctx.dry_run {
                    "success"
                } else if all_failed {
                    "fail"
                } else if skipped {
                    "warn"
                } else {
                    "success"
                };

                let message = if blocked {
                    let who = if processes.is_empty() {
                        "相关应用".to_string()
                    } else {
                        processes.clone()
                    };
                    if ctx.dry_run {
                        format!(
                            "演练：{who} 正在运行，需先关闭才能清理（{}）",
                            format_bytes(action.bytes_expected)
                        )
                    } else {
                        format!(
                            "{who} 正在运行，已跳过（{}）",
                            format_bytes(action.bytes_expected)
                        )
                    }
                } else if ctx.dry_run {
                    format!("演练：将删除 {}", format_bytes(action.bytes_expected))
                } else if all_failed {
                    format!("{} 项删除失败（可能被占用或无权限）", action.failed_item_count)
                } else if skipped {
                    format!(
                        "已删除 {} · {} 项被跳过",
                        format_bytes(action.released_bytes),
                        action.failed_item_count
                    )
                } else {
                    format!("已删除 {}", format_bytes(action.released_bytes))
                };
                results.push(ActionItemResult {
                    item_id: item.id.clone(),
                    name: item.name.clone(),
                    kind: kind.to_string(),
                    ok: kind != "fail",
                    message,
                    released_bytes: Some(action.released_bytes),
                    backup: None,
                    via: Some(format!("core:CleanupService/{:?}", action.action_kind)),
                });
            }
            None => results.push(failure(item, "该规则未被执行（可能因预检被跳过）")),
        }
    }

    Ok(RunOutcome { results, released_bytes: outcome.released_bytes })
}

// ── duplicates ──────────────────────────────────────────────────────────────

/// Delete the non-keep copies of the selected groups.
///
/// Core takes `(path, expected_bytes, expected_modified_at_ms)` per candidate and
/// rejects stale selections, so the candidate list must be built from the page's
/// recorded entries — never from a fresh scan. The keep entry is skipped here as a
/// second line of defence (the page already hides its checkbox).
fn duplicates_delete(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    use mangodisk_core::{DuplicateFileService, PermanentDeleteCandidate};

    let scan_id = ctx
        .page
        .session
        .as_ref()
        .and_then(|session| session.scan_id)
        .ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "页面没有重复文件会话，请重新运行 duplicates_scan",
            )
        })?;

    let mut candidates: Vec<PermanentDeleteCandidate> = Vec::new();
    let mut per_group: Vec<(String, String)> = Vec::new();
    for item in ctx.items {
        let keep_path = item
            .meta
            .get("keepPath")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        let entries = item
            .meta
            .get("entries")
            .and_then(|value| value.as_array())
            .cloned()
            .unwrap_or_default();
        let mut count = 0usize;
        for entry in entries {
            if entry.get("selectable").and_then(|v| v.as_bool()) != Some(true) {
                continue;
            }
            let path = entry.get("path").and_then(|v| v.as_str()).unwrap_or_default();
            if path.is_empty() || path == keep_path {
                continue;
            }
            candidates.push(PermanentDeleteCandidate {
                path: path.to_string(),
                expected_bytes: entry.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                expected_modified_at_ms: entry.get("modifiedAtMs").and_then(|v| v.as_u64()),
            });
            count += 1;
        }
        per_group.push((item.id.clone(), item.name.clone()));
        if count == 0 {
            // Nothing selectable in this group: keep the item, report later.
            continue;
        }
    }

    if candidates.is_empty() {
        return Err(WsysError::invalid("所选分组没有可删除的副本（每组至少保留一份）"));
    }

    let total = ctx.items.len();
    report(ctx, 0, total, "校验删除目标");

    if ctx.dry_run {
        let results = ctx
            .items
            .iter()
            .map(|item| ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!("演练：将删除该组多余副本，保留 {}", item.meta.get("keepPath").and_then(|v| v.as_str()).unwrap_or("—")),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:duplicates/preview".to_string()),
            })
            .collect::<Vec<_>>();
        report(ctx, total, total, "完成");
        return Ok(RunOutcome { results, released_bytes: 0 });
    }

    report(ctx, 0, total, "删除中");
    let outcome = DuplicateFileService::delete_files_permanently(scan_id, candidates)
        .map_err(WsysError::from_core)?;

    let removed: std::collections::BTreeSet<&str> =
        outcome.removed_paths.iter().map(String::as_str).collect();
    let failed: std::collections::BTreeMap<&str, String> = outcome
        .failed
        .iter()
        .map(|failure| (failure.path.as_str(), failure.details.message.clone()))
        .collect();

    let mut results = Vec::with_capacity(total);
    for (item_id, name) in per_group {
        let item = ctx.items.iter().find(|candidate| candidate.id == item_id);
        let entries = item
            .and_then(|item| item.meta.get("entries"))
            .and_then(|value| value.as_array())
            .cloned()
            .unwrap_or_default();
        let mut deleted = 0usize;
        let mut failures: Vec<String> = Vec::new();
        for entry in entries {
            if entry.get("selectable").and_then(|v| v.as_bool()) != Some(true) {
                continue;
            }
            let path = entry.get("path").and_then(|v| v.as_str()).unwrap_or_default();
            if removed.contains(path) {
                deleted += 1;
            } else if let Some(reason) = failed.get(path) {
                failures.push(reason.clone());
            }
        }
        let (kind, message) = if deleted == 0 && !failures.is_empty() {
            ("fail", format!("删除失败：{}", failures.join("；")))
        } else if !failures.is_empty() {
            ("warn", format!("已删除 {deleted} 份，{} 份失败", failures.len()))
        } else if deleted == 0 {
            ("warn", "没有可删除的副本".to_string())
        } else {
            ("success", format!("已删除 {deleted} 份副本"))
        };
        results.push(ActionItemResult {
            item_id,
            name,
            kind: kind.to_string(),
            ok: kind != "fail",
            message,
            released_bytes: Some(0),
            backup: None,
            via: Some("core:DuplicateFileService/delete_files_permanently".to_string()),
        });
    }

    Ok(RunOutcome { results, released_bytes: outcome.released_bytes })
}

// ── privacy ─────────────────────────────────────────────────────────────────

fn privacy_plan_id(ctx: &RunContext<'_>) -> WsysResult<String> {
    ctx.page
        .session
        .as_ref()
        .and_then(|session| session.plan_id.clone())
        .ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "页面没有清除计划（planId），请先运行 privacy_plan 重新生成",
            )
        })
}

/// Step 1 (only when the plan says browsers lock their databases).
fn privacy_close_browsers(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let plan_id = privacy_plan_id(ctx)?;
    let source_ids: Vec<String> = ctx
        .items
        .iter()
        .filter_map(|item| item.meta.get("sourceId").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    if source_ids.is_empty() {
        return Err(WsysError::invalid("所选条目没有 sourceId"));
    }
    report(ctx, 0, 1, "关闭浏览器");
    if ctx.dry_run {
        report(ctx, 1, 1, "完成");
        return Ok(RunOutcome {
            results: vec![ActionItemResult {
                item_id: ctx.items[0].id.clone(),
                name: ctx.items[0].name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!("演练：将关闭 {} 个浏览器目标", source_ids.len()),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:privacy/preview".to_string()),
            }],
            released_bytes: 0,
        });
    }

    let message = crate::domains::privacy::close_browsers(&plan_id, &source_ids, false)?;
    report(ctx, 1, 1, "完成");
    Ok(RunOutcome {
        results: vec![ActionItemResult {
            item_id: ctx.items[0].id.clone(),
            name: ctx.items[0].name.clone(),
            kind: "success".to_string(),
            ok: true,
            message,
            released_bytes: Some(0),
            backup: None,
            via: Some("core:PrivacyService/close_browsers".to_string()),
        }],
        released_bytes: 0,
    })
}

/// Step 2: run the prepared plan (one-shot; Core takes the plan).
fn privacy_apply(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let plan_id = privacy_plan_id(ctx)?;
    let total = ctx.items.len();
    report(ctx, 0, total, "清除中");

    if ctx.dry_run {
        let results = ctx
            .items
            .iter()
            .map(|item| ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!("演练：将清除 {}", format_bytes(item.size.unwrap_or(0))),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:privacy/preview".to_string()),
            })
            .collect::<Vec<_>>();
        report(ctx, total, total, "完成");
        return Ok(RunOutcome { results, released_bytes: 0 });
    }

    crate::domains::privacy::apply(&plan_id, &[])?;

    // Core returns aggregate counts only (no per-token detail for privacy), so
    // every selected item is reported from the aggregate, explicitly not guessed.
    let results = ctx
        .items
        .iter()
        .map(|item| ActionItemResult {
            item_id: item.id.clone(),
            name: item.name.clone(),
            kind: "success".to_string(),
            ok: true,
            message: "已清除（按来源聚合报告，不逐条回执）".to_string(),
            released_bytes: Some(0),
            backup: None,
            via: Some("core:PrivacyService/execute".to_string()),
        })
        .collect::<Vec<_>>();
    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

// ── 应用卸载 ────────────────────────────────────────────────────────────────

/// 关闭阻止卸载的运行中进程（L4）。
fn apps_close(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let ids: Vec<String> = ctx
        .items
        .iter()
        .filter_map(|item| {
            item.meta
                .get("applicationId")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        })
        .collect();
    if ids.is_empty() {
        return Err(WsysError::invalid("所选条目没有 applicationId"));
    }
    report(ctx, 0, 1, "关闭应用");
    if ctx.dry_run {
        report(ctx, 1, 1, "完成");
        return Ok(RunOutcome {
            results: vec![ActionItemResult {
                item_id: ctx.items[0].id.clone(),
                name: ctx.items[0].name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!("演练：将关闭 {} 个应用", ids.len()),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:apps/preview".to_string()),
            }],
            released_bytes: 0,
        });
    }
    let message = crate::domains::apps_uninstall::close_running(&ids, false)?;
    report(ctx, 1, 1, "完成");
    Ok(RunOutcome {
        results: vec![ActionItemResult {
            item_id: ctx.items[0].id.clone(),
            name: ctx.items[0].name.clone(),
            kind: "success".to_string(),
            ok: true,
            message,
            released_bytes: Some(0),
            backup: None,
            via: Some("core:ApplicationUninstallService/close_applications_from_catalog".to_string()),
        }],
        released_bytes: 0,
    })
}

/// 执行卸载计划（L9）。
///
/// `authorization_prompt` 记录"用户批准了什么"，随 Core 的执行记录留存。
fn apps_uninstall(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let total = ctx.items.len();
    report(ctx, 0, total, "校验计划");
    let authorization = format!(
        "用户在结果页面批准卸载 {} 个应用（action=apps_uninstall）",
        total
    );
    // 把勾选条目的 applicationId 一并传下去：用户可能跳过了"生成计划"那一步，
    // 由 execute 在现场按默认组件补一个计划，而不是报"没有待执行的卸载计划"。
    let fallback_ids: Vec<String> = ctx
        .items
        .iter()
        .filter_map(|item| {
            item.meta
                .get("applicationId")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .or_else(|| item.id.strip_prefix("app:").map(str::to_string))
        })
        .collect();
    let message =
        crate::domains::apps_uninstall::execute(ctx.dry_run, &authorization, &fallback_ids)?;
    let kind = if message.contains("失败") {
        "warn"
    } else {
        "success"
    };
    report(ctx, total, total, "完成");
    let results = ctx
        .items
        .iter()
        .map(|item| ActionItemResult {
            item_id: item.id.clone(),
            name: item.name.clone(),
            kind: kind.to_string(),
            ok: true,
            message: message.clone(),
            released_bytes: Some(0),
            backup: None,
            via: Some("core:ApplicationUninstallService/execute_batch".to_string()),
        })
        .collect::<Vec<_>>();
    Ok(RunOutcome { results, released_bytes: 0 })
}

/// 只删除注册表里的卸载登记，不动文件（L6）。
///
/// 用在 `apps_scan` 的「已卸载程序的残留登记」上：程序本体已经没了，
/// 只剩一条登记项让工具以为它还装着。
fn apps_remove_record(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    use mangodisk_core::ApplicationUninstallService;

    let total = ctx.items.len();
    report(ctx, 0, total, "删除安装记录");

    let mut results = Vec::with_capacity(total);
    for (index, item) in ctx.items.iter().enumerate() {
        let application_id = item
            .meta
            .get("applicationId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WsysError::internal(format!("条目 {} 缺少 applicationId", item.id)))?;

        match ApplicationUninstallService::remove_application_record(application_id, ctx.dry_run) {
            Ok(()) => results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: if ctx.dry_run {
                    "演练：将删除该安装登记（不动任何文件）".to_string()
                } else {
                    "已删除安装登记（文件未动）".to_string()
                },
                released_bytes: Some(0),
                backup: None,
                via: Some("core:ApplicationUninstallService/remove_application_record".to_string()),
            }),
            Err(error) => results.push(failure(item, &format!("删除登记失败：{error}"))),
        }
        report(ctx, index + 1, total, "删除安装记录");
    }

    Ok(RunOutcome { results, released_bytes: 0 })
}

// ── export ──────────────────────────────────────────────────────────────────

/// 把来源页面渲染成文件。
///
/// 来源只从 `meta.sourcePageId` 取（页面记录），不接受调用方直接给内容 ——
/// 否则导出的东西可以和用户在页面上看到的完全不同。
fn export_report(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let mut results = Vec::with_capacity(ctx.items.len());
    let total = ctx.items.len();
    for (index, item) in ctx.items.iter().enumerate() {
        let source_id = item
            .meta
            .get("sourcePageId")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        let format = item
            .meta
            .get("format")
            .and_then(|value| value.as_str())
            .unwrap_or("csv");
        let Some(source) = crate::page::store::global().page(source_id) else {
            results.push(failure(item, "来源页面已不存在（可能被挤出 64 个槽位）"));
            continue;
        };
        report(ctx, index, total, &format!("导出 {}", item.name));

        let body = if format == "html" {
            crate::domains::export::render_html(&source)
        } else {
            crate::domains::export::render_csv(&source)
        };
        // 行数按来源页面算，不能数文件的物理行（HTML 的"行"没有意义）。
        let rows: u64 = source
            .sections
            .iter()
            .map(|section| section.items.len() as u64)
            .sum();

        if ctx.dry_run {
            let dir = crate::domains::export::export_dir()?;
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!(
                    "演练：将导出 {rows} 行到 {}（{} KB）",
                    dir.display(),
                    body.len().div_ceil(1024)
                ),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:export/preview".to_string()),
            });
            continue;
        }

        let dir = crate::domains::export::export_dir()?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = dir.join(format!("{}-{}.{}", source.tool, stamp, format));
        match std::fs::write(&path, body.as_bytes()) {
            Ok(()) => results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!("已导出 {rows} 行 → {}", path.display()),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:export/write".to_string()),
            }),
            Err(error) => results.push(failure(item, &format!("写文件失败: {error}"))),
        }
    }
    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

// ── maintenance ─────────────────────────────────────────────────────────────

/// 取消一个运行中的维护任务。
///
/// L3：可安全取消，但**已经完成的部分不会回滚** —— 页面上必须这么说，
/// 否则用户会以为"取消 = 什么都没发生"。
fn maintenance_cancel(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    use mangodisk_core::SystemMaintenanceService;

    let mut results = Vec::with_capacity(ctx.items.len());
    let total = ctx.items.len();
    for (index, item) in ctx.items.iter().enumerate() {
        let execution_id = item
            .meta
            .get("executionId")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        if execution_id.is_empty() {
            results.push(failure(item, "该条目没有 executionId"));
            continue;
        }
        report(ctx, index, total, &format!("取消 {}", item.name));
        if ctx.dry_run {
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!("演练：将请求取消任务 {execution_id}"),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:maintenance/preview".to_string()),
            });
            continue;
        }
        match SystemMaintenanceService::cancel_execution(&execution_id) {
            Ok(job) => {
                let status = format!("{:?}", job.status);
                let cancelling = status == "Cancelling";
                results.push(ActionItemResult {
                    item_id: item.id.clone(),
                    name: item.name.clone(),
                    kind: if cancelling { "success" } else { "warn" }.to_string(),
                    ok: true,
                    message: if cancelling {
                        "已请求取消；已完成的部分不会回滚".to_string()
                    } else {
                        format!("状态为 {status}，可能已结束，无需取消")
                    },
                    released_bytes: Some(0),
                    backup: None,
                    via: Some("core:SystemMaintenanceService/cancel_execution".to_string()),
                });
            }
            Err(error) => {
                let mapped = WsysError::from_core(error);
                results.push(failure(item, &mapped.message));
            }
        }
    }
    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

/// One Core maintenance job per selected task; each is awaited before the next.
///
/// `authorization_prompt` records what the human approved, so the audit trail
/// carries the reason, not just the effect.
fn maintenance_run(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let scan_id = ctx
        .page
        .session
        .as_ref()
        .and_then(|session| session.extra.get("maintenanceScanId"))
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "页面没有维护会话，请重新运行 maintenance_scan",
            )
        })?;

    let total = ctx.items.len();
    let mut results = Vec::with_capacity(total);
    for (index, item) in ctx.items.iter().enumerate() {
        let task_id = item
            .meta
            .get("taskId")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        report(ctx, index, total, &format!("执行 {}", item.name));
        let authorization = format!(
            "用户在结果页面批准执行 {}（{}）",
            item.name,
            ctx.action_id
        );
        match crate::domains::maintenance::run_task(
            &scan_id,
            &task_id,
            &authorization,
            ctx.dry_run,
        ) {
            Ok(message) => {
                let kind = if message.contains("失败") {
                    "fail"
                } else if message.contains("演练") || message.contains("仍在") {
                    "warn"
                } else {
                    "success"
                };
                results.push(ActionItemResult {
                    item_id: item.id.clone(),
                    name: item.name.clone(),
                    kind: kind.to_string(),
                    ok: kind != "fail",
                    message,
                    released_bytes: Some(0),
                    backup: None,
                    via: Some("core:SystemMaintenanceService/start_execution".to_string()),
                });
            }
            Err(error) => results.push(failure(item, &error.message)),
        }
    }
    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

// ── settings ────────────────────────────────────────────────────────────────

/// Execute a settings change through the plan the page was built from.
///
/// `SystemSettingsChangeResult` carries `requires_restart` and
/// `recovery_available`; both are facts a user must see, so they go into the
/// summary line rather than being swallowed.
fn settings_change(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    use mangodisk_core::SystemSettingsService;

    let plan_id = ctx
        .page
        .session
        .as_ref()
        .and_then(|session| session.plan_id.clone())
        .ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "页面没有变更计划（planId），请先运行 settings_plan 重新生成",
            )
        })?;

    let total = ctx.items.len();
    report(ctx, 0, total, "校验计划");

    if ctx.dry_run {
        let results = ctx
            .items
            .iter()
            .map(|item| ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: "演练：将按计划写入该设置项".to_string(),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:settings/preview".to_string()),
            })
            .collect::<Vec<_>>();
        report(ctx, total, total, "完成");
        return Ok(RunOutcome { results, released_bytes: 0 });
    }

    report(ctx, 0, total, "写入设置");
    let outcome = SystemSettingsService::execute_change(plan_id).map_err(WsysError::from_core)?;

    let mut results = Vec::with_capacity(total);
    for item in ctx.items {
        let setting_id = item
            .meta
            .get("settingId")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        match outcome.items.iter().find(|entry| entry.setting_id == setting_id) {
            Some(entry) => {
                let status = format!("{:?}", entry.status);
                let (kind, message) = match status.as_str() {
                    "Changed" => (
                        "success",
                        if outcome.requires_restart {
                            "已写入，重启或注销后生效".to_string()
                        } else {
                            "已写入".to_string()
                        },
                    ),
                    "Unchanged" => ("warn", "无需改动（已是目标状态）".to_string()),
                    other => (
                        "fail",
                        format!(
                            "写入失败：{other} {}",
                            entry
                                .failure_reason
                                .as_ref()
                                .map(|reason| format!("{reason:?}"))
                                .unwrap_or_default()
                        ),
                    ),
                };
                results.push(ActionItemResult {
                    item_id: item.id.clone(),
                    name: item.name.clone(),
                    kind: kind.to_string(),
                    ok: kind != "fail",
                    message,
                    released_bytes: Some(0),
                    backup: None,
                    via: Some("core:SystemSettingsService/execute_change".to_string()),
                });
            }
            None => results.push(failure(item, "该设置项不在执行结果中（可能被计划跳过）")),
        }
    }

    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

// ── startup ─────────────────────────────────────────────────────────────────

/// Execute a startup change **through the plan** the page was built from.
///
/// Core takes the plan when executing, so the plan is one-shot: a second execute
/// fails with "plan not found", which is the same property as our approval ticket.
fn startup_change(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    use mangodisk_core::StartupService;

    let plan_id = ctx
        .page
        .session
        .as_ref()
        .and_then(|session| session.plan_id.clone())
        .ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "页面没有变更计划（planId），请先运行 startup_plan 重新生成",
            )
        })?;

    let total = ctx.items.len();
    report(ctx, 0, total, "校验计划");

    if ctx.dry_run {
        // Core consumes the plan when executing, so a rehearsal must not call it.
        let results = ctx
            .items
            .iter()
            .map(|item| ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: "演练：将按计划变更该启动项".to_string(),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:startup/preview".to_string()),
            })
            .collect::<Vec<_>>();
        report(ctx, total, total, "完成");
        return Ok(RunOutcome { results, released_bytes: 0 });
    }

    report(ctx, 0, total, "执行变更");
    let outcome = StartupService::execute_change(plan_id, None).map_err(WsysError::from_core)?;

    let mut results = Vec::with_capacity(total);
    for item in ctx.items {
        let item_id = item
            .meta
            .get("itemId")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        match outcome.items.iter().find(|entry| entry.item_id == item_id) {
            Some(entry) => {
                // `verified` is Core's own post-check; a change without it must
                // not be reported as success (参考实现教训 3：不验证就报成功).
                let (kind, message) = match format!("{:?}", entry.status).as_str() {
                    "Changed" if entry.verified => {
                        ("success", format!("已变更并验证（{:?}）", entry.configured_state))
                    }
                    "Changed" => ("warn", "已下发但未能验证结果".to_string()),
                    "Unchanged" => ("warn", "状态未改变（已是目标状态）".to_string()),
                    other => (
                        "fail",
                        format!(
                            "变更失败：{} {:?}",
                            other,
                            entry.failure_reason.map(|reason| format!("{reason:?}")).unwrap_or_default()
                        ),
                    ),
                };
                results.push(ActionItemResult {
                    item_id: item.id.clone(),
                    name: item.name.clone(),
                    kind: kind.to_string(),
                    ok: kind != "fail",
                    message,
                    released_bytes: Some(0),
                    backup: None,
                    via: Some("core:StartupService/execute_change".to_string()),
                });
            }
            None => results.push(failure(item, "该条目不在执行结果中（可能被计划跳过）")),
        }
    }

    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

// ── apps ────────────────────────────────────────────────────────────────────

/// Remove a registration whose program no longer exists (L6: dialog + backup).
///
/// Deliberately narrow: only `OrphanedRegistration` items reach here, and Core


// ── large files ─────────────────────────────────────────────────────────────

fn large_files_delete(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    use mangodisk_core::LargeFileService;

    // The delete must be bound to the session the page was built from.
    let scan_id: u64 = ctx
        .page
        .session
        .as_ref()
        .and_then(|session| session.scan_id)
        .ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "页面没有有效的扫描会话，请重新运行 large_files_scan",
            )
        })?;

    let paths: Vec<String> = ctx
        .items
        .iter()
        .filter_map(|item| item.meta.get("path").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    if paths.is_empty() {
        return Err(WsysError::invalid("所选条目没有可删除的路径"));
    }

    let total = ctx.items.len();
    report(ctx, 0, total, "校验删除目标");

    if ctx.dry_run {
        // Rehearsal: Core is not asked to delete, Core's own resolution is skipped,
        // so we report the page's own figure (which came from the same scan).
        let results = ctx
            .items
            .iter()
            .map(|item| ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!("演练：将永久删除 {}", format_bytes(item.size.unwrap_or(0))),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:large_files/preview".to_string()),
            })
            .collect::<Vec<_>>();
        report(ctx, total, total, "完成");
        return Ok(RunOutcome { results, released_bytes: 0 });
    }

    report(ctx, 0, total, "删除中");
    let outcome = LargeFileService::delete_files_permanently(scan_id, paths.clone())
        .map_err(WsysError::from_core)?;

    let removed: std::collections::BTreeSet<&str> =
        outcome.removed_paths.iter().map(String::as_str).collect();
    let absent: std::collections::BTreeSet<&str> =
        outcome.already_absent_paths.iter().map(String::as_str).collect();
    let failed: std::collections::BTreeMap<&str, &str> = outcome
        .failed
        .iter()
        .map(|failure| (failure.path.as_str(), failure.details.message.as_str()))
        .collect();

    let mut results = Vec::with_capacity(total);
    for item in ctx.items {
        let path = item.meta.get("path").and_then(|v| v.as_str()).unwrap_or_default();
        let size = item.size.unwrap_or(0);
        let (kind, ok, message) = if removed.contains(path) {
            ("success", true, format!("已永久删除 {}", format_bytes(size)))
        } else if absent.contains(path) {
            ("warn", true, "文件已不存在（可能已被其他程序删除）".to_string())
        } else if let Some(reason) = failed.get(path) {
            ("fail", false, format!("删除失败：{reason}"))
        } else {
            ("warn", true, "未在删除结果中（可能已被会话判定跳过）".to_string())
        };
        results.push(ActionItemResult {
            item_id: item.id.clone(),
            name: item.name.clone(),
            kind: kind.to_string(),
            ok,
            message,
            released_bytes: if removed.contains(path) { Some(size) } else { Some(0) },
            backup: None,
            via: Some("core:LargeFileService/delete_files_permanently".to_string()),
        });
    }

    Ok(RunOutcome { results, released_bytes: outcome.released_bytes })
}

// ── history ─────────────────────────────────────────────────────────────────

fn history_clear(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    report(ctx, 0, 1, "清空历史");
    if ctx.dry_run {
        return Ok(RunOutcome {
            results: vec![ActionItemResult {
                item_id: "history".to_string(),
                name: "操作历史".to_string(),
                kind: "success".to_string(),
                ok: true,
                message: "演练：将清空全部操作历史".to_string(),
                released_bytes: None,
                backup: None,
                via: Some("core:HistoryService/clear".to_string()),
            }],
            released_bytes: 0,
        });
    }
    mangodisk_core::HistoryService::clear().map_err(WsysError::from_core)?;
    Ok(RunOutcome {
        results: vec![ActionItemResult {
            item_id: "history".to_string(),
            name: "操作历史".to_string(),
            kind: "success".to_string(),
            ok: true,
            message: "已清空".to_string(),
            released_bytes: None,
            backup: None,
            via: Some("core:HistoryService/clear".to_string()),
        }],
        released_bytes: 0,
    })
}

// ── helpers ─────────────────────────────────────────────────────────────────

fn failure(item: &Item, message: &str) -> ActionItemResult {
    ActionItemResult {
        item_id: item.id.clone(),
        name: item.name.clone(),
        kind: "fail".to_string(),
        ok: false,
        message: message.to_string(),
        released_bytes: None,
        backup: None,
        via: Some("wsys:precheck".to_string()),
    }
}

/// 把所选浏览器的默认首页改成扫描时指定的地址。
///
/// 目标地址来自**页面**（`session.extra.targetUrl`），不是执行请求里的参数 ——
/// `/api/execute` 的 body 只有 pageId/actionId/itemIds/dryRun，没有传额外参数的通道。
/// 这样也保证了"用户在弹窗里看到的地址"和"真正写入的地址"是同一个（都来自页面），
/// 不存在批准 A 却写入 B 的可能。
/// 通过组策略设置首页。
///
/// 这个动作为什么存在：Chromium 系把首页/启动页记进 `Secure Preferences` 的
/// HMAC 校验，直接改 `Preferences` 会被浏览器下次启动时重置。组策略是独立一层，
/// 优先级最高、运行中立即生效，是唯一能真正落地的途径。
///
/// 代价要写在结果里：策略是强制的，用户之后在浏览器设置界面改不了。
fn browser_homepage_policy(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let url = ctx
        .page
        .session
        .as_ref()
        .and_then(|session| session.extra.get("targetUrl"))
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            WsysError::invalid(
                "页面没有目标地址（targetUrl）：请带上 url 参数重新运行 browser_homepage_scan",
            )
        })?;

    let total = ctx.items.len().max(1);

    if ctx.dry_run {
        let mut results = Vec::with_capacity(ctx.items.len());
        for (index, item) in ctx.items.iter().enumerate() {
            report(ctx, index, total, &format!("演练 {}", item.name));
            let browser_id = item
                .meta
                .get("browserId")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "dry-run".to_string(),
                ok: true,
                message: format!(
                    "演练：会向组策略 {browser_id} 写入 RestoreOnStartup=4、\
                     RestoreOnStartupURLs\\1={url}、HomepageLocation={url}（不写注册表）"
                ),
                released_bytes: None,
                backup: None,
                via: Some("wsys:dry-run".to_string()),
            });
        }
        return Ok(RunOutcome {
            results,
            released_bytes: 0,
        });
    }

    let mut results = Vec::with_capacity(ctx.items.len());
    for (index, item) in ctx.items.iter().enumerate() {
        report(ctx, index, total, &format!("写入组策略 {}", item.name));
        let browser_id = item
            .meta
            .get("browserId")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        match crate::domains::browser_homepage::apply_policy(browser_id, &url) {
            Ok(steps) => results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "done".to_string(),
                ok: true,
                message: format!(
                    "已通过组策略设为 {url}。写入：{}。注意策略是强制的 —— \
                     浏览器设置界面之后会显示「由你的组织管理」并且改不了；\
                     要还回控制权用「撤销首页组策略」",
                    steps.join("；")
                ),
                released_bytes: None,
                backup: None,
                via: Some("wsys:policy".to_string()),
            }),
            Err(message) => results.push(failure(item, &message)),
        }
    }
    Ok(RunOutcome {
        results,
        released_bytes: 0,
    })
}

/// 撤销本工具通过组策略设置的首页，把控制权还给浏览器设置界面。
fn browser_homepage_policy_clear(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let total = ctx.items.len().max(1);

    if ctx.dry_run {
        let mut results = Vec::with_capacity(ctx.items.len());
        for (index, item) in ctx.items.iter().enumerate() {
            report(ctx, index, total, &format!("演练 {}", item.name));
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "dry-run".to_string(),
                ok: true,
                message: "演练：会删除 RestoreOnStartup / RestoreOnStartupURLs\\1 / \
                          HomepageLocation 三个策略值（不动其它策略，也不写注册表）"
                    .to_string(),
                released_bytes: None,
                backup: None,
                via: Some("wsys:dry-run".to_string()),
            });
        }
        return Ok(RunOutcome {
            results,
            released_bytes: 0,
        });
    }

    let mut results = Vec::with_capacity(ctx.items.len());
    for (index, item) in ctx.items.iter().enumerate() {
        report(ctx, index, total, &format!("撤销组策略 {}", item.name));
        let browser_id = item
            .meta
            .get("browserId")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        match crate::domains::browser_homepage::revert_policy(browser_id) {
            Ok(steps) => results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "done".to_string(),
                ok: true,
                message: format!("已撤销：{}", steps.join("；")),
                released_bytes: None,
                backup: None,
                via: Some("wsys:policy".to_string()),
            }),
            Err(message) => results.push(failure(item, &message)),
        }
    }
    Ok(RunOutcome {
        results,
        released_bytes: 0,
    })
}
/// 用 UI Automation 模拟用户在浏览器设置页上操作，把启动页设成目标网址。
///
/// 不写配置文件、不写注册表、不碰组策略 —— 全程点按钮和填输入框，
/// 让浏览器进程自己把 Secure Preferences（含 HMAC / enclave）算好并落盘。
///
/// 具体流程在 `assets/browser_homepage_uia.ps1` 里，这里只负责：
/// 把脚本落地到临时目录、按浏览器逐个调用、把 JSON 结果翻译成 ActionItemResult。
fn browser_homepage_uia_apply(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    const SCRIPT: &str = include_str!("../../../../assets/browser_homepage_uia.ps1");

    let target_url = ctx
        .page
        .session
        .as_ref()
        .and_then(|s| s.extra.get("targetUrl"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            WsysError::invalid(
                "页面没有目标地址（targetUrl）：请重新运行 browser_homepage_uia 并带上 url 参数",
            )
        })?;

    let total = ctx.items.len().max(1);

    // 演练：只说清楚将要发生什么，不关浏览器、不启动任何进程。
    if ctx.dry_run {
        let mut results = Vec::with_capacity(ctx.items.len());
        for (index, item) in ctx.items.iter().enumerate() {
            report(ctx, index, total, &format!("演练 {}", item.name));
            let target = crate::domains::browser_homepage_uia::TARGETS
                .iter()
                .find(|t| t.id == item.id);
            let (current, can_auto) = match target {
                Some(t) => {
                    let cur = crate::domains::browser_homepage_uia::read_startup(t)
                        .map(|(_, urls)| urls.join(", "))
                        .unwrap_or_else(|| "（读不到）".to_string());
                    (cur, t.can_automate)
                }
                None => ("（未知浏览器）".to_string(), false),
            };
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "dry-run".to_string(),
                ok: true,
                message: if can_auto {
                    format!(
                        "演练：会关闭 {} 并重启，在设置页上模拟点击把启动页从 [{current}] 改成 [{target_url}]，然后关闭并验证。不执行任何操作",
                        item.name
                    )
                } else {
                    format!(
                        "演练：{} 的设置页不暴露 UI Automation，只会把设置页打开（当前 [{current}]）。剩余步骤需要你手动完成",
                        item.name
                    )
                },
                released_bytes: None,
                backup: None,
                via: Some("wsys:dry-run".to_string()),
            });
        }
        return Ok(RunOutcome {
            results,
            released_bytes: 0,
        });
    }

    // 把内嵌脚本写到临时目录（PowerShell 用 -File 调用更稳，避免 -Command 的转义地狱）
    let script_path = std::env::temp_dir().join(format!(
        "wsys-homepage-uia-{}.ps1",
        std::process::id()
    ));
    std::fs::write(&script_path, SCRIPT)
        .map_err(|e| WsysError::internal(format!("写临时脚本失败：{e}")))?;

    let mut results = Vec::with_capacity(ctx.items.len());

    for (index, item) in ctx.items.iter().enumerate() {
        report(ctx, index, total, &format!("处理 {}", item.name));

        let target = match crate::domains::browser_homepage_uia::TARGETS
            .iter()
            .find(|t| t.id == item.id)
        {
            Some(t) => t,
            None => {
                results.push(ActionItemResult {
                    item_id: item.id.clone(),
                    name: item.name.clone(),
                    kind: "fail".to_string(),
                    ok: false,
                    message: "未知的浏览器标识".to_string(),
                    released_bytes: None,
                    backup: None,
                    via: Some("wsys:browser-homepage-uia".to_string()),
                });
                continue;
            }
        };

        let user_data = match crate::domains::browser_homepage_uia::user_data_dir(target) {
            Some(p) => p,
            None => {
                results.push(ActionItemResult {
                    item_id: item.id.clone(),
                    name: item.name.clone(),
                    kind: "fail".to_string(),
                    ok: false,
                    message: "找不到 LOCALAPPDATA，无法定位浏览器 profile".to_string(),
                    released_bytes: None,
                    backup: None,
                    via: Some("wsys:browser-homepage-uia".to_string()),
                });
                continue;
            }
        };

        let output = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script_path)
            .args(["-Exe", target.exe])
            .args(["-UserData", &user_data.to_string_lossy()])
            .args(["-Url", &target_url])
            .args(["-SettingsUrl", target.settings_url])
            .args(["-BrowserName", target.process])
            .output();

        let (ok, message, via) = match output {
            Err(e) => (
                false,
                format!("启动 PowerShell 失败：{e}"),
                "wsys:browser-homepage-uia".to_string(),
            ),
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                // 脚本最后一行是 JSON 结果；前面是进度日志，不用管
                let json_line = stdout
                    .lines()
                    .rev()
                    .find(|l| l.trim_start().starts_with('{'))
                    .map(str::trim);
                match json_line.and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
                    Some(v) => {
                        let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                        let err = v
                            .get("error")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        let steps = v
                            .get("steps")
                            .and_then(|x| x.as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|s| s.as_str())
                                    .collect::<Vec<_>>()
                                    .join(" → ")
                            })
                            .unwrap_or_default();
                        let urls = v
                            .get("verified")
                            .and_then(|x| x.get("startup_urls"))
                            .and_then(|x| x.as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|s| s.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_default();
                        if ok {
                            (
                                true,
                                format!("已设为 [{urls}]。过程：{steps}"),
                                "wsys:browser-homepage-uia".to_string(),
                            )
                        } else if target.can_automate {
                            (
                                false,
                                format!("{err}。过程：{steps}"),
                                "wsys:browser-homepage-uia".to_string(),
                            )
                        } else {
                            // Chrome 之类不支持自动化的：脚本失败是预期内的，
                            // 报"需要手动"而不是"执行失败"，否则用户会以为功能坏了
                            (
                                false,
                                format!(
                                    "设置页打不开自动操作通道（{err}）。请在设置页里手动点「打开特定网页」→「添加新网页」。过程：{steps}"
                                ),
                                "wsys:browser-homepage-uia".to_string(),
                            )
                        }
                    }
                    None => (
                        false,
                        format!(
                            "脚本没有返回可解析的结果（退出码 {:?}）。stderr: {}",
                            out.status.code(),
                            String::from_utf8_lossy(&out.stderr).trim()
                        ),
                        "wsys:browser-homepage-uia".to_string(),
                    ),
                }
            }
        };

        results.push(ActionItemResult {
            item_id: item.id.clone(),
            name: item.name.clone(),
            kind: if ok { "success".to_string() } else { "fail".to_string() },
            ok,
            message,
            released_bytes: None,
            backup: None,
            via: Some(via),
        });
    }

    let _ = std::fs::remove_file(&script_path);

    Ok(RunOutcome {
        results,
        released_bytes: 0,
    })
}

fn browser_homepage_set(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let url = ctx
        .page
        .session
        .as_ref()
        .and_then(|session| session.extra.get("targetUrl"))
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            WsysError::invalid(
                "页面没有目标地址（targetUrl）：请带上 url 参数重新运行 browser_homepage_scan",
            )
        })?;

    let total = ctx.items.len().max(1);

    if ctx.dry_run {
        // 演练：只说明会改成什么，不碰任何文件。
        let mut results = Vec::with_capacity(ctx.items.len());
        for (index, item) in ctx.items.iter().enumerate() {
            report(ctx, index, total, &format!("演练 {}", item.name));
            let current = item
                .meta
                .get("currentHomepage")
                .and_then(|v| v.as_str())
                .unwrap_or("（未设置）");
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "dry-run".to_string(),
                ok: true,
                message: format!("演练：首页将从「{current}」改为「{url}」（不写文件）"),
                released_bytes: None,
                backup: None,
                via: Some("wsys:dry-run".to_string()),
            });
        }
        return Ok(RunOutcome {
            results,
            released_bytes: 0,
        });
    }

    let outcomes = crate::domains::browser_homepage::apply(ctx.items, &url);
    let by_token: std::collections::BTreeMap<String, String> = outcomes.into_iter().collect();
    let mut results = Vec::with_capacity(ctx.items.len());
    for (index, item) in ctx.items.iter().enumerate() {
        report(ctx, index, total, &format!("写入 {}", item.name));
        let token = item
            .meta
            .get("token")
            .and_then(|v| v.as_str())
            .unwrap_or(&item.id)
            .to_string();
        match by_token.get(&token) {
            Some(message) if message.starts_with("失败") => results.push(failure(item, message)),
            Some(message) => results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "done".to_string(),
                ok: true,
                message: format!("首页已改为 {url}；{message}"),
                released_bytes: None,
                backup: item
                    .meta
                    .get("configPath")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                via: Some("wsys:browser-homepage".to_string()),
            }),
            None => results.push(failure(item, "没有拿到这一项的写入结果")),
        }
    }
    Ok(RunOutcome {
        results,
        released_bytes: 0,
    })
}


/// 把所选副本换成指向保留项的硬链接。
///
/// 与「删除重复副本」的本质区别：
/// * 所有路径**依然存在**，内容、权限继承自同一份数据；
/// * 删除其中任意一个路径都不影响其它路径（NTFS 的链接计数）；
/// * 不丢数据 —— 最坏情况是链接没建成，副本还在（顺序保证）。
///
/// 硬链接不能跨卷，所以必须先按卷分组，跨卷的副本直接跳过并如实报告，
/// 绝不能"删了再试着链"。
fn duplicates_hardlink(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let total = ctx.items.len().max(1);
    report(ctx, 0, total, "校验硬链接目标");

    let mut results: Vec<ActionItemResult> = Vec::new();
    let mut linked = 0usize;

    for item in ctx.items {
        let keep_path = item
            .meta
            .get("keepPath")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if keep_path.is_empty() || !std::path::Path::new(&keep_path).exists() {
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "warn".to_string(),
                ok: false,
                message: "该组没有可用的保留项（可能已被移走），已跳过".to_string(),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:duplicates/hardlink".to_string()),
            });
            continue;
        }

        let entries = item
            .meta
            .get("entries")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut group_linked = 0usize;
        let mut group_skipped: Vec<String> = Vec::new();
        let mut group_failed: Vec<(String, String)> = Vec::new();

        for entry in &entries {
            if entry.get("selectable").and_then(|v| v.as_bool()) != Some(true) {
                continue;
            }
            let path = entry.get("path").and_then(|v| v.as_str()).unwrap_or_default();
            if path.is_empty() || path == keep_path {
                continue;
            }
            // 跨卷无法硬链接 —— 先判断，再决定要不要动这个文件。
            if !crate::page::hardlink::same_volume(&keep_path, path) {
                group_skipped.push(path.to_string());
                continue;
            }
            if ctx.dry_run {
                group_linked += 1;
                continue;
            }
            match crate::page::hardlink::replace_with_hardlink(&keep_path, path) {
                Ok(()) => group_linked += 1,
                Err(message) => group_failed.push((path.to_string(), message)),
            }
        }

        if ctx.dry_run {
            let message = if group_skipped.is_empty() {
                format!("演练：将把 {group_linked} 份副本合并为指向保留项的硬链接")
            } else {
                format!(
                    "演练：将把 {group_linked} 份副本合并为硬链接；{} 份因跨卷无法链接，会被跳过",
                    group_skipped.len()
                )
            };
            results.push(ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message,
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:duplicates/hardlink-preview".to_string()),
            });
            continue;
        }

        linked += group_linked;
        let (kind, ok, message) = if !group_failed.is_empty() {
            (
                "fail",
                false,
                format!(
                    "{} 份已合并为硬链接；{} 份失败：{}",
                    group_linked,
                    group_failed.len(),
                    group_failed
                        .iter()
                        .take(3)
                        .map(|(p, e)| format!("{p}（{e}）"))
                        .collect::<Vec<_>>()
                        .join("；")
                ),
            )
        } else if !group_skipped.is_empty() {
            (
                "warn",
                true,
                format!(
                    "{} 份已合并为硬链接；{} 份在其他磁盘上，无法硬链接，保持原样",
                    group_linked,
                    group_skipped.len()
                ),
            )
        } else {
            (
                "success",
                true,
                format!("{group_linked} 份副本已合并为硬链接，数据只保留一份"),
            )
        };
        results.push(ActionItemResult {
            item_id: item.id.clone(),
            name: item.name.clone(),
            kind: kind.to_string(),
            ok,
            message,
            released_bytes: Some(0),
            backup: None,
            via: Some("wsys:duplicates/hardlink".to_string()),
        });
    }

    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: linked as u64 })
}

// ── explorer_menu_set ────────────────────────────────────────────────────────

/// 切换资源管理器右键菜单项（L4：对话框 + 备份）。
///
/// 右键菜单项是 `SystemSettingsService` 的 `windows.explorer.*` 条目，
/// 所以执行逻辑复用 `settings_change` 的路径：从页面的 planId 执行变更。
fn explorer_menu_set(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    use mangodisk_core::SystemSettingsService;

    let plan_id = ctx
        .page
        .session
        .as_ref()
        .and_then(|session| session.plan_id.clone())
        .ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "页面没有变更计划（planId），请先运行 explorer_scan 并生成计划",
            )
        })?;

    let total = ctx.items.len();
    report(ctx, 0, total, "校验计划");

    if ctx.dry_run {
        let results = ctx
            .items
            .iter()
            .map(|item| ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: "演练：将切换该右键菜单项".to_string(),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:explorer/preview".to_string()),
            })
            .collect::<Vec<_>>();
        report(ctx, total, total, "完成");
        return Ok(RunOutcome { results, released_bytes: 0 });
    }

    report(ctx, 0, total, "切换菜单项");
    let outcome = SystemSettingsService::execute_change(plan_id).map_err(WsysError::from_core)?;

    let mut results = Vec::with_capacity(total);
    for item in ctx.items {
        let setting_id = item
            .meta
            .get("settingId")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        match outcome.items.iter().find(|entry| entry.setting_id == setting_id) {
            Some(entry) => {
                let status = format!("{:?}", entry.status);
                let (kind, message) = match status.as_str() {
                    "Changed" => ("success", "已切换".to_string()),
                    "Unchanged" => ("warn", "无需改动（已是目标状态）".to_string()),
                    other => (
                        "fail",
                        format!(
                            "切换失败：{other} {}",
                            entry
                                .failure_reason
                                .as_ref()
                                .map(|reason| format!("{reason:?}"))
                                .unwrap_or_default()
                        ),
                    ),
                };
                results.push(ActionItemResult {
                    item_id: item.id.clone(),
                    name: item.name.clone(),
                    kind: kind.to_string(),
                    ok: kind != "fail",
                    message,
                    released_bytes: Some(0),
                    backup: None,
                    via: Some("core:SystemSettingsService/execute_change".to_string()),
                });
            }
            None => results.push(failure(item, "该菜单项不在执行结果中（可能被计划跳过）")),
        }
    }

    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

// ── cleanup_close_apps ───────────────────────────────────────────────────────

/// 关闭清理项关联的运行中应用（L3：对话框，可逆）。
///
/// 在执行清理之前，先关闭与清理项关联的应用进程，避免文件被占用。
/// 复用 `apps_close` 的关闭逻辑，但目标进程从清理项的 `runningProcesses` 中提取。
fn cleanup_close_apps(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    let total = ctx.items.len();
    report(ctx, 0, total, "关闭相关应用");

    // 从条目的 meta 中收集运行中进程名
    let mut process_names: Vec<String> = Vec::new();
    for item in ctx.items.iter() {
        if let Some(processes) = item.meta.get("runningProcesses").and_then(|v| v.as_array()) {
            for p in processes {
                if let Some(name) = p.as_str() {
                    process_names.push(name.to_string());
                }
            }
        }
    }

    if ctx.dry_run {
        let results = ctx
            .items
            .iter()
            .map(|item| ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "success".to_string(),
                ok: true,
                message: format!("演练：将关闭关联应用（共 {} 个进程）", process_names.len()),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:cleanup/preview".to_string()),
            })
            .collect::<Vec<_>>();
        report(ctx, total, total, "完成");
        return Ok(RunOutcome { results, released_bytes: 0 });
    }

    // 调用 Core 关闭应用
    let message = crate::domains::apps_uninstall::close_running(&process_names, false)?;

    let results = ctx
        .items
        .iter()
        .map(|item| ActionItemResult {
            item_id: item.id.clone(),
            name: item.name.clone(),
            kind: "success".to_string(),
            ok: true,
            message: message.clone(),
            released_bytes: Some(0),
            backup: None,
            via: Some("core:ApplicationUninstallService/close_applications_from_catalog".to_string()),
        })
        .collect::<Vec<_>>();

    report(ctx, total, total, "完成");
    Ok(RunOutcome { results, released_bytes: 0 })
}

// ── leftovers_apply ─────────────────────────────────────────────────────────

/// 删除应用残留（L8：对话框 + 双重确认）。
///
/// Windows 平台不支持残留扫描，所以此 runner 返回明确的能力不可用错误。
fn leftovers_apply(ctx: &RunContext<'_>) -> WsysResult<RunOutcome> {
    // 当前平台不支持残留扫描，返回明确的错误
    let total = ctx.items.len();
    report(ctx, 0, total, "检查平台支持");

    if ctx.dry_run {
        let results = ctx
            .items
            .iter()
            .map(|item| ActionItemResult {
                item_id: item.id.clone(),
                name: item.name.clone(),
                kind: "fail".to_string(),
                ok: false,
                message: "当前平台不支持残留扫描".to_string(),
                released_bytes: Some(0),
                backup: None,
                via: Some("wsys:leftovers/unsupported".to_string()),
            })
            .collect::<Vec<_>>();
        report(ctx, total, total, "完成");
        return Ok(RunOutcome { results, released_bytes: 0 });
    }

    Err(WsysError::capability(
        "当前平台不支持应用残留扫描，请使用应用管理中的「删除安装记录」或磁盘分析逐目录确认",
    ))
}