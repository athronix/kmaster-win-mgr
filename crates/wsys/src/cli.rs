//! CLI adapter.
//!
//! Same tool surface as MCP (`wsys <tool-name> [--args]`), plus an explicit
//! terminal apply channel for automation. The apply channel goes through the
//! **same** approval gate as the page: it must create an approval ticket, satisfy
//! every confirmation step (including typed confirmation at L9/L10) and then
//! execute. There is no `--force`.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::client::{self, ApiClient};
use crate::error::{ErrorCode, WsysError, WsysResult};

pub fn run(argv: &[String]) -> i32 {
    match dispatch(argv) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("错误: {error}");
            match error.code {
                ErrorCode::ElevationRequired => {
                    eprintln!("提示: 请以管理员身份重新运行（右键 → 以管理员身份运行）。")
                }
                ErrorCode::ApprovalRequired | ErrorCode::ApprovalRejected | ErrorCode::ApprovalExpired => {
                    eprintln!("提示: 请先用 --dry-run 预览，或重新发起审批。")
                }
                _ => {}
            }
            2
        }
    }
}

fn dispatch(argv: &[String]) -> WsysResult<i32> {
    let Some(first) = argv.first().map(String::as_str) else {
        print_usage();
        return Ok(0);
    };
    match first {
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(0)
        }
        "-V" | "--version" | "version" => {
            println!("{}", crate::banner());
            Ok(0)
        }
        "mcp" => {
            crate::paths::bootstrap_core()?;
            // 解析启动门参数：--allow-write / --allow-system / --deny-roots
            apply_gate_flags(&argv);
            crate::mcp::serve_stdio()?;
            Ok(0)
        }
        "serve" => {
            crate::paths::bootstrap_core()?;
            let open = argv.iter().any(|a| a == "--open");
            // 解析启动门参数
            apply_gate_flags(&argv);
            // 解析 serve 专用参数：--bind <addr> --https --cert <path> --key <path>
            let mut config = crate::page::http::ServeConfig::default();
            let mut iter = argv.iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--bind" => {
                        if let Some(addr) = iter.next() {
                            config.bind_addr = addr.clone();
                        }
                    }
                    "--https" => {
                        config.https = true;
                    }
                    "--cert" => {
                        if let Some(path) = iter.next() {
                            config.cert_path = Some(std::path::PathBuf::from(path));
                        }
                    }
                    "--key" => {
                        if let Some(path) = iter.next() {
                            config.key_path = Some(std::path::PathBuf::from(path));
                        }
                    }
                    _ => {}
                }
            }
            crate::page::http::serve_with_config(open, config)?;
            Ok(0)
        }
        // 内部子命令：由 `runas` 提权拉起，执行一个已审批的动作。
        // 不出现在帮助里，也不该被用户直接调用 —— 它需要主进程写好的 spec 文件。
        "_elevated" => {
            let spec = argv
                .get(1)
                .ok_or_else(|| WsysError::invalid("_elevated 需要 spec 文件路径"))?;
            crate::paths::bootstrap_core()?;
            Ok(crate::actions::elevated::run_from_spec(spec))
        }
        "mcp-config" => {
            print_mcp_config(&argv[1..]);
            Ok(0)
        }
        "install" => run_install(&argv[1..]),
        "uninstall" => run_uninstall(&argv[1..]),
        "tools" => {
            let tools = crate::domains::tool_list_json();
            println!("{}", serde_json::to_string_pretty(&tools).unwrap_or_default());
            Ok(0)
        }
        "status" => {
            let client = client::ensure_server()?;
            print_page(&client, "session_status", &json!({}), false, false)
        }
        "page" => run_page(argv),
        "apply" | "request" => run_request(&argv[1..]),
        "preview" => run_preview(&argv[1..]),
        tool => run_tool(tool, &argv[1..]),
    }
}


// ── 安装 / 配置 ─────────────────────────────────────────────────────────────

