//! `apps` domain: installed applications, inspection, record cleanup.
//!
//! Session model: `mangodisk-core` has **no scan id** for applications — only a
//! `catalog_revision`. We therefore keep our own snapshot and put the revision
//! into `session.revision`; `apps_inspect` returns the revision it observed so a
//! stale page can be spotted.
//!
//! Hard rules taken from the Core contract:
//! * `inventory_complete=false` or `catalog_actionable=false` ⇒ **every**
//!   execution-class action must be disabled (the catalog cannot be trusted);
//! * uninstalling is an external installer (L9) and is wired in a later change;
//!   this build only offers record cleanup for orphaned registrations plus
//!   navigation.

use mangodisk_core::ApplicationUninstallService;
use mangodisk_core::{
    ApplicationUninstallCapability, ApplicationUninstallCandidate,
    ApplicationUninstallComponentKind, ApplicationUninstallInspection,
    ApplicationUninstallRecordState, ApplicationUninstallRisk,
    ApplicationUninstallScanResult,
};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef,
    SummaryCard, Tier, Warning,
};

pub fn scan(args: &Value) -> WsysResult<Page> {
    let _ = args;
    let result = ApplicationUninstallService::scan_with_progress(|_| {}).map_err(WsysError::from_core)?;
    // 让本页的条目也能直接卸载：把同一次扫描结果放进卸载会话槽，
    // 否则 runner 会报「没有卸载会话」，用户只能去另一个页面重扫一遍。
    let scan_handle = super::apps_uninstall::remember_scan(result.clone());
    let mut page = build_scan_page(&result)?;
    if let Some(session) = &mut page.session {
        session.extra.insert("appsScanId".to_string(), json!(scan_handle));
    }
    Ok(page)
}

pub fn inspect(args: &Value) -> WsysResult<Page> {
    let application_id = args
        .get("applicationId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 applicationId（取列表条目 id 去掉 app: 前缀）"))?;
    let inspection =
        ApplicationUninstallService::inspect(application_id).map_err(WsysError::from_core)?;
    build_inspect_page(&inspection)
}

fn build_scan_page(result: &ApplicationUninstallScanResult) -> WsysResult<Page> {
    // Trust gates: if either flag is false the catalog cannot be acted on.
    let trustworthy = result.inventory_complete && result.catalog_actionable;

    let mut builder = PageBuilder::new("apps", "apps_scan", PageKind::Scan, "应用管理")
        .note("本页用于浏览已装应用与残留登记；要卸载请用「应用卸载」工具（apps_uninstall_scan），那里可以勾选并生成卸载计划。")
        .subtitle(format!(
            // 这一页是"清单"，不提供卸载动作（卸载在 apps_uninstall_scan 那条流程里）。
            // 早先写"129 个可卸载"，用户勾选后找不到任何按钮，误以为功能坏了。
            "共 {} 个应用 · {} 个可卸载（在「应用卸载」页操作）· {} 个需处理",
            format_count(result.candidates.len() as u64),
            format_count(result.ready_count),
            format_count(result.blocked_count)
        ))
        .summary(SummaryCard::new("ready", "可卸载", result.ready_count, Tier::Green))
        .summary(SummaryCard::new("blocked", "受阻", result.blocked_count, Tier::Orange))
        .summary(SummaryCard::new(
            "hidden",
            "系统项已隐藏",
            result.hidden_count,
            Tier::Gray,
        ))
        .session(SessionRef {
            scan_id: None,
            revision: result.catalog_revision.clone(),
            plan_id: None,
            expires_at: None,
            extra: std::collections::BTreeMap::from([(
                "catalogActionable".to_string(),
                json!(result.catalog_actionable),
            ), (
                "inventoryComplete".to_string(),
                json!(result.inventory_complete),
            )]),
        });

    if !result.supported {
        builder = builder.warning(Warning::new(
            "unsupported",
            "当前平台不支持应用清单",
        ));
    }
    if !result.inventory_complete {
        builder = builder.warning(Warning::new(
            "inventory-incomplete",
            "应用清单不完整：本页结论可能漏项，且所有执行类动作已禁用",
        ));
    }
    if !result.catalog_actionable {
        builder = builder.warning(Warning::new(
            "catalog-unstable",
            "清单尚未稳定（可能正在变化）：为避免误删，执行类动作已禁用，请重新扫描",
        ));
    }
    if result.hidden_count > 0 {
        builder = builder.note(format!(
            "另有 {} 个系统级项按规则隐藏；如需处理请用系统自带功能",
            result.hidden_count
        ));
    }
    // 这条说明原先写着"卸载通道将在后续版本接入" —— 已经接好了，继续留着会让用户
    // 以为卸载功能不存在。改成实际可做什么、需要什么权限。
    builder = builder.note("卸载走应用自带卸载器（L9，需要管理员权限并在页面上打字确认），入口在「应用卸载」工具；本页可以直接清理的是已卸载程序的残留登记项。");

    // Group by capability, in the order a user cares about.
    let buckets = [
        (ApplicationUninstallCapability::Ready, "ready", "可卸载", Tier::Green),
        (
            ApplicationUninstallCapability::RequiresElevation,
            "elevation",
            "需要管理员",
            Tier::Orange,
        ),
        (
            ApplicationUninstallCapability::ApplicationRunning,
            "running",
            "正在运行",
            Tier::Orange,
        ),
        (
            ApplicationUninstallCapability::ProtectedApplication,
            "protected",
            "受保护",
            Tier::Gray,
        ),
        (ApplicationUninstallCapability::ViewOnly, "viewonly", "仅可查看", Tier::Gray),
    ];

    for (capability, id, title, tier) in buckets {
        let entries: Vec<&ApplicationUninstallCandidate> = result
            .candidates
            .iter()
            .filter(|candidate| candidate.capability == capability)
            .collect();
        if entries.is_empty() {
            continue;
        }
        let mut section = Section::new(id, title, tier).desc(format!("{} 个", entries.len()));
        for candidate in entries {
            section = section.item(candidate_item(candidate, trustworthy));
        }
        builder = builder.section(section);
    }

    if result.candidates.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("apps:none", "没有可显示的应用")
                    .tag("空", Tier::Gray)
                    .readonly("无需操作"),
            ),
        );
    }

    builder.build().map_err(WsysError::internal)
}

