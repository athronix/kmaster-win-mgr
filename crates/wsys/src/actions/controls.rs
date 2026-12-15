//! Risk controls: the only place that turns a [`Level`] into concrete
//! confirmation steps.
//!
//! Both the renderer and the executor read `requires` from here, so a level can
//! never be "softened" by a domain or by the page.
//!
//! The table is aligned with the reference product's authoritative
//! `RISK_LEVELS`/`controls_for` (see `docs/02-设计/RESEARCH-winMgr-adoptions.md`),
//! with two documented deviations:
//!
//! * **`elevate` comes from the action, not the level.** The reference table
//!   hardcodes "typically needs admin" per level; our data is "this action on
//!   this target needs admin", which `mangodisk-core` knows exactly. Forcing
//!   elevation at L7 would turn an ordinary user-cache cleanup into an
//!   administrator operation, so the action flag wins. The reference's own hard
//!   rule — *never derive `need_admin` from `risk`* — is the stronger one.
//! * **Level names are adapted** where the reference name would be untrue here
//!   (we have no recycle-bin channel, so L6 is not "删除到回收站").

use crate::page::model::{ActionDef, IconHint, Level, Requires};

/// Derive the confirmation requirements for a level.
///
/// `needs_admin` is authoritative for elevation; `backup` ORs the action's own
/// need with the level's default (L2+ always keeps a recovery path).
pub fn requires_for(level: Level, needs_admin: bool, backup: bool) -> Requires {
    // (dialog, double_confirm, type_confirm, level_backup)
    let (dialog, double_confirm, type_confirm, level_backup) = match level {
        Level::L0 | Level::L1 => (false, false, None, false),
        Level::L2 => (true, false, None, true),
        Level::L3 => (true, false, None, false),
        Level::L4 => (true, false, None, true),
        Level::L5 => (true, false, None, true),
        Level::L6 => (true, false, None, true),
        Level::L7 => (true, true, None, true),
        Level::L8 => (true, true, None, true),
        Level::L9 => (true, true, Some("确认".to_string()), true),
        Level::L10 => (true, true, Some("删除".to_string()), true),
    };
    let elevate = needs_admin || matches!(level, Level::L9 | Level::L10);
    let backup = backup || level_backup;
    let kinds = kinds_for(level, dialog, double_confirm, type_confirm.is_some(), elevate, backup);
    let icon_hints = icon_hints_for(level, &kinds);
    Requires {
        dialog,
        double_confirm,
        type_confirm,
        elevate,
        backup,
        kinds,
        icon_hints,
    }
}

/// Risk-control categories, in the vocabulary the renderer understands.
fn kinds_for(
    level: Level,
    dialog: bool,
    double_confirm: bool,
    type_confirm: bool,
    elevate: bool,
    backup: bool,
) -> Vec<String> {
    let mut kinds = Vec::new();
    if level == Level::L0 {
        kinds.push("readonly".to_string());
        return kinds;
    }
    if backup {
        kinds.push("backup_required".to_string());
    }
    if matches!(level, Level::L1 | Level::L3) {
        kinds.push("reversible".to_string());
    }
    if matches!(level, Level::L6 | Level::L7 | Level::L8) {
        // We delete permanently: there is no recycle-bin channel, so the badge
        // means "assume it is gone".
        kinds.push("irreversible_delete".to_string());
    }
    if elevate {
        kinds.push("elevate".to_string());
    }
    if dialog && !matches!(level, Level::L0 | Level::L1) {
        kinds.push("approval_required".to_string());
    }
    if double_confirm {
        kinds.push("double_confirm".to_string());
    }
    if type_confirm {
        kinds.push("type_confirm".to_string());
    }
    kinds
}

fn icon_hints_for(level: Level, kinds: &[String]) -> Vec<IconHint> {
    let mut hints = Vec::new();
    if kinds.iter().any(|kind| kind == "backup_required") {
        hints.push(IconHint {
            icon: "🔒".to_string(),
            label: "需备份".to_string(),
            desc: "执行前会备份原值，可从备份目录回滚".to_string(),
        });
    }
    if kinds.iter().any(|kind| kind == "reversible") {
        hints.push(IconHint {
            icon: "♻".to_string(),
            label: "可恢复".to_string(),
            desc: "改动可以撤回".to_string(),
        });
    }
    if matches!(level, Level::L8 | Level::L9 | Level::L10) {
        hints.push(IconHint {
            icon: "⏱".to_string(),
            label: "耗时".to_string(),
            desc: "执行可能需要较长时间，请不要关闭页面".to_string(),
        });
    }
    hints
}

