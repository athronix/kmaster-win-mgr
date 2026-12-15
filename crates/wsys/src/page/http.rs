//! Local HTTP server: renders pages, owns the approval gate and executes actions.
//!
//! This is the **only** component that can execute an action for real.
//!
//! Security posture (three independent locks):
//! * binds loopback by default (--bind 可配 LAN 地址)；
//! * every `/api/*` call needs `X-WSYS-Token`（32 hex，进程级）——但 token
//!   **不是**审批授权，因为本地任何进程都能读 `server.json`；
//! * 审批还需要页面 cookie（渲染 `/view/{id}` 时发放），所以只有浏览器渲染的页面能说"同意"；
//! * 真实执行消耗一次性票据（页面+动作+条目集+TTL）；
//! * 演练不修改系统，因此不需要票据。
//!
//! LAN 场景加固：
//! * token 有过期时间（默认 8 小时，可用 WSYS_TOKEN_TTL_HOURS 覆盖）；
//! * 失败 token 尝试有频率限制（每分钟最多 10 次，超限返回 429）。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::actions;
use crate::error::{ErrorCode, WsysError, WsysResult};
use crate::page::model::{Item, Page, PageBuilder, PageKind, Section, Tier, Warning};
use crate::page::store::{self, JobState};

const REPORT_HTML: &str = include_str!("../../../../assets/report.html");

/// 页面会话 TTL（30 分钟）。
const PAGE_SESSION_TTL_MS: u64 = 30 * 60 * 1000;
const PAGE_COOKIE: &str = "wsys_page";

/// token 有效期（默认 8 小时）。可用 WSYS_TOKEN_TTL_HOURS 覆盖。
/// LAN 场景下 token 会被更多客户端使用，需要过期机制防止长期泄漏。
const TOKEN_TTL_MS: u64 = 8 * 60 * 60 * 1000;

/// 失败 token 尝试的速率限制：每分钟最多 10 次。
/// 超限返回 429，防止暴力枚举 token。
const TOKEN_RATE_LIMIT_WINDOW_MS: u64 = 60 * 1000;
const TOKEN_RATE_LIMIT_MAX: usize = 10;

/// 失败 token 尝试的时间戳记录（滑动窗口）。
struct TokenRateLimiter {
    failures: Vec<u64>,
}

impl TokenRateLimiter {
    fn new() -> Self {
        Self { failures: Vec::new() }
    }

    /// 记录一次失败，返回是否超限。
    fn record_failure(&mut self, now_ms: u64) -> bool {
        self.failures.retain(|&t| now_ms.saturating_sub(t) < TOKEN_RATE_LIMIT_WINDOW_MS);
        self.failures.push(now_ms);
        self.failures.len() > TOKEN_RATE_LIMIT_MAX
    }

    /// 重置窗口（成功时调用）。
    fn reset(&mut self) {
        self.failures.clear();
    }
}

fn token_rate_limiter() -> &'static Mutex<TokenRateLimiter> {
    static LIMITER: OnceLock<Mutex<TokenRateLimiter>> = OnceLock::new();
    LIMITER.get_or_init(|| Mutex::new(TokenRateLimiter::new()))
}

/// 检查 token 是否过期。
///
/// token 在进程启动时生成，有效期默认 8 小时。
/// 通过 `started_epoch_secs()` 与当前时间比较。
fn token_expired(token: &str, now_ms: u64) -> bool {
    // token 过期检查基于进程启动时间：进程启动后超过 TOKEN_TTL_MS 则 token 过期。
    // 这是最保守的方案——LAN 场景下 token 不应无限期有效。
    if let Some(start_secs) = started_epoch_secs() {
        let start_ms = start_secs * 1000;
        return now_ms.saturating_sub(start_ms) >= TOKEN_TTL_MS;
    }
    false
}

/// 页面会话证明：一个*页面*被渲染给了给定的 `pageId`。
///
/// The API token cannot serve as approval authority: it sits in `server.json` and
/// any local process (including an agent with a shell) can read it. So a decision
/// additionally requires this cookie, which the server only sets while serving
/// `/view/{id}` to a browser.
struct PageSession {
    page_id: String,
    created_ms: u64,
}

fn page_sessions() -> &'static Mutex<HashMap<String, PageSession>> {
    static SESSIONS: OnceLock<Mutex<HashMap<String, PageSession>>> = OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn mint_page_session(page_id: &str) -> String {
    let token = crate::paths::random_token();
    let mut sessions = page_sessions().lock().unwrap_or_else(|e| e.into_inner());
    sessions.retain(|_, session| now_ms().saturating_sub(session.created_ms) < PAGE_SESSION_TTL_MS);
    sessions.insert(
        token.clone(),
        PageSession {
            page_id: page_id.to_string(),
            created_ms: now_ms(),
        },
    );
    token
}