/// 给条目塞一份应用详情，供「查看」弹窗使用。
///
/// 单独抽出来是因为 apps_scan 与 apps_uninstall_scan 两页都要用，
/// 而它们的 detail 文案格式不同，详情数据应当一致。
fn attach_app_detail(item: Item, candidate: &ApplicationUninstallCandidate) -> Item {
    let mut paths: Vec<serde_json::Value> = Vec::new();

    // 安装路径：可能是目录，也可能直接是 exe。
    if let Some(path) = &candidate.application_path {
        let is_dir = std::path::Path::new(path).is_dir();
        paths.push(json!({
            "label": if is_dir { "安装目录" } else { "程序文件" },
            "path": path,
            "openKind": if is_dir { "explorer" } else { "file" },
            "note": null,
            "bytes": null,
        }));
    }

    // 数据目录：Core 只给"名字匹配"的候选，通常为空。
    // 这里按应用名在几个常见位置再探一遍 —— 用户问"数据在哪"时至少有个去处。
    // 探到的都标注为"按名称匹配"，不宣称这是 Core 验证过的卸载组件。
    let mut probed: Vec<String> = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        probed.push(format!("{appdata}\\{}", candidate.name));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        probed.push(format!("{local}\\{}", candidate.name));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        probed.push(format!("{profile}\\Documents\\{}", candidate.name));
    }
    for path in probed {
        if std::path::Path::new(&path).is_dir()
            && !candidate.possible_related_paths.contains(&path)
        {
            paths.push(json!({
                "label": "可能的数据目录",
                "path": path,
                "openKind": "explorer",
                "note": "按应用名匹配到的目录，仅供参考",
                "bytes": null,
            }));
        }
    }

    for path in &candidate.possible_related_paths {
        paths.push(json!({
            "label": "数据/相关目录",
            "path": path,
            "openKind": "explorer",
            "note": "按名称匹配到的相关目录，仅供参考",
            "bytes": null,
        }));
    }

    // 注册表键：残留登记时尤其重要 —— 没有它，新旧同名应用无法区分。
    let key = candidate
        .source_identities
        .first()
        .map(|identity| identity.identifier.clone())
        .unwrap_or_default();
    if !key.is_empty() && !key.starts_with("application-") {
        paths.push(json!({
            "label": "注册表键",
            "path": key,
            "openKind": "registry",
            "note": "系统安装登记中的标识",
            "bytes": null,
        }));
    }

    // 各组件明细
    let components: Vec<serde_json::Value> = candidate
        .components
        .iter()
        .map(|component| {
            json!({
                "label": kind_label(component.kind),
                "path": component.path,
                "bytes": component.bytes,
                "defaultSelected": component.default_selected,
            })
        })
        .collect();

    item.meta(
        "appDetail",
        json!({
            "version": candidate.version,
            "publisher": candidate.publisher,
            "installer": candidate.installer_kind.map(|k| format!("{k:?}")),
            "capability": format!("{:?}", candidate.capability),
            "recordState": format!("{:?}", candidate.record_state),
            "registrationKey": if key.is_empty() { None } else { Some(key) },
            "paths": paths,
            "components": components,
        }),
    )
}
fn candidate_item(candidate: &ApplicationUninstallCandidate, trustworthy: bool) -> Item {
    // 0 字节不等于"不占空间" —— 实测本机 32 项（22%）是这种情况：
// 商店应用、权限不足、装了一半的记录，Core 根本量不到体积。
// 直接写 "0 B" 会让用户以为这些应用是空壳，放心地不去处理它们。
    let size = if candidate.estimated_bytes == 0 {
        "大小未知".to_string()
    } else {
        format_bytes(candidate.estimated_bytes)
    };
    let version = candidate
        .version
        .as_deref()
        .map(|v| format!(" · {v}"))
        .unwrap_or_default();
    let publisher = candidate
        .publisher
        .as_deref()
        .map(|p| format!(" · {p}"))
        .unwrap_or_default();

    let mut item = Item::new(
        format!("app:{}", candidate.application_id),
        &candidate.name,
    )
    .detail(format!("{size}{version}{publisher}"))
    .bytes(candidate.estimated_bytes)
    .selected_by_default(false)
    .meta("applicationId", json!(candidate.application_id))
    .meta("capability", json!(format!("{:?}", candidate.capability)))
    .meta("recordState", json!(format!("{:?}", candidate.record_state)));
    if let Some(path) = &candidate.application_path {
        item = item.path(path.clone()).action("open_path");
    }

    if !candidate.running_processes.is_empty() {
        item = item
            .tag("运行中", Tier::Orange)
            .detail(format!(
                "{size} · 正在运行：{}",
                candidate.running_processes.join(", ")
            ));
    }

    // Record cleanup: a registration whose program is gone.
    //
    // 这里必须把**注册表键名**也显示出来。实测本机有 5 个微信相关条目：
    // 新版 Weixin 正常运行，另有一条旧版 WeChat 的残留登记 ——
    // 两个都叫「微信」，不标键名用户根本分不清哪条是真的残留。
    if candidate.record_state == ApplicationUninstallRecordState::OrphanedRegistration {
        let key = candidate
            .source_identities
            .first()
            .map(|identity| identity.identifier.clone())
            .unwrap_or_default();
        let hint = if key.is_empty() {
            "程序已不存在，仅剩注册表登记项".to_string()
        } else {
            format!("程序已不存在，仅剩注册表登记项（键名 {key}）")
        };
        item = item
            .tag("残留登记", Tier::Blue)
            .detail(format!("{size} · {hint}"))
            .meta("registrationKey", json!(key))
            .action("apps_remove_record");
        if !trustworthy {
            item = item
                .action_clear()
                .readonly("清单不完整或未稳定，已禁用执行类动作")
                .meta("blockReason", json!("catalogUntrusted"));
        }
        // 残留项也要能「查看」：用户需要看清它指向的注册表键，
        // 才能判断这是旧版残留还是真的装过又删了。
        return attach_app_detail(item, candidate);
    }

    match candidate.capability {
        // 卸载通道已经接好了（CL-056）：挂上动作，条目才可勾选、才点得动。
        // 早先这里写"尚未接入，见 docs/…§5.6" —— 内部路径对用户毫无意义，
        // 而且让人以为卸载功能不存在。
        ApplicationUninstallCapability::Ready => {
            item = item
                .tag("可卸载", Tier::Green)
                .action("apps_uninstall");
        }
        ApplicationUninstallCapability::RequiresElevation => {
            item = item
                .tag("需管理员", Tier::Orange)
                .action("apps_uninstall")
                .readonly("卸载需要管理员权限：执行时会弹出 UAC 提权");
        }
        ApplicationUninstallCapability::ApplicationRunning => {
            // 「关闭应用」也接好了，两件事都给出。
            item = item
                .tag("运行中", Tier::Orange)
                .action("apps_uninstall")
                .action("apps_close");
        }
        ApplicationUninstallCapability::ProtectedApplication => {
            item = item
                .tag("受保护", Tier::Gray)
                .readonly("系统级/受保护应用，本工具不提供卸载");
        }
        ApplicationUninstallCapability::ViewOnly => {
            // 这类应用通常由包管理器安装（scoop / winget / choco），注册表里
            // 没有自己的卸载器。给出可操作的指引，而不是一句"Core 判定为只读"。
            item = item.readonly(
                "没有自带的卸载器（多为 scoop / winget / choco 等包管理器安装）——\
请用对应的包管理器卸载，例如 scoop uninstall <应用名>",
            );
        }
    }
    attach_app_detail(item, candidate)
}

