//! Domain registry: the single list of implemented tools.
//!
//! A tool is a **read-only page producer**. It never mutates: it resolves a
//! question (what can be cleaned / what is installed / what would happen) and
//! returns a [`Page`] whose `actions` the human can approve in the renderer.
//!
//! Tools that are designed in the contract but not implemented in this build are
//! reported by [`planned_tools`] and surfaced honestly by `session_status`; they
//! are **not** registered in `tools/list`, so an agent can never call something
//! that silently does nothing.

pub mod analysis;
pub mod apps;
pub mod browser_homepage;
pub mod browser_homepage_uia;
pub mod apps_uninstall;
pub mod cleanup;
pub mod conformance;
pub mod duplicates;
pub mod explorer;
pub mod export;
pub mod history;
pub mod large_files;
pub mod labels;
pub mod leftovers;
pub mod privacy;
pub mod maintenance;
pub mod session;
pub mod settings;
pub mod startup;
pub mod volumes;

use serde_json::Value;

use crate::error::{WsysError, WsysResult};
use crate::page::model::Page;

pub struct ToolSpec {
    pub name: &'static str,
    pub domain: &'static str,
    pub description: &'static str,
    /// JSON-schema `properties` object.
    pub input: fn() -> Value,
    pub handler: fn(&Value) -> WsysResult<Page>,
    /// True when the tool would change system state. Such a tool is **gated**:
    /// `dryRun:false` from an agent is refused by [`gate`], and the call returns
    /// `NEED_UI_CONFIRM` pointing at `page_tool` so the user decides on the page.
    pub destructive: bool,
    /// Scan tool that produces the decision page for a destructive tool.
    pub page_tool: &'static str,
}

fn no_input() -> Value {
    serde_json::json!({ "type": "object", "properties": {} })
}

fn cleanup_scan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "volumes": {
                "type": "array",
                "items": { "type": "string" },
                "description": "只扫描指定卷的挂载点（如 \"D:\\\\\"）；省略则扫描用户目录与系统缓存"
            }
        }
    })
}

fn store_scalar_input(field: &str, description: &str, required: bool) -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            field: { "type": "string", "description": description }
        },
        "required": if required { serde_json::json!([field]) } else { serde_json::json!([]) }
    })
}

fn privacy_details_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "scanId": { "type": "string", "description": "隐私扫描 id（privacy_scan 页面 session.extra.privacyScanId）" },
            "token": { "type": "string", "description": "隐私项条目上的 token" },
            "offset": { "type": "integer", "description": "起始位置，默认 0" },
            "limit": { "type": "integer", "description": "每页条数，默认 50，上限 200" }
        },
        "required": ["scanId", "token"]
    })
}

fn apps_uninstall_plan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "applicationIds": {
                "type": "array",
                "items": { "type": "string" },
                "description": "要卸载的 applicationId 列表（取自 apps_uninstall_scan 页面）"
            }
        },
        "required": ["applicationIds"]
    })
}

fn export_plan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "pageId": { "type": "string", "description": "要导出的结果页 id" },
            "format": { "type": "string", "enum": ["csv", "html"], "description": "导出格式，默认 csv" }
        },
        "required": ["pageId"]
    })
}

fn leftovers_scan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "probe": {
                "type": "boolean",
                "description": "是否真扫一次磁盘（默认 false）。Windows 上 Core 要跑约 40 秒才返回 supported=false，默认直接给能力报告"
            }
        }
    })
}

fn explorer_scan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "includeTaskbar": { "type": "boolean", "description": "是否一并显示任务栏相关项（默认 false）" }
        }
    })
}

fn duplicates_scan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "paths": { "type": "array", "items": { "type": "string" }, "description": "扫描位置；省略则用 USERPROFILE" },
            "minimumBytes": { "type": "integer", "description": "参与比较的最小文件大小，默认 1024 字节" },
            "excludePaths": { "type": "array", "items": { "type": "string" }, "description": "额外排除路径" }
        }
    })
}

fn duplicates_page_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "scanId": { "type": "integer", "description": "duplicates_scan 返回的 scanId（单槽，新扫描会顶掉）" },
            "offset": { "type": "integer", "description": "从第几组开始" },
            "limit": { "type": "integer", "description": "本页组数（1-100，默认 40）" }
        },
        "required": ["scanId"]
    })
}