/// Read `wsys_page` from the request's `Cookie` header.
fn page_session_from(request: &Request) -> Option<String> {
    for header in request.headers() {
        if !header.field.equiv("Cookie") {
            continue;
        }
        for pair in header.value.as_str().split(';') {
            let pair = pair.trim();
            if let Some(value) = pair.strip_prefix("wsys_page=") {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Verify that this request carries a live page session for `page_id`.
fn verify_page_session(request: &Request, page_id: &str) -> Result<(), WsysError> {
    let Some(token) = page_session_from(request) else {
        return Err(WsysError::human_confirmation_required("缺少页面会话"));
    };
    let sessions = page_sessions().lock().unwrap_or_else(|e| e.into_inner());
    match sessions.get(&token) {
        Some(session)
            if session.page_id == page_id
                && now_ms().saturating_sub(session.created_ms) < PAGE_SESSION_TTL_MS =>
        {
            Ok(())
        }
        Some(_) => Err(WsysError::human_confirmation_required("页面会话已过期或不匹配")),
        None => Err(WsysError::human_confirmation_required("页面会话无效")),
    }
}
const PORT_RANGE: std::ops::Range<u16> = 7711..7731;

pub struct ServerHandle {
    pub port: u16,
    pub token: String,
}

/// 服务配置：绑定地址 + 是否启用 HTTPS。
#[derive(Debug, Clone)]
pub struct ServeConfig {
    /// 绑定地址，默认 "127.0.0.1"。LAN 场景传 "0.0.0.0" 或具体 IP。
    pub bind_addr: String,
    /// 是否启用 HTTPS。
    pub https: bool,
    /// 自签名证书路径（https=true 时使用；为空则自动生成临时证书）。
    pub cert_path: Option<std::path::PathBuf>,
    /// 私钥路径。
    pub key_path: Option<std::path::PathBuf>,
}

impl Default for ServeConfig {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1".to_string(),
            https: false,
            cert_path: None,
            key_path: None,
        }
    }
}

/// Bind the first free port in the reserved range and serve forever.
pub fn serve(open_browser: bool) -> WsysResult<ServerHandle> {
    serve_with_config(open_browser, ServeConfig::default())
}

/// 带配置的服务启动：支持 LAN 绑定与 HTTPS。
pub fn serve_with_config(
    open_browser: bool,
    config: ServeConfig,
) -> WsysResult<ServerHandle> {
    let (server, port) = bind(&config)?;
    let token = crate::paths::random_token();
    let info = crate::paths::ServerInfo {
        port,
        pid: std::process::id(),
        token: token.clone(),
        started_at: crate::paths::now_iso(),
        version: crate::APP_VERSION.to_string(),
        bind_addr: config.bind_addr.clone(),
        https: config.https,
    };
    crate::paths::write_server_info(&info)?;

    let scheme = if config.https { "https" } else { "http" };
    log::info!(
        "页面服务已启动 {scheme}://{}:{port}/ (pid {})",
        config.bind_addr,
        info.pid
    );

    let handle = ServerHandle { port, token: token.clone() };
    if open_browser {
        open_url(&format!("{scheme}://{}:{port}/", config.bind_addr));
    }

    // 每个请求一个线程。
    //
    // 之前是串行处理：一个长扫描（几十秒、上百万文件）会把后面所有请求堵死，
    // 客户端只能等到超时 —— 表现为"服务明明活着、server.json 也在，就是不回话"。
    // 共享状态都在 store 的 Mutex 里，天然可并发；这里只把连接本身分出去。
    let shared_token = Arc::new(token);
    for request in server.incoming_requests() {
        let token = Arc::clone(&shared_token);
        std::thread::spawn(move || {
            if let Err(error) = handle_request(request, &token) {
                log::warn!("请求处理失败: {error}");
            }
        });
    }
    crate::paths::clear_server_info();
    Ok(handle)
}

fn bind(config: &ServeConfig) -> WsysResult<(Server, u16)> {
    // 端口选择保持"取第一个空闲"：**不要**为了稳定端口去杀占用的进程。
    // 那个看似聪明的做法实际很危险 —— CLI 的一次调用就可能把正在给用户
    // 页面提供服务的实例干掉，已打开的页面全部失效。
    //
    // 端口漂移带来的旧页面失效，改由前端给出明确提示（见 report.html 的
    // explainNetworkFailure），而不是靠杀进程去"维持假稳定"。
    let mut last_error = None;
    for port in PORT_RANGE {
        let result = if config.https {
            // HTTPS：尝试加载证书，失败则自动生成临时自签名证书
            let ssl_config = match load_or_generate_cert(config) {
                Ok(ssl) => ssl,
                Err(e) => {
                    last_error = Some(format!("HTTPS 证书加载失败: {e}"));
                    continue;
                }
            };
            Server::https((&config.bind_addr[..], port), ssl_config)
        } else {
            Server::http((&config.bind_addr[..], port))
        };
        match result {
            Ok(server) => return Ok((server, port)),
            Err(error) => last_error = Some(error.to_string()),
        }
    }
    // 起不来也要留下证据：自动拉起的服务 stdio 被丢弃，调用方否则只能看到
    // 「服务在 N 秒内未就绪」这种没有信息量的结论。
    let detail = last_error.unwrap_or_default();
    crate::paths::write_server_error(&format!(
        "无法绑定 {}:7711-7730：{detail}",
        config.bind_addr
    ));
    Err(WsysError::internal(format!(
        "无法绑定 {}:7711-7730：{detail}",
        config.bind_addr
    )))
}

/// 加载证书，或自动生成临时自签名证书。
///
/// 返回 tiny_http 的 `SslConfig`（PEM 字节）。
/// HTTPS 场景下，如果用户没有提供证书，自动生成一个临时的自签名证书。
/// 这在 LAN 场景下足够用（端侧需要信任该证书或忽略证书错误）。
fn load_or_generate_cert(config: &ServeConfig) -> Result<tiny_http::SslConfig, String> {
    // 优先使用用户提供的证书
    if let (Some(cert_path), Some(key_path)) = (&config.cert_path, &config.key_path) {
        let cert_pem = std::fs::read_to_string(cert_path)
            .map_err(|e| format!("读取证书失败 {}: {e}", cert_path.display()))?;
        let key_pem = std::fs::read_to_string(key_path)
            .map_err(|e| format!("读取私钥失败 {}: {e}", key_path.display()))?;

        return Ok(tiny_http::SslConfig {
            certificate: cert_pem.into_bytes(),
            private_key: key_pem.into_bytes(),
        });
    }

    // 自动生成临时自签名证书
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()])
        .map_err(|e| format!("生成自签名证书失败: {e}"))?;

    let cert_pem = cert.cert.pem();
    let key_pem = cert.key_pair.serialize_pem();

    Ok(tiny_http::SslConfig {
        certificate: cert_pem.into_bytes(),
        private_key: key_pem.into_bytes(),
    })
}