/// 打印可粘贴的 MCP 客户端配置片段。
///
/// 之所以做成命令而不是只写文档：路径必须是**当前这个 exe 的真实绝对路径**，
/// 抄文档里的示例路径必然错。这也是安装后最常见的失败原因。
fn print_mcp_config(rest: &[String]) {
    let exe = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "wsys.exe".to_string());
    let entry = serde_json::json!({
        "command": exe,
        "args": ["mcp"],
    });

    if rest.iter().any(|arg| arg == "--raw") {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": { crate::APP_NAME: entry }
        })).unwrap_or_default());
        return;
    }

    println!("把下面这段加进 MCP 客户端的配置文件（键名 {0}）：\n", crate::APP_NAME);
    println!("{}", serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": { crate::APP_NAME: entry }
    })).unwrap_or_default());
    println!("\n常见位置：");
    println!("  Claude Desktop : %APPDATA%\\Claude\\claude_desktop_config.json");
    println!("  Cursor         : %USERPROFILE%\\.cursor\\mcp.json");
    println!("  VS Code        : .vscode\\mcp.json（工作区）");
    println!("\n注意：command 必须是绝对路径（上面已是）。改完重启客户端。");
    println!("自检：`wsys mcp` 能直接跑起来，或 `wsys tools` 能列出 {} 个工具。", crate::domains::tools().len());
}

/// 把当前 exe 复制到状态目录下的 bin/，并可选加入用户 PATH。
///
/// 不写注册表、不建服务、不改系统设置 —— 安装只是"放一个文件 + 方便调用"。
fn run_install(rest: &[String]) -> WsysResult<i32> {
    let dry_run = rest.iter().any(|arg| arg == "--dry-run");
    let no_path = rest.iter().any(|arg| arg == "--no-path");

    let exe = std::env::current_exe().map_err(|error| WsysError::internal(format!("找不到当前 exe: {error}")))?;
    let dest_dir = crate::paths::state_root()?.join("bin");
    let dest = dest_dir.join("wsys.exe");

    println!("源   : {}", exe.display());
    println!("目标 : {}", dest.display());
    if dry_run {
        println!("\n[dry-run] 未改动任何文件。");
        return Ok(0);
    }

    std::fs::create_dir_all(&dest_dir)
        .map_err(|error| WsysError::internal(format!("创建目录失败: {error}")))?;
    if exe != dest {
        std::fs::copy(&exe, &dest)
            .map_err(|error| WsysError::internal(format!("复制 exe 失败: {error}")))?;
    }
    println!("已安装 ✅");

    if !no_path {
        match add_to_user_path(&dest_dir) {
            Ok(true) => println!("已加入用户 PATH（新开的终端生效）"),
            Ok(false) => println!("用户 PATH 中已存在，跳过"),
            Err(error) => println!("PATH 未改动（{error}）；可直接用完整路径调用"),
        }
    }

    println!("\n下一步：运行 `wsys mcp-config` 拿到 MCP 客户端配置。");
    Ok(0)
}

fn add_to_user_path(dir: &std::path::Path) -> Result<bool, String> {
    use std::process::Command;
    let dir = dir.display().to_string();
    let current = Command::new("powershell")
        .args(["-NoProfile", "-Command", "[Environment]::GetEnvironmentVariable('Path','User')"])
        .output()
        .map_err(|error| error.to_string())?;
    let current = String::from_utf8_lossy(&current.stdout).trim().to_string();
    if current.split(';').any(|entry| entry.eq_ignore_ascii_case(&dir)) {
        return Ok(false);
    }
    let updated = if current.is_empty() {
        dir
    } else {
        format!("{current};{dir}")
    };
    let status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("[Environment]::SetEnvironmentVariable('Path','{updated}','User')"),
        ])
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(true)
    } else {
        Err("SetEnvironmentVariable 返回失败".to_string())
    }
}