fn privacy_scan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "timeRange": { "type": "string", "enum": ["lastHour", "today", "lastSevenDays", "allTime"], "description": "统计时间范围，默认 allTime" }
        }
    })
}

fn privacy_plan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "scanId": { "type": "string", "description": "privacy_scan 页面的 session.extra.privacyScanId" },
            "tokens": { "type": "array", "items": { "type": "string" }, "description": "要清除的痕迹 token 列表" }
        },
        "required": ["scanId", "tokens"]
    })
}

fn settings_plan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "scanId": { "type": "string", "description": "settings_scan 页面的 session.extra.settingsScanId" },
            "settingIds": { "type": "array", "items": { "type": "string" }, "description": "要变更的 settingId 列表" },
            "target": { "type": "string", "enum": ["optimized", "default"], "description": "optimized=应用优化（默认），default=还原为默认值" }
        },
        "required": ["scanId", "settingIds"]
    })
}

fn startup_plan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "scanId": { "type": "string", "description": "startup_scan 页面的 session.startupScanId（形如 startup-<ms>-<rev>）" },
            "itemIds": { "type": "array", "items": { "type": "string" }, "description": "要变更的条目 id（最多 256）" },
            "desiredState": { "type": "string", "enum": ["enabled", "disabled", "removed"], "description": "目标状态" }
        },
        "required": ["scanId", "itemIds", "desiredState"]
    })
}

fn apps_inspect_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "applicationId": { "type": "string", "description": "应用 id（列表条目 id 去掉 app: 前缀，形如 application-<24 hex>）" }
        },
        "required": ["applicationId"]
    })
}

fn analysis_scan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "分析根目录（必填）。省略不得默认扫全盘 —— 那会跑几分钟并让 MCP 客户端超时" },
            "refresh": { "type": "boolean", "description": "是否丢弃缓存重新扫描（默认 false）" },
            "scanMode": { "type": "string", "enum": ["standard", "fast"], "description": "standard=逻辑大小，fast=已分配大小" },
            "excludePaths": { "type": "array", "items": { "type": "string" }, "description": "额外排除路径" }
        },
        "required": ["path"]
    })
}

fn analysis_children_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "要下钻的子目录（取上一页某个目录条目的 path）" },
            "scanMode": { "type": "string", "enum": ["standard", "fast"] }
        },
        "required": ["path"]
    })
}

fn analysis_remainder_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "scanId": { "type": "integer", "description": "页面 session.scanId" },
            "parentPath": { "type": "string", "description": "父目录" },
            "visiblePaths": { "type": "array", "items": { "type": "string" }, "description": "已经显示过的路径（最多 500）" },
            "offset": { "type": "integer", "description": "从第几条开始" },
            "snapshotId": { "type": "integer", "description": "翻页时回传上一页的 snapshotId" }
        },
        "required": ["scanId", "parentPath"]
    })
}

fn large_files_scan_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "roots": {
                "type": "array",
                "items": { "type": "string" },
                "description": "扫描根目录；省略则用 USERPROFILE（找不到时退化为 C:\\）"
            },
            "minimumBytes": {
                "type": "integer",
                "description": "阈值（字节）。默认 100 MiB；低于 50 MiB 会被 Core 抬到候选下限"
            },
            "excludePaths": {
                "type": "array",
                "items": { "type": "string" },
                "description": "额外排除的路径"
            }
        }
    })
}

fn large_files_filter_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "scanId": { "type": "integer", "description": "上一次 large_files_scan 返回的 scanId" },
            "minimumBytes": { "type": "integer", "description": "新阈值（字节）" }
        },
        "required": ["scanId"]
    })
}

fn page_get_input() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "pageId": { "type": "string", "description": "page_list 返回的结果页 id" }
        },
        "required": ["pageId"]
    })
}

static TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "volumes_list",
        domain: "volumes",
        description: "列出本机磁盘卷（容量/可用空间），生成只读结果页。",
        input: no_input,
        destructive: false,
        page_tool: "",
