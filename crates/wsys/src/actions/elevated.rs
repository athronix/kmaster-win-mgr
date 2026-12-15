//! 提权代理：把「需要管理员权限」的动作交给一个 UAC 提权进程执行。
//!
//! 为什么要这一层：Windows 上非提权进程改不了 HKLM / 系统目录，而用户已经
//! 在页面上审批过了——此时再让用户「以管理员重开整个程序」是把审批白做一遍。
//! 正确做法是**在执行这一刻**用 `runas` 拉起自身，把同一件事做完。
//!
//! 协议（两个临时文件，都在 `%TEMP%` 下，用完即删）：
//!
//! ```text
//! 主进程                         提权进程（wsys _elevated）
//!   ├─ 写 spec.json  ───────────▶ 读 spec.json
//!   ├─ ShellExecuteW "runas"         执行 actions::execute（此时已提权）
//!   ├─ 轮询 out.json   ◀─────────── 写 out.json
//!   └─ 解析 out.json → ExecutionOutcome
//! ```
//!
//! 安全边界：spec 里带的是**页面 id + 条目 id + 审批单 id**，
//! 提权进程会重新从 store 取页面、重新走一遍 `actions::execute` 的全部闸门
//! （审批单一次性、条目必须还属于该页面），所以提权不会绕过任何检查。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ErrorCode, WsysError, WsysResult};
use crate::page::model::Page;
use crate::page::store::ActionItemResult;

/// 主进程写、提权进程读的任务描述。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElevatedSpec {
    pub action_id: String,
    pub item_ids: Vec<String>,
    pub dry_run: bool,
    pub approval_id: String,
    /// 页面快照：提权进程可能跑在另一个进程里，读不到内存 store，
    /// 所以直接把页面一起带过去。条目合法性由 `execute` 再校验一遍。
    pub page: Value,
    pub out_path: String,
}

/// 提权进程写、主进程读的结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElevatedReport {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub results: Vec<ActionItemResult>,
    #[serde(default)]
    pub released_bytes: u64,
    #[serde(default)]
    pub failed: usize,
    #[serde(default)]
    pub summary: Value,
}

fn temp_path(tag: &str) -> std::path::PathBuf {
    let token = &crate::paths::random_token()[..12];
    std::env::temp_dir().join(format!("wsys-elev-{tag}-{token}.json"))
}

/// 主进程侧：把任务交出去，等结果。
pub fn delegate(
    page: &Page,
    action_id: &str,
    item_ids: &[String],
    dry_run: bool,
    approval_id: &str,
) -> WsysResult<ElevatedReport> {
    let spec_path = temp_path("spec");
    let out_path = temp_path("out");

    let spec = ElevatedSpec {
        action_id: action_id.to_string(),
        item_ids: item_ids.to_vec(),
        dry_run,
        approval_id: approval_id.to_string(),
        page: serde_json::to_value(page)
            .map_err(|e| WsysError::internal(format!("序列化页面失败: {e}")))?,
        out_path: out_path.to_string_lossy().to_string(),
    };
    let body = serde_json::to_vec(&spec)
        .map_err(|e| WsysError::internal(format!("序列化提权任务失败: {e}")))?;
    std::fs::write(&spec_path, body)
        .map_err(|e| WsysError::internal(format!("写提权任务失败: {e}")))?;

    let args = vec![
        "_elevated".to_string(),
        spec_path.to_string_lossy().to_string(),
    ];
    log::warn!("delegate 诊断: 即将调用 run_elevated，args={:?}", args);
    let launched = crate::page::shell::run_elevated(&args);
    log::warn!("delegate 诊断: run_elevated 返回 ok={}", launched.is_ok());

    // 无论启动是否成功，spec 都该清掉；out 由提权进程写。
    let _ = std::fs::remove_file(&spec_path);
    launched?;

    // 等提权进程把结果写完。用户要在 UAC 上点一下，所以给足时间。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(180);
    loop {
        if out_path.exists() {
            match std::fs::read(&out_path) {
                Ok(bytes) if !bytes.is_empty() => {
                    let _ = std::fs::remove_file(&out_path);
                    return serde_json::from_slice::<ElevatedReport>(&bytes).map_err(|e| {
                        WsysError::internal(format!("解析提权结果失败: {e}"))
                    });
                }
                _ => {}
            }
        }
        if std::time::Instant::now() > deadline {
            let _ = std::fs::remove_file(&out_path);
            return Err(WsysError::new(
                ErrorCode::ElevationRequired,
                "提权执行超时：没有收到结果（可能在 UAC 上取消了授权）",
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// 提权进程侧：读 spec、执行、写结果。返回退出码。
pub fn run_from_spec(spec_path: &str) -> i32 {
    let report = match std::fs::read(spec_path) {
        Ok(bytes) => match serde_json::from_slice::<ElevatedSpec>(&bytes) {
            Ok(spec) => execute_spec(&spec),
            Err(error) => ElevatedReport {
                ok: false,
                error: Some(format!("提权任务格式错误: {error}")),
                error_code: Some("INVALID_INPUT".to_string()),
                level: None,
                dry_run: false,
                results: Vec::new(),
                released_bytes: 0,
                failed: 0,
                summary: Value::Null,
            },
        },
        Err(error) => ElevatedReport {
            ok: false,
            error: Some(format!("读取提权任务失败: {error}")),
            error_code: Some("INVALID_INPUT".to_string()),
            level: None,
            dry_run: false,
            results: Vec::new(),
            released_bytes: 0,
            failed: 0,
            summary: Value::Null,
        },
    };

    let out_path = std::fs::read(spec_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<ElevatedSpec>(&b).ok())
        .map(|s| s.out_path)
        .unwrap_or_default();
    if out_path.is_empty() {
        return 2;
    }
    let body = serde_json::to_vec(&report).unwrap_or_default();
    if std::fs::write(&out_path, body).is_err() {
        return 2;
    }
    let _ = std::fs::remove_file(spec_path);
    if report.ok { 0 } else { 1 }
}

fn execute_spec(spec: &ElevatedSpec) -> ElevatedReport {
    let page: Page = match serde_json::from_value(spec.page.clone()) {
        Ok(page) => page,
        Err(error) => {
            return ElevatedReport {
                ok: false,
                error: Some(format!("提权进程无法解析页面: {error}")),
                error_code: Some("INVALID_INPUT".to_string()),
                level: None,
                dry_run: spec.dry_run,
                results: Vec::new(),
                released_bytes: 0,
                failed: 0,
                summary: Value::Null,
            }
        }
    };

    match crate::actions::execute(crate::actions::ExecuteParams {
        page: &page,
        action_id: &spec.action_id,
        item_ids: &spec.item_ids,
        dry_run: spec.dry_run,
        approval_id: &spec.approval_id,
        job_id: None,
        progress: None,
    }) {
        Ok(outcome) => ElevatedReport {
            ok: true,
            error: None,
            error_code: None,
            level: Some(format!("{:?}", outcome.level)),
            dry_run: outcome.dry_run,
            results: outcome.results,
            released_bytes: outcome.released_bytes,
            failed: outcome.failed,
            summary: outcome.summary,
        },
        Err(error) => ElevatedReport {
            ok: false,
            error: Some(error.message.clone()),
            error_code: Some(format!("{:?}", error.code)),
            level: None,
            dry_run: spec.dry_run,
            results: Vec::new(),
            released_bytes: 0,
            failed: 0,
            summary: Value::Null,
        },
    }
}