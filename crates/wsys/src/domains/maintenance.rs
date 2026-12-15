//! `maintenance` domain: system maintenance tasks (network / search / repair).
//!
//! Execution model differs from `startup`/`settings`: there is **no plan object**.
//! Core validates the request against the live catalog session and returns a
//! *job* that runs in the background with a progress sink:
//!
//! ```text
//! scan()                 → catalog (scan_id, single slot)
//! start_execution(req)   → SystemMaintenanceJob (execution_id, status, progress)
//! ```
//!
//! Because the job is asynchronous, our runner starts it and waits on the sink
//! until the job reaches a terminal state; the page's own progress endpoint is
//! not enough here (Core owns the progress, not us).
//!
//! `authorization_prompt` is a short human-readable statement of what the user
//! approved (≤240 chars). We build it from the action + task ids so the audit
//! trail records *why* it was allowed, not just *that* it happened.

use mangodisk_core::{
    SystemMaintenanceCatalog, SystemMaintenanceExecutionRequest, SystemMaintenanceItem,
    SystemMaintenanceJobStatus, SystemMaintenanceService,
    SystemMaintenanceStatus,
};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef, SummaryCard, Tier,
};

const SCAN_HANDLE: &str = "maintenanceScanId";

/// Human-readable task names. Core exposes only `taskId`.
fn task_label(task_id: &str) -> String {
    let label = match task_id {
        "windows.maintenance.dns-cache" => "刷新 DNS 缓存",
        "windows.maintenance.time-sync" => "同步系统时间",
        "windows.maintenance.search-index" => "重建搜索索引",
        "windows.maintenance.explorer-cache" => "重建资源管理器缓存",
        "windows.maintenance.system-integrity" => "系统文件完整性检查（SFC/DISM）",
        "windows.maintenance.update-components" => "修复更新组件",
        "windows.maintenance.print-queue" => "清理打印队列",
        "windows.maintenance.performance-counters" => "重建性能计数器",
        "windows.maintenance.system-disk" => "磁盘错误检查",
        "windows.maintenance.audio-service" => "重启音频服务",
        "windows.maintenance.store-cache" => "清理应用商店缓存",
        _ => return task_id.to_string(),
    };
    label.to_string()
}

pub fn scan(args: &Value) -> WsysResult<Page> {
    let _ = args;
    let catalog = SystemMaintenanceService::scan().map_err(WsysError::from_core)?;
    build_scan_page(&catalog)
}

fn build_scan_page(catalog: &SystemMaintenanceCatalog) -> WsysResult<Page> {
    let summary = &catalog.summary;
    let mut builder = PageBuilder::new("maintenance", "maintenance_scan", PageKind::Scan, "系统维护")
        .subtitle(format!(
            "{} 项 · 建议处理 {} · 可执行 {} · 状态良好 {}",
            format_count(summary.item_count),
            format_count(summary.recommended_count),
            format_count(summary.available_count),
            format_count(summary.healthy_count)
        ))
        .summary(SummaryCard::new("items", "任务", summary.item_count, Tier::Blue))
        // 原来是「建议处理」（recommendedCount），实测出现「建议处理 0 · 可执行 11」
        // 这种自相矛盾的组合 —— Core 的 recommended 和 available 是两个不同的判定。
        // 用户关心的是"我能动几个"，所以卡片用 available，recommended 留在副标题里。
        .summary(SummaryCard::new("available", "可执行", summary.available_count, Tier::Orange))
        .summary(SummaryCard::new("healthy", "状态良好", summary.healthy_count, Tier::Green))
        .summary(SummaryCard::new("unavailable", "不可用", summary.unavailable_count, Tier::Gray))
        .session(SessionRef {
            scan_id: None,
            revision: None,
            plan_id: None,
            expires_at: None,
            extra: std::collections::BTreeMap::from([(
                SCAN_HANDLE.to_string(),
                json!(catalog.scan_id),
            )]),
        })
        .note("维护任务会立即执行（不提供预算/计划对象）；执行前仍需你在本页确认。");

    let buckets = [
        (mangodisk_core::SystemMaintenanceCategory::Network, "网络", Tier::Blue),
        (
            mangodisk_core::SystemMaintenanceCategory::SearchAndInterface,
            "搜索与界面",
            Tier::Blue,
        ),
        (
            mangodisk_core::SystemMaintenanceCategory::SystemRepair,
            "系统修复",
            Tier::Orange,
        ),
    ];

    for (category, title, tier) in buckets {
        let entries: Vec<&SystemMaintenanceItem> = catalog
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
            section = section.item(task_item(item, &catalog.scan_id));
        }
        builder = builder.section(section);
    }

    if catalog.items.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("maintenance:none", "没有可执行的维护任务")
                    .tag("空", Tier::Gray)
                    .readonly("无需操作"),
            ),
        );
    }

    builder.build().map_err(WsysError::internal)
}

