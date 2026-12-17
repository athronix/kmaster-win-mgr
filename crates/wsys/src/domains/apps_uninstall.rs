//! `apps` 卸载通道：扫描 → 计划 → 关闭占用 → 卸载。
//!
//! 与其它域不同，这里 Core 要求**扫描结果常驻内存**：
//! `prepare_batch_from_catalog(selections, &scan)` 之后才有 `BatchPlan`，而
//! `execute_batch(plan, dry_run, ..)` 只需要 plan。关闭占用进程又要 `&mut scan`。
//!
//! 所以本模块自己维护一份**单槽会话**（扫描 + 已准备计划），语义与 Core 的
//! 其它域一致：新扫描顶掉旧会话，准备新计划顶掉旧计划。
//!
//! 安全边界：
//! * 卸载是 **L9**（输入"确认" + 双重确认），因为它是不可逆的；
//! * `ProtectedApplication` / `ViewOnly` / `RequiresElevation` 不给卸载按钮，只给原因；
//! * 有进程在跑的应用**先关再卸**，关闭是单独一次审批（L4）—— 强关会丢未保存内容。

use mangodisk_core::{
    ApplicationCloseMode, ApplicationUninstallBatchPlan, ApplicationUninstallBatchSelection,
    ApplicationUninstallCapability, ApplicationUninstallCandidate,
    ApplicationUninstallCloseRequest, ApplicationUninstallRecordState, ApplicationUninstallService,
    ApplicationUninstallScanResult,
};
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef,
    SummaryCard, Tier, Warning,
};

/// 单槽会话：Core 的卸载目录 + 已准备计划。
struct Session {
    scan: ApplicationUninstallScanResult,
    plan: Option<ApplicationUninstallBatchPlan>,
}

fn sessions() -> &'static Mutex<Option<Session>> {
    static SLOT: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

const SCAN_HANDLE: &str = "appsScanId";

/// 把一次扫描结果放进单槽会话。
///
/// `apps_scan`（应用清单页）也调用这个：它扫出来的东西和这里完全一样，
/// 只是页面侧重不同。不共享会话的话，清单页的条目即使挂上卸载动作，
/// runner 也会报"没有卸载会话"。
pub(crate) fn remember_scan(result: ApplicationUninstallScanResult) -> String {
    let handle = format!("apps-{}", result.scanned_at_ms);
    let mut slot = sessions().lock().unwrap_or_else(|error| error.into_inner());
    *slot = Some(Session { scan: result, plan: None });
    handle
}

pub fn scan(args: &Value) -> WsysResult<Page> {
    let _ = args;
    let result = ApplicationUninstallService::scan().map_err(WsysError::from_core)?;
    let page = build_scan_page(&result)?;
    let scan_handle = format!("apps-{}", result.scanned_at_ms);
    {
        let mut slot = sessions().lock().unwrap_or_else(|error| error.into_inner());
        *slot = Some(Session { scan: result, plan: None });
    }
    // scan handle 写进页面：后续 plan 需要它来确认"用的是哪一次扫描"。
    let mut page = page;
    if let Some(session) = &mut page.session {
        session.extra.insert(SCAN_HANDLE.to_string(), json!(scan_handle));
    }
    Ok(page)
}

/// 为选中的应用准备卸载计划。
pub fn plan(args: &Value) -> WsysResult<Page> {
    let application_ids: Vec<String> = args
        .get("applicationIds")
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if application_ids.is_empty() {
        return Err(WsysError::invalid("applicationIds 不能为空"));
    }

    let mut slot = sessions().lock().unwrap_or_else(|error| error.into_inner());
    let session = slot.as_mut().ok_or_else(|| {
        WsysError::new(
            crate::error::ErrorCode::SessionExpired,
            "没有卸载扫描会话（单槽：新扫描会顶掉旧的），请先运行 apps_uninstall_scan",
        )
    })?;

    // 组件范围取自扫描结果里"默认选中"的组件：用户勾的是应用，组件粒度由 Core 决定。
    let mut selections = Vec::with_capacity(application_ids.len());
    for application_id in &application_ids {
        let candidate = session
            .scan
            .candidates
            .iter()
            .find(|candidate| &candidate.application_id == application_id)
            .ok_or_else(|| {
                WsysError::invalid(format!("扫描结果里没有应用 {application_id}"))
            })?;
        let component_ids: Vec<String> = candidate
            .components
            .iter()
            .filter(|component| component.default_selected)
            .map(|component| component.component_id.clone())
            .collect();
        if component_ids.is_empty() {
            return Err(WsysError::invalid(format!(
                "应用 {} 没有可卸载组件",
                candidate.name
            )));
        }
        selections.push(ApplicationUninstallBatchSelection {
            application_id: application_id.clone(),
            component_ids,
        });
    }

    let preparation =
        ApplicationUninstallService::prepare_batch_from_catalog(&selections, &session.scan)
            .map_err(WsysError::from_core)?;
    let plan_page = build_plan_page(&preparation.plan, &session.scan)?;
    session.plan = Some(preparation.plan);
    Ok(plan_page)
}