/// 删除安装产物（exe 与状态目录）。默认只报告，`--yes` 才真删。
fn run_uninstall(rest: &[String]) -> WsysResult<i32> {
    let yes = rest.iter().any(|arg| arg == "--yes");
    let state = crate::paths::state_root()?;
    let bin = state.join("bin");

    println!("将删除：");
    println!("  {}", bin.display());
    println!("  （保留 {} 下的审批记录与页面缓存）", state.display());

    if !yes {
        println!("\n这是预览。确认请加 --yes。");
        return Ok(0);
    }

    if bin.exists() {
        std::fs::remove_dir_all(&bin)
            .map_err(|error| WsysError::internal(format!("删除 bin 失败: {error}")))?;
    }
    println!("已删除 bin ✅");
    println!("提示：用户 PATH 里的条目需要你手动移除（我们不擅自改 PATH 之外的系统设置）。");
    Ok(0)
}
fn run_tool(name: &str, rest: &[String]) -> WsysResult<i32> {
    let (args, flags) = parse_args(rest)?;
    let open = flags.contains_key("open");
    let summary = flags.contains_key("summary");
    let client = client::ensure_server()?;
    print_page(&client, name, &args, open, summary)
}

fn print_page(
    client: &ApiClient,
    tool: &str,
    args: &Value,
    open: bool,
    summary_only: bool,
) -> WsysResult<i32> {
    let response = client.post("/api/tool", &json!({ "name": tool, "args": args }))?;
    let page_id = response["pageId"].as_str().unwrap_or_default().to_string();
    let page_url = response["pageUrl"].as_str().unwrap_or_default().to_string();
    let page = client.get(&format!("/api/page/{page_id}"))?;

    if open && !page_url.is_empty() {
        open_url(&page_url);
    }
    if summary_only {
        println!("{}", summarize(&page));
        println!("页面: {page_url}");
    } else {
        println!("{}", serde_json::to_string_pretty(&page).unwrap_or_default());
        eprintln!("页面: {page_url}");
    }
    Ok(0)
}

fn summarize(page: &Value) -> String {
    let title = page["title"].as_str().unwrap_or_default();
    let subtitle = page["subtitle"].as_str().unwrap_or_default();
    let count = page["meta"]["totalItems"].as_u64().unwrap_or(0);
    let sections = page["sections"].as_array().cloned().unwrap_or_default();
    let mut out = format!("{title}\n{subtitle}\n共 {count} 项\n");
    for section in sections {
        let name = section["title"].as_str().unwrap_or_default();
        let items = section["items"].as_array().cloned().unwrap_or_default();
        out.push_str(&format!("\n[{name}] {} 项\n", items.len()));
        for item in items.iter().take(12) {
            let item_name = item["name"].as_str().unwrap_or_default();
            let detail = item["detail"].as_str().unwrap_or("");
            out.push_str(&format!("  - {item_name}  {detail}\n"));
        }
        if items.len() > 12 {
            out.push_str(&format!("  … 其余 {} 项见页面\n", items.len() - 12));
        }
    }
    out
}

fn run_page(argv: &[String]) -> WsysResult<i32> {
    let sub = argv.get(1).map(String::as_str).unwrap_or("list");
    let client = client::ensure_server()?;
    match sub {
        "list" => {
            let pages = client.get("/api/pages")?;
            println!("{}", serde_json::to_string_pretty(&pages).unwrap_or_default());
        }
        "get" => {
            let id = argv
                .get(2)
                .ok_or_else(|| WsysError::invalid("用法: wsys page get <pageId>"))?;
            let page = client.get(&format!("/api/page/{id}"))?;
            println!("{}", serde_json::to_string_pretty(&page).unwrap_or_default());
        }
        "open" => {
            let id = argv
                .get(2)
                .ok_or_else(|| WsysError::invalid("用法: wsys page open <pageId>"))?;
            let info = crate::paths::read_server_info()
                .ok_or_else(|| WsysError::internal("页面服务未运行"))?;
            open_url(&format!("http://127.0.0.1:{}/view/{}", info.port, id));
        }
        other => return Err(WsysError::invalid(format!("未知子命令 page {other}"))),
    }
    Ok(0)
}

/// Rehearse an action: no approval needed, nothing is mutated.
///
/// This is the only execution-shaped command an agent may use on its own.
fn run_preview(argv: &[String]) -> WsysResult<i32> {
    let (page_id, action_id, items, _flags) = parse_selection(argv)?;
    let client = client::ensure_server()?;
    run_job(&client, &page_id, &action_id, &items, None, true)
}