fn handle_request(mut request: Request, token: &str) -> WsysResult<()> {
    let method = request.method().clone();
    let url = request.url().to_string();
    let (path, query) = match url.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (url.clone(), String::new()),
    };

    // ── unauthenticated ──
    if path == "/status" || path == "/api/status" {
        // Deliberately public: it carries pid/port/page count only (no token,
        // no page ids), and the CLI uses it to decide "reuse or restart".
        return json_ok(
            request,
            serde_json::json!({
                "ok": true,
                "app": crate::APP_NAME,
                "version": crate::APP_VERSION,
                "pid": std::process::id(),
                "port": crate::paths::read_server_info().map(|i| i.port).unwrap_or(0),
                "pages": store::global().page_index().len(),
                "uptimeSecs": started_epoch_secs().map(|start| now_secs().saturating_sub(start)).unwrap_or(0),
            }),
        );
    }
    if path == "/api/health" {
        return json_ok(
            request,
            serde_json::json!({
                "ok": true,
                "version": crate::APP_VERSION,
                "pid": std::process::id(),
                "schema": crate::PAGE_SCHEMA_VERSION,
                "bindAddr": crate::paths::read_server_info().map(|i| i.bind_addr.clone()).unwrap_or_else(|| "127.0.0.1".to_string()),
                "port": crate::paths::read_server_info().map(|i| i.port).unwrap_or(0),
                "https": crate::paths::read_server_info().map(|i| i.https).unwrap_or(false),
            }),
        );
    }

    // ── browser navigation: token travels in the query string ──
    if let Some(page_id) = path.strip_prefix("/view/") {
        if !query_token_matches(&query, token) {
            return text(request, StatusCode(401), "无效的访问令牌");
        }
        let page_id = page_id.to_string();
        return render_page(request, &page_id);
    }
    if path == "/" || path == "/index" {
        if !query_token_matches(&query, token) {
            return text(request, StatusCode(401), "无效的访问令牌");
        }
        return render_index(request, token);
    }

    // ── everything else needs the header ──
    {
        let now_ms = now_ms();
        // 先检查频率限制：失败次数过多直接 429
        let limiter = token_rate_limiter().lock().unwrap_or_else(|e| e.into_inner());
        if !limiter.failures.is_empty()
            && now_ms.saturating_sub(
                limiter.failures.first().copied().unwrap_or(0)
            ) < TOKEN_RATE_LIMIT_WINDOW_MS
            && limiter.failures.len() > TOKEN_RATE_LIMIT_MAX
        {
            return json_error(
                request,
                StatusCode(429),
                &WsysError::new(ErrorCode::PermissionDenied, "请求过于频繁，请稍后再试"),
            );
        }
        drop(limiter);

        if !header_token_matches(&request, token) {
            let mut limiter = token_rate_limiter().lock().unwrap_or_else(|e| e.into_inner());
            let over_limit = limiter.record_failure(now_ms);
            drop(limiter);
            return json_error(
                request,
                StatusCode(401),
                &WsysError::new(ErrorCode::PermissionDenied, "缺少或错误的 X-WSYS-Token"),
            );
        }

        // token 过期检查
        if token_expired(token, now_ms) {
            let mut limiter = token_rate_limiter().lock().unwrap_or_else(|e| e.into_inner());
            limiter.reset();
            drop(limiter);
            return json_error(
                request,
                StatusCode(401),
                &WsysError::new(ErrorCode::PermissionDenied, "访问令牌已过期，请重启服务获取新令牌"),
            );
        }

        // 成功：重置频率窗口
        let mut limiter = token_rate_limiter().lock().unwrap_or_else(|e| e.into_inner());
        limiter.reset();
        drop(limiter);
    }

    match (&method, path.as_str()) {
        (Method::Get, "/api/actions") => json_ok(request, actions::catalog::catalog_json()),
        (Method::Get, "/api/pages") => json_ok(request, serde_json::Value::Array(store::global().page_index())),
        (Method::Post, "/api/tool") => {
            let body = read_body(&mut request)?;
            run_tool(request, &body)
        }
        (Method::Post, "/api/approval") => {
            let body = read_body(&mut request)?;
            create_approval(request, &body)
        }
        (Method::Post, "/api/inspect") => {
            let body = read_body(&mut request)?;
            handle_inspect(request, &body)
        }
        (Method::Post, "/api/execute") => {
            let body = read_body(&mut request)?;
            start_execution(request, &body)
        }
        (Method::Post, "/api/page") => {
            let body = read_body(&mut request)?;
            publish_page(request, &body)
        }
        (Method::Post, "/api/shutdown") => {
            json_ok(request, serde_json::json!({ "ok": true }))?;
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(80));
                crate::paths::clear_server_info();
                std::process::exit(0);
            });
            Ok(())
        }
        (Method::Get, _) if path.starts_with("/api/page/") => {
            let page_id = path.trim_start_matches("/api/page/").to_string();
            // G3 说明：这里是 token 授权、不做 requireView。
            // CLI/MCP 读页面同样走这条 HTTP 通道（不是进程内），加闸会直接打断
            // `wsys page_get` / 所有工具。而 token 持有者本来就能建页面，
            // 读内容多一道 cookie 挡不住本地 token 泄漏——所以真正的闸放在
            // 「真实执行」上（见 start_execution）。
            match store::global().page(&page_id) {
                Some(page) => {
                    let mut page_json = serde_json::to_value(page).unwrap_or_default();
                    // 脱敏门：默认裁剪 path 字段为「相对+末段」
                    if !crate::actions::gate::server_gate().include_full_paths {
                        trim_paths_in_json(&mut page_json);
                    }
                    json_ok(request, page_json)
                }
                None => json_error(request, StatusCode(404), &WsysError::invalid("页面不存在或已过期")),
            }
        }
        (Method::Get, _) if path.starts_with("/api/progress/") => {
            let job_id = path.trim_start_matches("/api/progress/").to_string();
            match store::global().job(&job_id) {
                Some(job) => json_ok(request, serde_json::to_value(job).unwrap_or_default()),
                None => json_error(request, StatusCode(404), &WsysError::invalid("任务不存在")),
            }
        }
        (Method::Post, _) if path.starts_with("/api/approval/") && path.ends_with("/decide") => {
            let approval_id = path
                .trim_start_matches("/api/approval/")
                .trim_end_matches("/decide")
                .trim_end_matches('/')
                .to_string();
            let body = read_body(&mut request)?;
            decide(request, &approval_id, &body)
        }
        _ => json_error(request, StatusCode(404), &WsysError::invalid("未知端点")),
    }
}