/// 关闭阻止卸载的运行中应用（L4，单独一次审批）。
pub(crate) fn close_running(application_ids: &[String], force: bool) -> WsysResult<String> {
    let mut slot = sessions().lock().unwrap_or_else(|error| error.into_inner());
    let session = slot.as_mut().ok_or_else(|| {
        WsysError::new(
            crate::error::ErrorCode::SessionExpired,
            "没有卸载扫描会话，请重新扫描",
        )
    })?;
    let result = ApplicationUninstallService::close_applications_from_catalog(
        ApplicationUninstallCloseRequest {
            application_ids: application_ids.to_vec(),
            mode: if force {
                ApplicationCloseMode::Force
            } else {
                ApplicationCloseMode::Graceful
            },
        },
        &mut session.scan,
    )
    .map_err(WsysError::from_core)?;

    Ok(format!(
        "已请求关闭 {} 个目标，{} 个完成{}",
        result.targets.len(),
        result
            .targets
            .iter()
            .filter(|target| format!("{:?}", target.status).contains("Completed"))
            .count(),
        if result.remaining_process_count > 0 {
            format!(" · 仍有 {} 个进程存活（可能需要强制关闭）", result.remaining_process_count)
        } else {
            String::new()
        }
    ))
}

/// 执行已准备计划。`plan` 被 Core 按值取走，因此一次只能兑现一次。
///
/// `fallback_ids`：用户可能根本没走"生成计划"这一步，而是直接在扫描页勾选后点卸载。
/// 那种情况下 session.plan 是空的，这里按扫描结果里的默认组件现补一个计划，
/// 而不是甩一句"没有待执行的卸载计划"让用户卡住。
pub(crate) fn execute(
    dry_run: bool,
    authorization: &str,
    fallback_ids: &[String],
) -> WsysResult<String> {
    let plan = {
        let mut slot = sessions().lock().unwrap_or_else(|error| error.into_inner());
        let session = slot.as_mut().ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "没有卸载会话，请重新扫描并准备计划",
            )
        })?;
        if session.plan.is_none() && !fallback_ids.is_empty() {
            // 现补计划：组件粒度仍由 Core 决定（default_selected）。
            let mut selections = Vec::with_capacity(fallback_ids.len());
            for application_id in fallback_ids {
                let candidate = session
                    .scan
                    .candidates
                    .iter()
                    .find(|candidate| &candidate.application_id == application_id)
                    .ok_or_else(|| {
                        WsysError::invalid(format!("扫描结果里没有应用 {application_id}"))
                    })?;
                let component_ids: Vec<String> = candidate
                    .components
                    .iter()
                    .filter(|component| component.default_selected)
                    .map(|component| component.component_id.clone())
                    .collect();
                if component_ids.is_empty() {
                    return Err(WsysError::invalid(format!(
                        "应用 {} 没有可卸载组件",
                        candidate.name
                    )));
                }
                selections.push(ApplicationUninstallBatchSelection {
                    application_id: application_id.clone(),
                    component_ids,
                });
            }
            let preparation =
                ApplicationUninstallService::prepare_batch_from_catalog(&selections, &session.scan)
                    .map_err(WsysError::from_core)?;
            session.plan = Some(preparation.plan);
        }
        session.plan.take().ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "没有待执行的卸载计划（计划一次性：执行过或已被新计划顶掉）",
            )
        })?
    };

    let result = ApplicationUninstallService::execute_batch_with_progress(
        plan,
        dry_run,
        Some(authorization),
        |_| {},
    )
    .map_err(WsysError::from_core)?;

    // 演练时 Core 只填 *previewed_* 计数，affected_* 为 0；用错字段就会显示"0 个应用"。
    let apps = if result.dry_run {
        result.previewed_application_count
    } else {
        result.affected_application_count
    };
    let items = if result.dry_run {
        result.previewed_item_count
    } else {
        result.affected_item_count
    };
    Ok(format!(
        "{} {} 个应用（{} 项）· 释放 {}{}{}",
        if result.dry_run { "演练：" } else { "已卸载" },
        apps,
        items,
        format_bytes(if result.dry_run {
            result.previewed_bytes
        } else {
            result.released_bytes
        }),
        if result.failed_application_count > 0 {
            format!(" · {} 个应用失败", result.failed_application_count)
        } else {
            String::new()
        },
        if result.restart_required { " · 需要重启" } else { "" }
    ))
}

