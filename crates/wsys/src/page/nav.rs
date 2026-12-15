//! Navigation actions: page → page transitions that **must never execute anything**.
//!
//! `inspect` is the first of these. It exists because the biggest gap in a
//! size-oriented page is that it says "this folder is 12 GB" and cannot say what is
//! inside. Clicking it re-analyses the target as a new root and shows the result —
//! read-only, no approval, no job, no ticket.
//!
//! Design decision (deliberate, and enforced by tests):
//! * navigation actions live **outside** `actions::catalog`, so `/api/execute` can
//!   never run them;
//! * they are still declared in `/api/actions` under `nav`, so the renderer knows
//!   the label and does not fall into its "unregistered action → disabled" branch;
//! * `POST /api/inspect` revalidates that the target is a real directory before
//!   handing the path to Core.

use serde_json::Value;

use crate::error::{WsysError, WsysResult};
use crate::page::model::{Item, Page};

/// Drill into a directory (re-analyse as a new root).
pub const INSPECT: &str = "inspect";

/// 查看：按目标类型分派 —— 目录用资源管理器打开、可读文件用默认应用打开、
/// 其它目标给属性页。**只读**，不进审批、不进执行流。
pub const VIEW: &str = "view";

/// 打开：目录 → 资源管理器，文件 → 默认程序。
///
/// 这两个和 view 一样是**只读**的：它们不修改任何东西。
/// 早先它们挂在 CATALOG 里当普通动作，结果前端点「打开」会先弹一张审批窗
/// （用户以为出错了），实际只是把一个目录开出来。
pub const OPEN_PATH: &str = "open_path";
/// 定位：在资源管理器里选中该文件（不打开它）。
pub const REVEAL_PATH: &str = "reveal_path";

/// Every navigation action. Kept tiny on purpose: each entry here is a promise that
/// the action cannot change the system.
pub fn all() -> &'static [&'static str] {
    &[INSPECT, VIEW, OPEN_PATH, REVEAL_PATH]
}

pub fn is_nav(action_id: &str) -> bool {
    all().contains(&action_id)
}

/// Declared to the page renderer so it can draw these as links, not as approval
/// buttons.
pub fn catalog_json() -> Value {
    let items: Vec<Value> = all()
        .iter()
        .map(|id| {
            serde_json::json!({
                "actionId": id,
                "label": match *id {
                    // 「下钻」这个词太抽象：它是把该目录**当成新根重新统计**，
                    // 用来找出这个目录里谁最占地方。名字直接说清楚用途。
                    INSPECT => "看内部占用",
                    VIEW => "查看",
                    // CL-058 把这两个从 actions::catalog 挪进 NAV 时，漏了这里的映射，
                    // 于是 /api/actions 把它们报成 label="open_path"（英文 id）、
                    // impact 还套用了 INSPECT 的说明。补上。
                    OPEN_PATH => "打开",
                    REVEAL_PATH => "定位",
                    other => other,
                },
                "level": "L0",
                "levelName": "只读",
                "impact": match *id {
                    VIEW => "查看：目录用资源管理器打开、文件用默认应用打开、其它给属性页。不修改任何文件",
                    OPEN_PATH => "在文件管理器中打开该位置（目录），或用默认应用打开该文件。不修改任何内容",
                    REVEAL_PATH => "在文件管理器中定位并选中该位置。不修改任何内容",
                    _ => "看内部占用：把这个目录当成新的分析根，列出它里面各子目录/文件占了多少，生成一张新页面。只读，不改任何文件",
                },
                "needsAdmin": false,
                "irreversible": false,
                "backup": false,
                "parallelGroup": "readonly",
                "channel": "inspect",
            })
        })
        .collect();
    Value::Array(items)
}

