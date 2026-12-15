//! Action execution: the one and only path to a system mutation.
//!
//! Contract:
//! * Every call requires a **consumed approval ticket** bound to
//!   `(page, action, item set)`.
//! * `dry_run` defaults to `true` at the adapter boundary; the caller must opt in
//!   to a real run explicitly.
//! * All confirmation steps declared by the level are re-verified server-side, so
//!   a hand-crafted HTTP request cannot skip them.
//!
//! The MCP adapter never calls into this module (see `docs/02-设计/INTERFACE-page-json-v1.md`
//! §7 G1); only `page::http` and `cli` do.

use std::sync::Arc;

pub mod catalog;
pub mod controls;
pub mod core_port;
pub mod gate;
pub mod prechecks;
pub mod runners;

pub mod elevated;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{ErrorCode, WsysError, WsysResult};
use crate::page::model::{Level, Page};
use crate::page::store::{self, ActionItemResult, ApprovalState};

/// Hard ceiling for a single action; guards against an accidental "select all"
/// on a huge file set. Configure with `WSYS_MAX_ACTION_BYTES`.
pub fn max_action_bytes() -> u64 {
    std::env::var("WSYS_MAX_ACTION_BYTES")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(50 * 1024 * 1024 * 1024)
}

/// Progress callback: `(done, total, message)`.
pub type ProgressCallback = dyn Fn(usize, usize, &str);

pub struct ExecuteParams<'a> {
    pub page: &'a Page,
    pub action_id: &'a str,
    pub item_ids: &'a [String],
    /// Explicit opt-in to mutate. Anything else is a rehearsal.
    pub dry_run: bool,
    pub approval_id: &'a str,
    /// Pre-created job id (the HTTP layer needs to return it before the work
    /// starts). `None` lets the executor create its own job.
    pub job_id: Option<&'a str>,
    /// `(done, total, message)` — called on the calling thread.
    pub progress: Option<&'a ProgressCallback>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionOutcome {
    pub level: Level,
    pub dry_run: bool,
    pub results: Vec<ActionItemResult>,
    pub released_bytes: u64,
    pub failed: usize,
    pub summary: serde_json::Value,
}

