//! MCP adapter over stdio (JSON-RPC 2.0, one message per line).
//!
//! Every tool exposed here is read-only: it produces a result page and returns
//! its URL. The agent can then ask the human to open that page; the page — not
//! this adapter — obtains approval and executes actions.
//!
//! The adapter therefore never references `crate::actions`; that is a hard rule
//! checked by the `mcp_is_read_only` test in `tests/contracts.rs`.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use crate::error::WsysError;

const PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2024-11-05"];

pub fn serve_stdio() -> Result<(), WsysError> {
    // One process serves both MCP and the approval pages, so domain sessions held
    // by `mangodisk-core` stay reachable from the page.
    let http = std::thread::Builder::new()
        .name("wsys-http".to_string())
        .spawn(|| {
            if let Err(error) = crate::page::http::serve(false) {
                log::error!("页面服务退出: {error}");
            }
        })
        .map_err(|e| WsysError::internal(format!("无法启动页面服务线程: {e}")))?;
    let _ = http;

    let mut waited = 0;
    while crate::paths::read_server_info().is_none() && waited < 100 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        waited += 1;
    }

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut line = String::new();
    loop {
        line.clear();
        let read = stdin
            .lock()
            .read_line(&mut line)
            .map_err(|e| WsysError::internal(format!("读取 stdin 失败: {e}")))?;
        if read == 0 {
            return Ok(());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(error) => {
                log::warn!("无法解析 MCP 消息: {error}");
                continue;
            }
        };
        let id = message.get("id").cloned();
        let method = message.get("method").and_then(|m| m.as_str()).unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        // Notifications have no id and never get a response.
        let Some(id) = id else {
            if method == "notifications/initialized" {
                log::info!("MCP 客户端握手完成");
            }
            continue;
        };

        let response = match method {
            "initialize" => {
                let requested = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let version = PROTOCOL_VERSIONS
                    .iter()
                    .find(|v| **v == requested)
                    .copied()
                    .unwrap_or(PROTOCOL_VERSIONS[0]);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": version,
                        "capabilities": {
                            "tools": { "listChanged": false },
                            "resources": { "subscribe": false, "listChanged": false }
                        },
                        "serverInfo": { "name": crate::APP_NAME, "version": crate::APP_VERSION },
                        "instructions": INSTRUCTIONS
                    }
                })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": crate::domains::tool_list_json() }
            }),
            "tools/call" => tools_call(&id, &params),
            "resources/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "resources": resources() }
            }),
            "resources/read" => resources_read(&id, &params),
            "prompts/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "prompts": [] } }),
            other => error_response(&id, -32601, &format!("未实现的方法: {other}")),
        };

        let encoded = serde_json::to_string(&response).unwrap_or_else(|_| "{}".to_string());
        if writeln!(stdout, "{encoded}").is_err() {
            return Ok(());
        }
        let _ = stdout.flush();
    }
}

const INSTRUCTIONS: &str = "\
这些工具只做只读扫描，**不会修改系统**。每个工具都会生成一个本地结果页（pageUrl）。\n\
执行任何清理/优化/卸载动作的正确流程：\n\
1) 调用相应 *_scan 工具，拿到 pageUrl 与 pageId；\n\
2) 把 pageUrl 交给用户，请其在页面中勾选并审批；\n\
3) 页面会显示风险级别、影响说明、需要的确认步骤；用户点击确认后才由页面服务执行；\n\
4) 需要结果时调用 page_get 或 session_status 查看。\n\
不要尝试通过工具参数直接执行破坏性动作——没有这样的工具。";

fn tools_call(id: &Value, params: &Value) -> Value {
    let name = params.get("name").and_then(|v| v.as_str()).unwrap_or_default();
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    match crate::domains::dispatch(name, &args) {
        Ok(page) => {
            let page_id = crate::page::store::global().publish(page.clone());
            let info = crate::paths::read_server_info();
            let page_url = info
                .as_ref()
                .map(|i| format!("http://127.0.0.1:{}/view/{}", i.port, page_id))
                .unwrap_or_default();
            let action_ids: Vec<&String> = page.actions.keys().collect();
            let payload = json!({
                "pageId": page_id,
                "pageUrl": page_url,
                "title": page.title,
                "subtitle": page.subtitle,
                "itemCount": page.meta.total_items,
                "actions": action_ids,
                "summary": page.summary,
                "warnings": page.warnings,
                "note": "本工具未执行任何破坏性动作。请在 pageUrl 页面上勾选并审批后执行。",
            });
            let text = format!(
                "{}\n\n页面：{}（{} 项）\n可用动作：{}\n提示：{}",
                page.subtitle.clone().unwrap_or_else(|| page.title.clone()),
                page_url,
                page.meta.total_items,
                if action_ids.is_empty() {
                    "无".to_string()
                } else {
                    action_ids.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                },
                "该工具只读；破坏性动作需在页面上审批后执行。"
            );
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [ { "type": "text", "text": text } ],
                    "structuredContent": payload,
                    "isError": false
                }
            })
        }
        Err(error) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [ { "type": "text", "text": format!("工具执行失败：{}", error) } ],
                "structuredContent": { "ok": false, "error": error.to_json() },
                "isError": true
            }
        }),
    }
}

fn resources() -> Vec<Value> {
    vec![
        json!({
            "uri": "wsys://catalog/actions",
            "name": "动作目录与风险分级",
            "description": "全部可执行动作的级别(L0-L10)、影响说明、需要的确认步骤",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "wsys://catalog/tools",
            "name": "工具清单",
            "description": "当前构建实现的只读工具及其输入 schema",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "wsys://catalog/planned",
            "name": "未实现能力",
            "description": "契约中已定义但当前构建未实现的工具（调用会失败）",
            "mimeType": "application/json"
        }),
    ]
}

fn resources_read(id: &Value, params: &Value) -> Value {
    let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or_default();
    let (mime, text) = match uri {
        "wsys://catalog/actions" => (
            "application/json",
            crate::actions::catalog::catalog_json().to_string(),
        ),
        "wsys://catalog/tools" => ("application/json", crate::domains::tool_list_json().to_string()),
        "wsys://catalog/planned" => {
            let items: Vec<Value> = crate::domains::planned_tools()
                .iter()
                .map(|(name, note)| json!({ "name": name, "reason": note }))
                .collect();
            ("application/json", Value::Array(items).to_string())
        }
        other => {
            return error_response(id, -32602, &format!("未知资源: {other}"));
        }
    };
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "contents": [ { "uri": uri, "mimeType": mime, "text": text } ] }
    })
}

fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}