fn task_item(item: &SystemMaintenanceItem, scan_id: &str) -> Item {
    let status_label = match item.status {
        SystemMaintenanceStatus::Healthy => "状态良好",
        SystemMaintenanceStatus::Recommended => "建议处理",
        SystemMaintenanceStatus::Available => "可执行",
        SystemMaintenanceStatus::Unavailable => "不可用",
    };
    let risk = format!("{:?}", item.risk_level);
    let tier = match item.status {
        SystemMaintenanceStatus::Healthy => Tier::Green,
        SystemMaintenanceStatus::Recommended => {
            if risk == "Caution" {
                Tier::Orange
            } else {
                Tier::Blue
            }
        }
        SystemMaintenanceStatus::Available => Tier::Blue,
        SystemMaintenanceStatus::Unavailable => Tier::Gray,
    };

    let mut detail = status_label.to_string();
    if item.estimated_duration_seconds > 0 {
        detail.push_str(&format!(" · 约 {} 秒", item.estimated_duration_seconds));
    }
    if item.requires_elevation {
        detail.push_str(" · 需管理员");
    }
    if item.requires_restart {
        detail.push_str(" · 需重启");
    }
    if risk == "Caution" {
        detail.push_str(" · ⚠ 谨慎");
    }

    let mut page_item = Item::new(format!("task:{}", item.task_id), task_label(&item.task_id))
        .detail(detail)
        .tag(status_label, tier)
        .selected_by_default(false)
        .meta("taskId", json!(item.task_id))
        .meta("maintenanceScanId", json!(scan_id))
        .meta("requiresElevation", json!(item.requires_elevation))
        .meta("requiresRestart", json!(item.requires_restart));

    match item.status {
        SystemMaintenanceStatus::Unavailable => {
            page_item = page_item.readonly(
                item.diagnostic
                    .as_ref()
                    .map(|code| format!("当前不可执行（{code:?}）"))
                    .unwrap_or_else(|| "当前不可执行".to_string()),
            );
        }
        SystemMaintenanceStatus::Healthy => {
            // 已健康的任务仍可执行（例如用户就是要重建索引），但默认不勾选。
            page_item = page_item.action("maintenance_run").tag("无需处理", Tier::Green);
        }
        _ => {
            page_item = page_item.action("maintenance_run");
        }
    }
    page_item
}

/// 正在运行的维护任务 + 取消入口。
///
/// Core 的任务是异步的，长任务（SFC/DISM 十几分钟）必须能看见、能取消，
/// 否则用户只能等。这里把 `runtime_state()` 渲染成页面，每个运行中的任务带
/// `maintenance_cancel` 动作（L3，页面上确认后执行）。
pub fn status(args: &Value) -> WsysResult<Page> {
    let _ = args;
    let state = SystemMaintenanceService::runtime_state().map_err(WsysError::from_core)?;

    let mut builder = PageBuilder::new(
        "maintenance",
        "maintenance_status",
        PageKind::Detail,
        "维护任务状态",
    )
    .subtitle(format!(
        "{} 个任务记录{}",
        state.executions.len(),
        ""
    ))
    .summary(SummaryCard::new(
        "executions",
        "任务记录",
        state.executions.len() as u64,
        Tier::Blue,
    ));

    let mut running = Section::new("running", "运行中", Tier::Orange);
    let mut finished = Section::new("finished", "已结束", Tier::Gray);

    for job in &state.executions {
        let status = format!("{:?}", job.status);
        let terminal = status == "Finished";
        let mut item = Item::new(format!("execution:{}", job.execution_id), task_label(&job.task_id))
            .detail(format!(
                "{status} · 任务 {} · 会话 {}",
                job.task_id, job.scan_id
            ))
            .tag(&status, if terminal { Tier::Gray } else { Tier::Orange })
            .meta("executionId", json!(job.execution_id))
            .meta("taskId", json!(job.task_id));
        if let Some(progress) = &job.progress {
            item = item.detail(format!(
                "{status} · {} · {:?}",
                task_label(&job.task_id),
                progress.phase
            ));
        }
        if !terminal && job.cancelable {
            item = item.action("maintenance_cancel");
        } else if !terminal {
            item = item.readonly("该任务不支持取消");
        } else {
            item = item.readonly("已结束");
        }
        if terminal {
            finished = finished.item(item);
        } else {
            running = running.item(item);
        }
    }

    if running.is_empty() {
        running = Section::new("running", "运行中", Tier::Green).item(
            Item::new("maintenance:none", "没有正在运行的维护任务")
                .tag("空闲", Tier::Green)
                .readonly("无需操作"),
        );
    }
    builder = builder.section(running);
    if !finished.is_empty() {
        builder = builder.section(finished);
    }

    builder.build().map_err(WsysError::internal)
}

