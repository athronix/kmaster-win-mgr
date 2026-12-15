//! Stable outward-facing error codes plus the internal error type.
//!
//! The codes in [`ErrorCode`] are a **contract** (see
//! `docs/02-设计/INTERFACE-page-json-v1.md` §9); they do not change when the
//! vendored `mangodisk_core::CoreErrorCode` set changes. Mapping happens in
//! [`WsysError::from_core`] only.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidInput,
    Busy,
    Cancelled,
    PlanExpired,
    PlanStale,
    ResultExpired,
    SessionExpired,
    CapabilityMissing,
    ElevationRequired,
    PermissionDenied,
    ApprovalRequired,
    ApprovalRejected,
    ApprovalExpired,
    /// A destructive tool was called by an agent without going through the page.
    NeedUiConfirm,
    /// An approval decision arrived from a non-page caller (API token / CLI).
    HumanConfirmationRequired,
    PageViewRequired,
    Partial,
    /// 服务未开启写权限（--allow-write），写动作不可用。
    WriteDisabled,
    Internal,
}

impl ErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "INVALID_INPUT",
            Self::Busy => "BUSY",
            Self::Cancelled => "CANCELLED",
            Self::PlanExpired => "PLAN_EXPIRED",
            Self::PlanStale => "PLAN_STALE",
            Self::ResultExpired => "RESULT_EXPIRED",
            Self::SessionExpired => "SESSION_EXPIRED",
            Self::CapabilityMissing => "CAPABILITY_MISSING",
            Self::ElevationRequired => "ELEVATION_REQUIRED",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::ApprovalRequired => "APPROVAL_REQUIRED",
            Self::ApprovalRejected => "APPROVAL_REJECTED",
            Self::ApprovalExpired => "APPROVAL_EXPIRED",
            Self::NeedUiConfirm => "NEED_UI_CONFIRM",
            Self::HumanConfirmationRequired => "HUMAN_CONFIRMATION_REQUIRED",
            Self::PageViewRequired => "PAGE_VIEW_REQUIRED",
            Self::Partial => "PARTIAL",
            Self::WriteDisabled => "WRITE_DISABLED",
            Self::Internal => "INTERNAL",
        }
    }

    pub const fn retryable(self) -> bool {
        matches!(self, Self::Busy)
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug)]
pub struct WsysError {
    pub code: ErrorCode,
    pub message: String,
    /// Suggest a retry delay for `BUSY`; rendered as `retryAfterMs`.
    pub retry_after_ms: Option<u64>,
    /// Underlying core code, kept for diagnostics only (never parsed by clients).
    pub core_code: Option<String>,
    /// Machine-usable next step, e.g. which scan tool produces the page.
    pub how_to: Option<String>,
    /// Explicit instructions so an agent stops retrying the blocked call.
    pub caller_should: Vec<String>,
}

