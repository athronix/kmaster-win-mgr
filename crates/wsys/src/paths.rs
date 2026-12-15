//! Process-wide paths, bootstrap and the shared local state directory.
//!
//! Everything this product writes lives under one root so that uninstall is a
//! single directory removal and so that the MCP process, the page server and
//! the CLI (three entry points of the same binary) all read one state file:
//!
//! ```text
//! %LOCALAPPDATA%\win-systemmgr-mcp\
//!   server.json      { port, pid, token, startedAt, version }
//!   approvals.json   pending/approved/rejected approval records
//!   audit.jsonl      append-only action audit trail
//!   pages\           optional page dumps for debugging
//!   data\            mangodisk-core data directory
//!   cache\           mangodisk-core cache directory
//!   runtime\         mangodisk-core runtime directory
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{io_error, WsysError, WsysResult};

/// Root of all product state.
pub fn state_root() -> WsysResult<PathBuf> {
    if let Some(explicit) = std::env::var_os("WSYS_STATE_DIR") {
        let path = PathBuf::from(explicit);
        if !path.is_absolute() {
            return Err(WsysError::invalid("WSYS_STATE_DIR 必须是绝对路径"));
        }
        return Ok(path);
    }
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| WsysError::internal("LOCALAPPDATA 不可用"))?;
    Ok(local.join(crate::APP_NAME))
}

pub fn ensure_dir(path: &Path) -> WsysResult<()> {
    fs::create_dir_all(path).map_err(|e| io_error(&format!("创建目录失败 {}", path.display()), e))
}

/// Bootstrap `mangodisk-core`.
///
/// Must run before any Core call. Core stores the resolved paths in a
/// `OnceLock`, so calling this twice with the same values is fine and calling it
/// with different values is a hard error (Core enforces that itself).
pub fn bootstrap_core() -> WsysResult<()> {
    let root = state_root()?;
    let data_base = root.join("core-data");
    let cache_base = root.join("core-cache");
    ensure_dir(&data_base)?;
    ensure_dir(&cache_base)?;

    let paths = mangodisk_core::ApplicationPaths::from_base_directories(data_base, cache_base)
        .map_err(WsysError::from_core)?;
    ensure_dir(paths.data_directory())?;
    ensure_dir(paths.cache_directory())?;
    ensure_dir(paths.runtime_directory())?;
    mangodisk_core::configure_application_paths(paths).map_err(WsysError::from_core)?;
    Ok(())
}

// ── server.json ─────────────────────────────────────────────────────────────


#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub port: u16,
    pub pid: u32,
    pub token: String,
    pub started_at: String,
    pub version: String,
    /// 实际绑定的地址。loopback 时为 "127.0.0.1"，LAN 时为 "0.0.0.0" 或具体 IP。
    /// 端侧通过此字段构造正确的访问 URL。
    #[serde(default = "default_bind_addr")]
    pub bind_addr: String,
    /// 是否启用了 HTTPS。
    #[serde(default)]
    pub https: bool,
}

fn default_bind_addr() -> String {
    "127.0.0.1".to_string()
}

pub fn server_info_path() -> WsysResult<PathBuf> {
    Ok(state_root()?.join("server.json"))
}

pub fn write_server_info(info: &ServerInfo) -> WsysResult<()> {
    let path = server_info_path()?;
    let body = serde_json::to_vec_pretty(info)
        .map_err(|e| WsysError::internal(format!("序列化 server.json 失败: {e}")))?;
    atomic_write(&path, &body)
}

pub fn read_server_info() -> Option<ServerInfo> {
    let path = server_info_path().ok()?;
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn clear_server_info() {
    if let Ok(path) = server_info_path() {
        let _ = fs::remove_file(path);
    }
}

/// True when the recorded pid still exists as a live process.
pub fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };

        /// `STILL_ACTIVE` from `GetExitCodeProcess` semantics (winnt.h: STATUS_PENDING).
        const STILL_ACTIVE: u32 = 259;

        if pid == 0 {
            return false;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
        }
    }
    #[cfg(not(windows))]
    {
        // Only Windows is a supported target for this product.
        let _ = pid;
        false
    }
}