handler: volumes::list,
    },
    ToolSpec {
        name: "volumes_system",
        domain: "volumes",
        description: "只看系统盘的空间占用，生成只读结果页。",
        input: no_input,
        destructive: false,
        page_tool: "",
handler: volumes::system,
    },
    ToolSpec {
        name: "cleanup_scan",
        domain: "cleanup",
        description: "扫描可清理的缓存/日志/构建产物，生成审批页；清理必须由人在页面上勾选并确认。",
        input: cleanup_scan_input,
        destructive: false,
        page_tool: "",
handler: cleanup::scan,
    },
    ToolSpec {
        name: "privacy_details",
        domain: "privacy",
        description: "查看某个隐私项的具体条目（只读、翻页）。清除前先看清是什么。",
        input: privacy_details_input,
        destructive: false,
        page_tool: "",
        handler: privacy::details,
    },
    ToolSpec {
        name: "page_close",
        domain: "session",
        description: "关闭一个页面、回收槽位（页面是最多 64 个的内存缓存）。不影响系统。",
        input: || store_scalar_input("pageId", "要关闭的页面 id", true),
        destructive: false,
        page_tool: "",
        handler: session::page_close,
    },
    ToolSpec {
        name: "apps_uninstall_scan",
        domain: "apps",
        description: "扫描可卸载应用（含运行状态、受阻原因）。只读；单槽会话，新扫描顶掉旧的。",
        input: no_input,
        destructive: false,
        page_tool: "",
        handler: apps_uninstall::scan,
    },
    ToolSpec {
        name: "apps_uninstall_plan",
        domain: "apps",
        description: "为选中的应用准备卸载计划（不可逆，L9）；执行前由人在计划页确认。",
        input: apps_uninstall_plan_input,
        destructive: false,
        page_tool: "",
        handler: apps_uninstall::plan,
    },
    ToolSpec {
        name: "export_plan",
        domain: "export",
        description: "把某个结果页导出为 CSV/HTML：先生成确认页，用户确认后才写文件。只读。",
        input: export_plan_input,
        destructive: false,
        page_tool: "",
        handler: export::plan,
    },
    ToolSpec {
        name: "explorer_scan",
        domain: "explorer",
        description: "外观与资源管理器相关设置（右键菜单/文件扩展名/隐藏文件/紧凑模式等）的视图。只读。",
        input: explorer_scan_input,
        destructive: false,
        page_tool: "",
        handler: explorer::scan,
    },
    ToolSpec {
        name: "leftovers_scan",
        domain: "leftovers",
        description: "应用残留扫描。Windows 上默认即时返回能力说明（不扫描磁盘）；probe=true 会真扫一次（约 40 秒）。",
        input: leftovers_scan_input,
        destructive: false,
        page_tool: "",
        handler: leftovers::scan,
    },
    ToolSpec {
        name: "duplicates_scan",
        domain: "duplicates",
        description: "查找内容完全相同的重复文件/目录组（单槽会话，首屏最多 40 组）。服务端会为每组锁定一份保留项。只读。",
        input: duplicates_scan_input,
        destructive: false,
        page_tool: "",
        handler: duplicates::scan,
    },
    ToolSpec {
        name: "duplicates_page",
        domain: "duplicates",
        description: "翻页查看重复组（首屏之后的组）。会话是单槽的：重新扫描会让旧 scanId 立即失效。",
        input: duplicates_page_input,
        destructive: false,
        page_tool: "",
        handler: duplicates::page,
    },
    ToolSpec {
        name: "privacy_scan",
        domain: "privacy",
        description: "扫描隐私痕迹（浏览器活动/账号状态/应用活动/系统活动），只读。清除需先出计划再由人确认。",
        input: privacy_scan_input,
        destructive: false,
        page_tool: "",
        handler: privacy::scan,
    },
    ToolSpec {
        name: "privacy_plan",
        domain: "privacy",
        description: "为选中的痕迹生成清除计划（5 分钟有效、一次性）；需要关浏览器时会标出并单列一步。",
        input: privacy_plan_input,
        destructive: false,
        page_tool: "",
        handler: privacy::plan,
    },
    ToolSpec {
        name: "maintenance_scan",
        domain: "maintenance",
        description: "扫描系统维护任务（网络/搜索界面/系统修复），按分类分组。只读。",
        input: no_input,
        destructive: false,
        page_tool: "",
        handler: maintenance::scan,
    },
    ToolSpec {
        name: "maintenance_status",
        domain: "maintenance",
        description: "查看正在运行/已结束的维护任务（长任务可在此取消）。只读。",
        input: no_input,
        destructive: false,
        page_tool: "",
        handler: maintenance::status,
    },
    ToolSpec {
        name: "settings_scan",
        domain: "settings",
        description: "扫描系统优化项（性能/效率/隐私/存储/游戏/外观），按分类分组。只读。",
        input: no_input,
        destructive: false,
        page_tool: "",
        handler: settings::scan,
    },
    ToolSpec {
        name: "settings_plan",
        domain: "settings",
        description: "为选中的设置项生成变更计划（5 分钟有效、一次性），由人在计划页确认后执行。",
        input: settings_plan_input,
        destructive: false,
        page_tool: "",
        handler: settings::plan,
    },
    ToolSpec {
        name: "startup_scan",
        domain: "startup",
        description: "扫描开机自启项（注册表/启动文件夹/计划任务/服务等），按来源分组。只读。",
        input: no_input,
        destructive: false,
        page_tool: "",
        handler: startup::scan,
    },
    ToolSpec {
        name: "startup_plan",
        domain: "startup",
        description: "为选中的启动项生成变更计划（5 分钟有效、一次性）。计划页面上由人确认后才会执行。",
        input: startup_plan_input,
        destructive: false,
        page_tool: "",
        handler: startup::plan,
    },
    ToolSpec {
        name: "apps_scan",
        domain: "apps",
        description: "列出已安装应用（按能力分组），已卸载程序的残留登记项可直接在页面上清理。只读。",
        input: no_input,
        destructive: false,
        page_tool: "",
        handler: apps::scan,
    },
    ToolSpec {
        name: "apps_inspect",
        domain: "apps",
        description: "查看某个应用由哪些组件组成（必需/可重建/用户数据），只读，不产生任何改动。",
        input: apps_inspect_input,
        destructive: false,
        page_tool: "",
        handler: apps::inspect,
    },
    ToolSpec {
        name: "analysis_scan",
        domain: "analysis",
        description: "分析一个目录的空间占用（按占比分档），可下钻。生成审批页；删除必须由人确认。",
        input: analysis_scan_input,
        destructive: false,
        page_tool: "",
        handler: analysis::scan,
    },
    ToolSpec {
        name: "analysis_children",
        domain: "analysis",
        description: "把某个子目录作为新根重新分析（Core 无「列子项」API）。会返回新的 scanId。",
        input: analysis_children_input,
        destructive: false,
        page_tool: "",
        handler: analysis::children,
    },
    ToolSpec {
        name: "analysis_remainder",
        domain: "analysis",
        description: "翻页查看被截断的其余子项（Core 单页最多 500 条，快照只保留 2 份）。",
        input: analysis_remainder_input,
        destructive: false,
        page_tool: "",
        handler: analysis::remainder,
    },
    ToolSpec {
        name: "large_files_scan",
        domain: "large_files",
        description: "找出超过阈值的大文件（默认 100 MiB），按大小分档生成审批页；删除必须由人在页面上确认。",
        input: large_files_scan_input,
        destructive: false,
        page_tool: "",
        handler: large_files::scan,
    },
    ToolSpec {
        name: "large_files_filter",
        domain: "large_files",
        description: "在上一次大文件扫描的会话上换阈值（不重扫）。会返回新的 scanId，后续删除必须用新 id。",
        input: large_files_filter_input,
        destructive: false,
        page_tool: "",
        handler: large_files::filter,
    },
    ToolSpec {
        name: "conformance_run",
        domain: "conformance",
        description: "运行契约自检（12 项）：工具命名/注解、动作元数据、级别矩阵、风控词表、自保护等。只读。",
        input: no_input,
        destructive: false,
        page_tool: "",
        handler: conformance::run,
    },
    ToolSpec {
        name: "history_list",
        domain: "history",
        description: "列出本产品记录的操作历史（只读）。",
        input: no_input,
        destructive: false,
        page_tool: "",
handler: history::list,
    },
    ToolSpec {
        name: "session_status",
        domain: "session",
        description: "报告运行时状态：数据目录、页面服务、已实现工具与未实现能力（只读）。",
        input: no_input,
        destructive: false,
        page_tool: "",
handler: session::session_status,
    },
    ToolSpec {
        name: "page_list",
        domain: "session",
        description: "列出本进程内的结果页（只读）。",
        input: no_input,
        destructive: false,
        page_tool: "",
handler: session::page_list,
    },
    ToolSpec {
        name: "page_get",
        domain: "session",
        description: "按 pageId 读取一个结果页的完整 JSON（只读）。",
        input: page_get_input,
        destructive: false,
        page_tool: "",
handler: session::page_get,
    },
    ToolSpec {
        name: "browser_homepage_scan",
        domain: "browser",
        description: "读取各浏览器（Chrome / Edge / Brave / Vivaldi / Opera / Firefox）的默认首页配置。只读。",
        input: no_input,
        destructive: false,
        page_tool: "",
        handler: browser_homepage::scan,
    },
    ToolSpec {
        name: "browser_homepage_uia",
        domain: "browser",
        description: "设置浏览器启动页：通过 UI Automation 模拟用户在设置页上点击和输入，\
                      让浏览器自己写入（绕开 HMAC / enclave 保护）。会关闭并重启目标浏览器。\
                      Edge 可全自动，Chrome 只能把设置页打开（其 WebUI 不暴露 UI Automation）。",
        input: browser_homepage_uia::input_spec,
        destructive: false,
        page_tool: "",
        handler: browser_homepage_uia::set,
    },
];

