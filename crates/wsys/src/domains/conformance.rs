//! `conformance` domain: the 12-point self-check.
//!
//! Modelled on the reference product's `test/tools/check_conformance.py`. The point
//! is that every later domain change is checked by the same machine instead of by
//! reading code: run `wsys conformance` (or `cargo test`) and the invariants are
//! re-proved.
//!
//! Checks (from `docs/02-设计/INTERFACE-page-json-v1.md` §7 + winMgr 统一结果反馈规范 §4):

use serde_json::{json, Value};

use crate::actions;
use crate::error::{WsysError, WsysResult};
use crate::page::model::{Item, Level, Page, PageBuilder, PageKind, Section, SummaryCard, Tier};

struct CheckOutcome {
    id: &'static str,
    title: &'static str,
    passed: bool,
    detail: String,
}

pub fn run(_args: &Value) -> WsysResult<Page> {
    let outcomes = vec![
        check_tool_names(),
        check_tool_descriptions(),
        check_input_schema(),
        check_annotations(),
        check_destructive_page_hint(),
        check_action_metadata(),
        check_action_dialog_matrix(),
        check_irreversible(),
        check_kind_vocabulary(),
        check_type_confirm(),
        check_planned_not_callable(),
        check_self_protection(),
        check_no_executor_tool(),
        check_nav_actions_are_not_executable(),
    ];

    let failures = outcomes.iter().filter(|o| !o.passed).count();
    let mut builder = PageBuilder::new(
        "conformance",
        "conformance_run",
        PageKind::Report,
        "契约自检",
    )
    .subtitle(format!(
        "{} 项检查 · 通过 {} · 失败 {}",
        outcomes.len(),
        outcomes.len() - failures,
        failures
    ))
    .summary(SummaryCard::new("checks", "检查项", outcomes.len(), Tier::Blue))
    .summary(SummaryCard::new(
        "passed",
        "通过",
        outcomes.len() - failures,
        Tier::Green,
    ))
    .summary(SummaryCard::new(
        "failed",
        "失败",
        failures,
        if failures == 0 { Tier::Green } else { Tier::Red },
    ));

    if failures > 0 {
        builder = builder.note("存在失败项：修复后重跑 `wsys conformance`。契约测试同时会拦住同类问题。");
    }

    let mut passed_section = Section::new("passed", "已通过", Tier::Green);
    let mut failed_section = Section::new("failed", "未通过", Tier::Red);
    for outcome in outcomes {
        let item = Item::new(format!("check:{}", outcome.id), outcome.title)
            .detail(outcome.detail)
            .tag(
                if outcome.passed { "通过" } else { "失败" },
                if outcome.passed { Tier::Green } else { Tier::Red },
            )
            .meta("checkId", json!(outcome.id))
            .readonly("自检结果，不可操作");
        if outcome.passed {
            passed_section = passed_section.item(item);
        } else {
            failed_section = failed_section.item(item);
        }
    }
    builder = builder.section(failed_section).section(passed_section);
    builder.build().map_err(WsysError::internal)
}

// ── checks ──────────────────────────────────────────────────────────────────

/// Declared, documented exceptions to "<domain>_<verb>".
///
/// `session` owns the page-inspection tools and names them `page_*` because that
/// is what a reader searches for; the alias keeps the check meaningful instead of
/// renaming a stable tool surface.
const DOMAIN_PREFIX_ALIASES: [(&str, &str); 1] = [("session", "page")];

fn check_tool_names() -> CheckOutcome {
    let mut seen = std::collections::BTreeSet::new();
    let mut problems = Vec::new();
    for spec in crate::domains::tools() {
        if !seen.insert(spec.name) {
            problems.push(format!("重复工具名 {}", spec.name));
        }
        let alias_ok = DOMAIN_PREFIX_ALIASES
            .iter()
            .any(|(domain, prefix)| *domain == spec.domain && spec.name.starts_with(prefix));
        if !spec.name.starts_with(spec.domain) && !alias_ok {
            problems.push(format!(
                "{} 未以域名 {} 开头（也没有登记前缀别名）",
                spec.name, spec.domain
            ));
        }
        if !spec.name.contains('_') {
            problems.push(format!("{} 不是 <域>_<动作> 形式", spec.name));
        }
    }
    CheckOutcome {
        id: "tool-names",
        title: "工具命名与唯一性",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            format!("{} 个工具全部为 <域>_<动作> 且不重复", seen.len())
        } else {
            problems.join("；")
        },
    }
}