/// Build the drill-down page for one item of `page`.
///
/// Stateless by design: the new page becomes the current page, and the caller can go
/// back with the browser. Nothing about the parent page is mutated (its approval
/// tickets stay valid for its own actions).
/// 解析并校验下钻目标，**不接触文件系统**。
///
/// 拆出来是为了让守卫逻辑可以脱离 Core 环境被单测覆盖：真正需要磁盘的部分只有
/// 最后那一次 `analysis::children`。
pub fn inspect_target(page: &Page, item_id: &str) -> WsysResult<String> {
    let item = page
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .find(|item| item.id == item_id)
        .ok_or_else(|| WsysError::invalid(format!("页面里没有条目 {item_id}")))?;

    // The target must come from the page's own recorded path — never from the
    // caller — so a crafted request cannot point the analyser anywhere else.
    let path = item
        .path
        .clone()
        .or_else(|| {
            item.meta
                .get("path")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        })
        .ok_or_else(|| WsysError::invalid("该条目没有路径，无法查看内容"))?;

    // 只读条目（本产品自身路径、无法测量等）不给下钻：它们的路径对分析没有意义。
    if let Some(reason) = &item.readonly_reason {
        return Err(WsysError::invalid(reason.clone()));
    }

    Ok(path)
}

/// 下钻：解析目标 → 交给 Core 重新分析该目录 → 新页面。
///
/// 目标路径一律取自页面自身记录的 `path`，**从不取自调用方**，所以伪造请求无法把
/// 分析器指向别处。
pub fn inspect(page: &Page, item_id: &str) -> WsysResult<Page> {
    let path = inspect_target(page, item_id)?;
    // Reuse the analysis drill-down: Core's only way to list a subtree is to treat
    // it as a new root, so this is exactly `analysis_children` with that path.
    crate::domains::analysis::children(&serde_json::json!({ "path": path }))
}

/// 「打开」/「定位」：纯只读，直接调系统程序，不进审批也不建页面。
///
/// 这两个动作原本在 CATALOG 里当普通动作，前端点一下会先弹审批窗 ——
/// 用户看到一个"执行审批"以为出错了，其实只是要把一个目录开出来。
pub fn open_or_reveal(page: &Page, item_id: &str, reveal: bool) -> WsysResult<ViewOutcome> {
    let item = page
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .find(|item| item.id == item_id)
        .ok_or_else(|| WsysError::invalid(format!("页面里没有条目 {item_id}")))?;

    let path = item
        .path
        .clone()
        .or_else(|| {
            item.meta
                .get("path")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        })
        .ok_or_else(|| WsysError::invalid("该条目没有路径，无法打开"))?;

    if reveal {
        crate::page::shell::open_in_explorer(&path, true, Some(&item.name))?;
        return Ok(ViewOutcome::Opened {
            target: "explorer",
            message: "已在文件资源管理器中定位".to_string(),
            path,
        });
    }

    let probe = std::path::Path::new(&path);
    if !probe.exists() {
        return Err(WsysError::invalid(format!("路径不存在：{path}")));
    }
    if probe.is_dir() {
        crate::page::shell::open_in_explorer(&path, false, Some(&item.name))?;
        Ok(ViewOutcome::Opened {
            target: "explorer",
            message: "已在文件资源管理器中打开".to_string(),
            path,
        })
    } else {
        crate::page::shell::open_with_default(&path, Some(&item.name))?;
        Ok(ViewOutcome::Opened {
            target: "default-app",
            message: "已用默认应用打开".to_string(),
            path,
        })
    }
}

/// Reject a navigation action that arrived on the execution channel.
///
/// Returns `Ok(())` for ordinary actions so callers keep one call site.
pub fn reject_on_execute_channel(action_id: &str) -> WsysResult<()> {
    if is_nav(action_id) {
        let mut error = WsysError::new(
            crate::error::ErrorCode::InvalidInput,
            format!("{action_id} 是导航动作（只读），不走执行通道"),
        );
        error.how_to = Some("POST /api/inspect {\"pageId\":\"...\",\"itemId\":\"...\"}".to_string());
        return Err(error);
    }
    Ok(())
}
/// 仅用于契约测试：构造一个带路径的最小页面。
#[doc(hidden)]
pub fn nav_probe_page() -> Page {
    use crate::page::model::{PageBuilder, PageKind, Section};
    PageBuilder::new("probe", "nav_probe", PageKind::Detail, "导航探针")
        .section(Section::new("s", "s", crate::page::model::Tier::Blue).item(
            Item::new("probe:1", "探针条目").path("C:\\Windows".to_string()),
        ))
        .build()
        .expect("probe page")
}
// ── 查看（view）────────────────────────────────────────────────────────────