pub fn tools() -> &'static [ToolSpec] {
    TOOLS
}

pub fn find(name: &str) -> Option<&'static ToolSpec> {
    TOOLS.iter().find(|spec| spec.name == name)
}

/// Protocol-layer gate.
///
/// The single choke point between "an agent asked for something" and "the system
/// changes". A destructive tool call with `dryRun:false` is refused here — the
/// only way to execute is the result page (or the CLI `apply`, which goes through
/// the same approval gate).
///
/// Modelled on the reference product's `registry.call` gate: one place, so no
/// domain can forget it.
pub fn gate(spec: &ToolSpec, args: &Value) -> WsysResult<()> {
    if !spec.destructive {
        return Ok(());
    }
    let dry_run = args
        .get("dryRun")
        .or_else(|| args.get("dry_run"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    if dry_run {
        return Ok(());
    }
    let page_hint = if spec.page_tool.is_empty() {
        format!("先调用 {} 的扫描工具获取结果页，把 pageUrl 交给用户", spec.domain)
    } else {
        format!(
            "调用 {} 获取结果页，把 pageUrl 交给用户；用户在页面上勾选、审批并点击执行",
            spec.page_tool
        )
    };
    Err(WsysError::need_ui_confirm(spec.page_tool_or_self(), "destructive", &page_hint))
}

impl ToolSpec {
    /// The tool an agent should call instead — the page producer.
    fn page_tool_or_self(&self) -> &'static str {
        if self.page_tool.is_empty() {
            self.name
        } else {
            self.page_tool
        }
    }
}

/// Run one tool. Returns the produced page **without** publishing it.
pub fn dispatch(name: &str, args: &Value) -> WsysResult<Page> {
    let spec = find(name).ok_or_else(|| {
        WsysError::capability(format!("工具 {name} 不在当前构建的工具集中"))
    })?;
    gate(spec, args)?;
    let page = (spec.handler)(args)?;
    if page.domain != spec.domain {
        log::warn!("工具 {} 返回的域 {} 与登记不一致", name, page.domain);
    }
    Ok(page)
}

/// Contract-defined tools that this build does not implement yet, with the
/// reason. Surfaced by `session_status` so the gap is visible instead of silent.
pub fn planned_tools() -> &'static [(&'static str, &'static str)] {
    &[
        ("cleanup_rules", "规则目录浏览（需先抽出 rule catalog 只读视图）"),
        ("cleanup_plan", "清理计划（Core 的 CleanupPlanService 尚未接入命令层）"),
        ("cleanup_status", "扫描会话状态"),
        ("maintenance_job", "维护任务状态轮询"),
        ("explorer_status", "资源管理器右键菜单集成状态"),
    ]
}

pub fn tool_list_json() -> Value {
    let list: Vec<Value> = TOOLS
        .iter()
        .map(|spec| {
            serde_json::json!({
                "name": spec.name,
                "description": spec.description,
                "inputSchema": (spec.input)(),
                "annotations": { "readOnlyHint": true, "destructiveHint": false },
                "_meta": {
                    "domain": spec.domain,
                    "risk": "L0",
                    "riskCn": "只读",
                    "requiresConfirm": false,
                    "producesPage": true,
                }
            })
        })
        .collect();
    Value::Array(list)
}