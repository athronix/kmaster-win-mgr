//! Result-page data model (`page-json/v1`).
//!
//! This is the single structure every domain produces and the only structure the
//! renderer and the action executor consume. See
//! `docs/02-设计/INTERFACE-page-json-v1.md` for the normative description.
//!
//! Normalization rules enforced by [`PageBuilder::build`]:
//! 1. `items[].id` unique across the page;
//! 2. `items[].actions` and `sections[].actions` are subsets of `actions`;
//! 3. empty sections are dropped;
//! 4. `tier` is always one of the five legal values;
//! 5. `dims` are filled when the domain left them empty;
//! 6. every referenced action has `label`/`level`/`impact` (checked at catalog
//!    registration time, so by construction they are present here).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SCHEMA: &str = "page-json/v1";

// ── tier ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Red,
    Orange,
    Blue,
    Green,
    #[default]
    Gray,
}

impl Tier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Gray => "gray",
        }
    }

    /// Severity rank used when collapsing several tags into one risk dim.
    /// `blue`/`gray` are informational and rank below `green`.
    pub const fn severity(self) -> u8 {
        match self {
            Self::Red => 4,
            Self::Orange => 3,
            Self::Green => 2,
            Self::Blue => 1,
            Self::Gray => 0,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "red" => Some(Self::Red),
            "orange" => Some(Self::Orange),
            "blue" => Some(Self::Blue),
            "green" => Some(Self::Green),
            "gray" => Some(Self::Gray),
            _ => None,
        }
    }
}


// ── dims ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dim {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub order: i32,
}

impl Dim {
    pub fn new(key: &str, label: &str, order: i32) -> Self {
        Self { key: key.to_string(), label: label.to_string(), order }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Dims {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk: Option<Dim>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<Dim>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Dim>,
}

impl Dims {
    pub fn is_empty(&self) -> bool {
        self.risk.is_none() && self.state.is_none() && self.action.is_none()
    }
}

// ── item ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tag {
    pub text: String,
    pub tier: Tier,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Tag>,
    #[serde(default)]
    pub dims: Dims,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default = "default_true")]
    pub selectable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readonly_reason: Option<String>,
    /// Pre-checked when the page opens (mirrors Core's `recommended_selected`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub default_selected: bool,
    /// Filled by the page server after execution: success | warn | fail | error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_message: Option<String>,
    /// Domain-private payload consumed by the action executor (never rendered).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meta: BTreeMap<String, Value>,
}

fn default_true() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Item {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            detail: None,
            size: None,
            file_count: None,
            path: None,
            tags: Vec::new(),
            dims: Dims::default(),
            actions: Vec::new(),
            selectable: true,
            readonly_reason: None,
            default_selected: false,
            status: None,
            status_message: None,
            meta: BTreeMap::new(),
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn bytes(mut self, bytes: u64) -> Self {
        self.size = Some(bytes);
        self
    }

    pub fn files(mut self, count: u64) -> Self {
        self.file_count = Some(count);
        self
    }

    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn tag(mut self, text: &str, tier: Tier) -> Self {
        self.tags.push(Tag { text: text.to_string(), tier });
        self
    }

    pub fn action(mut self, action: &str) -> Self {
        if !self.actions.iter().any(|a| a == action) {
            self.actions.push(action.to_string());
        }
        self
    }

    /// 条件式追加动作：`cond` 为假时原样返回，避免调用点写 if/else。
    pub fn action_maybe(mut self, cond: bool, action: &str) -> Self {
        if cond && !self.actions.iter().any(|a| a == action) {
            self.actions.push(action.to_string());
        }
        self
    }

    pub fn selected_by_default(mut self, selected: bool) -> Self {
        self.default_selected = selected;
        self
    }

    /// Drop every action from this item (used when a late check — e.g.
    /// self-protection — must make it non-actionable).
    pub fn action_clear(mut self) -> Self {
        self.actions.clear();
        self
    }

    /// 纯展示项：只呈现信息，不提供任何执行动作、不可勾选。
    ///
    /// 与 `readonly` 的区别：`readonly` 是"这一项现在不能动"，仍保留查看/定位；
    /// `display_only` 是"这一项本来就没有动作"（磁盘卷、状态快照、历史记录……）。
    /// 标记后 `build()` 不会再自动补 `reveal_path`，前端也不会画复选框。
    pub fn display_only(mut self) -> Self {
        self.selectable = false;
        self.meta.insert("displayOnly".to_string(), Value::Bool(true));
        self
    }

    pub fn readonly(mut self, reason: impl Into<String>) -> Self {
        self.selectable = false;
        self.readonly_reason = Some(reason.into());
        self
    }

    pub fn meta(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.meta.insert(key.to_string(), value.into());
        self
    }

    /// Highest-severity tag, used by dim inference.
    pub fn dominating_tier(&self) -> Option<Tier> {
        self.tags.iter().map(|t| t.tier).max_by_key(|t| t.severity())
    }
}