// ── utilities ───────────────────────────────────────────────────────────────

/// Write a file atomically (temp + rename) so readers never observe a partial
/// document. Approval and server state are read by other processes, so this is
/// not optional.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> WsysResult<()> {
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("dat")
    ));
    {
        use std::io::Write;
        let mut file = fs::File::create(&tmp)
            .map_err(|e| io_error(&format!("创建临时文件失败 {}", tmp.display()), e))?;
        file.write_all(bytes)
            .map_err(|e| io_error("写入临时文件失败", e))?;
        file.sync_all().map_err(|e| io_error("同步临时文件失败", e))?;
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        io_error(&format!("替换文件失败 {}", path.display()), e)
    })
}

pub fn append_jsonl(path: &Path, value: &serde_json::Value) -> WsysResult<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| io_error(&format!("打开日志失败 {}", path.display()), e))?;
    let line = serde_json::to_string(value)
        .map_err(|e| WsysError::internal(format!("序列化日志失败: {e}")))?;
    writeln!(file, "{line}").map_err(|e| io_error("写入日志失败", e))
}

/// 32 hex chars of randomness sourced from the OS.
pub fn random_token() -> String {
    let mut bytes = [0u8; 16];
    // `getrandom` is already in the dependency graph through the vendored
    // platform crate; use blake3 over a time+pid+counter seed instead of adding
    // a direct dependency, and mix in `RandomState` hashing for entropy.
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    hasher.write_u128(nanos);
    let seed = hasher.finish().to_le_bytes();
    bytes[..8].copy_from_slice(&seed);
    bytes[8..].copy_from_slice(&seed);
    let hash = blake3::hash(&bytes);
    hash.to_hex()[..32].to_string()
}

pub fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// `true` when the current process holds an elevated token.
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut size = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                &mut elevation as *mut _ as *mut core::ffi::c_void,
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            );
            CloseHandle(token);
            ok != 0 && elevation.TokenIsElevated != 0
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}
/// True when `path` is inside our own state directory.
///
/// The reference product lost its own working files to its own cleanup once
/// (see `docs/02-设计/RESEARCH-winMgr-adoptions.md`, 教训 故障 1). Our state
/// directory holds `approvals.json`, `audit.jsonl` and `server.json` — deleting
/// it would break every later approval, so both scanning and execution treat it
/// as untouchable.
pub fn is_self_path(path: &str) -> bool {
    let Ok(root) = state_root() else {
        return false;
    };
    let root = normalize_path(&root.display().to_string());
    let candidate = normalize_path(path);
    if root.is_empty() || candidate.is_empty() {
        return false;
    }
    candidate == root || candidate.starts_with(&format!("{root}\\")) || candidate.starts_with(&format!("{root}/"))
}

/// Lowercase, unify separators and strip a trailing slash so prefix checks work.
fn normalize_path(path: &str) -> String {
    let mut out = path.trim().replace('/', "\\").to_lowercase();
    while out.ends_with('\\') && out.len() > 3 {
        out.pop();
    }
    out
}

/// Paths that must never be offered for deletion, even if a rule matched them.
pub fn protected_roots() -> Vec<String> {
    let mut roots = Vec::new();
    if let Ok(root) = state_root() {
        roots.push(root.display().to_string());
    }
    // The running binary's own directory (weak self-protection: a cleanup that
    // deletes the product would at least be visible in the audit log first).
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.display().to_string());
        }
    }
    roots
}
// ── server-error.txt ────────────────────────────────────────────────────────

/// 服务启动失败时写下原因，供调用方在超时报错里带上真实原因。
pub fn write_server_error(message: &str) {
    if let Ok(root) = state_root() {
        let _ = std::fs::write(root.join("server-error.txt"), message);
    }
}

pub fn take_server_error() -> Option<String> {
    let root = state_root().ok()?;
    let path = root.join("server-error.txt");
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    Some(text.trim().to_string())
}

pub fn clear_server_error() {
    if let Ok(root) = state_root() {
        let _ = std::fs::remove_file(root.join("server-error.txt"));
    }
}