/// Ask for a human decision: create the approval, then hand over the page URL.
///
/// Deliberately **unable** to approve: the decision endpoint requires the page
/// cookie, which only a rendered browser page receives.
fn run_request(argv: &[String]) -> WsysResult<i32> {
    let (page_id, action_id, items, flags) = parse_selection(argv)?;
    let client = client::ensure_server()?;
    let ticket = client.post(
        "/api/approval",
        &json!({ "pageId": page_id, "actionId": action_id, "itemIds": items }),
    )?;

    let level = ticket["level"].as_str().unwrap_or("L0");
    let level_name = ticket["levelName"].as_str().unwrap_or("");
    let approval_id = ticket["approvalId"].as_str().unwrap_or_default();
    let info = crate::paths::read_server_info();
    let page_url = info
        .as_ref()
        .map(|i| format!("http://127.0.0.1:{}/view/{}?token={}", i.port, page_id, i.token))
        .unwrap_or_default();

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "approvalId": approval_id,
            "pageId": page_id,
            "pageUrl": page_url,
            "level": level,
            "levelName": level_name,
            "steps": ticket["steps"],
            "itemCount": ticket["itemCount"],
            "totalBytes": ticket["totalBytes"],
            "expiresAtMs": ticket["expiresAtMs"],
        }))
        .unwrap_or_default()
    );
    eprintln!("动作: {action_id}  级别: {level} {level_name}");
    eprintln!("请在页面上勾选并确认：{page_url}");
    eprintln!("（命令行不能替人批准；确认后由页面服务执行，可用 `wsys jobs` 查看结果）");
    if flags.contains_key("open") {
        open_url(&page_url);
    }
    Ok(0)
}

/// `(pageId, actionId, itemIds, flags)` — the shape every selection command needs.
type Selection = (String, String, Vec<String>, BTreeMap<String, String>);

fn parse_selection(argv: &[String]) -> WsysResult<Selection> {
    let (_, flags) = parse_args(argv)?;
    let page_id = flags
        .get("page")
        .cloned()
        .ok_or_else(|| WsysError::invalid("缺少 --page <pageId>（wsys page list 可查）"))?;
    let action_id = flags
        .get("action")
        .cloned()
        .ok_or_else(|| WsysError::invalid("缺少 --action <actionId>（见 /api/actions）"))?;
    let items: Vec<String> = flags
        .get("items")
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if items.is_empty() {
        return Err(WsysError::invalid("缺少 --items（逗号分隔的条目 id）"));
    }
    Ok((page_id, action_id, items, flags))
}

/// Start an execution and poll it to completion.
fn run_job(
    client: &ApiClient,
    page_id: &str,
    action_id: &str,
    items: &[String],
    approval_id: Option<&str>,
    dry_run: bool,
) -> WsysResult<i32> {
    let started = client.post(
        "/api/execute",
        &json!({
            "pageId": page_id,
            "actionId": action_id,
            "itemIds": items,
            "approvalId": approval_id.unwrap_or_default(),
            "dryRun": dry_run,
        }),
    )?;
    let job_id = started["jobId"].as_str().unwrap_or_default().to_string();
    if dry_run {
        eprintln!("模式: 演练（不会修改系统）");
    }

    let mut printed = 0usize;
    for _ in 0..1800 {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let job = client.get(&format!("/api/progress/{job_id}"))?;
        let state = job["state"].as_str().unwrap_or("running");
        let results = job["results"].as_array().cloned().unwrap_or_default();
        while printed < results.len() {
            let result = &results[printed];
            let icon = match result["kind"].as_str().unwrap_or("success") {
                "success" => "✓",
                "warn" => "⚠",
                "fail" => "✗",
                _ => "☠",
            };
            eprintln!(
                "  {icon} {} — {}",
                result["name"].as_str().unwrap_or_default(),
                result["message"].as_str().unwrap_or_default()
            );
            printed += 1;
        }
        if state != "running" {
            println!("{}", serde_json::to_string_pretty(&job).unwrap_or_default());
            return Ok(if state == "done" { 0 } else { 1 });
        }
    }
    Err(WsysError::internal("等待执行结果超时"))
}
/// Parse `--key value`, `--flag`, `--json '<obj>'` into a JSON object plus flags.
fn parse_args(argv: &[String]) -> WsysResult<(Value, BTreeMap<String, String>)> {
    let mut object = serde_json::Map::new();
    let mut flags = BTreeMap::new();
    let mut index = 0;
    while index < argv.len() {
        let token = &argv[index];
        if token == "--" {
            index += 1;
            continue;
        }
        let Some(key) = token.strip_prefix("--") else {
            return Err(WsysError::invalid(format!("无法解析参数: {token}")));
        };
        if key == "json" {
            let value = argv
                .get(index + 1)
                .ok_or_else(|| WsysError::invalid("--json 需要一个 JSON 参数"))?;
            let parsed: Value = serde_json::from_str(value)
                .map_err(|e| WsysError::invalid(format!("--json 解析失败: {e}")))?;
            if let Value::Object(map) = parsed {
                for (k, v) in map {
                    object.insert(k, v);
                }
            }
            index += 2;
            continue;
        }
        match argv.get(index + 1) {
            Some(next) if !next.starts_with("--") => {
                object.insert(key.to_string(), infer_value(next));
                flags.insert(key.to_string(), next.clone());
                index += 2;
            }
            _ => {
                object.insert(key.to_string(), Value::Bool(true));
                flags.insert(key.to_string(), "true".to_string());
                index += 1;
            }
        }
    }
    Ok((Value::Object(object), flags))
}