// ── handlers ────────────────────────────────────────────────────────────────

/// 导航动作通道：只读，无审批、无 job、无 ticket。
///
/// 与 `/api/execute` 分开是刻意的 —— 一个只有"读"的通道不该持有任何执行能力，
/// 这样即使调用方搞混两个通道，也变不出一个能删东西的请求。
fn handle_inspect(request: Request, body: &[u8]) -> WsysResult<()> {
    #[derive(serde::Deserialize)]
    struct InspectBody {
        #[serde(default, alias = "pageId")]
        page_id: String,
        #[serde(default, alias = "itemId")]
        item_id: String,
        #[serde(default, alias = "actionId")]
        action_id: Option<String>,
    }

    let parsed: InspectBody = match serde_json::from_slice(body) {
        Ok(parsed) => parsed,
        Err(error) => {
            return json_error(
                request,
                StatusCode(400),
                &WsysError::invalid(format!("请求体解析失败: {error}")),
            )
        }
    };
    if let Some(action_id) = parsed.action_id.as_deref() {
        if !crate::page::nav::is_nav(action_id) {
            return json_error(
                request,
                StatusCode(400),
                &WsysError::invalid(format!("{action_id} 不是导航动作")),
            );
        }
    }

    let page = match store::global().page(&parsed.page_id) {
        Some(page) => page,
        None => {
            return json_error(
                request,
                StatusCode(404),
                &WsysError::invalid("页面不存在或已过期"),
            )
        }
    };

    // 按 actionId 分派。
    //   * `view`   —— 查看：目录/文件直接唤起系统程序（不产页面），其它返回属性数据（前端弹 dialog）；
    //   * `inspect`—— 分析此目录：产出一张新的分析页。
    let nav_action = parsed.action_id.as_deref().unwrap_or(crate::page::nav::INSPECT);

    // 打开 / 定位：只读动作，直接调系统程序。
    // 必须判在 VIEW 之前 —— 它们不是 view，也不是 inspect（那会变成下钻分析）。
    if nav_action == crate::page::nav::OPEN_PATH || nav_action == crate::page::nav::REVEAL_PATH {
        let reveal = nav_action == crate::page::nav::REVEAL_PATH;
        return match crate::page::nav::open_or_reveal(&page, &parsed.item_id, reveal) {
            Ok(crate::page::nav::ViewOutcome::Opened { target, message, path }) => json_ok(
                request,
                serde_json::json!({
                    "ok": true, "kind": "opened",
                    "target": target, "message": message, "path": path,
                }),
            ),
            Ok(_) => json_error(
                request,
                StatusCode(400),
                &WsysError::internal("打开动作返回了非预期结果"),
            ),
            Err(error) => json_error(request, StatusCode(400), &error),
        };
    }

    if nav_action == crate::page::nav::VIEW {
        return match crate::page::nav::view(&page, &parsed.item_id) {
            Ok(crate::page::nav::ViewOutcome::Opened {
                target,
                message,
                path,
            }) => json_ok(
                request,
                serde_json::json!({
                    "ok": true,
                    "kind": "opened",
                    "target": target,
                    "message": message,
                    "path": path,
                }),
            ),
            Ok(crate::page::nav::ViewOutcome::Props { name, path, props }) => {
                let rows: Vec<serde_json::Value> = props
                    .into_iter()
                    .map(|(label, value, tone)| {
                        serde_json::json!({ "label": label, "value": value, "tone": tone })
                    })
                    .collect();
                json_ok(
                    request,
                    serde_json::json!({
                        "ok": true,
                        "kind": "props",
                        "name": name,
                        "path": path,
                        "props": rows,
                    }),
                )
            }
            Ok(crate::page::nav::ViewOutcome::Duplicates {
                group_id,
                name,
                copies,
                per_file_bytes,
                reclaimable_bytes,
                keep_path,
                warning,
                warning_level,
                entries,
            }) => {
                let rows: Vec<serde_json::Value> = entries
                    .into_iter()
                    .map(|entry| {
                        serde_json::json!({
                            "index": entry.index,
                            "path": entry.path,
                            "bytes": entry.bytes,
                            "modifiedAtMs": entry.modified_at_ms,
                            "role": entry.role,
                            "selectable": entry.selectable,
                            "isKeep": entry.is_keep,
                            "protected": entry.protected,
                        })
                    })
                    .collect();
                json_ok(
                    request,
                    serde_json::json!({
                        "ok": true,
                        "kind": "duplicates",
                        "groupId": group_id,
                        "name": name,
                        "copies": copies,
                        "perFileBytes": per_file_bytes,
                        "reclaimableBytes": reclaimable_bytes,
                        "keepPath": keep_path,
                        "warning": warning,
                        "warningLevel": warning_level,
                        "entries": rows,
                    }),
                )
            }
            Ok(crate::page::nav::ViewOutcome::App {
                name,
                version,
                publisher,
                installer,
                capability,
                record_state,
                registration_key,
                paths,
                components,
            }) => {
                let path_rows: Vec<serde_json::Value> = paths
                    .into_iter()
                    .map(|entry| {
                        serde_json::json!({
                            "label": entry.label,
                            "path": entry.path,
                            "openKind": entry.open_kind,
                            "note": entry.note,
                            "bytes": entry.bytes,
                        })
                    })
                    .collect();
                let comp_rows: Vec<serde_json::Value> = components
                    .into_iter()
                    .map(|entry| {
                        serde_json::json!({
                            "label": entry.label,
                            "path": entry.path,
                            "bytes": entry.bytes,
                            "defaultSelected": entry.default_selected,
                        })
                    })
                    .collect();
                json_ok(
                    request,
                    serde_json::json!({
                        "ok": true,
                        "kind": "app",
                        "name": name,
                        "version": version,
                        "publisher": publisher,
                        "installer": installer,
                        "capability": capability,
                        "recordState": record_state,
                        "registrationKey": registration_key,
                        "paths": path_rows,
                        "components": comp_rows,
                    }),
                )
            }
            Err(error) => json_error(request, StatusCode(400), &error),
        };
    }

    match crate::page::nav::inspect(&page, &parsed.item_id) {
        Ok(child) => {
            let child_id = store::global().publish(child);
            json_ok(
                request,
                serde_json::json!({
                    "ok": true,
                    "kind": "page",
                    "pageId": child_id,
                    "viewUrl": format!("/view/{child_id}"),
                }),
            )
        }
        Err(error) => json_error(request, StatusCode(400), &error),
    }
}