fn build_scan_page(result: &ApplicationUninstallScanResult) -> WsysResult<Page> {
    let mut builder = PageBuilder::new(
        "apps",
        "apps_uninstall_scan",
        PageKind::Scan,
        "应用卸载",
    )
    .subtitle(format!(
        "{} 个应用 · 可卸载 {} · 受阻 {}",
        format_count(result.candidates.len() as u64),
        format_count(result.ready_count),
        format_count(result.blocked_count)
    ))
    .summary(SummaryCard::new("apps", "应用", result.candidates.len() as u64, Tier::Blue))
    .summary(SummaryCard::new("ready", "可卸载", result.ready_count, Tier::Green))
    .summary(SummaryCard::new("blocked", "受阻", result.blocked_count, Tier::Gray))
    .session(SessionRef {
        scan_id: None,
        revision: result.catalog_revision.clone(),
        plan_id: None,
        expires_at: None,
        extra: std::collections::BTreeMap::new(),
    });

    if !result.supported || !result.execution_supported {
        builder = builder.warning(Warning::new(
            "unsupported",
            "当前平台不支持应用卸载执行；下面只作为清单展示",
        ));
    }
    if !result.catalog_actionable {
        builder = builder.warning(Warning::new(
            "not-actionable",
            "目录不可操作（部分条目无法读取）：不会提供卸载动作",
        ));
    }
    if !result.inventory_complete {
        builder = builder.warning(Warning::new(
            "partial",
            "安装清单不完整：可能缺少部分应用",
        ));
    }

    let mut ready = Section::new("ready", "可以卸载", Tier::Orange);
    let mut blocked = Section::new("blocked", "不能卸载", Tier::Gray);
    for candidate in &result.candidates {
        let item = app_item(candidate);
        if candidate.capability == ApplicationUninstallCapability::Ready
            || candidate.capability == ApplicationUninstallCapability::ApplicationRunning
        {
            ready = ready.item(item);
        } else {
            blocked = blocked.item(item);
        }
    }
    if ready.is_empty() {
        ready = Section::new("ready", "可以卸载", Tier::Green).item(
            Item::new("apps:none", "没有可卸载的应用")
                .tag("空", Tier::Gray)
                .readonly("无需操作"),
        );
    }
    builder = builder.section(ready);
    if !blocked.is_empty() {
        builder = builder.section(blocked);
    }

    builder.build().map_err(WsysError::internal)
}

fn app_item(candidate: &ApplicationUninstallCandidate) -> Item {
    let capability = format!("{:?}", candidate.capability);
    let running = !candidate.running_processes.is_empty();
    let mut detail = format!(
        "{} · 约 {}{}",
        candidate
            .version
            .as_deref()
            .map(|version| format!("v{version}"))
            .unwrap_or_else(|| "版本未知".to_string()),
        format_bytes(candidate.total_bytes),
        candidate
            .publisher
            .as_deref()
            .map(|publisher| format!(" · {publisher}"))
            .unwrap_or_default()
    );
    if running {
        detail.push_str(&format!(" · {} 个进程在运行", candidate.running_processes.len()));
    }
    if candidate.record_state == ApplicationUninstallRecordState::OrphanedRegistration {
        detail.push_str(" · 登记项残留（程序本体可能已删除）");
    }

    let mut item = Item::new(
        format!("app:{}", candidate.application_id),
        &candidate.name,
    )
    .detail(detail)
    .bytes(candidate.total_bytes)
    .selected_by_default(capability == "Ready" && !running)
    .meta("applicationId", json!(candidate.application_id))
    .meta("capability", json!(capability))
    .meta("runningProcesses", json!(candidate.running_processes.clone()));
    if let Some(path) = &candidate.application_path {
        item = item.path(path.clone());
    }

    match candidate.capability {
        ApplicationUninstallCapability::Ready => {
            // 挂上动作，条目才能被勾选（前端 isSelectable 要求"有执行动作"）。
            // 先勾选再点「生成卸载计划」可以看组件明细；直接点卸载也行 ——
            // runner 会用 Core 的默认组件现场补一个计划。
            item = item
                .tag("可卸载", Tier::Green)
                .action("apps_uninstall");
        }
        ApplicationUninstallCapability::ApplicationRunning => {
            // 运行中的也能勾：卸载前要先关闭进程，这一页把「关闭」也一并给出。
            item = item
                .tag("运行中", Tier::Orange)
                .action("apps_uninstall")
                .action("apps_close");
        }
        ApplicationUninstallCapability::RequiresElevation => {
            item = item
                .tag("需管理员", Tier::Gray)
                .readonly("需要管理员权限才能卸载；本页不提供动作，请以管理员身份重跑后再选");
        }
        ApplicationUninstallCapability::ProtectedApplication => {
            item = item
                .tag("受保护", Tier::Gray)
                .readonly("系统或厂商保护的应用，不提供卸载");
        }
        ApplicationUninstallCapability::ViewOnly => {
            item = item.tag("只读", Tier::Gray).readonly("只能查看，不能卸载");
        }
    }
    item
}

