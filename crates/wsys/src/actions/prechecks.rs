//! Declarative prechecks.
//!
//! A domain declares intent through item metadata; the executor runs the same
//! five checks for every action, in a fixed order, and returns the **worst**
//! verdict. This is what lets the page grey out a row before the user clicks,
//! and what stops a hand-crafted request from acting on a stale item.

use crate::page::model::Item;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Warn(String),
    Fail(String),
}

impl Verdict {
    fn rank(&self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Warn(_) => 1,
            Self::Fail(_) => 2,
        }
    }

    pub fn is_fail(&self) -> bool {
        matches!(self, Self::Fail(_))
    }
}

#[derive(Debug, Clone)]
pub struct PrecheckReport {
    pub verdicts: Vec<(&'static str, Verdict)>,
}

impl PrecheckReport {
    pub fn worst(&self) -> Verdict {
        self.verdicts
            .iter()
            .map(|(_, v)| v.clone())
            .max_by_key(|v| v.rank())
            .unwrap_or(Verdict::Ok)
    }

    pub fn blocking(&self) -> Option<String> {
        self.verdicts.iter().find_map(|(name, verdict)| match verdict {
            Verdict::Fail(message) => Some(format!("{name}: {message}")),
            _ => None,
        })
    }

    pub fn warnings(&self) -> Vec<String> {
        self.verdicts
            .iter()
            .filter_map(|(name, verdict)| match verdict {
                Verdict::Warn(message) => Some(format!("{name}: {message}")),
                _ => None,
            })
            .collect()
    }
}

pub fn run(page: &crate::page::model::Page, action_id: &str, items: &[Item]) -> PrecheckReport {
    let mut verdicts = Vec::new();

    // ① existence — every id must still resolve on the page
    let missing: Vec<&str> = items
        .iter()
        .filter(|item| page.find_item(&item.id).is_none())
        .map(|item| item.id.as_str())
        .collect();
    verdicts.push((
        "target_exists",
        if missing.is_empty() {
            Verdict::Ok
        } else {
            Verdict::Fail(format!("{} 个目标已不在当前结果中", missing.len()))
        },
    ));

    // ② action support — the item must declare the action
    let unsupported: Vec<&str> = items
        .iter()
        .filter(|item| !item.actions.iter().any(|a| a == action_id))
        .map(|item| item.id.as_str())
        .collect();
    verdicts.push((
        "action_supported",
        if unsupported.is_empty() {
            Verdict::Ok
        } else {
            Verdict::Fail(format!("{} 个目标不支持该动作", unsupported.len()))
        },
    ));

    // ③ selectability — locked rows must not slip through
    let locked: Vec<&str> = items.iter().filter(|item| !item.selectable).map(|i| i.id.as_str()).collect();
    verdicts.push((
        "selectable",
        if locked.is_empty() {
            Verdict::Ok
        } else {
            Verdict::Fail(format!("{} 个目标当前不可操作", locked.len()))
        },
    ));

    // ④ idempotency — skip items already handled in this page session
    // 「已执行过就别重复」只对**不可重复**的动作成立。
    // 导出这类操作天生可重复：跑第二次不会造成任何损害，只是又写了一份文件。
    // 若对它也套用这条，用户第二次导出就会被"已执行成功"挡住。
    let done: Vec<&str> = items
        .iter()
        .filter(|item| item.status.as_deref() == Some("success"))
        .map(|item| item.id.as_str())
        .collect();
    verdicts.push((
        "not_already_done",
        if !done.is_empty() && !is_repeatable(action_id) {
            Verdict::Fail(format!("{} 个目标已执行成功，无需重复执行", done.len()))
        } else {
            Verdict::Ok
        },
    ));

    // ⑤ path requirement for shell actions
    if matches!(action_id, "open_path" | "reveal_path") {
        let without_path = items.iter().filter(|item| item.path.is_none()).count();
        verdicts.push((
            "path_present",
            if without_path == 0 {
                Verdict::Ok
            } else {
                Verdict::Fail(format!("{without_path} 个目标没有可定位的路径"))
            },
        ));
    }

    // ⑥ block reasons reported by the domain (e.g. running process, elevation)
    let blocked: Vec<String> = items
        .iter()
        .filter_map(|item| {
            item.meta
                .get("blockReason")
                .and_then(|v| v.as_str())
                .map(|reason| format!("{}: {reason}", item.id))
        })
        .collect();
    verdicts.push((
        "domain_block",
        if blocked.is_empty() {
            Verdict::Ok
        } else {
            Verdict::Fail(format!("{} 个目标被域阻止：{}", blocked.len(), blocked.join("; ")))
        },
    ));

    PrecheckReport { verdicts }
}



/// 可以安全重复执行的动作。
///
/// 判据：**重复执行不会改变结果、也不会造成额外损害**。清单刻意很短 ——
/// 多加一个都要能回答"为什么重复它是安全的"。
fn is_repeatable(action_id: &str) -> bool {
    matches!(action_id, "export_report" | "reveal_path" | "open_path")
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::model::{Item, Level, PageBuilder, PageKind, Section, Tier};

    fn page_with(item: Item) -> crate::page::model::Page {
        PageBuilder::new("t", "t", PageKind::Scan, "t")
            .action("cleanup_apply")
            .section(Section::new("s", "s", Tier::Green).item(item))
            .build()
            .unwrap()
    }

    #[test]
    fn locked_item_blocks_execution() {
        let page = page_with(
            Item::new("a", "a").action("cleanup_apply").readonly("正在运行"),
        );
        let report = run(&page, "cleanup_apply", &page.sections[0].items);
        assert!(report.blocking().is_some());
    }

    #[test]
    fn clean_item_passes() {
        let page = page_with(Item::new("a", "a").action("cleanup_apply"));
        let report = run(&page, "cleanup_apply", &page.sections[0].items);
        assert!(report.blocking().is_none());
        assert_eq!(report.worst(), Verdict::Ok);
        let _ = Level::L7;
    }
}