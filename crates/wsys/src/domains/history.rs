//! `history` domain: operation history (read-only) + clear action declaration.

use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, Item, Page, PageBuilder, PageKind, Section, SummaryCard, Tier,
};

fn category_label(category: &str) -> &'static str {
    match category {
        "DeepCleanup" => "深度清理",
        "LargeFileCleanup" => "大文件清理",
        "DuplicateFileCleanup" => "重复文件清理",
        "ApplicationUninstall" => "应用卸载",
        "StartupManagement" => "启动项管理",
        "SystemOptimization" => "系统优化",
        "PrivacyCleanup" => "隐私清理",
        _ => "其它操作",
    }
}

fn outcome_label(outcome: &str) -> (&'static str, Tier) {
    match outcome {
        "completed" => ("已完成", Tier::Green),
        "completed_with_warnings" => ("完成（有告警）", Tier::Orange),
        "cancelled" => ("已取消", Tier::Gray),
        _ => ("未知", Tier::Gray),
    }
}

/// 把 Core 的失败原因枚举翻成能照着做的话。
///
/// `CleanupActionReason` 是 Core 里就有的稳定诊断码（`cleanup/models.rs:486`），
/// 注释还专门写了 "rendered by the UI in the current locale"——
/// 也就是说翻译是调用方的责任。早先 wsys 完全没读 `details`，
/// 导致历史记录只显示「3 项失败」而不知道是哪 3 项、为什么失败。
fn reason_label(reason: Option<&mangodisk_core::CleanupActionReason>) -> &'static str {
    use mangodisk_core::CleanupActionReason as R;
    match reason {
        Some(R::NameExclusionsUnsupported) => "不支持按名称排除",
        Some(R::Cancelled) => "已取消",
        Some(R::RunningProcesses) => "相关程序正在运行",
        Some(R::ItemsSkipped) => "部分内容被跳过",
        Some(R::RequiredToolUnavailable) => "缺少所需系统工具",
        Some(R::PreflightFailed) => "预检未通过",
        Some(R::ExecutionFailed) => "执行失败",
        Some(R::VerificationFailed) => "清理后校验未通过",
        Some(R::CleanerUnavailable) => "清理器不可用",
        None => "原因未记录",
    }
}

/// 从 `OperationDetails` 里把"没做成的项"摊平出来。
///
/// **Core 早就有这些数据**，是 wsys 一直没读 —— 五种操作类型的 details 都带逐项结果：
///
/// | 类型 | 逐项字段 | 失败标志 | 原因 |
/// |---|---|---|---|
/// | 深度清理 | `cleanup.actions` | `Failed/Partial/Blocked` | `reason_code` 枚举 |
/// | 大文件 / 重复文件 | `items` | `Failed` | 无（只有 path） |
/// | 隐私清理 | `items` | `Failed/Cancelled` | `failure_reason` 字符串 |
/// | 系统优化 | `items` | `Failed` | `failure_reason` 枚举 |
/// | 启动项 | `items` | `Failed` | `failure_reason` 字符串 |
///
/// 应用卸载的逐项结果嵌在 `applications[].actions[]` 里，本机没有这类失败记录，
/// 先不展开（等有真实样本再补，避免瞎猜字段语义）。
fn failed_summary(record: &mangodisk_core::OperationRecord) -> Option<String> {
    use mangodisk_core::{
        CleanupActionStatus, FileCleanupHistoryItemStatus, OperationDetails,
        PrivacyCleanupHistoryItemStatus, StartupHistoryItemStatus,
        SystemOptimizationHistoryItemStatus,
    };

    // (显示名, 原因) 的扁平列表
    let mut failures: Vec<(String, String)> = Vec::new();

    match &record.details {
        OperationDetails::DeepCleanup(details) => {
            if let Some(cleanup) = &details.cleanup {
                for action in &cleanup.actions {
                    if matches!(
                        action.status,
                        CleanupActionStatus::Failed
                            | CleanupActionStatus::Partial
                            | CleanupActionStatus::Blocked
                    ) {
                        failures.push((
                            action.rule_id.clone(),
                            reason_label(action.reason_code.as_ref()).to_string(),
                        ));
                    }
                }
            }
        }
        OperationDetails::LargeFileCleanup(details)
        | OperationDetails::DuplicateFileCleanup(details) => {
            for item in &details.items {
                if item.status == FileCleanupHistoryItemStatus::Failed {
                    // FileCleanupHistoryItem 只有 path + status，没有原因字段。
                    // 报路径就够了 —— 用户看到路径就知道是哪个文件。
                    failures.push((item.path.clone(), "删除失败".to_string()));
                }
            }
        }
        OperationDetails::PrivacyCleanup(details) => {
            for item in &details.items {
                if matches!(
                    item.status,
                    PrivacyCleanupHistoryItemStatus::Failed
                        | PrivacyCleanupHistoryItemStatus::Cancelled
                ) {
                    failures.push((
                        format!("{}（{:?}）", item.source_id, item.kind),
                        item.failure_reason
                            .clone()
                            .unwrap_or_else(|| "原因未记录".to_string()),
                    ));
                }
            }
        }
        OperationDetails::SystemOptimization(details) => {
            for item in &details.items {
                if item.status == SystemOptimizationHistoryItemStatus::Failed {
                    failures.push((
                        item.setting_id.clone(),
                        setting_failure_label(item.failure_reason.as_ref()).to_string(),
                    ));
                }
            }
        }
        OperationDetails::StartupManagement(details) => {
            for item in &details.items {
                if item.status == StartupHistoryItemStatus::Failed {
                    failures.push((
                        item.display_name.clone(),
                        item.failure_reason
                            .clone()
                            .unwrap_or_else(|| "原因未记录".to_string()),
                    ));
                }
            }
        }
        OperationDetails::ApplicationUninstall(_) => {}
    }

    if failures.is_empty() {
        return None;
    }

    let shown: Vec<String> = failures
        .iter()
        .take(3)
        .map(|(name, reason)| format!("{name}（{reason}）"))
        .collect();
    let more = if failures.len() > 3 {
        format!("，另有 {} 项", failures.len() - 3)
    } else {
        String::new()
    };
    Some(format!("未完成：{}{}", shown.join("、"), more))
}