/// Run a domain tool inside the server process and publish its page.
///
/// Domain scans hold `mangodisk-core` sessions in **this** process; the CLI is a
/// thin client so that a page produced by `wsys cleanup_scan` can still be
/// executed by the server later.
fn run_tool(request: Request, body: &[u8]) -> WsysResult<()> {
    #[derive(Deserialize)]
    struct Body {
        name: String,
        #[serde(default)]
        args: serde_json::Value,
    }
    let body: Body = match serde_json::from_slice(body) {
        Ok(body) => body,
        Err(error) => {
            return json_error(
                request,
                StatusCode(400),
                &WsysError::invalid(format!("请求体解析失败: {error}")),
            )
        }
    };
    let args = if body.args.is_null() { serde_json::json!({}) } else { body.args };
    match crate::domains::dispatch(&body.name, &args) {
        Ok(page) => {
            let page_id = store::global().publish(page);
            json_ok(request, serde_json::json!({
                "pageId": page_id,
                "pageUrl": view_url(&page_id),
            }))
        }
        Err(error) => json_error(request, StatusCode(400), &error),
    }
}

fn publish_page(request: Request, body: &[u8]) -> WsysResult<()> {
    let page: Page = match serde_json::from_slice(body) {
        Ok(page) => page,
        Err(error) => {
            return json_error(
                request,
                StatusCode(400),
                &WsysError::invalid(format!("页面 JSON 解析失败: {error}")),
            )
        }
    };
    if page.schema != crate::page::SCHEMA {
        return json_error(
            request,
            StatusCode(400),
            &WsysError::invalid(format!("不支持的页面 schema: {}", page.schema)),
        );
    }
    let page_id = store::global().publish(page);
    json_ok(request, serde_json::json!({ "pageId": page_id }))
}

fn create_approval(request: Request, body: &[u8]) -> WsysResult<()> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Body {
        page_id: String,
        action_id: String,
        item_ids: Vec<String>,
    }
    let body: Body = match serde_json::from_slice(body) {
        Ok(body) => body,
        Err(error) => {
            return json_error(
                request,
                StatusCode(400),
                &WsysError::invalid(format!("请求体解析失败: {error}")),
            )
        }
    };
    let page = match store::global().page(&body.page_id) {
        Some(page) => page,
        None => return json_error(request, StatusCode(400), &WsysError::invalid("页面不存在或已过期")),
    };
    match store::global().create_approval(&page, &body.action_id, body.item_ids) {
        Ok(approval) => {
            // 级别名必须跟着**运行时**的 level 走，而不是目录里的静态值。
            //
            // `approval.level` 是按所选条目的体量/路径重算过的（实测：172 MB → L7，
            // 1557 MB → L8），而 `def.level_name` 是目录里写死的。直接用后者会出现
            // 「L8 小量彻底清理」这种自相矛盾的显示 —— 级别升到 L8，名字还停在小量。
            //
            // 唯一的例外是动作**显式覆盖**了级别名（如「合并为硬链接」→
            // 「文件系统结构变更」）：那种情况下目录里的名字与级别默认名不同，
            // 应当保留覆盖值。
            let level_name = match crate::actions::catalog::definition(&approval.action_id) {
                Some(def) if def.level_name != def.level.name() => def.level_name.clone(),
                _ => approval.level.name().to_string(),
            };
            json_ok(request, serde_json::json!({
            "approvalId": approval.id,
            "actionId": approval.action_id,
            "level": approval.level,
            "levelName": level_name,
            "requires": approval.requires,
            "steps": crate::actions::controls::steps_for(&approval.requires),
            "itemCount": approval.item_count,
            "totalBytes": approval.total_bytes,
            "expiresAtMs": approval.expires_at_ms,
            }))
        }
        Err(error) => json_error(request, StatusCode(400), &error),
    }
}

fn decide(request: Request, approval_id: &str, body: &[u8]) -> WsysResult<()> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Body {
        decision: String,
        #[serde(default)]
        typed_text: Option<String>,
    }
    let body: Body = match serde_json::from_slice(body) {
        Ok(body) => body,
        Err(error) => {
            return json_error(
                request,
                StatusCode(400),
                &WsysError::invalid(format!("请求体解析失败: {error}")),
            )
        }
    };
    let approve = match body.decision.as_str() {
        "approve" => true,
        "reject" => false,
        other => return json_error(request, StatusCode(400), &WsysError::invalid(format!("未知决策: {other}"))),
    };

    // ── the human gate ──
    // Rejecting is harmless, but *approving* must come from the rendered page.
    let Some(approval) = store::global().approval(approval_id) else {
        return json_error(request, StatusCode(404), &WsysError::invalid("审批单不存在或已过期"));
    };
    if approve {
        if let Err(error) = verify_page_session(&request, &approval.page_id) {
            return json_error(request, StatusCode(403), &error);
        }
    }
    match store::global().decide(approval_id, approve, body.typed_text) {
        Ok(record) => json_ok(request, serde_json::json!({
            "approvalId": record.id,
            "state": record.state,
            "decidedAtMs": record.decided_at_ms,
        })),
        Err(error) => json_error(request, StatusCode(400), &error),
    }
}