fn check_tool_descriptions() -> CheckOutcome {
    let missing: Vec<&str> = crate::domains::tools()
        .iter()
        .filter(|spec| spec.description.trim().is_empty())
        .map(|spec| spec.name)
        .collect();
    CheckOutcome {
        id: "tool-descriptions",
        title: "每个工具都有说明",
        passed: missing.is_empty(),
        detail: if missing.is_empty() {
            "所有工具都有 description（agent 靠它选工具）".to_string()
        } else {
            format!("缺说明: {}", missing.join(", "))
        },
    }
}

fn check_input_schema() -> CheckOutcome {
    let mut problems = Vec::new();
    for spec in crate::domains::tools() {
        let schema = (spec.input)();
        if schema.get("type").and_then(|v| v.as_str()) != Some("object") {
            problems.push(format!("{} 的 schema 不是 object", spec.name));
        }
        if schema.get("properties").and_then(|v| v.as_object()).is_none() {
            problems.push(format!("{} 的 schema 缺 properties", spec.name));
        }
    }
    CheckOutcome {
        id: "input-schema",
        title: "输入 schema 合法",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            "所有工具输入都是 object + properties".to_string()
        } else {
            problems.join("；")
        },
    }
}

fn check_annotations() -> CheckOutcome {
    let mut problems = Vec::new();
    for tool in crate::domains::tool_list_json().as_array().cloned().unwrap_or_default() {
        let name = tool["name"].as_str().unwrap_or_default();
        if tool["annotations"]["readOnlyHint"].as_bool() != Some(true)
            && tool["annotations"]["destructiveHint"].as_bool() != Some(true)
        {
            problems.push(format!("{name} 既非只读也未标破坏性"));
        }
        if tool["_meta"]["risk"].as_str().is_none() {
            problems.push(format!("{name} 缺 _meta.risk"));
        }
    }
    CheckOutcome {
        id: "annotations",
        title: "工具注解完整",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            "每个工具都声明了 readOnly/destructive 与风险级别".to_string()
        } else {
            problems.join("；")
        },
    }
}

fn check_destructive_page_hint() -> CheckOutcome {
    let missing: Vec<&str> = crate::domains::tools()
        .iter()
        .filter(|spec| spec.destructive && spec.page_tool.is_empty())
        .map(|spec| spec.name)
        .collect();
    CheckOutcome {
        id: "destructive-page-hint",
        title: "破坏性工具必须有页面入口",
        passed: missing.is_empty(),
        detail: if missing.is_empty() {
            "所有破坏性工具都指向一个扫描工具（否则用户无路可走）".to_string()
        } else {
            format!("缺 page_tool: {}", missing.join(", "))
        },
    }
}

fn check_action_metadata() -> CheckOutcome {
    let mut problems = Vec::new();
    for (id, def) in actions::catalog::all() {
        if def.label.trim().is_empty() {
            problems.push(format!("{id} 缺 label"));
        }
        if def.impact.trim().is_empty() {
            problems.push(format!("{id} 缺 impact"));
        }
        if def.steps.is_empty() {
            problems.push(format!("{id} 缺 steps"));
        }
        if def.level_name.trim().is_empty() {
            problems.push(format!("{id} 缺 levelName"));
        }
    }
    CheckOutcome {
        id: "action-metadata",
        title: "动作元数据完整",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            format!("{} 个动作都有 label/impact/steps/levelName", actions::catalog::all().len())
        } else {
            problems.join("；")
        },
    }
}