/// 系统设置改动失败的原因。
fn setting_failure_label(
    reason: Option<&mangodisk_core::SystemSettingChangeFailureReason>,
) -> &'static str {
    use mangodisk_core::SystemSettingChangeFailureReason as R;
    match reason {
        Some(R::PermissionDenied) => "没有权限",
        Some(R::Unsupported) => "本机不支持这一项",
        Some(R::VerificationFailed) => "改完后校验未通过",
        Some(R::PlatformFailure) => "系统调用失败",
        Some(R::UserCancelled) => "被取消",
        // 这个变体代表"其实改成了"，不该出现在失败列表里，但防御一下
        Some(R::SettingChanged) => "已改动",
        None => "原因未记录",
    }
}

pub fn list(_args: &Value) -> WsysResult<Page> {
    let records = mangodisk_core::HistoryService::list().map_err(WsysError::from_core)?;
    let mut builder = PageBuilder::new("history", "history_list", PageKind::Report, "操作历史")
        .subtitle(format!("最近 {} 条操作记录", records.len()))
        .summary(SummaryCard::new("records", "记录数", records.len(), Tier::Blue));

    if records.is_empty() {
        return builder
            .section(
                Section::new("empty", "结果", Tier::Green).item(
                    Item::new("history:none", "暂无操作记录")
                        .detail("执行一次清理/优化后，这里会出现可追溯的记录")
                        .tag("空", Tier::Gray)
                        .readonly("无需操作"),
                ),
            )
            .build()
            .map_err(WsysError::internal);
    }

    let total_released: u64 = records.iter().filter_map(|r| r.released_bytes).sum();
    builder = builder
        .summary(SummaryCard::new("released", "累计释放", format_bytes(total_released), Tier::Green))
        .action("history_clear");

    let mut section = Section::new("records", "记录", Tier::Blue).desc("按时间倒序，只读");
    for record in records.iter().take(100) {
        let (outcome_text, tier) = outcome_label(record.outcome.as_str());
        let category = category_label(&format!("{:?}", record.category));
        let released = record.released_bytes.unwrap_or(0);
        let when = chrono::DateTime::from_timestamp_millis(record.finished_at_ms as i64)
            .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "-".to_string());
        let mut item = Item::new(format!("record:{}", record.operation_id), format!("{category} · {when}"))
            .detail({
                // 有逐项失败原因就写出来 —— 只说「3 项失败」等于没说：
                // 成功了不用管，只有失败才需要重试，那才是用户来看历史的目的。
                match failed_summary(record) {
                    Some(detail) => format!(
                        "{outcome_text} · 释放 {} · 影响 {} 项 · {detail}",
                        format_bytes(released),
                        record.affected_item_count
                    ),
                    None => format!(
                        "{outcome_text} · 释放 {} · 影响 {} 项{}",
                        format_bytes(released),
                        record.affected_item_count,
                        if record.failed_item_count > 0 {
                            format!(" · {} 项失败", record.failed_item_count)
                        } else {
                            String::new()
                        }
                    ),
                }
            })
            .bytes(released)
            .tag(category, Tier::Blue)
            .tag(outcome_text, tier)
            .meta("operationId", json!(record.operation_id))
            .meta("category", json!(format!("{:?}", record.category)));
        if record.dry_run {
            item = item.tag("演练", Tier::Gray);
        }
        section = section.item(item);
    }

    builder.section(section).build().map_err(WsysError::internal)
}

/// The clear operation itself only runs after approval; this page exists so a
/// domain tool can hand the human a decision surface for it.
pub fn clear_reference(_args: &Value) -> WsysResult<Page> {
    PageBuilder::new("history", "history_clear", PageKind::Info, "清空操作历史")
        .subtitle("该操作只能在页面上审批后执行")
        .section(
            Section::new("target", "目标", Tier::Orange).item(
                Item::new("history:all", "全部操作历史")
                    .detail("删除本产品记录的全部操作历史；不影响系统任何内容")
                    .tag("可恢复", Tier::Green)
                    .action("history_clear"),
            ),
        )
        .build()
        .map_err(WsysError::internal)
}