fn start_execution(request: Request, body: &[u8]) -> WsysResult<()> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Body {
        page_id: String,
        action_id: String,
        item_ids: Vec<String>,
        /// Optional: a rehearsal needs no ticket, and a real run gets a clean
        /// APPROVAL_REQUIRED from the executor when it is empty.
        #[serde(default)]
        approval_id: String,
        #[serde(default)]
        dry_run: Option<bool>,
    }
    let body: Body = match serde_json::from_slice(body) {
        Ok(body) => body,
        // Respond here instead of returning `Err`: an un-responded request
        // becomes an opaque 500 (empty body) at the transport layer.
        Err(error) => {
            return json_error(
                request,
                StatusCode(400),
                &WsysError::invalid(format!("请求体解析失败: {error}")),
            )
        }
    };
    let Some(page) = store::global().page(&body.page_id) else {
        return json_error(request, StatusCode(400), &WsysError::invalid("页面不存在或已过期"));
    };

    // 导航动作（只读）必须走 /api/inspect。在这里就拒绝，而不是让它变成一个
    // 稍后才失败的 job：调用方需要立刻知道通道用错了。
    if let Err(error) = crate::page::nav::reject_on_execute_channel(&body.action_id) {
        return json_error(request, StatusCode(400), &error);
    }

    // Default is a rehearsal; a real run must be requested explicitly.
    let dry_run = body.dry_run.unwrap_or(true);

    // G3：真实执行除了审批票据，还要求"这次请求来自真正打开过的页面"。
    // 演练不需要（它不产生副作用，也是 MCP/CLI 唯一能触发的形态）。
    // 这样即使审批票据文件泄漏，也只有浏览器里那个页面能把它兑现。
    if !dry_run && verify_page_session(&request, &body.page_id).is_err() {
        return json_error(
            request,
            StatusCode(403),
            &WsysError::page_view_required(&body.page_id),
        );
    }

    // ── the last human gate ──
    //
    // A rehearsal stops here. For a **destructive** level (L6+) a real run always
    // needs a click in a native modal owned by this process: the page cookie only
    // proves "some HTTP client rendered the page", and any local program can do
    // that. L0–L5 real runs (open/reveal/reversible edits) stay click-through,
    // because the worst case there is recoverable.

    let job_id = store::global().create_job(&page.page_id, &body.action_id, body.item_ids.len(), dry_run);

    let approval_id = body.approval_id.clone();
    let action_id = body.action_id.clone();
    let item_ids = body.item_ids.clone();
    let page_id = page.page_id.clone();
    let job_for_thread = job_id.clone();

    std::thread::Builder::new()
        .name(format!("wsys-exec-{job_id}"))
        .spawn(move || {
            let Some(page_for_thread) = store::global().page(&page_id) else {
                store::global().update_job(&job_for_thread, |job| {
                    job.state = JobState::Failed;
                    job.message = "页面已过期".to_string();
                    job.finished_at_ms = Some(now_ms());
                });
                return;
            };
            // Cheap validation before any modal: a request without a live,
            // matching approval is doomed, so never bother the user with a dialog.
            let ticket_ok = store::global()
                .approval(&approval_id)
                .is_some_and(|ticket| {
                    ticket.state == store::ApprovalState::Approved
                        && ticket.page_id == page_id
                        && ticket.action_id == action_id
                });
            if !dry_run && !ticket_ok {
                store::global().update_job(&job_for_thread, |job| {
                    job.state = JobState::Failed;
                    job.message =
                        "需要先由人在页面上批准的审批单（APPROVAL_REQUIRED）".to_string();
                    job.finished_at_ms = Some(now_ms());
                });
                return;
            }

            // The human gate runs here, in the job thread, so a pending modal
            // never blocks the HTTP loop. Fail closed: no click, no execution.
            let is_destructive = actions::catalog::definition(&action_id)
                .map(|def| def.level.is_destructive())
                .unwrap_or(false);
            if !dry_run && is_destructive {
                let def = actions::catalog::definition(&action_id);
                let summary = format!(
                    "即将执行：{}\n级别：{} {}\n条目数：{}\n\n该操作不可撤销。确认继续？",
                    def.as_ref().map(|d| d.label.clone()).unwrap_or_else(|| action_id.clone()),
                    def.as_ref().map(|d| d.level.as_str()).unwrap_or("?"),
                    def.as_ref().map(|d| d.level_name.clone()).unwrap_or_default(),
                    item_ids.len(),
                );
                if !native_confirm(&summary) {
                    store::global().update_job(&job_for_thread, |job| {
                        job.state = JobState::Failed;
                        job.message =
                            "未在原生确认框中确认（HUMAN_CONFIRMATION_REQUIRED）".to_string();
                        job.finished_at_ms = Some(now_ms());
                    });
                    if let Ok(root) = crate::paths::state_root() {
                        let record = serde_json::json!({
                            "at": now_ms(),
                            "event": "execute.refused",
                            "action": action_id,
                            "reason": "native_confirm_declined",
                            "items": item_ids.len(),
                        });
                        let _ = crate::paths::append_jsonl(&root.join("audit.jsonl"), &record);
                    }
                    return;
                }
            }

            let result = actions::execute(actions::ExecuteParams {
                page: &page_for_thread,
                action_id: &action_id,
                item_ids: &item_ids,
                dry_run,
                approval_id: &approval_id,
                job_id: Some(&job_for_thread),
                progress: None,
            });
            match result {
                Ok(outcome) => {
                    store::global().update_job(&job_for_thread, |job| {
                        job.state = if outcome.failed > 0 { JobState::Failed } else { JobState::Done };
                        job.done = outcome.results.len();
                        job.results = outcome.results.clone();
                        job.summary = Some(outcome.summary.clone());
                        job.message = if outcome.failed > 0 {
                            format!("完成，其中 {} 项失败", outcome.failed)
                        } else {
                            "全部完成".to_string()
                        };
                        job.finished_at_ms = Some(now_ms());
                    });
                    // Reflect per-item status back onto the page so a reload shows it.
                    //
                    // **只在真实执行时回写**。演练的结果只是"假如执行会怎样"，
                    // 若也写成 status=success，prechecks 的 not_already_done 就会认为
                    // 该条目已完成 —— 用户试跑一次之后就再也执行不了，报
                    // 「1 个目标已执行成功，无需重复执行」。
                    if !dry_run {
                        if let Some(mut updated) = store::global().page(&page_id) {
                            for section in &mut updated.sections {
                                for item in &mut section.items {
                                    if let Some(found) = outcome.results.iter().find(|r| r.item_id == item.id) {
                                        item.status = Some(found.kind.clone());
                                        item.status_message = Some(found.message.clone());
                                    }
                                }
                            }
                            store::global().replace_page(updated);
                        }
                    }
                }
                Err(error) => {
                    store::global().update_job(&job_for_thread, |job| {
                        job.state = JobState::Failed;
                        job.message = error.message.clone();
                        job.finished_at_ms = Some(now_ms());
                    });
                }
            }
        })
        .map_err(|e| WsysError::internal(format!("无法启动执行线程: {e}")))?;

    json_ok(request, serde_json::json!({ "jobId": job_id, "dryRun": dry_run }))
}