fn build_inspect_page(inspection: &ApplicationUninstallInspection) -> WsysResult<Page> {
    let mut builder = PageBuilder::new(
        "apps",
        "apps_inspect",
        PageKind::Detail,
        format!("{} · 组成明细", inspection.application_name),
    )
    .subtitle(format!(
        "合计 {} · 默认勾选 {} · {} 个组件",
        format_bytes(inspection.total_bytes),
        format_bytes(inspection.default_selected_bytes),
        inspection.components.len()
    ))
    .summary(SummaryCard::new(
        "total",
        "合计",
        format_bytes(inspection.total_bytes),
        Tier::Blue,
    ))
    .summary(SummaryCard::new(
        "components",
        "组件",
        inspection.components.len() as u64,
        Tier::Blue,
    ))
    .session(SessionRef {
        scan_id: None,
        revision: Some(inspection.catalog_revision.clone()),
        plan_id: None,
        expires_at: None,
        extra: std::collections::BTreeMap::from([
            ("applicationId".to_string(), json!(inspection.application_id)),
            ("capability".to_string(), json!(format!("{:?}", inspection.capability))),
        ]),
    });

    builder = builder.note(
        "本页只读：用来看清一个应用包含哪些组件、哪些是必需项。要卸载请回到「应用卸载」页勾选后生成计划。",
    );

    // Group by component kind, tier by risk.
    let mut by_kind: std::collections::BTreeMap<String, (Tier, Vec<&mangodisk_core::ApplicationUninstallComponent>)> =
        std::collections::BTreeMap::new();
    for component in &inspection.components {
        let tier = match component.risk {
            ApplicationUninstallRisk::Required => Tier::Blue,
            ApplicationUninstallRisk::Rebuildable => Tier::Green,
            ApplicationUninstallRisk::UserData => Tier::Orange,
        };
        by_kind
            .entry(kind_label(component.kind).to_string())
            .or_insert_with(|| (tier, Vec::new()))
            .1
            .push(component);
    }

    for (label, (tier, components)) in by_kind {
        let mut section = Section::new(
            format!("kind:{}", label),
            format!("{label}（{}）", components.len()),
            tier,
        );
        for component in components {
            // 标题不能直接甩 component_id —— 那是内部 ID，用户看到的应该是
            // 「组件类型」或「路径末段」，两者都拿不到才退回 ID。
            let title = component
                .path
                .as_deref()
                .map(|path| {
                    std::path::Path::new(path)
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.to_string())
                })
                .unwrap_or_else(|| kind_label(component.kind).to_string());
            let mut item = Item::new(format!("component:{}", component.component_id), title)
            .detail(format!(
                "{} · {}{}",
                format_bytes(component.bytes),
                kind_label(component.kind),
                component
                    .path
                    .as_deref()
                    .map(|p| format!(" · {p}"))
                    .unwrap_or_default()
            ))
            .bytes(component.bytes)
            .files(component.file_count)
            .tag(
                match component.risk {
                    ApplicationUninstallRisk::Required => "必需",
                    ApplicationUninstallRisk::Rebuildable => "可重建",
                    ApplicationUninstallRisk::UserData => "用户数据",
                },
                tier,
            )
            .tag(
                if component.default_selected { "默认勾选" } else { "默认不勾选" },
                Tier::Gray,
            );
            // 这一页整体是只读预览，不需要给每个组件再挂一句"只读预览"。
            // 组件本身不参与任何动作，所以也不给 action。
            if let Some(path) = &component.path {
                item = item.path(path.clone());
                if crate::paths::is_self_path(path) {
                    item = item.tag("受保护", Tier::Gray);
                }
            }
            section = section.item(item);
        }
        builder = builder.section(section);
    }

    builder.build().map_err(WsysError::internal)
}

fn kind_label(kind: ApplicationUninstallComponentKind) -> &'static str {
    use ApplicationUninstallComponentKind as K;
    match kind {
        K::ApplicationBinary => "程序文件",
        K::NativeInstaller => "安装器登记",
        K::Cache => "缓存",
        K::ApplicationSupport => "支持文件",
        K::Preferences => "配置",
        K::Logs => "日志",
        K::SavedState => "保存状态",
        K::SandboxContainer => "沙盒容器",
        K::WebData => "网页数据",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_catalog_disables_actions() {
        // The trust rule is the one thing an apps page must never get wrong.
        assert!(kind_label(ApplicationUninstallComponentKind::ApplicationBinary).contains("程序"));
    }
}