// ── section ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub tier: Tier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    #[serde(default)]
    pub items: Vec<Item>,
}

impl Section {
    pub fn new(id: impl Into<String>, title: impl Into<String>, tier: Tier) -> Self {
        Self { id: id.into(), title: title.into(), tier, desc: None, actions: Vec::new(), items: Vec::new() }
    }

    pub fn desc(mut self, desc: impl Into<String>) -> Self {
        self.desc = Some(desc.into());
        self
    }

    pub fn action(mut self, action: &str) -> Self {
        if !self.actions.iter().any(|a| a == action) {
            self.actions.push(action.to_string());
        }
        self
    }

    /// 条件式追加动作：`cond` 为假时原样返回，避免调用点写 if/else。
    pub fn action_maybe(mut self, cond: bool, action: &str) -> Self {
        if cond && !self.actions.iter().any(|a| a == action) {
            self.actions.push(action.to_string());
        }
        self
    }

    pub fn item(mut self, item: Item) -> Self {
        self.items.push(item);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

// ── actions / requires ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Level {
    L0,
    L1,
    L2,
    L3,
    L4,
    L5,
    L6,
    L7,
    L8,
    L9,
    L10,
}

impl Level {
    pub const ALL: [Level; 11] = [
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
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Level::L0 => "L0",
            Level::L1 => "L1",
            Level::L2 => "L2",
            Level::L3 => "L3",
            Level::L4 => "L4",
            Level::L5 => "L5",
            Level::L6 => "L6",
            Level::L7 => "L7",
            Level::L8 => "L8",
            Level::L9 => "L9",
            Level::L10 => "L10",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Level::L0 => "只读",
            Level::L1 => "打开/定位",
            Level::L2 => "轻微修改",
            Level::L3 => "可逆修改",
            Level::L4 => "备份后修改",
            Level::L5 => "归档",
            Level::L6 => "删除配置/登记项",
            Level::L7 => "小量彻底清理",
            Level::L8 => "大量彻底清理",
            Level::L9 => "卸载/外部安装器",
            Level::L10 => "系统级不可逆",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|l| l.as_str() == text)
    }

    /// Whether the action permanently destroys data (no recycle bin exists in
    /// this product, so every delete path is irreversible).
    pub const fn is_destructive(self) -> bool {
        matches!(self, Level::L6 | Level::L7 | Level::L8 | Level::L9 | Level::L10)
    }