fn check_action_dialog_matrix() -> CheckOutcome {
    let mut problems = Vec::new();
    for (id, def) in actions::catalog::all() {
        let expected = def.level >= Level::L2;
        if def.requires.dialog != expected {
            problems.push(format!(
                "{id} 级别 {} 的 dialog={} 与规则（应为 {expected}）不符",
                def.level.as_str(),
                def.requires.dialog
            ));
        }
    }
    CheckOutcome {
        id: "dialog-matrix",
        title: "确认弹窗与级别一致",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            "L0/L1 无弹窗，L2 及以上必须弹窗".to_string()
        } else {
            problems.join("；")
        },
    }
}

fn check_irreversible() -> CheckOutcome {
    let problems: Vec<String> = actions::catalog::all()
        .iter()
        .filter(|(_, def)| def.level.is_destructive() && !def.irreversible)
        .map(|(id, _)| format!("{id} 是破坏性动作却未标记 irreversible"))
        .collect();
    CheckOutcome {
        id: "irreversible",
        title: "破坏性动作标记不可逆",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            "L6 及以上全部 irreversible（本产品无回收站通道）".to_string()
        } else {
            problems.join("；")
        },
    }
}

fn check_kind_vocabulary() -> CheckOutcome {
    const KNOWN: [&str; 8] = [
        "readonly",
        "backup_required",
        "reversible",
        "irreversible_delete",
        "elevate",
        "approval_required",
        "double_confirm",
        "type_confirm",
    ];
    let mut problems = Vec::new();
    for level in all_levels() {
        let requires = actions::controls::requires_for(level, false, true);
        if requires.kinds.is_empty() {
            problems.push(format!("{} 没有任何风控类别", level.as_str()));
        }
        for kind in &requires.kinds {
            if !KNOWN.contains(&kind.as_str()) {
                problems.push(format!("{} 出现未知类别 {kind}", level.as_str()));
            }
        }
    }
    CheckOutcome {
        id: "kind-vocabulary",
        title: "风控类别词表合法",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            "11 个级别都只使用 8 类约定词表".to_string()
        } else {
            problems.join("；")
        },
    }
}

fn check_type_confirm() -> CheckOutcome {
    let mut problems = Vec::new();
    for level in [Level::L9, Level::L10] {
        let requires = actions::controls::requires_for(level, false, true);
        if requires.type_confirm.is_none() {
            problems.push(format!("{} 必须打字确认", level.as_str()));
        }
        if !requires.elevate {
            problems.push(format!("{} 必须要求提权", level.as_str()));
        }
    }
    let l9 = actions::controls::requires_for(Level::L9, false, true);
    if l9.type_confirm.as_deref() != Some("确认") {
        problems.push("L9 的确认词应为「确认」".to_string());
    }
    let l10 = actions::controls::requires_for(Level::L10, false, true);
    if l10.type_confirm.as_deref() != Some("删除") {
        problems.push("L10 的确认词应为「删除」".to_string());
    }
    CheckOutcome {
        id: "type-confirm",
        title: "高危级别打字确认",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            "L9 输入「确认」、L10 输入「删除」，且都必须提权".to_string()
        } else {
            problems.join("；")
        },
    }
}

fn check_planned_not_callable() -> CheckOutcome {
    let mut problems = Vec::new();
    for (name, _) in crate::domains::planned_tools() {
        if crate::domains::find(name).is_some() {
            problems.push(format!("{name} 同时在已实现与规划清单里"));
        }
    }
    CheckOutcome {
        id: "planned-not-callable",
        title: "规划中工具不可调用",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            format!(
                "{} 个规划工具未注册（不会出现「能调但不干活」）",
                crate::domains::planned_tools().len()
            )
        } else {
            problems.join("；")
        },
    }
}

fn check_self_protection() -> CheckOutcome {
    let roots = crate::paths::protected_roots();
    let state_root = crate::paths::state_root().ok();
    let guarded = state_root
        .as_ref()
        .map(|root| crate::paths::is_self_path(&root.display().to_string()))
        .unwrap_or(false);
    let passed = !roots.is_empty() && guarded;
    CheckOutcome {
        id: "self-protection",
        title: "自身状态目录受保护",
        passed,
        detail: if passed {
            format!("已保护 {} 个根：{}", roots.len(), roots.join(", "))
        } else {
            "状态目录未进入保护清单（清理可能删掉审批单/审计）".to_string()
        },
    }
}