fn build_plan_page(
    plan: &ApplicationUninstallBatchPlan,
    scan: &ApplicationUninstallScanResult,
) -> WsysResult<Page> {
    let running: Vec<String> = plan
        .plans
        .iter()
        .filter_map(|entry| {
            scan.candidates
                .iter()
                .find(|candidate| candidate.application_id == entry.application_id)
                .filter(|candidate| !candidate.running_processes.is_empty())
                .map(|candidate| candidate.application_id.clone())
        })
        .collect();

    let mut builder = PageBuilder::new(
        "apps",
        "apps_uninstall_plan",
        PageKind::Detail,
        "应用卸载计划",
    )
    .subtitle(format!(
        "{} 个应用 · 预计释放 {}",
        plan.plans.len(),
        format_bytes(plan.expected_bytes)
    ))
    .summary(SummaryCard::new("apps", "待卸载", plan.plans.len() as u64, Tier::Red))
    .summary(SummaryCard::new(
        "bytes",
        "预计释放",
        format_bytes(plan.expected_bytes),
        Tier::Orange,
    ))
    .session(SessionRef {
        scan_id: None,
        revision: Some(plan.catalog_revision.clone()),
        plan_id: Some(plan.batch_id.clone()),
        expires_at: None,
        extra: std::collections::BTreeMap::from([(
            "batchHash".to_string(),
            json!(plan.batch_hash),
        )]),
    })
    .note("卸载计划一次有效；执行前请核对每一个应用。");

    if !running.is_empty() {
        builder = builder.warning(Warning::new(
            "running",
            format!(
                "{} 个应用正在运行：需要先「关闭应用」才能卸载（单独一次确认，强关会丢失未保存内容）",
                running.len()
            ),
        ));
    }

    let mut section = Section::new("apps", "将卸载", Tier::Red);
    for entry in &plan.plans {
        let candidate = scan
            .candidates
            .iter()
            .find(|candidate| candidate.application_id == entry.application_id);
        let mut item = Item::new(
            format!("app:{}", entry.application_id),
            candidate
                .map(|candidate| candidate.name.clone())
                .unwrap_or_else(|| entry.application_id.clone()),
        )
        .detail(format!(
            "{} 个组件 · 预计 {}",
            entry.items.len(),
            format_bytes(entry.expected_bytes)
        ))
        .bytes(entry.expected_bytes)
        .tag("不可逆", Tier::Red)
        .selected_by_default(true)
        .action("apps_uninstall")
        .meta("applicationId", json!(entry.application_id));
        if running.iter().any(|id| id == &entry.application_id) {
            item = item.action("apps_close").tag("运行中", Tier::Orange);
        }
        section = section.item(item);
    }
    builder = builder.section(section);

    if !running.is_empty() {
        let mut close = Section::new("close", "第一步：关闭应用", Tier::Orange)
            .desc("关闭是单独的确认：它会结束进程，未保存的内容会丢失")
            .action("apps_close");
        for application_id in &running {
            let name = scan
                .candidates
                .iter()
                .find(|candidate| &candidate.application_id == application_id)
                .map(|candidate| candidate.name.clone())
                .unwrap_or_else(|| application_id.clone());
            close = close.item(
                Item::new(format!("app:{application_id}"), name)
                    .tag("运行中", Tier::Orange)
                    .selected_by_default(true)
                    .action("apps_close")
                    .meta("applicationId", json!(application_id)),
            );
        }
        builder = builder.section(close);
    }

    builder.build().map_err(WsysError::internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_is_single_slot() {
        // 单槽语义：取走计划后不能再用（计划一次性）。
        let mut slot = sessions().lock().unwrap_or_else(|error| error.into_inner());
        *slot = None;
        drop(slot);
        let result = execute(true, "test", &[]);
        assert!(result.is_err(), "没有计划时必须拒绝执行");
    }
}