/// Process start time, so `/status` can report uptime without extra state.
fn started_epoch_secs() -> Option<u64> {
    static START: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *START.get_or_init(|| {
        let info = crate::paths::read_server_info()?;
        chrono::DateTime::parse_from_rfc3339(&info.started_at)
            .ok()
            .map(|dt| dt.timestamp().max(0) as u64)
    })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Native "do you really want this?" dialog, shown by the server process.
///
/// The page cookie already proves "a page was rendered", but a program can fetch
/// that page too. A modal owned by the app cannot be answered by an agent: it
/// needs a click on the interactive desktop. Called only for real (non-rehearsal)
/// runs that did **not** come from a page session.
#[cfg(windows)]
fn native_confirm(summary: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let caption = wide("win-systemmgr-mcp · 需要你确认");
    let body = wide(summary);
    let style = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    let answer = unsafe { MessageBoxW(std::ptr::null_mut(), body.as_ptr(), caption.as_ptr(), style) };
    answer == IDYES
}

#[cfg(not(windows))]
fn native_confirm(_summary: &str) -> bool {
    false
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ── html ────────────────────────────────────────────────────────────────────

fn view_url(page_id: &str) -> String {
    let info = crate::paths::read_server_info();
    match info {
        Some(info) => format!("http://127.0.0.1:{}/view/{}?token={}", info.port, page_id, info.token),
        None => String::new(),
    }
}

fn render_page(request: Request, page_id: &str) -> WsysResult<()> {
    if store::global().page(page_id).is_none() {
        return text(request, StatusCode(404), "页面不存在或已过期，请重新运行扫描");
    }
    let token = crate::paths::read_server_info().map(|i| i.token).unwrap_or_default();
    let bootstrap = serde_json::json!({
        "pageId": page_id,
        "token": token,
        "apiBase": "",
        "version": crate::APP_VERSION,
    });
    // The renderer reads `window.__WSYS__` at startup; inject it as the last
    // thing in <head> so it is defined before any script runs.
    let script = format!(
        "<script>window.__WSYS__ = {};</script>",
        serde_json::to_string(&bootstrap).unwrap_or_else(|_| "{}".to_string())
    );
    let injected = if REPORT_HTML.contains("</head>") {
        REPORT_HTML.replacen("</head>", &format!("{script}\n</head>"), 1)
    } else {
        format!("{script}\n{REPORT_HTML}")
    };
    // This is the only place a decision becomes possible: the cookie is minted
    // while serving the page and is required by `/api/approval/{id}/decide`.
    let session = mint_page_session(page_id);
    respond_html_with_cookie(
        request,
        200,
        injected,
        Some(format!("{PAGE_COOKIE}={session}; Path=/; HttpOnly; SameSite=Strict")),
    )
}

fn render_index(request: Request, token: &str) -> WsysResult<()> {
    let pages = store::global().page_index();
    let mut rows = String::new();
    for page in &pages {
        let id = page["pageId"].as_str().unwrap_or_default();
        let title = html_escape(page["title"].as_str().unwrap_or_default());
        let subtitle = html_escape(page["subtitle"].as_str().unwrap_or(""));
        let domain = html_escape(page["domain"].as_str().unwrap_or_default());
        let count = page["itemCount"].as_u64().unwrap_or(0);
        let created = html_escape(page["createdAt"].as_str().unwrap_or_default());
        rows.push_str(&format!(
            "<tr><td><a href=\"/view/{id}?token={token}\">{title}</a><div class=\"sub\">{subtitle}</div></td>\
             <td>{domain}</td><td class=\"num\">{count}</td><td class=\"sub\">{created}</td></tr>"
        ));
    }
    if rows.is_empty() {
        rows.push_str("<tr><td colspan=\"4\" class=\"empty\">还没有页面。运行任一扫描类工具后会出现在这里。</td></tr>");
    }
    let html = format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">
<title>win-systemmgr-mcp</title>
<style>
body{{font:14px/1.6 -apple-system,"Segoe UI","Microsoft YaHei",sans-serif;margin:0;padding:28px;background:#f6f7f9;color:#1c1f23}}
h1{{font-size:18px;margin:0 0 4px}} .meta{{color:#6b7280;font-size:12px;margin-bottom:20px}}
table{{width:100%;border-collapse:collapse;background:#fff;border:1px solid #e5e7eb;border-radius:8px;overflow:hidden}}
th,td{{text-align:left;padding:10px 14px;border-bottom:1px solid #f0f1f3;vertical-align:top}}
th{{background:#fafbfc;font-size:12px;color:#6b7280;font-weight:600}}
a{{color:#2563eb;text-decoration:none}} a:hover{{text-decoration:underline}}
.sub{{color:#6b7280;font-size:12px}} .num{{font-variant-numeric:tabular-nums}}
.empty{{color:#9ca3af;text-align:center;padding:36px}}
</style></head><body>
<h1>win-systemmgr-mcp 结果页</h1>
<div class="meta">v{version} · 页面 {count} 个 · 所有破坏性动作都只能在此页面审批后执行</div>
<table><thead><tr><th>页面</th><th>域</th><th>条目</th><th>创建时间</th></tr></thead><tbody>{rows}</tbody></table>
</body></html>"#,
        version = crate::APP_VERSION,
        count = pages.len(),
        rows = rows,
    );
    respond_html(request, 200, html)
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// ── plumbing ────────────────────────────────────────────────────────────────

fn query_token_matches(query: &str, token: &str) -> bool {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .any(|(key, value)| key == "token" && value == token)
}

/// 脱敏门：将 JSON 中所有 `path` 字段裁剪为「相对+末段」。
///
/// 例如 `D:\Users\towyq\Documents\Projects` 变为 `Projects`。
/// 这样页面输出不会暴露完整的用户目录结构，但保留足够的辨识度。
fn trim_paths_in_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, val) in map.iter_mut() {
                if key == "path" {
                    if let Some(path_str) = val.as_str() {
                        let trimmed = trim_path(path_str);
                        *val = serde_json::Value::String(trimmed);
                    }
                } else {
                    trim_paths_in_json(val);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr.iter_mut() {
                trim_paths_in_json(item);
            }
        }
        _ => {}
    }
}

/// 裁剪路径为「相对+末段」。
fn trim_path(path: &str) -> String {
    // 取最后一个路径分隔符后的部分
    let parts: Vec<&str> = path.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    parts.last().map(|s| s.to_string()).unwrap_or_else(|| path.to_string())
}

fn header_token_matches(request: &Request, token: &str) -> bool {
    request
        .headers()
        .iter()
        .any(|header| header.field.equiv("X-WSYS-Token") && header.value.as_str() == token)
}

fn read_body(request: &mut Request) -> WsysResult<Vec<u8>> {
    let mut buffer = Vec::new();
    request
        .as_reader()
        .read_to_end(&mut buffer)
        .map_err(|e| WsysError::invalid(format!("读取请求体失败: {e}")))?;
    if buffer.len() > 8 * 1024 * 1024 {
        return Err(WsysError::invalid("请求体过大"));
    }
    Ok(buffer)
}

fn respond_html(request: Request, status: u16, html: String) -> WsysResult<()> {
    respond_html_with_cookie(request, status, html, None)
}

fn respond_html_with_cookie(
    request: Request,
    status: u16,
    html: String,
    set_cookie: Option<String>,
) -> WsysResult<()> {
    let header = Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap();
    let mut response = Response::from_string(html)
        .with_status_code(StatusCode(status))
        .with_header(header);
    if let Some(cookie) = set_cookie {
        if let Ok(header) = Header::from_bytes("Set-Cookie", cookie) {
            response = response.with_header(header);
        }
    }
    request
        .respond(response)
        .map_err(|e| WsysError::internal(format!("响应失败: {e}")))
}

fn text(request: Request, status: StatusCode, body: &str) -> WsysResult<()> {
    let header = Header::from_bytes("Content-Type", "text/plain; charset=utf-8").unwrap();
    request
        .respond(Response::from_string(body.to_string()).with_status_code(status).with_header(header))
        .map_err(|e| WsysError::internal(format!("响应失败: {e}")))
}

fn json_ok(request: Request, value: serde_json::Value) -> WsysResult<()> {
    respond_json(request, 200, value)
}

fn json_error(request: Request, status: StatusCode, error: &WsysError) -> WsysResult<()> {
    respond_json(request, status.0, serde_json::json!({ "ok": false, "error": error.to_json() }))
}

fn respond_json(request: Request, status: u16, value: serde_json::Value) -> WsysResult<()> {
    let body = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string());
    let header = Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap();
    let cache = Header::from_bytes("Cache-Control", "no-store").unwrap();
    request
        .respond(
            Response::from_string(body)
                .with_status_code(StatusCode(status))
                .with_header(header)
                .with_header(cache),
        )
        .map_err(|e| WsysError::internal(format!("响应失败: {e}")))
}

fn open_url(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("explorer.exe")
            .arg(url)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
}

/// Build the "capability missing" page used when a domain is not available on
/// this platform or build. Keeps the tool surface uniform and honest.
pub fn capability_page(domain: &str, tool: &str, title: &str, reason: &str) -> WsysResult<Page> {
    PageBuilder::new(domain, tool, PageKind::Info, title)
        .subtitle("当前平台或当前构建不支持该能力")
        .warning(Warning::new("capabilityMissing", reason))
        .section(
            Section::new("unsupported", "不可用原因", Tier::Gray).item(
                Item::new("capability", "该能力不可用")
                    .detail(reason)
                    .tag("不支持", Tier::Gray),
            ),
        )
        .build()
        .map_err(WsysError::internal)
}