impl WsysError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after_ms: None,
            core_code: None,
            how_to: None,
            caller_should: Vec::new(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }

    pub fn capability(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::CapabilityMissing, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    pub fn busy(retry_after_ms: u64) -> Self {
        Self {
            code: ErrorCode::Busy,
            message: "另一个操作正在进行，请稍后重试".to_string(),
            retry_after_ms: Some(retry_after_ms),
            core_code: None,
            how_to: None,
            caller_should: Vec::new(),
        }
    }

    /// The protocol-layer gate: an agent asked to *execute* something that only a
    /// human may trigger from the result page.
    ///
    /// The payload is deliberately instructive (`howTo` + `callerShould`) so a
    /// model stops retrying with `dryRun:false` and switches to handing the page
    /// URL to the user.
    pub fn need_ui_confirm(tool: &str, risk: &str, page_hint: &str) -> Self {
        let mut error = Self::new(
            ErrorCode::NeedUiConfirm,
            "破坏性操作不能由工具调用直接执行 —— 选择权与执行权都归用户，必须通过结果页面点击执行。",
        );
        error.how_to = Some(page_hint.to_string());
        error.caller_should = vec![
            "不要用 dryRun=false 重试".to_string(),
            format!("改为调用 {tool} 获取结果页，把 pageUrl 交给用户"),
            "由用户在页面上勾选、审批并点击执行后，服务端才会真正改动系统".to_string(),
        ];
        error.core_code = Some(format!("gated:{risk}"));
        error
    }

    /// A destructive decision must be made by a person in the rendered page.
    ///
    /// An API token is **not** enough: the token lives in `server.json` and any
    /// local process can read it, so accepting it here would let an agent approve
    /// its own request.
    /// 读页面内容必须先"打开过"这个页面（G3 requireView）。
    ///
    /// 光有 token 只能建页面、看存在哪些页面，不能读页面内容 —— 这样即使 token
    /// 泄漏到浏览器上下文，也无法在没渲染页面的情况下枚举结果、拼出审批。
    pub fn page_view_required(page_id: &str) -> Self {
        let mut error = Self::new(
            ErrorCode::PageViewRequired,
            "读页面内容前必须先打开该页面（缺少页面会话）",
        );
        error.how_to = Some(format!("GET /view/{page_id}（页面会种下会话 cookie）"));
        error.caller_should = vec![
            "MCP/CLI 读页面走进程内接口，不受此限制".to_string(),
            "HTTP 调用方应先 GET /view/{page_id} 再读 /api/page/{page_id}".to_string(),
        ];
        error
    }

    pub fn human_confirmation_required(why: &str) -> Self {
        let mut error = Self::new(
            ErrorCode::HumanConfirmationRequired,
            format!("该决策必须由人在结果页面上完成（{why}）"),
        );
        error.how_to = Some("打开 pageUrl，由用户在页面上勾选并点击确认".to_string());
        error.caller_should = vec![
            "不要把 X-WSYS-Token 当作审批凭据".to_string(),
            "把 pageUrl 交给用户，等他/她在页面上确认".to_string(),
            "确认后由服务端执行，调用方只负责读取结果".to_string(),
        ];
        error
    }

    pub fn from_core(error: mangodisk_core::CoreError) -> Self {
        let core_code = format!("{:?}", error.code());
        let raw = error.diagnostic().to_string();
        let code = map_core_code(&core_code, &raw);
        // Core 的诊断是英文 + 调试痕迹（`kind=NotFound os_code=Some(3) error=…`），
        // 直接给用户看等于把内部细节抛出去。这里翻成能照着做的话。
        let message = humanize_core_message(&raw, code);
        let mut mapped = Self::new(code, message);
        // 原文仍然保留在 coreCode 之外的地方是拿不到的 —— 但至少 CLI / 日志里
        // 还能从 coreCode 看出来是哪一类。真要排查就把 `--verbose` 打出来。
        mapped.core_code = Some(core_code);
        mapped
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        map.insert("code".into(), self.code.as_str().into());
        map.insert("message".into(), self.message.clone().into());
        map.insert("retryable".into(), self.code.retryable().into());
        if let Some(delay) = self.retry_after_ms {
            map.insert("retryAfterMs".into(), delay.into());
        }
        if let Some(core) = &self.core_code {
            map.insert("coreCode".into(), core.clone().into());
        }
        if let Some(how_to) = &self.how_to {
            map.insert("howTo".into(), how_to.clone().into());
        }
        if !self.caller_should.is_empty() {
            map.insert("callerShould".into(), self.caller_should.clone().into());
        }
        if self.code == ErrorCode::NeedUiConfirm {
            map.insert("blocked".into(), true.into());
        }
        serde_json::Value::Object(map)
    }
}