    pub fn escalate(self, bytes: u64, files: u64) -> Self {
        const SMALL_BYTES: u64 = 200 * 1024 * 1024;
        const SMALL_FILES: u64 = 2000;
        match self {
            Level::L7 if bytes >= SMALL_BYTES || files >= SMALL_FILES => Level::L8,
            other => other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Requires {
    pub dialog: bool,
    pub double_confirm: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_confirm: Option<String>,
    pub elevate: bool,
    pub backup: bool,
    /// Risk-control categories (`readonly` / `approval_required` /
    /// `double_confirm` / `type_confirm` / `elevate` / `backup_required` /
    /// `reversible` / `trash_first`), the vocabulary the renderer keys off.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Icon badges: 🔒 needs backup, ♻ reversible, ⏱ slow.
    #[serde(default)]
    pub icon_hints: Vec<IconHint>,
}

/// One derived badge shown next to an action button and in the approval dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconHint {
    pub icon: String,
    pub label: String,
    pub desc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionDef {
    pub label: String,
    pub level: Level,
    pub level_name: String,
    pub impact: String,
    pub needs_admin: bool,
    pub irreversible: bool,
    pub backup: bool,
    pub parallel_group: String,
    pub requires: Requires,
    pub steps: Vec<String>,
}

impl ActionDef {
    pub fn typing_word(&self) -> Option<&str> {
        self.requires.type_confirm.as_deref()
    }
}

// ── summary / session / warnings ────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryCard {
    pub key: String,
    pub label: String,
    pub value: String,
    pub tier: Tier,
}

impl SummaryCard {
    pub fn new(key: &str, label: &str, value: impl ToString, tier: Tier) -> Self {
        Self { key: key.to_string(), label: label.to_string(), value: value.to_string(), tier }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRef {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scan_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Domain-specific handles (e.g. duplicate scan cursor, maintenance task id).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityInfo {
    pub platform: String,
    pub elevated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl Default for CapabilityInfo {
    fn default() -> Self {
        Self {
            platform: std::env::consts::OS.to_string(),
            elevated: crate::paths::is_elevated(),
            notes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Warning {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
}

impl Warning {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.to_string(), message: message.into(), count: None }
    }

    pub fn with_count(code: &str, message: impl Into<String>, count: u64) -> Self {
        Self { code: code.to_string(), message: message.into(), count: Some(count) }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub total_items: usize,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub render_hints: BTreeMap<String, Value>,
}

// ── page ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageKind {
    Scan,
    Detail,
    Report,
    Info,
}

impl PageKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scan => "scan",
            Self::Detail => "detail",
            Self::Report => "report",
            Self::Info => "info",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub schema: String,
    pub page_id: String,
    pub created_at: String,
    pub domain: String,
    pub tool: String,
    pub kind: PageKind,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub summary: Vec<SummaryCard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionRef>,
    pub capability: CapabilityInfo,
    #[serde(default)]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub actions: BTreeMap<String, ActionDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
    pub meta: Meta,
}

impl Page {
    pub fn item_count(&self) -> usize {
        self.sections.iter().map(|s| s.items.len()).sum()
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.sections.iter().flat_map(|s| s.items.iter())
    }

    /// 按 id 找条目。
    ///
    /// 另外支持一种「重复项选集」语法：`group:<id>@sel=0,2,5`。
    ///
    /// 语义：**`@sel=` 列出的索引就是"重复项"（要被删/被合并的那些）**，
    /// 没列出的自动成为"保留项"。这样用户可以在弹窗里自由改标记 ——
    /// 把原本的保留项改成重复项、把某个副本改成保留项，都只需换一个索引列表。
    ///
    /// 由此推出的两件事：
    /// * 保留项路径（`keepPath`）由**第一个未被选中的项**决定；全被选中视为无效
    ///   （没有任何保留项 = 会把整组删光）。
    /// * 选集里的项强制 `selectable=true`、其余强制 `false`，
    ///   否则 runner 仍会按 Core 原来的 keep 策略跳过该删的、删了不该删的。
    pub fn find_item(&self, id: &str) -> Option<std::borrow::Cow<'_, Item>> {
        if let Some((base, sel)) = id.split_once("@sel=") {
            let item = self.items().find(|i| i.id == base)?;
            let wanted: Vec<usize> = sel
                .split(',')
                .filter_map(|token| token.trim().parse::<usize>().ok())
                .collect();
            let Some(entries) = item.meta.get("entries").and_then(|v| v.as_array()) else {
                return Some(std::borrow::Cow::Borrowed(item));
            };

            // 保留项 = 第一个不在选集里的项。
            let keep_index = entries
                .iter()
                .enumerate()
                .find(|(index, _)| !wanted.contains(index))
                .map(|(index, _)| index);
            let Some(keep_index) = keep_index else {
                // 全选 = 没有保留项。拒绝而不是默默删光。
                return None;
            };
            let keep_path = entries
                .get(keep_index)
                .and_then(|entry| entry.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();

            let mut picked: Vec<serde_json::Value> = Vec::new();
            for (index, entry) in entries.iter().enumerate() {
                let mut clone = entry.clone();
                let is_dup = wanted.contains(&index);
                if let Some(object) = clone.as_object_mut() {
                    object.insert("selectable".to_string(), serde_json::json!(is_dup));
                    object.insert(
                        "role".to_string(),
                        serde_json::json!(if is_dup { "重复项" } else { "保留项" }),
                    );
                }
                if is_dup {
                    picked.push(clone);
                }
            }
            if picked.is_empty() {
                return Some(std::borrow::Cow::Borrowed(item));
            }

            let mut subset = item.clone();
            let bytes: u64 = picked
                .iter()
                .filter_map(|entry| entry.get("bytes").and_then(|v| v.as_u64()))
                .sum();
            subset.size = Some(bytes);
            subset.file_count = Some(picked.len() as u64);
            subset.meta.insert("entries".to_string(), serde_json::Value::Array(picked));
            subset
                .meta
                .insert("keepPath".to_string(), serde_json::json!(keep_path));
            subset.meta.insert("partialSelection".to_string(), serde_json::json!(true));
            return Some(std::borrow::Cow::Owned(subset));
        }
        self.items()
            .find(|i| i.id == id)
            .map(std::borrow::Cow::Borrowed)
    }
}

// ── builder ─────────────────────────────────────────────────────────────────

pub struct PageBuilder {
    page_id: String,
    domain: String,
    tool: String,
    kind: PageKind,
    title: String,
    subtitle: Option<String>,
    summary: Vec<SummaryCard>,
    session: Option<SessionRef>,
    capability: CapabilityInfo,
    sections: Vec<Section>,
    actions: BTreeMap<String, ActionDef>,
    warnings: Vec<Warning>,
    truncated: bool,
    render_hints: BTreeMap<String, Value>,
    /// Action ids referenced by the domain but missing from the catalog.
    /// Kept so `build()` can fail closed instead of silently dropping them.
    unknown_actions: Vec<String>,
}

impl PageBuilder {
    pub fn new(domain: &str, tool: &str, kind: PageKind, title: impl Into<String>) -> Self {
        Self {
            page_id: crate::page::new_page_id(),
            domain: domain.to_string(),
            tool: tool.to_string(),
            kind,
            title: title.into(),
            subtitle: None,
            summary: Vec::new(),
            session: None,
            capability: CapabilityInfo::default(),
            sections: Vec::new(),
            actions: BTreeMap::new(),
            warnings: Vec::new(),
            truncated: false,
            render_hints: BTreeMap::new(),
            unknown_actions: Vec::new(),
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn summary(mut self, card: SummaryCard) -> Self {
        self.summary.push(card);
        self
    }

    pub fn session(mut self, session: SessionRef) -> Self {
        self.session = Some(session);
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.capability.notes.push(note.into());
        self
    }

    pub fn warning(mut self, warning: Warning) -> Self {
        self.warnings.push(warning);
        self
    }

    pub fn truncated(mut self, truncated: bool) -> Self {
        self.truncated = truncated;
        self
    }

    pub fn render_hint(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.render_hints.insert(key.to_string(), value.into());
        self
    }

    /// Declare an action used by this page. The definition comes from the global
    /// catalog, so risk/controls stay in one place.
    pub fn action(mut self, action_id: &str) -> Self {
        if !self.actions.contains_key(action_id) {
            // 导航动作（inspect）不是执行动作，不在 catalog 里，但页面可以引用它们；
            // 它们不带任何风险控制，因此不走 `actions` 表，只作为条目动作出现。
            if crate::page::nav::is_nav(action_id) {
                return self;
            }
            match crate::actions::catalog::definition(action_id) {
                Some(def) => {
                    self.actions.insert(action_id.to_string(), def);
                }
                None => self.unknown_actions.push(action_id.to_string()),
            }
        }
        self
    }

    pub fn section(mut self, section: Section) -> Self {
        for action in &section.actions {
            self = self.action(action);
        }
        for item in &section.items {
            for action in &item.actions {
                self = self.action(action);
            }
        }
        self.sections.push(section);
        self
    }

    pub fn build(mut self) -> Result<Page, String> {
        self.sections.retain(|s| !s.is_empty());

        if !self.unknown_actions.is_empty() {
            let mut ids = self.unknown_actions.clone();
            ids.sort();
            ids.dedup();
            return Err(format!("页面引用了动作目录中不存在的动作: {}", ids.join(", ")));
        }

        // 1. unique item ids
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for section in &self.sections {
            for item in &section.items {
                if item.id.is_empty() {
                    return Err(format!("分区 {} 存在空 item id", section.id));
                }
                if !seen.insert(item.id.as_str()) {
                    return Err(format!("item id 重复: {}", item.id));
                }
            }
        }

        // 2/3. action references are subsets of the declared catalog
        for section in &self.sections {
            for action in &section.actions {
                // 导航动作不需要在 `actions` 表里（它不携带风险控制），但必须是已声明的。
                if crate::page::nav::is_nav(action) {
                    continue;
                }
                if !self.actions.contains_key(action) {
                    return Err(format!("分区 {} 引用了未声明动作 {}", section.id, action));
                }
            }
            for item in &section.items {
                for action in &item.actions {
                    if crate::page::nav::is_nav(action) {
                        continue;
                    }
                    if !self.actions.contains_key(action) {
                        return Err(format!("条目 {} 引用了未声明动作 {}", item.id, action));
                    }
                }
            }
        }

        // 4. 保留动作自动注入（G2）：把「只读不破坏」变成 build 的强制行为，
        //    而不是各域各自记得加。两条不变量：
        //      a) 有路径的条目必须能「在资源管理器中定位」——这是唯一不改变系统的
        //         快捷操作，缺了它用户只能自己去翻目录；
        //      b) 只读/受保护条目绝不能带破坏性动作——哪怕域里忘了 action_clear()，
        //         这里也会剥掉，且顺带把它变成不可勾选。
        for section in &mut self.sections {
            for item in &mut section.items {
                // 纯展示项：不补定位按钮、不可勾选。
                if item
                    .meta
                    .get("displayOnly")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    item.actions.clear();
                    item.selectable = false;
                    continue;
                }
                // blockReason 为 null 时不锁：有些域用它表达「需提权但仍可选」。
                let locked = item.readonly_reason.is_some()
                    || item
                        .meta
                        .get("blockReason")
                        .map(|value| !value.is_null())
                        .unwrap_or(false);
                if locked {
                    // 只保留只读动作（导航 + 定位/打开），其余一律剥掉。
                    item.actions.retain(|action| {
                        crate::page::nav::is_nav(action)
                            || matches!(
                                crate::actions::catalog::definition(action).map(|def| def.level.as_str()),
                                Some("L0")
                            )
                    });
                    item.selectable = false;
                    // 用户会问「为什么这一项勾不上」——必须给出可见原因，
                    // 而不是让它默默变灰。已有原因就沿用，没有就补一条通用说明。
                    if item.readonly_reason.is_none() && !item.meta.contains_key("blockReason") {
                        item.readonly_reason = Some("当前不可选".to_string());
                    }
                }
                // 不再自动补 `reveal_path`：「定位」已并入「查看」。
                // 「查看」对目录打开资源管理器、对文件用默认应用打开、
                // 其它项弹属性窗 —— 每条再挂一个"定位"按钮纯属噪音。
            }
        }
        // 5. dims
        for section in &mut self.sections {
            for item in &mut section.items {
                crate::page::dims::fill(item, section.tier);
            }
        }

        let total_items = self.sections.iter().map(|s| s.items.len()).sum();
        let mut render_hints = self.render_hints;
        render_hints
            .entry("groupBy".to_string())
            .or_insert_with(|| Value::from(vec!["risk", "state", "action"]));
        render_hints
            .entry("defaultCollapsed".to_string())
            .or_insert_with(|| Value::from(true));

        Ok(Page {
            schema: SCHEMA.to_string(),
            page_id: self.page_id,
            created_at: crate::paths::now_iso(),
            domain: self.domain,
            tool: self.tool,
            kind: self.kind,
            title: self.title,
            subtitle: self.subtitle,
            summary: self.summary,
            session: self.session,
            capability: self.capability,
            sections: self.sections,
            actions: self.actions,
            warnings: self.warnings,
            meta: Meta { total_items, truncated: self.truncated, render_hints },
        })
    }
}

// ── formatting helpers shared by domains ────────────────────────────────────

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

pub fn format_count(count: u64) -> String {
    // Group with thin separators for legibility in a dense table.
    let text = count.to_string();
    let mut out = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index > 0 && (text.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}