fn infer_value(text: &str) -> Value {
    if let Ok(number) = text.parse::<i64>() {
        return json!(number);
    }
    if text == "true" || text == "false" {
        return json!(text == "true");
    }
    if text.starts_with('[') || text.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(text) {
            return value;
        }
    }
    json!(text)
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

fn print_usage() {
    println!(
        "{}\n\n\
用法:\n\
  wsys mcp                         以 MCP stdio 方式运行（自动附带页面服务）\n\
  wsys serve [--open] [--bind <addr>] [--https] [--cert <path>] [--key <path>]\n\
                                 只运行页面服务\n\
       --bind <addr>   绑定地址（默认 127.0.0.1；LAN 用 0.0.0.0）\n\
       --https          启用 HTTPS（无证书时自动生成临时自签名证书）\n\
       --cert <path>   自定义证书 PEM 路径\n\
       --key <path>    自定义私钥 PEM 路径\n\
  wsys tools                       列出已实现的只读工具\n\
  wsys status                      运行状态页\n\
  wsys <tool> [--参数 值] [--open] [--summary]\n\
                                  调用只读工具并生成结果页\n\
  wsys page list|get <id>|open <id>\n\
  wsys mcp-config [--raw]          打印可粘贴的 MCP 客户端配置（用真实 exe 绝对路径）\n\
  wsys install [--dry-run] [--no-path]\n\
                                  把 exe 装到状态目录 bin/ 并加入用户 PATH\n\
  wsys uninstall [--yes]           卸载（默认只预览）\n\
  wsys preview --page <id> --action <id> --items <a,b>
                                  演练：不落地、无需审批（agent 可自由用）
  wsys request --page <id> --action <id> --items <a,b> [--open]
                                  生成审批单并把页面交给用户；**命令行不能替人批准**\n\
\n\
约束（不可协商）：MCP 工具永不修改系统；演练不需要审批但不落地；
真实执行必须由**人在结果页面上**勾选并确认 —— 命令行只有演练与「申请审批」两种能力。",
        crate::banner()
    );
}

/// 解析启动门参数并设置全局服务门配置。
///
/// 支持：
/// * `--allow-write` / `--no-write`：控制写权限
/// * `--allow-system` / `--no-system`：控制系统写权限
/// * `--deny-roots <path>`（可多次）：禁止删除的目录前缀
fn apply_gate_flags(argv: &[String]) {
    use crate::actions::gate::{set_server_gate, ServerGate};

    let mut gate = ServerGate::default();
    let mut iter = argv.iter();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--no-write" => gate.allow_write = false,
            "--allow-write" => gate.allow_write = true,
            "--no-system" => gate.allow_system = false,
            "--allow-system" => gate.allow_system = true,
            "--include-full-paths" => gate.include_full_paths = true,
            "--deny-roots" => {
                if let Some(path) = iter.next() {
                    gate.deny_roots.push(path.clone());
                }
            }
            _ => {}
        }
    }

    set_server_gate(gate);
}