/// Execute one action for an explicit item set.
pub fn execute(params: ExecuteParams<'_>) -> WsysResult<ExecutionOutcome> {
    let def = catalog::definition(params.action_id)
        .ok_or_else(|| WsysError::invalid(format!("未知动作 {}", params.action_id)))?;

    // ── -1. 启动门：检查服务是否允许写操作 ──
    //
    // 无 `--allow-write` 时，所有写动作返回 WRITE_DISABLED。
    // 无 `--allow-system` 时，settings/startup/maintenance 的写动作也返回 WRITE_DISABLED。
    // 这样可以在"只读部署模式"下启动服务，比如只给 agent 扫描能力、不给写能力。
    if !params.dry_run {
        let gate = crate::actions::gate::server_gate();
        if gate.write_disabled() {
            return Err(WsysError::new(
                ErrorCode::WriteDisabled,
                "服务未开启写权限（--allow-write），所有写动作不可用",
            ));
        }
        if gate.system_disabled()
            && gate::is_system_action(&params.action_id)
        {
            return Err(WsysError::new(
                ErrorCode::WriteDisabled,
                "服务未开启系统写权限（--allow-system），该动作不可用",
            ));
        }
    }

    // ── -0. 速率门：域级单飞 ──
    //
    // 同域的写操作串行执行，防止并发操作互相干扰。
    // 演练（dry_run）不获取锁，允许并发预览。
    // 锁在函数结束时自动释放（通过 _domain_guard 的生命周期）。
    let _domain_arc: Arc<std::sync::Mutex<()>> = if !params.dry_run {
        let domain = gate::domain_of_action(&params.action_id);
        gate::domain_lock_arc(domain)
    } else {
        Arc::new(std::sync::Mutex::new(()))
    };
    let _domain_guard = if !params.dry_run {
        Some(_domain_arc.lock().unwrap_or_else(|e| e.into_inner()))
    } else {
        None
    };

    // ── 0. 需要提权的动作，先把活交给提权进程 ──
    //
    // **必须在消费审批单之前判断。** 审批单是一次性的（防重放），而提权子进程
    // 会带着同一个 `approval_id` 完整重走一遍 `execute`。如果这里先消费了，
    // 子进程拿到的就是一张废票 —— 它会明确报「审批单已被使用（一次性）」并退出。
    // 表现就是：页面一直转、最后报「提权执行超时：没有收到结果」，
    // 而真实原因藏在提权进程写的结果文件里，从主进程完全看不到。
    //
    // 放前面的另一个好处：审批票据的消费点只剩一个（真正执行的那一层），
    // 「一次性」的语义更容易推理。
    //
    // 判 `needs_admin` 而不是 `controls::requires_for(..).elevate`：
    //   * `requires.elevate` 是**给用户看的**（页面上标"需提权"），L9/L10 自动带上；
    //   * 真正需要**本进程**已提权的，只有"我们自己要写 HKLM / 改服务"这类动作。
    // 卸载交给官方安装器，它自己会弹 UAC —— 强求先以管理员重开只会挡住正常使用。
    //
    // 演练不写系统，也就不需要提权：`!params.dry_run` 这条避免演练时无谓地弹 UAC。
    if def.needs_admin && !params.dry_run && !crate::paths::is_elevated() {
        let report = elevated::delegate(
            params.page,
            params.action_id,
            params.item_ids,
            params.dry_run,
            params.approval_id,
        )?;
        return if report.ok {
            Ok(ExecutionOutcome {
                level: def.level,
                dry_run: report.dry_run,
                results: report.results,
                released_bytes: report.released_bytes,
                failed: report.failed,
                summary: report.summary,
            })
        } else {
            Err(WsysError::new(
                ErrorCode::ElevationRequired,
                report.error.unwrap_or_else(|| "提权执行失败".to_string()),
            ))
        };
    }

    // ── 1. the human gate ──
    //
    // A rehearsal (default) mutates nothing, so it needs no ticket: an agent may
    // preview freely. A real run consumes a one-shot approval ticket that only a
    // person could have granted on the page — the HTTP layer refuses to decide an
    // approval without the page cookie.
    let approval = if params.dry_run {
        None
    } else {
        let consumed = store::global().consume_approval(
            params.approval_id,
            &params.page.page_id,
            params.action_id,
            params.item_ids,
        )?;
        debug_assert_eq!(consumed.state, ApprovalState::Consumed);
        Some(consumed)
    };

    // ── 2. recompute the level from the *current* item set ──
    let mut bytes = 0u64;
    let mut files = 0u64;
    let mut items = Vec::with_capacity(params.item_ids.len());
    for id in params.item_ids {
        let item = params
            .page
            .find_item(id)
            .ok_or_else(|| {
                // `group:<id>@sel=...` 找不到通常意味着「把所有项都标成了重复项」——
                // 没有保留项就该拒绝，而不是删光。
                if id.contains("@sel=") {
                    WsysError::invalid(
                        "所选重复项覆盖了该组全部副本：必须至少保留一份作为「保留项」",
                    )
                } else {
                    WsysError::invalid(format!("条目不存在: {id}"))
                }
            })?
            .into_owned();
        bytes += item.size.unwrap_or(0);
        files += item.file_count.unwrap_or(0);
        items.push(item.clone());
    }

    // ── 2a. 范围门：检查删除类动作的目标是否在 --deny-roots 范围内 ──
    if gate::is_destructive_action(&params.action_id) && !params.dry_run {
        let gate_cfg = gate::server_gate();
        if !gate_cfg.deny_roots.is_empty() {
            let denied: Vec<&str> = items
                .iter()
                .filter_map(|item| item.path.as_deref())
                .filter(|path| gate_cfg.is_path_denied(path))
                .collect();
            if !denied.is_empty() {
                return Err(WsysError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "{} 个目标在禁止删除的范围内（--deny-roots）：{}",
                        denied.len(),
                        denied.join(", ")
                    ),
                ));
            }
        }
    }

    let level = def.level.escalate(bytes, files);
    if let Some(approved) = &approval {
        if level > approved.level {
            // The item set grew between approval and execution — refuse rather than
            // silently upgrading the impact beyond what the user agreed to.
            return Err(WsysError::new(
                ErrorCode::PlanStale,
                format!(
                    "规模已变化（审批为 {}，当前为 {}），请重新发起审批",
                    approved.level.as_str(),
                    level.as_str()
                ),
            ));
        }
    }

    // ── 3. 提权已经在 L0 处理过了（那里必须早于审批单消费）──
    // The ceiling guards a bulk delete against an accidental "select all".
    // Navigation and reversible edits have no such failure mode, so a 238 GB
    // volume can still be opened or revealed.
    if level.is_destructive() && bytes > max_action_bytes() {
        return Err(WsysError::new(
            ErrorCode::InvalidInput,
            format!(
                "单次操作规模过大（{}），超过上限 {}，请分批处理",
                crate::page::format_bytes(bytes),
                crate::page::format_bytes(max_action_bytes())
            ),
        ));
    }

    // ── 4. prechecks ──
    let verdict = prechecks::run(params.page, params.action_id, &items);
    if let Some(failure) = verdict.blocking() {
        return Err(WsysError::invalid(format!("前置校验未通过：{failure}")));
    }

    // ── 5. dispatch ──
    let job_id = match params.job_id {
        Some(id) => id.to_string(),
        None => store::global().create_job(&params.page.page_id, params.action_id, items.len(), params.dry_run),
    };
    let report = runners::run(runners::RunContext {
        page: params.page,
        action_id: params.action_id,
        items: &items,
        dry_run: params.dry_run,
        level,
        job_id: &job_id,
        progress: params.progress,
    });

    let (results, released_bytes) = match report {
        Ok(outcome) => (outcome.results, outcome.released_bytes),
        Err(error) => {
            store::global().update_job(&job_id, |job| {
                job.state = store::JobState::Failed;
                job.message = error.message.clone();
                job.finished_at_ms = Some(now_ms());
            });
            audit(params.page, params.action_id, &items, level, params.dry_run, &error, 0);
            return Err(error);
        }
    };

    let failed = results.iter().filter(|r| !r.ok).count();
    let summary = json!({
        "jobId": job_id,
        "actionId": params.action_id,
        "level": level.as_str(),
        "dryRun": params.dry_run,
        "itemCount": items.len(),
        "releasedBytes": released_bytes,
        "failedCount": failed,
        "succeededCount": results.len() - failed,
    });

    store::global().update_job(&job_id, |job| {
        job.state = if failed > 0 { store::JobState::Failed } else { store::JobState::Done };
        job.done = results.len();
        job.message = if failed > 0 {
            format!("完成，其中 {failed} 项失败")
        } else {
            "全部完成".to_string()
        };
        job.finished_at_ms = Some(now_ms());
        job.results = results.clone();
        job.summary = Some(summary.clone());
    });

    audit(
        params.page,
        params.action_id,
        &items,
        level,
        params.dry_run,
        &WsysError::internal("ok"),
        released_bytes,
    );

    Ok(ExecutionOutcome { level, dry_run: params.dry_run, results, released_bytes, failed, summary })
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn audit(
    page: &Page,
    action_id: &str,
    items: &[crate::page::model::Item],
    level: Level,
    dry_run: bool,
    outcome: &WsysError,
    released_bytes: u64,
) {
    let Ok(root) = crate::paths::state_root() else { return };
    let record = json!({
        "ts": crate::paths::now_iso(),
        "pageId": page.page_id,
        "domain": page.domain,
        "tool": page.tool,
        "actionId": action_id,
        "level": level.as_str(),
        "dryRun": dry_run,
        "itemCount": items.len(),
        "itemIds": items.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
        "releasedBytes": released_bytes,
        "result": outcome.code.as_str(),
        "message": outcome.message,
    });
    if let Err(error) = crate::paths::append_jsonl(&root.join("audit.jsonl"), &record) {
        log::warn!("写审计日志失败: {error}");
    }
}