fn map_core_code(core_code: &str, message: &str) -> ErrorCode {
    let lower = message.to_lowercase();
    match core_code {
        "InvalidInput" => {
            if lower.contains("expired") {
                if lower.contains("custom") {
                    ErrorCode::SessionExpired
                } else {
                    ErrorCode::PlanExpired
                }
            } else {
                ErrorCode::InvalidInput
            }
        }
        "PermissionDenied" => ErrorCode::PermissionDenied,
        "OperationBusy" => ErrorCode::Busy,
        "OperationCancelled" => ErrorCode::Cancelled,
        "Platform" => {
            if lower.contains("elevat") || lower.contains("administrator") {
                ErrorCode::ElevationRequired
            } else {
                ErrorCode::CapabilityMissing
            }
        }
        _ => {
            // Core 有时用 Internal 包装"这个应用不可卸载"这类**输入问题**。
            // 报 INTERNAL 会让用户以为程序出错、要提 bug；实际是"换一个再试"。
            if lower.contains("expired") {
                // 扫描/计划会话过期不是"内部错误"，用户重跑一次就好。
                if lower.contains("custom") {
                    ErrorCode::SessionExpired
                } else if lower.contains("large-file") || lower.contains("scan") {
                    ErrorCode::SessionExpired
                } else {
                    ErrorCode::PlanExpired
                }
            } else if lower.contains("unavailable")
                || lower.contains("not found")
                || lower.contains("not ready")
                || lower.contains("does not exist")
            {
                ErrorCode::InvalidInput
            } else {
                ErrorCode::Internal
            }
        }
    }
}

/// 把 Core 的英文诊断翻成用户能照着做的话。
///
/// 认不出的消息**保留原文并加一句说明** —— 宁可露出诊断信息，
/// 也不要让用户只拿到一句"未知错误"。
fn humanize_core_message(raw: &str, code: ErrorCode) -> String {
    let lower = raw.to_lowercase();

    // ── 应用卸载 ──
    if lower.contains("not ready for uninstall planning") {
        return "该应用当前不能卸载：可能正在运行，或缺少卸载所需的信息。请先关闭它再试。".into();
    }
    if lower.contains("uninstall candidate is unavailable") {
        return "没有找到这个应用：可能已被卸载，或 applicationId 不对。".into();
    }

    // ── 隐私 ──
    if lower.contains("privacy scan session has expired") || lower.contains("privacy scan session expired") {
        return "隐私扫描会话已过期，请重新运行 privacy_scan。".into();
    }

    // ── 启动项 ──
    if lower.contains("startup item identifier is invalid") {
        return "启动项 ID 无效：scanId 或 itemId 对不上，请重新运行 startup_scan 后再试。".into();
    }

    // ── 计划过期 ──
    if matches!(code, ErrorCode::PlanExpired) {
        return "计划已过期（有效期 5 分钟），请重新生成。".into();
    }

    // ── 路径类（Core 会附带 os error N，翻译成动作建议）──
    if lower.contains("validate path metadata") || lower.contains("os error") {
        if lower.contains("os error 2") {
            return "找不到该文件或目录。".into();
        }
        if lower.contains("os error 3") {
            return "路径不存在：请检查盘符和目录名。".into();
        }
        if lower.contains("os error 5") {
            return "没有权限访问该路径。".into();
        }
        return "无法访问该路径。".into();
    }

    // ── 大文件结果会话过期 ──
    if lower.contains("the large-file result session expired") {
        return "大文件扫描结果已过期，请重新扫描。".into();
    }

    // ── 通用：Core 要求"先扫描，再准备变更" ──
    // 形如 `scan system settings before preparing changes`、
    // `scan startup items before preparing changes`
    if lower.contains("before preparing changes") || lower.contains("before preparing") {
        return "扫描句柄已失效或未提供：请重新运行对应的扫描工具（*_scan）后再试。".into();
    }

    // ── 通用：句柄/会话对不上 ──
    if lower.contains("scan_id") || lower.contains("scan id") {
        if lower.contains("invalid") || lower.contains("unknown") || lower.contains("not found") {
            return "扫描 ID 无法识别：请重新运行对应的扫描工具。".into();
        }
    }

    format!("{raw}（内部诊断信息，可反馈给开发者）")
}

impl fmt::Display for WsysError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for WsysError {}

pub type WsysResult<T> = Result<T, WsysError>;

/// Convert an `io::Error` into a stable code while keeping the message usable.
pub fn io_error(context: &str, error: std::io::Error) -> WsysError {
    let code = match error.kind() {
        std::io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        std::io::ErrorKind::NotFound => ErrorCode::InvalidInput,
        _ => ErrorCode::Internal,
    };
    WsysError::new(code, format!("{context}: {error}"))
}