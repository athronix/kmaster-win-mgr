//! Global action catalog.
//!
//! One registry, declared once. Pages only *reference* action ids; the renderer
//! reads `level`/`requires` from here through `/api/actions`, and the executor
//! resolves the runner from the same table. Adding a domain action means adding
//! one entry here plus one runner arm — never a rule in the renderer.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::page::model::{ActionDef, Level};
use crate::page::model::Requires;

fn def(
    label: &str,
    level: Level,
    impact: &str,
    needs_admin: bool,
    backup: bool,
    parallel_group: &str,
) -> ActionDef {
    ActionDef {
        label: label.to_string(),
        level,
        level_name: String::new(),
        impact: impact.to_string(),
        needs_admin,
        irreversible: level.is_destructive(),
        backup,
        parallel_group: parallel_group.to_string(),
        requires: Requires { dialog: false, double_confirm: false, type_confirm: None, elevate: false, backup: false, kinds: Vec::new(), icon_hints: Vec::new() },
        steps: Vec::new(),
    }
}

fn build() -> BTreeMap<String, ActionDef> {
    use Level::*;
    let mut map = BTreeMap::new();

    let mut insert = |id: &str, action: ActionDef| {
        map.insert(id.to_string(), crate::actions::controls::finalize(action));
    };

    // ── read-only ──
    //
    // 注意：open_path / reveal_path 不在这里。
    // 它们是**导航动作**，住在 `page::nav`（NAV = [inspect, view, open_path, reveal_path]）：
    //   * 不产生审批单、不进执行流、不需要页面会话之外的任何凭据
    //   * 走 `/api/inspect` 通道，点了就直接开
    // 早先它们同时在 CATALOG 里，导致前端点「打开」先弹一张审批窗（用户以为报错），
    // 而且 `conformance_run` 的「导航动作与执行动作分离」检查会直接判失败。

    // ── process control ──
    insert(
        "cleanup_close_apps",
        def(
            "关闭相关应用",
            L3,
            "先尝试正常关闭，失败后强制结束；未保存的编辑内容会丢失",
            false,
            false,
            "process",
        ),
    );
    insert(
        "apps_close",
        def("关闭应用", L3, "先尝试正常关闭，失败后强制结束；未保存的编辑内容会丢失", false, false, "process"),
    );
    insert(
        "privacy_close_browsers",
        def("关闭浏览器", L3, "关闭浏览器后才能清除其占用中的数据库；未保存的表单会丢失", false, false, "process"),
    );

    // ── filesystem deletion ──
    insert(
        "cleanup_apply",
        def(
            "清理",
            L7,
            "永久删除所选缓存/日志/构建产物，不进回收站、不可恢复；不影响已安装程序",
            false,
            false,
            "filesystem",
        ),
    );
    // `analysis_delete` 已移除：空间分析是查看页，不提供删除。
    // 删除磁盘占用请走「深度清理」（cleanup_apply）或「大文件」页——
    // 那些地方有占用进程、可恢复性、后果分级等执行所需的上下文。
    insert(
        "large_files_delete",
        def("永久删除", L7, "永久删除所选大文件，不进回收站、不可恢复", false, false, "filesystem"),
    );
    insert(
        "duplicates_delete",
        def(
            "删除重复副本",
            L7,
            "删除所选重复副本，每组至少保留一份；不进回收站、不可恢复",
            false,
            false,
            "filesystem",
        ),
    );
    insert(
        "duplicates_hardlink",
        // L3「可逆修改」而不是 L6/L7：这个动作**不丢任何数据**，只把重复的副本换成
        // 指向同一份数据的硬链接。所有路径仍然可读可写可执行；删掉任一路径也不影响
        // 其它路径（NTFS 的链接计数）。既然没有数据消失，就不需要备份，也不该报
        // "不可恢复" —— 那两句会让用户以为文件要没。
        //
        // 唯一需要提醒的是：原本各自独立的副本从此共享内容，改一处等于改全部。
        // 这一点写进 impact，不吃掉任何提示。
        def(
            "合并为硬链接",
            L3,
            "把所选的重复副本替换成指向保留项的硬链接：数据只留一份，所有路径仍可正常使用；\
删除任一路径不影响其它路径。不可逆之处——原本独立的副本从此共享内容，改动其一即改动全部。\
跨卷的副本无法硬链接，会被跳过。",
            false,
            false,
            "filesystem",
        ),
    );
    insert(
        "leftovers_apply",
        def("删除残留", L8, "永久删除所选应用残留目录，不可恢复", false, false, "filesystem"),
    );
    insert(
        "large_files_delete",
        def(
            "删除大文件",
            L7,
            "永久删除所选大文件，不进回收站、不可恢复；正在使用或无权限的文件会被跳过",
            false,
            false,
            "delete",
        ),
    );
    insert(
        "history_clear",
        def("清空历史", L7, "清空本产品的操作历史记录，不影响系统任何内容", false, false, "history"),
    );

    // ── installer / registry ──
    insert(
        "apps_uninstall",
        def(
            "卸载",
            L9,
            "调用应用自带卸载器移除程序；应用数据按所选组件一并删除，部分数据不可恢复",
            true,
            true,
            "installer",
        ),
    );
    insert(
        "apps_remove_record",
        def("仅删除安装记录", L6, "只删除注册表中的卸载登记，不删除任何文件；应用可能因此无法再被本工具识别", false, true, "registry"),
    );
    insert(
        "explorer_menu_set",
        def("切换右键菜单", L4, "注册/移除资源管理器右键菜单项，只影响当前用户；原状已备份", false, true, "registry"),
    );

    // ── startup ──
    insert(
        "startup_disable",
        def("禁用", L4, "禁用后该程序开机不再自动运行；原值已备份，可随时启用", false, true, "startup"),
    );
    insert(
        "startup_enable",
        def("启用", L4, "启用后该程序开机自动运行；原值已备份", false, true, "startup"),
    );
    insert(
        "startup_remove",
        def("移除启动项", L6, "删除该启动项的定义（快捷方式/注册表值/任务/服务项），原值已备份", false, true, "startup"),
    );

    // ── system settings ──
    insert(
        "settings_optimize",
        def(
            "应用优化",
            L4,
            "写入推荐的系统设置值，原始值已记入恢复账本，可一键还原；多数项需要重启资源管理器或注销",
            false,
            true,
            "settings",
        ),
    );
    insert(
        "settings_restore",
        def("还原", L4, "把设置写回优化之前的原始值；原始值来自恢复账本", false, true, "settings"),
    );

    // ── 应用卸载 ──
    insert(
        "apps_uninstall",
        def(
            "卸载应用",
            L9,
            "执行应用卸载（调用其官方卸载程序）；不可逆，已卸载的程序需要重新安装",
            // needs_admin=false 是刻意的：卸载由官方安装器执行，它自己会弹 UAC。
            // 要求"本进程已提权"只会逼用户先以管理员重开一次，没有额外安全收益。
            // 提权需求通过 L9 的 elevate 标记告知用户（页面 requirements.elevate）。
            false,
            false,
            "applications",
        ),
    );
    insert(
        "apps_close",
        def(
            "关闭应用",
            L4,
            "结束运行中的进程以便卸载；未保存的内容会丢失",
            false,
            false,
            "applications",
        ),
    );

    // ── 导出 ──
    insert(
        "export_report",
        def(
            "导出报告",
            L3,
            "把结果页导出为 CSV/HTML 文件；只新增文件，不改动系统",
            false,
            false,
            "export",
        ),
    );

    // ── maintenance ──
    insert(
        "maintenance_cancel",
        def(
            "取消维护任务",
            L3,
            "请求取消正在运行的维护任务；已经完成的部分不会回滚",
            false,
            false,
            "maintenance",
        ),
    );
    insert(
        "maintenance_run",
        def(
            "执行维护",
            L4,
            "运行系统自带的修复/维护命令（如 DISM、SFC、服务重启）；耗时可能数分钟",
            false,
            false,
            "maintenance",
        ),
    );

    // ── privacy ──
    insert(
        "privacy_apply",
        def(
            "清除痕迹",
            L7,
            "永久清除所选浏览历史/缓存/最近记录；部分项会导致账号退出或丢失已保存的密码",
            false,
            false,
            "filesystem",
        ),
    );

    // ── 浏览器首页 ──
    // 注意：必须在下面 `map.get_mut(...)` 之前调用 insert ——
    // `insert` 是借用 `&mut map` 的闭包，中间插一个 get_mut 会造成双重可变借用。
    insert(
        "browser_homepage_set",
        def(
            "设为首页",
            L4,
            "把所选浏览器的默认首页改成扫描时指定的地址。Firefox 直接改纯文本 prefs.js，可以正常生效；Chrome / Edge / Brave / Vivaldi 的首页设置受 Secure Preferences 的 HMAC 保护，外部改配置文件会被它们下次启动时重置，所以在这些浏览器上会被拒绝执行（改用浏览器设置界面或组策略）",
            false,
            true,
            "browser",
        ),
    );

    // 首页的「组策略」路径。为什么要单独一个动作：
    // Chromium 系的首页/启动页被 Secure Preferences 的 HMAC 保护，改文件会被重置，
    // 只有组策略这层能真正落地（运行中立即生效，不用关浏览器）。
    //
    // 为什么定 L3「可逆修改」而不是 L6：
    //   组策略改的是注册表配置，而且有配套的「撤销首页组策略」把三个值删掉 ——
    //   它是可逆的。而 `controls::requires_for` 对 L6 是硬编码的：
    //     * L34 强制 `level_backup = true` → 徽章显示「需备份」，可我们不备份注册表
    //     * L75 强制加 `irreversible_delete` → 徽章显示「不可逆删除」，与事实相反
    //   L3 不强制这两项，`needs_admin: true` 又能拿到 `elevate`（🔒 + UAC），
    //   得到的 kinds 正好是 `elevate, approval_required`。
    //
    // `level_name` 显式写成「组策略修改（可撤销）」—— L3 默认叫「可逆修改」，
    // 对"改 HKLM 注册表"这件事说得不够具体。
    //
    // 这里必须自己调 `controls::finalize`：`insert` 闭包会调，`map.insert` 不会，
    // 不调的话 `requires` / `steps` 是空的，前端拿不到「需要提权」这个信号。
    map.insert(
        "browser_homepage_policy".to_string(),
        crate::actions::controls::finalize({
            let mut action = def(
                "设为首页（组策略）",
                L3,
                "通过 Windows 组策略把首页设成扫描时指定的地址，写入 HKLM，需要管理员权限（会弹 UAC）。\
                 这样做的原因：Chrome / Edge / Brave / Vivaldi 把首页设置记进 Secure Preferences 的 HMAC 校验，\
                 直接改配置文件会被浏览器下次启动时重置，只有组策略这层能真正生效。\
                 ⚠ 副作用：策略是强制的，之后在浏览器设置界面会显示「由你的组织管理」并且改不了；\
                 想还回控制权，用「撤销首页组策略」把这三个值删掉",
                true,
                false,
                "browser",
            );
            action.level_name = "组策略修改（可撤销）".to_string();
            action
        }),
    );
    map.insert(
        "browser_homepage_policy_clear".to_string(),
        crate::actions::controls::finalize({
            let mut action = def(
                "撤销首页组策略",
                L3,
                "删掉本工具通过组策略设置的三个值（RestoreOnStartup / RestoreOnStartupURLs\\1 / HomepageLocation），\
                 把首页控制权还给浏览器设置界面。只删这三个值，不动同一个策略键下的其它设置。需要管理员权限",
                true,
                false,
                "browser",
            );
            action.level_name = "组策略修改（可撤销）".to_string();
            action
        }),
    );
    // 模拟用户在浏览器设置页上操作。不写配置、不写注册表、不碰组策略 ——
    // 全部通过 UI Automation 点按钮和填输入框，让浏览器自己把设置算好并落盘。
    //
    // 之所以要这么做：Chromium 把启动页设置套了三层保护（HMAC + 加密哈希 + Edge 的
    // enclave blob），外部改值会被判篡改并还原；组策略则被微软明确排除
    // （"适用于使用 Microsoft 帐户登录的配置文件：否"）。只有浏览器进程自己写才认。
    //
    // 代价是必须重启浏览器，所以等级给 L4 而不是 L2。
    //
    // 这里用 `map.insert` 而不是闭包 `insert`：上面两个组策略动作也用的 `map.insert`，
    // 而闭包借用了 `map`。再调一次闭包会把它的借用延续到这里，
    // 和上面的 `map.insert` 撞成 "cannot borrow map as mutable more than once"。
    map.insert(
        "browser_homepage_uia_apply".to_string(),
        crate::actions::controls::finalize({
            let mut action = def(
                "模拟操作设置启动页",
                L4,
                "把这个浏览器完全关闭，带无障碍参数重新启动，在它的设置页上模拟真实点击\
                 （选「打开自定义网站」→ 清空旧条目 → 添加目标网址），然后再关闭。\
                 全程 30~60 秒，期间窗口会闪烁、鼠标焦点会被抢走，结束后需要自己重新打开浏览器。\
                 只改启动页这一项，不动书签、历史、密码。",
                false,
                false,
                "browser",
            );
            action.level_name = "会重启浏览器".to_string();
            action
        }),
    );
    // 「合并为硬链接」不删任何数据，叫"删除配置/登记项"会误导；
    // 它真正做的事是改文件系统的目录项结构。
    if let Some(action) = map.get_mut("duplicates_hardlink") {
        action.level_name = "文件系统结构变更".to_string();
    }

    map
}