/// Ordered execution-step preview shown in the approval dialog.
///
/// Order is fixed by the contract: a level can add steps, never reorder them.
pub fn steps_for(requires: &Requires) -> Vec<String> {
    let mut steps = Vec::new();
    if requires.dialog {
        steps.push("approval".to_string());
    }
    if requires.type_confirm.is_some() {
        steps.push("type_confirm".to_string());
    }
    if requires.double_confirm {
        steps.push("double_confirm".to_string());
    }
    if requires.elevate {
        steps.push("elevate".to_string());
    }
    if requires.backup {
        steps.push("backup".to_string());
    }
    steps.push("execute".to_string());
    steps
}

/// Fill in `levelName`, `requires`, `steps` and `irreversible` from the level so
/// catalog entries only have to declare intent.
pub fn finalize(mut def: ActionDef) -> ActionDef {
    // 动作可以显式给出更准确的层级名（如「合并为硬链接」不是"删除"，
    // 但它确实改动文件系统结构）。没给才退回级别默认名。
    if def.level_name.is_empty() {
        def.level_name = def.level.name().to_string();
    }
    def.requires = requires_for(def.level, def.needs_admin, def.backup);
    def.steps = steps_for(&def.requires);
    def.irreversible = def.level.is_destructive();
    def
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l0_has_no_confirmation() {
        let req = requires_for(Level::L0, false, false);
        assert!(!req.dialog && !req.double_confirm && req.type_confirm.is_none());
        assert_eq!(req.kinds, vec!["readonly"]);
        assert_eq!(steps_for(&req), vec!["execute"]);
    }

    #[test]
    fn l2_marks_backup_and_asks_once() {
        // 参考实现里 L2 是「备份后标记」：要一次确认 + 备份，不要双重确认。
        let req = requires_for(Level::L2, false, false);
        assert!(req.dialog && !req.double_confirm && req.backup);
        assert!(req.kinds.contains(&"backup_required".to_string()));
        assert!(req.kinds.contains(&"approval_required".to_string()));
    }

    #[test]
    fn l6_is_a_single_confirmation_with_backup() {
        let req = requires_for(Level::L6, false, false);
        assert!(req.dialog);
        assert!(!req.double_confirm, "L6 只需一次确认");
        assert!(req.backup, "L6 必须先备份");
        assert!(req.kinds.contains(&"irreversible_delete".to_string()));
    }

    #[test]
    fn l7_and_above_need_double_confirm() {
        for level in [Level::L7, Level::L8, Level::L9, Level::L10] {
            let req = requires_for(level, false, false);
            assert!(req.double_confirm, "{level:?} 需要双重确认");
        }
    }

    #[test]
    fn l10_requires_typing_and_elevation() {
        let req = requires_for(Level::L10, false, true);
        assert!(req.elevate, "L10 must always require elevation");
        assert_eq!(req.type_confirm.as_deref(), Some("删除"));
        assert_eq!(
            steps_for(&req),
            vec!["approval", "type_confirm", "double_confirm", "elevate", "backup", "execute"]
        );
    }

    #[test]
    fn needs_admin_is_independent_of_level() {
        assert!(!requires_for(Level::L7, false, false).elevate);
        assert!(requires_for(Level::L4, true, true).elevate);
        // L9/L10 always escalate regardless of the action flag.
        assert!(requires_for(Level::L9, false, false).elevate);
    }

    #[test]
    fn icon_hints_follow_the_controls() {
        let req = requires_for(Level::L9, true, true);
        let icons: Vec<&str> = req.icon_hints.iter().map(|h| h.icon.as_str()).collect();
        assert!(icons.contains(&"🔒"), "L9 执行前有备份");
        assert!(icons.contains(&"⏱"), "L9 是耗时操作");
    }
}