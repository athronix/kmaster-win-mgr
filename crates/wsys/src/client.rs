//! Minimal HTTP/1.1 client for the loopback page server.
//!
//! Only the CLI uses it, so a hand-rolled client over `std::net::TcpStream`
//! keeps the dependency set at zero and the wire format trivial. Requests are
//! always `Connection: close`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::Value;

use crate::error::{WsysError, WsysResult};

pub struct ApiClient {
    port: u16,
    token: String,
    /// 读超时。工具调用可以久（扫描几十秒），但**探活必须短** ——
    /// 探活卡在 600 s 会让冷启动看起来像死锁（实测过一次 609 s）。
    read_timeout: Duration,
}

/// 探活用的短超时。
const PING_TIMEOUT: Duration = Duration::from_secs(2);

impl ApiClient {
    pub fn new(port: u16, token: String) -> Self {
        Self {
            port,
            token,
            read_timeout: Duration::from_secs(600),
        }
    }

    /// 探活用客户端：短超时，快速判定"这个端口还活着吗"。
    pub fn ping(port: u16, token: String) -> Self {
        Self {
            port,
            token,
            read_timeout: PING_TIMEOUT,
        }
    }

    pub fn get(&self, path: &str) -> WsysResult<Value> {
        self.request("GET", path, None)
    }

    pub fn post(&self, path: &str, body: &Value) -> WsysResult<Value> {
        self.request("POST", path, Some(body.to_string()))
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    fn request(&self, method: &str, path: &str, body: Option<String>) -> WsysResult<Value> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port))
            .map_err(|e| WsysError::internal(format!("连接页面服务失败: {e}")))?;
        stream
            .set_read_timeout(Some(self.read_timeout))
            .ok();
        stream
            .set_write_timeout(Some(Duration::from_secs(30)))
            .ok();

        let payload = body.unwrap_or_default();
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-WSYS-Token: {}\r\nAccept: application/json\r\nConnection: close\r\n",
            self.port, self.token
        );
        if method == "POST" {
            request.push_str("Content-Type: application/json\r\n");
            request.push_str(&format!("Content-Length: {}\r\n", payload.len()));
        }
        request.push_str("\r\n");
        request.push_str(&payload);
        stream
            .write_all(request.as_bytes())
            .map_err(|e| WsysError::internal(format!("发送请求失败: {e}")))?;

        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .map_err(|e| WsysError::internal(format!("读取响应失败: {e}")))?;
        let split = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| WsysError::internal("响应格式非法"))?;
        let headers = String::from_utf8_lossy(&response[..split]).to_lowercase();
        let raw_body = &response[split + 4..];
        let body = if headers.contains("transfer-encoding: chunked") {
            decode_chunked(raw_body)?
        } else {
            String::from_utf8_lossy(raw_body).to_string()
        };
        let value: Value = serde_json::from_str(body.trim()).map_err(|e| {
            WsysError::internal(format!("响应不是合法 JSON: {e}; body={}", truncate(&body, 200)))
        })?;
        if value.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            if let Some(error) = value.get("error") {
                let message = error
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("请求失败")
                    .to_string();
                let code = error
                    .get("code")
                    .and_then(|c| c.as_str())
                    .unwrap_or("INTERNAL");
                return Err(WsysError::new(
                    match code {
                        "INVALID_INPUT" => crate::error::ErrorCode::InvalidInput,
                        "APPROVAL_REQUIRED" => crate::error::ErrorCode::ApprovalRequired,
                        "APPROVAL_REJECTED" => crate::error::ErrorCode::ApprovalRejected,
                        "APPROVAL_EXPIRED" => crate::error::ErrorCode::ApprovalExpired,
                        "ELEVATION_REQUIRED" => crate::error::ErrorCode::ElevationRequired,
                        "BUSY" => crate::error::ErrorCode::Busy,
                        "CAPABILITY_MISSING" => crate::error::ErrorCode::CapabilityMissing,
                        _ => crate::error::ErrorCode::Internal,
                    },
                    message,
                ));
            }
        }
        Ok(value)
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let head: String = text.chars().take(max).collect();
        format!("{head}…")
    }
}

