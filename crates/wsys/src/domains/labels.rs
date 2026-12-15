//! Localized labels for cleanup rules.
//!
//! `mangodisk-core` intentionally carries no user-facing text: rule display
//! names live in the desktop app's locale files, keyed by the stable rule id.
//! We vendor the zh-CN dictionary (with attribution) so results pages can show
//! "旧临时文件" instead of `system.user-temp`. Updating it is a data-only change:
//! re-extract `cleanupRules.entries` from the upstream locale file.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

const RAW: &str = include_str!("../../data/zh-CN.cleanup.json");

#[derive(Debug, Deserialize)]
pub struct RuleText {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub impact: String,
}

#[derive(Debug, Deserialize)]
struct Document {
    #[serde(default)]
    categories: BTreeMap<String, String>,
    #[serde(default)]
    action_reasons: BTreeMap<String, String>,
    #[serde(default)]
    entries: BTreeMap<String, RuleText>,
}

#[derive(Debug)]
pub struct Labels {
    document: Document,
    aliases: BTreeMap<String, String>,
}

static LABELS: OnceLock<Labels> = OnceLock::new();

pub fn labels() -> &'static Labels {
    LABELS.get_or_init(|| {
        let document: Document = serde_json::from_str(RAW).unwrap_or_else(|error| {
            log::error!("内置中文词条解析失败，将退化为显示规则 id: {error}");
            Document {
                categories: BTreeMap::new(),
                action_reasons: BTreeMap::new(),
                entries: BTreeMap::new(),
            }
        });
        // `camelCase` keys in the source file.
        let mut aliases = BTreeMap::new();
        for (key, value) in [
            ("runningProcesses", "请关闭 {processes} 后重试"),
            ("itemsSkipped", "正在使用或无权限的文件已安全跳过"),
            ("requiredToolUnavailable", "未找到清理所需的应用或工具，未做任何更改"),
            ("preflightFailed", "无法安全检查所选文件，未做任何更改"),
            ("executionFailed", "清理未能完成，没有删除其他文件"),
            ("verificationFailed", "清理已执行，但无法确认结果，请重新扫描"),
            ("cleanerUnavailable", "此清理功能暂时不可用，未做任何更改"),
            ("nameExclusionsUnsupported", "此清理项无法安全应用名称排除，已跳过"),
        ] {
            aliases.insert(key.to_string(), value.to_string());
        }
        Labels { document, aliases }
    })
}

impl Labels {
    pub fn rule(&self, rule_id: &str) -> Option<&RuleText> {
        self.document.entries.get(rule_id)
    }

    /// Display name, falling back to the rule id so a new upstream rule is still
    /// visible (never silently hidden).
    pub fn rule_name(&self, rule_id: &str) -> String {
        self.rule(rule_id)
            .map(|text| text.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| rule_id.to_string())
    }

    pub fn rule_description(&self, rule_id: &str) -> Option<String> {
        self.rule(rule_id)
            .map(|text| text.description.clone())
            .filter(|text| !text.is_empty())
    }

    pub fn rule_impact(&self, rule_id: &str) -> Option<String> {
        self.rule(rule_id)
            .map(|text| text.impact.clone())
            .filter(|text| !text.is_empty())
    }

    pub fn category(&self, key: &str) -> Option<&str> {
        self.document.categories.get(key).map(String::as_str)
    }

    pub fn reason(&self, key: &str) -> Option<&str> {
        self.document
            .action_reasons
            .get(key)
            .or_else(|| self.aliases.get(key))
            .map(String::as_str)
    }

    pub fn rule_count(&self) -> usize {
        self.document.entries.len()
    }
}

/// Group label for `CleanupGroup`, kept here so both the page and the CLI use one
/// wording.
pub fn group_label(group_debug: &str) -> (&'static str, &'static str, i32) {
    match group_debug {
        "System" => ("system", "系统垃圾", 10),
        "UserCache" => ("user-cache", "用户缓存", 20),
        "Browser" => ("browser", "浏览器", 30),
        "Application" => ("application", "应用缓存", 40),
        "Development" => ("development", "开发工具", 50),
        "Project" => ("project", "项目构建产物", 60),
        "Ai" => ("ai", "AI 模型与缓存", 70),
        "Container" => ("container", "容器", 80),
        "Xcode" => ("xcode", "Xcode", 90),
        "ApplicationOptimization" => ("app-optimization", "应用优化", 100),
        "Custom" => ("custom", "自定义清理", 110),
        _ => ("other", "其它", 200),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_loads_and_covers_common_rules() {
        let labels = labels();
        assert!(labels.rule_count() > 200, "词条数量异常: {}", labels.rule_count());
        assert_eq!(labels.rule_name("system.user-temp"), "旧临时文件");
        assert!(labels.rule_description("system.user-temp").is_some());
    }

    #[test]
    fn unknown_rule_falls_back_to_id() {
        assert_eq!(labels().rule_name("does.not.exist"), "does.not.exist");
    }
}