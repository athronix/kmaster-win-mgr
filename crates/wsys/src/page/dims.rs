//! Three-layer dimension inference for results pages.
//!
//! Domains may set `dims` explicitly; whatever they leave empty is inferred here
//! so that all domains share one consistent collapsible structure
//! (`risk → state → action`). Inference order follows the winMgr规范:
//! tags → explicit fields → section tier.

use crate::page::model::{Dim, Dims, Item, Tier};

pub const DIM_ORDER: [&str; 3] = ["risk", "state", "action"];

pub fn fill(item: &mut Item, section_tier: Tier) {
    if item.dims.is_empty() {
        item.dims = Dims::default();
    }
    if item.dims.risk.is_none() {
        item.dims.risk = infer_risk(item, section_tier);
    }
    if item.dims.state.is_none() {
        item.dims.state = infer_state(item);
    }
    if item.dims.action.is_none() {
        item.dims.action = infer_action(item);
    }
}

fn infer_risk(item: &Item, section_tier: Tier) -> Option<Dim> {
    // Only red/orange/green participate; blue/gray are type labels, not risk.
    let tier = item
        .tags
        .iter()
        .map(|t| t.tier)
        .filter(|t| matches!(t, Tier::Red | Tier::Orange | Tier::Green))
        .max_by_key(|t| t.severity())
        .unwrap_or(section_tier);

    let (key, label, order) = match tier {
        Tier::Red => ("danger", "危险项", 10),
        Tier::Orange => ("warn", "需注意项", 20),
        Tier::Green => ("safe", "安全项", 30),
        Tier::Blue => ("info", "提示项", 40),
        Tier::Gray => ("unknown", "未分类项", 50),
    };
    Some(Dim::new(key, label, order))
}

const STATE_TAGS: [(&str, &str, &str); 8] = [
    ("已启用", "enabled", "已启用"),
    ("已禁用", "disabled", "已禁用"),
    ("运行中", "running", "运行中"),
    ("已停止", "stopped", "已停止"),
    ("已安装", "installed", "已安装"),
    ("未安装", "absent", "未安装"),
    ("可清理", "cleanable", "可清理"),
    ("需保留", "keep", "需保留"),
];

fn infer_state(item: &Item) -> Option<Dim> {
    for tag in &item.tags {
        for (needle, key, label) in STATE_TAGS {
            if tag.text.contains(needle) {
                return Some(Dim::new(key, label, 10));
            }
        }
    }
    None
}

fn infer_action(item: &Item) -> Option<Dim> {
    for tag in &item.tags {
        let text = tag.text.as_str();
        if text.starts_with("建议") || text.starts_with("可") || text.starts_with("无需") {
            let key = match text {
                t if t.contains("无需") => "none",
                t if t.contains("强烈") => "must_act",
                t if t.contains("建议") => "should_act",
                _ => "optional",
            };
            return Some(Dim::new(key, text, 10));
        }
    }
    if item.actions.is_empty() {
        return Some(Dim::new("none", "无需操作", 90));
    }
    let risk_tier = item
        .tags
        .iter()
        .map(|t| t.tier)
        .max_by_key(|t| t.severity())
        .unwrap_or(Tier::Gray);
    let dim = match risk_tier {
        Tier::Red => Dim::new("must_act", "建议处理", 10),
        Tier::Orange => Dim::new("decide", "需用户决策", 20),
        Tier::Green => Dim::new("optional", "可选操作", 40),
        Tier::Blue => Dim::new("optional", "可选操作", 50),
        Tier::Gray => Dim::new("decide", "需用户确认", 30),
    };
    Some(dim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::model::Item;

    #[test]
    fn fills_all_three_dims() {
        let mut item = Item::new("x", "x")
            .tag("危险", Tier::Red)
            .tag("已禁用", Tier::Blue)
            .action("startup_enable");
        fill(&mut item, Tier::Gray);
        assert_eq!(item.dims.risk.as_ref().unwrap().key, "danger");
        assert_eq!(item.dims.state.as_ref().unwrap().key, "disabled");
        assert_eq!(item.dims.action.as_ref().unwrap().key, "must_act");
    }

    #[test]
    fn skips_state_layer_when_unknown() {
        let mut item = Item::new("x", "x").tag("安全", Tier::Green);
        fill(&mut item, Tier::Gray);
        assert!(item.dims.state.is_none());
        // 没有可用动作 → 建议动作为「无需操作」\n        assert_eq!(item.dims.action.as_ref().unwrap().key, "none");
    }
}