/// Ensure a page server is running and return a client for it.
///
/// Starts a detached `wsys serve` when nothing is listening, then waits for
/// `server.json` to appear.
pub fn ensure_server() -> WsysResult<ApiClient> {
    if let Some(info) = live_server() {
        return Ok(ApiClient::new(info.port, info.token));
    }
    let exe = std::env::current_exe()
        .map_err(|e| WsysError::internal(format!("无法定位自身可执行文件: {e}")))?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // 「双跳」启动：`cmd /c start` 拉起服务，cmd 自己立刻退出。
        //
        // 直接 spawn 会让服务留在**调用方的进程树**里：宿主（pwsh / CI / 任何
        // 等子进程结束的壳）会一直等到它退出，而服务是长期存活的 —— 表现为
        // 命令卡死到超时（实测 600 s）。经 cmd 中转后服务被重新挂载，宿主
        // 不再等它。stdin/stdout/stderr 一律丢弃：否则服务会持有调用方的管道，
        // 同样把命令拖住。
        // 用 PowerShell 的 Start-Process 拉起：它是**唯一实测真正脱离**调用方
        // 进程树的方式。直接 spawn / DETACHED_PROCESS / cmd start 都会让服务
        // 留在壳的后代里，壳退出时要等它 → 命令卡到超时（实测 609 s）。
        std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "Start-Process -FilePath $env:WSYS_EXE -ArgumentList 'serve','--detach' -WindowStyle Hidden",
            ])
            .env("WSYS_EXE", &exe)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| WsysError::internal(format!("启动页面服务失败: {e}")))?;
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new(exe)
            .args(["serve", "--detach"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| WsysError::internal(format!("启动页面服务失败: {e}")))?;
    }

    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(info) = live_server() {
            return Ok(ApiClient::new(info.port, info.token));
        }
        // 服务若已明确失败（例如端口全被占），立刻带着真实原因返回，
        // 不要陪它等满 10 秒。
        if let Some(reason) = crate::paths::take_server_error() {
            let mut error = WsysError::internal(format!("页面服务启动失败：{reason}"));
            error.how_to = Some("结束占用 7711-7730 的进程（多为上次的服务实例）后重试；或手动运行 `wsys serve` 看完整输出".to_string());
            return Err(error);
        }
    }
    let mut error = WsysError::internal("页面服务在 10 秒内未就绪");
    error.how_to = Some(
        "检查 7711-7730 是否被占用（`wsys serve` 会打印原因），或看 %LOCALAPPDATA%\\win-systemmgr-mcp\\server-error.txt"
            .to_string(),
    );
    Err(error)
}

/// A server is reusable only when the pid is alive **and** it answers `/status`.
///
/// pid-only checking can be fooled by pid reuse after a crash; a ping makes the
/// decision authoritative (single-instance design in
/// `RESEARCH-winMgr-adoptions.md` · 单例服务 §2.2).
pub fn live_server() -> Option<crate::paths::ServerInfo> {
    let info = crate::paths::read_server_info()?;
    if !crate::paths::process_alive(info.pid) {
        crate::paths::clear_server_info();
        return None;
    }
    let client = ApiClient::ping(info.port, info.token.clone());
    match client.get("/status") {
        Ok(value) if value.get("ok").and_then(|v| v.as_bool()) == Some(true) => Some(info),
        _ => {
            log::warn!("页面服务 pid={} 未响应 /status，按陈旧状态处理", info.pid);
            crate::paths::clear_server_info();
            None
        }
    }
}
/// Decode an HTTP/1.1 `Transfer-Encoding: chunked` body.
///
/// tiny_http answers chunked whenever it cannot prove a content length, so the
/// client must decode rather than assume a plain body.
fn decode_chunked(raw: &[u8]) -> WsysResult<String> {
    let mut out: Vec<u8> = Vec::with_capacity(raw.len());
    let mut index = 0usize;
    while let Some(offset) = raw[index..].windows(2).position(|w| w == b"\r\n") {
        // chunk-size line: hex digits followed by CRLF (extensions ignored)
        let line_end = index + offset;
        let size_text = String::from_utf8_lossy(&raw[index..line_end]);
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let size = match usize::from_str_radix(size_text, 16) {
            Ok(size) => size,
            Err(_) => return Err(WsysError::internal(format!("分块长度非法: {size_text}"))),
        };
        index = line_end + 2;
        if size == 0 {
            break;
        }
        if index + size > raw.len() {
            out.extend_from_slice(&raw[index..]);
            break;
        }
        out.extend_from_slice(&raw[index..index + size]);
        index += size + 2; // skip trailing CRLF
    }
    Ok(String::from_utf8_lossy(&out).to_string())
}