static CATALOG: OnceLock<BTreeMap<String, ActionDef>> = OnceLock::new();

pub fn all() -> &'static BTreeMap<String, ActionDef> {
    CATALOG.get_or_init(build)
}

pub fn definition(action_id: &str) -> Option<ActionDef> {
    all().get(action_id).cloned()
}

pub fn exists(action_id: &str) -> bool {
    all().contains_key(action_id)
}

pub fn ids() -> Vec<&'static str> {
    all().keys().map(|k| k.as_str()).collect()
}

/// `GET /api/actions` payload: catalog + level table, so the renderer never
/// hardcodes a risk rule.
pub fn catalog_json() -> serde_json::Value {
    let actions: Vec<serde_json::Value> = all()
        .iter()
        .map(|(id, def)| {
            serde_json::json!({
                "actionId": id,
                "label": def.label,
                "level": def.level.as_str(),
                "levelName": def.level_name,
                "impact": def.impact,
                "needsAdmin": def.needs_admin,
                "irreversible": def.irreversible,
                "backup": def.backup,
                "parallelGroup": def.parallel_group,
                "requires": def.requires,
                "steps": def.steps,
            })
        })
        .collect();

    let nav = crate::page::nav::catalog_json();
    let levels: Vec<serde_json::Value> = Level::ALL
        .iter()
        .map(|level| {
            let requires = crate::actions::controls::requires_for(*level, false, false);
            serde_json::json!({
                "level": level.as_str(),
                "name": level.name(),
                "destructive": level.is_destructive(),
                "requires": {
                    "dialog": requires.dialog,
                    "doubleConfirm": requires.double_confirm,
                    "typeConfirm": requires.type_confirm,
                    "elevate": requires.elevate,
                },
            })
        })
        .collect();

    serde_json::json!({
        "schema": "action-catalog/v1",
        "actions": actions,
        "nav": nav,
        "levels": levels,
        "thresholds": { "purgeSmallBytes": 200u64 * 1024 * 1024, "purgeSmallFiles": 2000u64 },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_has_label_level_and_impact() {
        for (id, def) in all() {
            assert!(!def.label.is_empty(), "{id} 缺 label");
            assert!(!def.impact.is_empty(), "{id} 缺 impact");
            assert!(!def.steps.is_empty(), "{id} 缺 steps");
            // 层级名允许动作显式覆盖（如「合并为硬链接」不删数据，
            // 用"删除配置/登记项"会误导）；但必须非空，不能是别的级别的名字。
            assert!(!def.level_name.is_empty(), "{id} 缺 levelName");
            let is_own_name = def.level_name == def.level.name();
            let is_explicit_override = matches!(
                id.as_str(),
                "duplicates_hardlink" | "browser_homepage_policy" | "browser_homepage_policy_clear" | "browser_homepage_uia_apply"
            );
            assert!(
                is_own_name || is_explicit_override,
                "{id} levelName「{}」与级别 {} 不一致，且未在允许覆盖名单里",
                def.level_name,
                def.level.as_str()
            );
        }
    }

    #[test]
    fn destructive_actions_are_irreversible() {
        for (id, def) in all() {
            if def.level.is_destructive() {
                assert!(def.irreversible, "{id} 是破坏性动作但未标记 irreversible");
            }
        }
    }

    #[test]
    fn navigation_actions_are_not_in_the_execution_catalog() {
        // 导航动作必须在 page::nav 里，不能同时出现在执行目录 ——
        // 否则前端会把「打开一个文件夹」也送进审批流。
        for id in ["open_path", "reveal_path", "inspect", "view"] {
            assert!(
                definition(id).is_none(),
                "{id} 是导航动作，不应出现在执行动作目录里"
            );
            assert!(
                crate::page::nav::is_nav(id),
                "{id} 必须是已知的导航动作"
            );
        }
    }
}