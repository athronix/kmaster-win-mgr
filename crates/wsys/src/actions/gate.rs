//! 服务级启动门：控制哪些动作在当前进程配置下可用。
//!
//! 通过 `--allow-write` / `--allow-system` / `--deny-roots` / `--include-full-paths`
//! 启动参数控制：
//! * 无 `--allow-write` → 所有写动作返回 `WRITE_DISABLED`；
//! * 无 `--allow-system` → settings/startup/maintenance 的写动作也返回 `WRITE_DISABLED`；
//! * `--deny-roots` → 删除类动作的目标路径前缀校验；
//! * `--include-full-paths` → 脱敏门开关。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// 域级单飞锁：防止同一域的并发写操作。
///
/// 同域串行；全局并发 ≤2 个写操作。
/// 在 `actions::execute` 中获取，函数结束时释放。
static DOMAIN_LOCKS: OnceLock<RwLock<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();

fn domain_locks() -> &'static RwLock<HashMap<String, Arc<Mutex<()>>>> {
    DOMAIN_LOCKS.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 获取动作所属域的锁 Arc（用于在 execute 中阻塞获取）。
pub fn domain_lock_arc(domain: &str) -> Arc<Mutex<()>> {
    let mut locks = domain_locks().write().unwrap_or_else(|e| e.into_inner());
    locks
        .entry(domain.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// 获取动作所属的域（用于域级单飞）。
pub fn domain_of_action(action_id: &str) -> &'static str {
    match action_id {
        "cleanup_apply" | "cleanup_close_apps" => "cleanup",
        "large_files_delete" => "large_files",
        "duplicates_delete" | "duplicates_hardlink" => "duplicates",
        "privacy_apply" | "privacy_close_browsers" => "privacy",
        "apps_uninstall" | "apps_close" | "apps_remove_record" => "apps",
        "settings_optimize" | "settings_restore" | "explorer_menu_set" => "settings",
        "startup_disable" | "startup_enable" | "startup_remove" => "startup",
        "maintenance_run" | "maintenance_cancel" => "maintenance",
        "history_clear" => "history",
        "browser_homepage_set"
        | "browser_homepage_policy"
        | "browser_homepage_policy_clear"
        | "browser_homepage_uia_apply" => "browser",
        "export_report" => "export",
        "open_path" | "reveal_path" => "nav",
        _ => "other",
    }
}

/// 服务启动配置。
#[derive(Debug, Clone)]
pub struct ServerGate {
    /// 是否允许写操作（--allow-write）。
    pub allow_write: bool,
    /// 是否允许系统写操作（--allow-system）。
    pub allow_system: bool,
    /// 范围门：禁止删除的目录前缀列表（--deny-roots）。
    pub deny_roots: Vec<String>,
    /// 脱敏门：是否返回完整路径（--include-full-paths）。
    /// 默认 false，页面输出时裁剪为「相对+末段」。
    pub include_full_paths: bool,
}

impl ServerGate {
    /// 写操作是否被禁用。
    pub fn write_disabled(&self) -> bool {
        !self.allow_write
    }

    /// 系统写操作是否被禁用。
    pub fn system_disabled(&self) -> bool {
        !self.allow_system
    }

    /// 检查路径是否在拒绝删除的范围内。
    pub fn is_path_denied(&self, path: &str) -> bool {
        self.deny_roots
            .iter()
            .any(|root| path.to_lowercase().starts_with(&root.to_lowercase()))
    }
}

impl Default for ServerGate {
    fn default() -> Self {
        // 默认允许写和系统写（保持与之前的行为一致）。
        // 只有显式传 --no-write / --no-system / --deny-roots 才禁用/限制。
        // 脱敏门默认开启：不返回完整路径。
        Self {
            allow_write: true,
            allow_system: true,
            deny_roots: Vec::new(),
            include_full_paths: false,
        }
    }
}

/// 全局服务门配置（可变，用 RwLock 支持启动时设置）。
static GATE: OnceLock<RwLock<ServerGate>> = OnceLock::new();

fn gate_lock() -> &'static RwLock<ServerGate> {
    GATE.get_or_init(|| RwLock::new(ServerGate::default()))
}

/// 获取服务门配置（只读克隆）。
pub fn server_gate() -> ServerGate {
    gate_lock()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// 设置服务门配置（由 CLI 在启动时调用）。
pub fn set_server_gate(gate: ServerGate) {
    let mut guard = gate_lock().write().unwrap_or_else(|e| e.into_inner());
    *guard = gate;
}

/// 判断动作是否属于"系统写"类别。
///
/// 系统写动作：settings_optimize/settings_restore、startup_disable/enable/remove、
/// maintenance_run、explorer_menu_set、apps_remove_record。
pub fn is_system_action(action_id: &str) -> bool {
    matches!(
        action_id,
        "settings_optimize"
            | "settings_restore"
            | "startup_disable"
            | "startup_enable"
            | "startup_remove"
            | "maintenance_run"
            | "explorer_menu_set"
            | "apps_remove_record"
    )
}

/// 判断动作是否属于"删除"类别（用于范围门检查）。
pub fn is_destructive_action(action_id: &str) -> bool {
    matches!(
        action_id,
        "cleanup_apply"
            | "large_files_delete"
            | "duplicates_delete"
            | "leftovers_apply"
            | "history_clear"
            | "privacy_apply"
            | "apps_uninstall"
            | "apps_remove_record"
    )
}