/// 「查看」的执行结果。
///
/// 目录/文件分支**不产出页面**——它们直接唤起系统程序，然后告诉前端"已打开"；
/// 其它目标产出属性数据，由前端弹 dialog 显示。
/// 这样「查看」不会把用户带到另一张结果页（那是「分析此目录」的职责）。
#[derive(Debug, Clone)]
pub enum ViewOutcome {
    /// 已唤起系统程序（资源管理器 / 默认应用）。
    Opened {
        /// `explorer` | `default-app`
        target: &'static str,
        message: String,
        path: String,
    },
    /// 属性：交给前端在 dialog 里呈现。
    Props {
        name: String,
        path: String,
        /// (标签, 值, tone) —— tone 为 `warn` 时前端用警示色。
        props: Vec<(String, String, Option<&'static str>)>,
    },
    /// 重复文件组：前端要弹一张「所有副本」的清单，
    /// 每行可勾选、可单独删除，头部有全选与「删除所选」。
    ///
    /// 这不是属性表能表达的东西（有层级、有可选项、有逐行动作），
    /// 所以单独一种 outcome。
    Duplicates {
        group_id: String,
        name: String,
        copies: usize,
        per_file_bytes: u64,
        reclaimable_bytes: u64,
        /// 当前锁定的保留项路径（Core 的 keep 策略选出）。
        keep_path: String,
        /// 结构性命中的提示（如 scoop shims、node_modules）。
        warning: Option<String>,
        warning_level: Option<String>,
        entries: Vec<DuplicateEntryView>,
    },
    /// 应用详情：名称、版本、安装路径、数据路径、注册表键，每条路径都能就地打开。
    ///
    /// 这不是普通属性表能表达的 —— 每行需要一个「打开」按钮，且打开方式不同
    /// （目录 → 资源管理器 / 注册表 → regedit 定位 / 文件 → 默认程序）。
    App {
        name: String,
        version: Option<String>,
        publisher: Option<String>,
        installer: Option<String>,
        capability: Option<String>,
        record_state: Option<String>,
        /// 残留登记时才有的注册表键名（用于区分新旧同名应用）。
        registration_key: Option<String>,
        /// (标签, 路径, 打开方式, 说明)
        paths: Vec<AppPathView>,
        /// 各组件（占用明细）
        components: Vec<AppComponentView>,
    },
}


#[derive(Debug, Clone)]
pub struct AppPathView {
    /// 「安装路径」/「数据路径」/「注册表」
    pub label: String,
    pub path: String,
    /// `explorer` | `file` | `registry`
    pub open_kind: &'static str,
    pub note: Option<String>,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct AppComponentView {
    pub label: String,
    pub path: Option<String>,
    pub bytes: u64,
    pub default_selected: bool,
}

/// 弹窗里的一行副本。
#[derive(Debug, Clone)]
pub struct DuplicateEntryView {
    /// 在 `meta.entries` 里的下标 —— 前端拼 `@sel=` 时用它。
    pub index: usize,
    pub path: String,
    pub bytes: u64,
    pub modified_at_ms: Option<u64>,
    /// 保留项 / 受保护 / 副本
    pub role: String,
    pub selectable: bool,
    /// Core 认定的保留项（用户可以改标记，改完以用户为准）。
    pub is_keep: bool,
    /// Core 的硬保护（系统文件等）：前端不允许把它切换成「重复项」，
    /// 因为即使标了也删不掉，只会让用户以为可以。
    pub protected: bool,
}

/// 从条目的 `meta.appDetail` 还原出应用详情。
fn view_outcome_for_app(name: &str, detail: &Value) -> ViewOutcome {
    let s = |key: &str| detail.get(key).and_then(|v| v.as_str()).map(str::to_string);
    let paths: Vec<AppPathView> = detail
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|entry| {
                    let path = entry.get("path").and_then(|v| v.as_str())?;
                    if path.is_empty() {
                        return None;
                    }
                    Some(AppPathView {
                        label: entry
                            .get("label")
                            .and_then(|v| v.as_str())
                            .unwrap_or("路径")
                            .to_string(),
                        path: path.to_string(),
                        open_kind: match entry.get("openKind").and_then(|v| v.as_str()) {
                            Some("registry") => "registry",
                            Some("file") => "file",
                            _ => "explorer",
                        },
                        note: entry.get("note").and_then(|v| v.as_str()).map(str::to_string),
                        bytes: entry.get("bytes").and_then(|v| v.as_u64()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let components = detail
        .get("components")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .map(|entry| AppComponentView {
                    label: entry
                        .get("label")
                        .and_then(|v| v.as_str())
                        .unwrap_or("组件")
                        .to_string(),
                    path: entry.get("path").and_then(|v| v.as_str()).map(str::to_string),
                    bytes: entry.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                    default_selected: entry
                        .get("defaultSelected")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    // 注册表键在 Core 里是 `machine:WeChat` 这种标识，直接展示用户看不懂也复制不走。
    // 这里解析成真实路径（只解析这一个，不是批量，成本可接受）。
    let registration_key = s("registrationKey").map(|key| {
        crate::page::shell::resolve_uninstall_key(&key).unwrap_or(key)
    });
    // 路径列表里那条「注册表键」也要换成解析结果，否则弹窗上两处显示不一致。
    let mut paths = paths;
    if let Some(resolved) = &registration_key {
        for entry in &mut paths {
            if entry.open_kind == "registry" {
                entry.path = resolved.clone();
            }
        }
    }

    ViewOutcome::App {
        name: name.to_string(),
        version: s("version"),
        publisher: s("publisher"),
        installer: s("installer"),
        capability: s("capability"),
        record_state: s("recordState"),
        registration_key,
        paths,
        components,
    }
}

/// 「查看」的目标分派结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    /// 目录 → 用资源管理器打开
    Directory,
    /// 可读文件 → 用默认应用打开
    File,
    /// 其它（无路径 / 无权限 / 不可读）→ 只给属性
    Props,
}

/// 判定某个路径该怎么"查看"。
///
/// 判据刻意保守：**只做只读探测**（`metadata`），不读文件内容、不启动进程。
/// 读不到（权限/不存在）就退化成属性页，绝不因为"打不开"而报错。
pub fn classify_view_path(path: &str) -> ViewKind {
    if path.trim().is_empty() {
        return ViewKind::Props;
    }
    // Windows shell 命名空间（`shell:RecycleBinFolder`、`::{GUID}`）不是文件系统路径，
    // `metadata` 必然失败，但它们确实是"目录"——交给资源管理器打开。
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("shell:") || path.starts_with("::{") {
        return ViewKind::Directory;
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => ViewKind::Directory,
        Ok(meta) if meta.is_file() => {
            // 明显的二进制/大文件不给"用默认应用打开"：打开它们等于启动程序，
            // 那不是"查看"，而是执行。规范里这类只给属性。
            if is_viewable_file(path, meta.len()) {
                ViewKind::File
            } else {
                ViewKind::Props
            }
        }
        _ => ViewKind::Props,
    }
}

/// 可以「用默认应用打开」的文件。
///
/// 规则：常见文档/图片/文本 → 可以；可执行文件与超过 64 MiB 的 → 只给属性。
fn is_viewable_file(path: &str, size: u64) -> bool {
    const MAX_VIEW_BYTES: u64 = 64 * 1024 * 1024;
    if size > MAX_VIEW_BYTES {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    // 会启动程序 / 加载内核模块 / 脚本解释器的，一律不给"打开"
    const DENY: &[&str] = &[
        "exe", "dll", "sys", "msi", "msix", "appx", "bat", "cmd", "ps1", "vbs", "js", "jar",
        "scr", "com", "cpl", "ocx", "drv", "lnk", "reg",
    ];
    if DENY.contains(&ext) {
        return false;
    }
    const ALLOW: &[&str] = &[
        "txt", "md", "log", "ini", "cfg", "conf", "json", "yaml", "yml", "toml", "xml", "csv",
        "tsv", "html", "htm", "css", "png", "jpg", "jpeg", "gif", "bmp", "webp", "svg", "ico",
        "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "rtf",
    ];
    ALLOW.contains(&ext)
}

/// 对条目执行「查看」。
///
/// 三种目标三种落地方式：
/// * 目录 → 资源管理器打开（返回 `Opened`）
/// * 可读文件 → 默认应用打开（返回 `Opened`）
/// * 其它 → 只返回属性数据，由前端弹 dialog（返回 `Props`）
///
/// **不产出新页面**：跳页是「分析此目录」的职责，两个按钮不能都跳页，
/// 否则用户分不清"我是在看内容还是在做分析"。
pub fn view(page: &Page, item_id: &str) -> WsysResult<ViewOutcome> {
    // 详情弹窗里的「打开」按钮：路径不在页面条目里，直接按前缀分派。
    // 不这样的话，用户点了没有任何反应 —— 那些路径只是文本。
    if let Some(path) = item_id.strip_prefix("registry:") {
        crate::page::shell::open_registry(path)?;
        return Ok(ViewOutcome::Opened {
            target: "registry",
            message: "已打开注册表编辑器，键路径已复制到剪贴板（Ctrl+V 可直接定位）".to_string(),
            path: path.to_string(),
        });
    }
    if let Some(path) = item_id.strip_prefix("openpath:") {
        let is_dir = std::path::Path::new(path).is_dir();
        if is_dir {
            crate::page::shell::open_in_explorer(path, false, None)?;
            return Ok(ViewOutcome::Opened {
                target: "explorer",
                message: "已在文件资源管理器中打开".to_string(),
                path: path.to_string(),
            });
        }
        if std::path::Path::new(path).exists() {
            crate::page::shell::open_with_default(path, None)?;
            return Ok(ViewOutcome::Opened {
                target: "default-app",
                message: "已用默认应用打开".to_string(),
                path: path.to_string(),
            });
        }
        return Err(WsysError::invalid(format!("路径不存在：{path}")));
    }

    let item = page
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .find(|item| item.id == item_id)
        .ok_or_else(|| WsysError::invalid(format!("页面里没有条目 {item_id}")))?;

    // 「查看」用的路径优先级：meta.viewPath（域里为虚拟项显式指定的落点，
    // 如回收站 → `shell:RecycleBinFolder`）> item.path > meta.path。
    let path = item
        .meta
        .get("viewPath")
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .or_else(|| item.path.clone())
        .or_else(|| {
            item.meta
                .get("path")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default();

    // 应用条目：弹「应用详情」（安装路径/数据路径/注册表键，每行带打开按钮）。
    // 优先于文件/目录分支 —— 应用常常同时有 exe 路径和目录路径，
    // 直接打开 exe 或目录都不如给一张完整清单有用。
    if item.id.starts_with("app:") {
        if let Some(detail) = item.meta.get("appDetail") {
            return Ok(view_outcome_for_app(&item.name, detail));
        }
    }

    // 重复文件组优先：它的 meta 里有 entries，弹窗要看的是「所有副本」，
    // 而不是打开其中某一个副本所在目录（那反而看不出全貌）。
    if let Some(entries) = item.meta.get("entries").and_then(|v| v.as_array()) {
        if !entries.is_empty() {
            let keep_path = item
                .meta
                .get("keepPath")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let entries: Vec<DuplicateEntryView> = entries
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    let role = entry
                        .get("role")
                        .and_then(|v| v.as_str())
                        .unwrap_or("副本");
                    DuplicateEntryView {
                        index,
                        path: entry
                            .get("path")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                        bytes: entry.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                        modified_at_ms: entry.get("modifiedAtMs").and_then(|v| v.as_u64()),
                        role: role.to_string(),
                        selectable: entry.get("selectable").and_then(|v| v.as_bool()) == Some(true),
                        is_keep: role == "保留项",
                        protected: role == "受保护",
                    }
                })
                .collect();
            let reclaimable: u64 = entries
                .iter()
                .filter(|e| e.selectable)
                .map(|e| e.bytes)
                .sum();
            let per_file = entries.first().map(|e| e.bytes).unwrap_or(0);
            return Ok(ViewOutcome::Duplicates {
                group_id: item.id.clone(),
                name: item.name.clone(),
                copies: entries.len(),
                per_file_bytes: per_file,
                reclaimable_bytes: reclaimable,
                keep_path,
                warning: item
                    .meta
                    .get("criticalWarning")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                warning_level: item
                    .meta
                    .get("criticalLevel")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                entries,
            });
        }
    }

    match classify_view_path(&path) {
        ViewKind::Directory => {
            crate::page::shell::open_in_explorer(&path, false, Some(&item.name))?;
            Ok(ViewOutcome::Opened {
                target: "explorer",
                message: "已在文件资源管理器中打开".to_string(),
                path,
            })
        }
        ViewKind::File => {
            crate::page::shell::open_with_default(&path, Some(&item.name))?;
            Ok(ViewOutcome::Opened {
                target: "default-app",
                message: "已用默认应用打开".to_string(),
                path,
            })
        }
        ViewKind::Props => Ok(ViewOutcome::Props {
            name: item.name.clone(),
            path: path.clone(),
            props: collect_props(item, &path),
        }),
    }
}

/// 收集一个条目的已知属性（只读：只在需要时做一次 `metadata` 探测）。
fn collect_props(
    item: &Item,
    path: &str,
) -> Vec<(String, String, Option<&'static str>)> {
    use crate::page::model::format_bytes;

    let mut props: Vec<(String, String, Option<&'static str>)> = Vec::new();
    props.push(("名称".to_string(), item.name.clone(), None));
    if !path.is_empty() {
        props.push(("位置".to_string(), path.to_string(), None));
    }
    if let Some(size) = item.size {
        props.push(("大小".to_string(), format_bytes(size), None));
    }
    if let Some(files) = item.file_count {
        props.push(("文件数".to_string(), files.to_string(), None));
    }
    if let Some(detail) = &item.detail {
        props.push(("说明".to_string(), detail.clone(), None));
    }

    // 只读探测：存在性与类型。读不到不算错误——如实说明即可。
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => {
            props.push(("类型".to_string(), "目录".to_string(), None));
        }
        Ok(meta) if meta.is_file() => {
            props.push(("类型".to_string(), "文件".to_string(), None));
            if let Ok(modified) = meta.modified() {
                if let Ok(dt) = modified.duration_since(std::time::UNIX_EPOCH) {
                    if let Some(stamp) =
                        chrono::DateTime::from_timestamp_millis(dt.as_millis() as i64)
                    {
                        props.push((
                            "修改时间".to_string(),
                            stamp
                                .with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M")
                                .to_string(),
                            None,
                        ));
                    }
                }
            }
        }
        Ok(_) => {
            props.push(("类型".to_string(), "其它".to_string(), None));
        }
        Err(_) => {
            props.push((
                "类型".to_string(),
                "不存在或无法访问".to_string(),
                Some("warn"),
            ));
        }
    }

    if let Some(reason) = &item.readonly_reason {
        props.push(("只读原因".to_string(), reason.clone(), Some("warn")));
    }
    if let Some(warning) = item.meta.get("criticalWarning").and_then(|v| v.as_str()) {
        props.push(("风险".to_string(), warning.to_string(), Some("warn")));
    }
    props
}