/// No MCP tool may be able to execute anything.
///
/// This is the invariant the whole product rests on: tools only produce approval
/// pages; only the page (a human click) can execute. A regression here would be
/// silent, so it is checked mechanically over both the live and planned surface.
fn check_no_executor_tool() -> CheckOutcome {
    const FORBIDDEN: [&str; 6] = ["execute", "apply", "run_action", "mutate", "do_action", "commit"];
    let mut problems = Vec::new();
    for spec in crate::domains::tools() {
        let lowered = spec.name.to_lowercase();
        if FORBIDDEN.iter().any(|word| lowered.contains(word)) {
            problems.push(format!("{} 看起来能执行动作", spec.name));
        }
        if spec.destructive {
            problems.push(format!("{} 注册成了破坏性工具（应由页面执行）", spec.name));
        }
    }
    for (name, _) in crate::domains::planned_tools() {
        let lowered = name.to_lowercase();
        if FORBIDDEN.iter().any(|word| lowered.contains(word)) {
            problems.push(format!("规划工具 {name} 看起来能执行动作"));
        }
    }
    CheckOutcome {
        id: "no-executor-tool",
        title: "没有任何执行类 MCP 工具",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            format!(
                "{} 个已实现 + {} 个规划工具里没有 executor；执行只能发生在页面上",
                crate::domains::tools().len(),
                crate::domains::planned_tools().len()
            )
        } else {
            problems.join("；")
        },
    }
}

/// 导航动作（`inspect`）必须：① 不在执行目录里；② 声明为 L0 只读；③ 不被任何页面当成
/// 可执行动作授予审批。第一条一旦破，`/api/execute` 就能跑到导航通道上。
fn check_nav_actions_are_not_executable() -> CheckOutcome {
    let mut problems = Vec::new();
    let nav = crate::page::nav::all();
    for action_id in nav {
        if crate::actions::catalog::definition(action_id).is_some() {
            problems.push(format!("{action_id} 出现在执行动作目录里（应在 page::nav）"));
        }
    }
    // 反向：执行目录里不许出现只读动作，否则用户会为一个只读操作走三重闸门。
    for (id, def) in crate::actions::catalog::all() {
        if crate::page::nav::is_nav(id) {
            problems.push(format!("执行目录里混入了导航动作 {id}"));
        }
        if def.level.as_str() == "L0" && def.backup {
            problems.push(format!("{id} 是 L0 却要求备份"));
        }
    }
    CheckOutcome {
        id: "nav-actions-not-executable",
        title: "导航动作与执行动作分离",
        passed: problems.is_empty(),
        detail: if problems.is_empty() {
            format!(
                "{} 个导航动作（{}）只在 /api/inspect 通道；{} 个执行动作在 /api/execute 通道",
                nav.len(),
                nav.join(", "),
                crate::actions::catalog::all().len()
            )
        } else {
            problems.join("；")
        },
    }
}

fn all_levels() -> [Level; 11] {
    [
        Level::L0,
        Level::L1,
        Level::L2,
        Level::L3,
        Level::L4,
        Level::L5,
        Level::L6,
        Level::L7,
        Level::L8,
        Level::L9,
        Level::L10,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_check_passes_on_the_current_build() {
        let outcomes = [
            check_tool_names(),
            check_tool_descriptions(),
            check_input_schema(),
            check_annotations(),
            check_destructive_page_hint(),
            check_action_metadata(),
            check_action_dialog_matrix(),
            check_irreversible(),
            check_kind_vocabulary(),
            check_type_confirm(),
            check_planned_not_callable(),
            check_self_protection(),
            check_no_executor_tool(),
            check_nav_actions_are_not_executable(),
        ];
        let failures: Vec<&str> = outcomes
            .iter()
            .filter(|outcome| !outcome.passed)
            .map(|outcome| outcome.id)
            .collect();
        assert!(failures.is_empty(), "自检失败项: {failures:?}");
    }
}