/// Start one maintenance task and wait for it to reach a terminal state.
///
/// Core's job is asynchronous; we block on the sink so one item's result is known
/// before reporting it. The sink is per-job, so several tasks run sequentially.
pub(crate) fn run_task(
    scan_id: &str,
    task_id: &str,
    authorization: &str,
    dry_run: bool,
) -> WsysResult<String> {
    use std::sync::{Arc, Mutex};

    if dry_run {
        return Ok(format!("演练：将执行「{}」", task_label(task_id)));
    }

    let final_job: Arc<Mutex<Option<mangodisk_core::SystemMaintenanceJob>>> =
        Arc::new(Mutex::new(None));
    let finished = Arc::new(std::sync::Condvar::new());
    let done = Arc::new(Mutex::new(false));

    let final_for_sink = Arc::clone(&final_job);
    let finished_for_sink = Arc::clone(&finished);
    let done_for_sink = Arc::clone(&done);

    let sink: mangodisk_core::SystemMaintenanceJobUpdateSink =
        Arc::new(move |job: mangodisk_core::SystemMaintenanceJob| {
            let terminal = matches!(job.status, SystemMaintenanceJobStatus::Finished);
            *final_for_sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
            if terminal {
                *done_for_sink.lock().unwrap_or_else(|e| e.into_inner()) = true;
                finished_for_sink.notify_all();
            }
        });

    // The returned job is a snapshot; the sink carries the terminal state.
    let _job = SystemMaintenanceService::start_execution(
        SystemMaintenanceExecutionRequest {
            scan_id: scan_id.to_string(),
            task_id: task_id.to_string(),
            authorization_prompt: authorization.chars().take(240).collect(),
        },
        sink,
    )
    .map_err(WsysError::from_core)?;

    // Wait for a terminal state (bounded: the longest maintenance task is minutes).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    let mut guard = done.lock().unwrap_or_else(|e| e.into_inner());
    while !*guard {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let (next, timeout) = finished
            .wait_timeout(guard, remaining.min(std::time::Duration::from_secs(2)))
            .unwrap_or_else(|e| e.into_inner());
        guard = next;
        if timeout.timed_out() && !*guard && std::time::Instant::now() >= deadline {
            break;
        }
    }
    drop(guard);

    let observed = final_job
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .or(None)
        .unwrap_or_else(job_for_unknown);
    let status = format!("{:?}", observed.status);
    if status != "Finished" {
        return Ok(format!(
            "已启动「{}」，当前状态仍是 {}（用 maintenance_scan 重新查看状态）",
            task_label(task_id),
            status
        ));
    }
    // `Finished` covers success and failure; the item result decides which.
    match observed.result.as_ref() {
        Some(result) => {
            let executed = format!("{:?}", result.status);
            if executed.contains("Completed") {
                Ok(format!("已完成「{}」", task_label(task_id)))
            } else {
                Ok(format!("执行失败「{}」：{result:?}", task_label(task_id)))
            }
        }
        None => Ok(format!("「{}」已结束，但没有拿到结果", task_label(task_id))),
    }
}

fn job_for_unknown() -> mangodisk_core::SystemMaintenanceJob {
    // Only reached if the sink never fired; build a minimal placeholder.
    mangodisk_core::SystemMaintenanceJob {
        execution_id: String::new(),
        scan_id: String::new(),
        task_id: String::new(),
        revision: 0,
        status: SystemMaintenanceJobStatus::Queued,
        cancelable: false,
        queued_at_ms: 0,
        started_at_ms: None,
        finished_at_ms: None,
        progress: None,
        result: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_labels_cover_the_windows_catalog() {
        // Unknown ids must fall back to the id itself, never to an empty string.
        assert_eq!(task_label("windows.unknown.task"), "windows.unknown.task");
        assert!(task_label("windows.maintenance.dns-cache").contains("DNS"));
    }
}