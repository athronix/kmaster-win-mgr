//! `session` domain: runtime introspection (read-only).

use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{Item, Page, PageBuilder, PageKind, Section, SummaryCard, Tier, Warning};
use crate::page::store;

pub fn session_status(_args: &Value) -> WsysResult<Page> {
    let pages = store::global().page_index();
    let elevated = crate::paths::is_elevated();
    let state_root = crate::paths::state_root()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "-".to_string());
    let server = crate::paths::read_server_info();

    let mut builder = PageBuilder::new("session", "session_status", PageKind::Info, "运行状态")
        .subtitle(format!(
            "{} · {} 个结果页 · {}",
            crate::banner(),
            pages.len(),
            if elevated { "已提权" } else { "普通权限" }
        ))
        .summary(SummaryCard::new("pages", "结果页", pages.len(), Tier::Blue))
        .summary(SummaryCard::new(
            "rules",
            "中文词条",
            crate::domains::labels::labels().rule_count(),
            Tier::Blue,
        ))
        .summary(SummaryCard::new(
            "actions",
            "动作目录",
            crate::actions::catalog::all().len(),
            Tier::Blue,
        ))
        .summary(SummaryCard::new(
            "elevated",
            "管理员权限",
            if elevated { "是" } else { "否" },
            if elevated { Tier::Green } else { Tier::Orange },
        ));

    if !elevated {
        builder = builder.warning(Warning::new(
            "notElevated",
            "当前未提权：需要管理员权限的动作（如卸载、L9/L10 系统优化）会被拒绝",
        ));
    }

    let mut runtime = Section::new("runtime", "运行时", Tier::Blue);
    runtime = runtime.item(
        Item::new("runtime:data", "数据目录")
            .detail(state_root)
            .tag("本地", Tier::Gray)
            .readonly("只读信息"),
    );
    if let Some(info) = &server {
        runtime = runtime.item(
            Item::new("runtime:server", "页面服务")
                .detail(format!("http://127.0.0.1:{} · pid {}", info.port, info.pid))
                .tag("运行中", Tier::Green)
                .path(format!("http://127.0.0.1:{}/", info.port))
                .action("open_path"),
        );
    }

    let mut tools = Section::new("tools", "已实现工具", Tier::Green);
    for spec in crate::domains::tools() {
        tools = tools.item(
            Item::new(format!("tool:{}", spec.name), spec.name)
                .detail(spec.description)
                .tag(spec.domain, Tier::Blue)
                .tag("只读", Tier::Green)
                .readonly("工具本身不执行任何破坏性动作"),
        );
    }

    let mut planned = Section::new("planned", "规划中", Tier::Gray).desc("已在契约中定义、当前构建尚未实现");
    for (name, note) in crate::domains::planned_tools() {
        planned = planned.item(
            Item::new(format!("planned:{name}"), *name)
                .detail(*note)
                .tag("未实现", Tier::Gray)
                .readonly("未实现"),
        );
    }

    builder.section(runtime).section(tools).section(planned).build().map_err(WsysError::internal)
}

pub fn page_list(_args: &Value) -> WsysResult<Page> {
    let pages = store::global().page_index();
    let server = crate::paths::read_server_info();
    let builder = PageBuilder::new("session", "page_list", PageKind::Info, "结果页")
        .subtitle(format!("本进程内保留 {} 个结果页（最多 64 个）", pages.len()));

    if pages.is_empty() {
        return builder
            .section(
                Section::new("empty", "结果", Tier::Gray).item(
                    Item::new("page:none", "还没有结果页")
                        .detail("运行任一扫描类工具后会生成")
                        .readonly("无需操作"),
                ),
            )
            .build()
            .map_err(WsysError::internal);
    }

    let mut section = Section::new("pages", "页面", Tier::Blue);
    for page in pages {
        let page_id = page["pageId"].as_str().unwrap_or_default().to_string();
        let title = page["title"].as_str().unwrap_or_default().to_string();
        let subtitle = page["subtitle"].as_str().unwrap_or("").to_string();
        let count = page["itemCount"].as_u64().unwrap_or(0);
        let created = page["createdAt"].as_str().unwrap_or("").to_string();
        let mut item = Item::new(format!("page:{page_id}"), title)
            .detail(format!("{subtitle} · {count} 项 · {created}"))
            .tag(page["domain"].as_str().unwrap_or(""), Tier::Blue)
            .meta("pageId", json!(page_id))
            .readonly("用 page_get 读取内容");
        if let Some(info) = &server {
            item = item
                .path(format!("http://127.0.0.1:{}/view/{}", info.port, page_id))
                .action("open_path");
        }
        section = section.item(item);
    }
    builder.section(section).build().map_err(WsysError::internal)
}

pub fn page_get(args: &Value) -> WsysResult<Page> {
    let page_id = args
        .get("pageId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 pageId"))?;
    store::global()
        .page(page_id)
        .ok_or_else(|| WsysError::new(crate::error::ErrorCode::ResultExpired, "页面不存在或已过期"))
}
/// 关闭一个页面，回收 64 个槽位中的一个。
///
/// 为什么这是 tool 而不是 action：页面是**我们自己的内存缓存**，不是用户数据。
/// 关闭它不会修改系统、不可撤销也不可惜 —— 为此拉一次审批反而是形式主义。
/// 已绑定在该页面上的审批单与任务会一并失效（它们本来也无法再被执行）。
pub fn page_close(args: &Value) -> WsysResult<Page> {
    let page_id = args
        .get("pageId")
        .and_then(|value| value.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 pageId"))?
        .to_string();

    let existed = crate::page::store::global().page(&page_id).is_some();
    if !existed {
        return Err(WsysError::new(
            crate::error::ErrorCode::SessionExpired,
            format!("页面 {page_id} 不存在（可能已被挤出或已关闭）"),
        ));
    }
    let dropped = crate::page::store::global().close_page(&page_id);
    let remaining = crate::page::store::global().page_index().len();

    PageBuilder::new("session", "page_close", PageKind::Detail, "页面已关闭")
        .subtitle(format!("{page_id} · 剩余 {remaining} 个页面"))
        .summary(SummaryCard::new("remaining", "剩余页面", remaining as u64, Tier::Blue))
        .note(format!(
            "已关闭页面，同时失效 {} 个绑定其上的审批/任务。页面是内存缓存，关闭后无法恢复（需要重新扫描）。",
            dropped
        ))
        .section(
            Section::new("done", "已关闭", Tier::Green).item(
                Item::new(format!("closed:{page_id}"), page_id.clone())
                    .tag("已关闭", Tier::Green)
                    .readonly("页面已从内存移除"),
            ),
        )
        .build()
        .map_err(WsysError::internal)
}