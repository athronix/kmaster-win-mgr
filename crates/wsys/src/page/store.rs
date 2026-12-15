//! In-memory pages, approvals and jobs.
//!
//! Pages are intentionally **not** persisted: a page describes a live scan
//! session held by `mangodisk-core` in this process, so a page that survives a
//! restart would point at sessions that no longer exist. Approvals *are*
//! persisted so that (a) the TTL/one-shot rules survive a crash, and (b) a CLI
//! invoked later can consume an approval created by the page.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{Level, Page, Requires};

/// 页面槽位上限（默认 64）。可用 `WSYS_MAX_PAGES` 覆盖。
pub fn max_pages() -> usize {
    std::env::var("WSYS_MAX_PAGES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n >= 1 && n <= 1024)
        .unwrap_or(64)
}

/// 任务槽位上限（默认 64）。可用 `WSYS_MAX_JOBS` 覆盖。
pub fn max_jobs() -> usize {
    std::env::var("WSYS_MAX_JOBS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n >= 1 && n <= 1024)
        .unwrap_or(64)
}

/// 审批单 TTL（默认 10 分钟）。可用 `WSYS_APPROVAL_TTL_SECS` 覆盖。
pub fn approval_ttl() -> Duration {
    let secs = std::env::var("WSYS_APPROVAL_TTL_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&s| s >= 60 && s <= 3600)
        .unwrap_or(600);
    Duration::from_secs(secs)
}

/// 单次操作字节上限（默认 50 GiB）。可用 `WSYS_MAX_ACTION_BYTES` 覆盖。

// ── approvals ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Pending,
    Approved,
    Rejected,
    Consumed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub id: String,
    pub page_id: String,
    pub action_id: String,
    pub item_ids: Vec<String>,
    pub level: Level,
    pub requires: Requires,
    pub item_count: usize,
    pub total_bytes: u64,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
    pub state: ApprovalState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typed_text: Option<String>,
}

impl Approval {
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalTicket {
    pub approval_id: String,
    pub action_id: String,
    pub level: Level,
    pub level_name: &'static str,
    pub requires: Requires,
    pub item_count: usize,
    pub total_bytes: u64,
    pub expires_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_confirm: Option<String>,
}

// ── jobs ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionItemResult {
    pub item_id: String,
    pub name: String,
    /// success | warn | fail | error
    pub kind: String,
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub released_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    /// Which implementation handled it (`core:CleanupService`,
    /// `shell:explorer`, …). Lets a user/report trace a result to its code path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub job_id: String,
    pub page_id: String,
    pub action_id: String,
    pub state: JobState,
    pub done: usize,
    pub total: usize,
    pub dry_run: bool,
    pub message: String,
    pub started_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    pub results: Vec<ActionItemResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<serde_json::Value>,
}

// ── store ───────────────────────────────────────────────────────────────────

pub struct Store {
    pages: Mutex<BTreeMap<String, Page>>,
    page_order: Mutex<Vec<String>>,
    approvals: Mutex<BTreeMap<String, Approval>>,
    jobs: Mutex<BTreeMap<String, JobRecord>>,
    job_order: Mutex<Vec<String>>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

static STORE: OnceLock<Store> = OnceLock::new();

pub fn global() -> &'static Store {
    STORE.get_or_init(|| {
        let store = Store {
            pages: Mutex::new(BTreeMap::new()),
            page_order: Mutex::new(Vec::new()),
            approvals: Mutex::new(BTreeMap::new()),
            jobs: Mutex::new(BTreeMap::new()),
            job_order: Mutex::new(Vec::new()),
        };
        store.load_approvals();
        store
    })
}

/// 页面内容的稳定摘要（**只包含"用户看到的东西"**）。
///
/// 刻意排除：`pageId`（它就是由摘要算出来的）、`createdAt`、时间戳类字段——
/// 否则同一份数据每次扫描都会得到新 id，"内容寻址"就失效了。
///
/// 包含：工具/域/标题/摘要卡、会话句柄、每个分区与条目的可见属性、动作列表。
/// 这些正是"用户在页面上做的决策所依据的东西"，它们变了就不该复用旧页面。
pub fn content_digest(page: &Page) -> String {
    let mut hasher = blake3::Hasher::new();
    let mut feed = |tag: &str, value: &str| {
        hasher.update(tag.as_bytes());
        hasher.update(b"\x1f");
        hasher.update(value.as_bytes());
        hasher.update(b"\x1e");
    };

    feed("domain", &page.domain);
    feed("tool", &page.tool);
    feed("kind", &format!("{:?}", page.kind));
    feed("title", &page.title);
    feed("subtitle", page.subtitle.as_deref().unwrap_or(""));
    for card in &page.summary {
        feed("summary", &format!("{}|{}|{:?}", card.key, card.value, card.tier));
    }
    if let Some(session) = &page.session {
        feed(
            "session",
            &format!(
                "{:?}|{:?}|{:?}",
                session.scan_id, session.revision, session.plan_id
            ),
        );
        for (key, value) in &session.extra {
            feed("session-extra", &format!("{key}={value}"));
        }
    }
    for section in &page.sections {
        feed("section", &format!("{}|{}|{:?}", section.id, section.title, section.tier));
        for action in &section.actions {
            feed("section-action", action);
        }
        for item in &section.items {
            feed(
                "item",
                &format!(
                    "{}|{}|{:?}|{:?}|{}|{}|{:?}",
                    item.id,
                    item.name,
                    item.size,
                    item.file_count,
                    item.selectable,
                    item.default_selected,
                    item.readonly_reason
                ),
            );
            let mut actions = item.actions.clone();
            actions.sort();
            for action in &actions {
                feed("item-action", action);
            }
            for tag in &item.tags {
                feed("item-tag", &format!("{}|{:?}", tag.text, tag.tier));
            }
            if let Some(path) = &item.path {
                feed("item-path", path);
            }
        }
    }
    hasher.finalize().to_hex().to_string()
}
/// 这些工具的页面是"看一眼就够"的，用户不会回到上一次的结果。
///
/// 不特殊处理的话，每调一次就多占一个槽位：实测连续调 `page_list` 十几次就把
/// 64 个槽位填满，把真正的扫描结果挤出去 —— 于是"清理页面"这个动作本身
/// 反而让页面变多。这也是「page_close 越清越多」的真因。
///
/// 处理方式：publish 时先把**同一个工具**的旧页面清掉，保证一工具最多一页。
/// 注意只清同工具 —— `page_get` 看过的页面不该被 `page_list` 顶掉。
const EPHEMERAL_TOOLS: &[&str] = &[
    "page_list",
    "page_get",
    "page_close",
    "session_status",
    "conformance_run",
    "history_list",
];

impl Store {
    // pages ─────────────────────────────────────────────────────────────────

    /// 发布页面（**内容寻址**，G10）。
    ///
    /// 页面 id 由内容摘要决定，所以：
    /// * 同一份数据重复扫描 → 同一个 id → **复用**，不占新槽位、旧链接仍然有效；
    /// * 数据变了 → 新 id，旧页面保留（用户可能还在看它）。
    ///
    /// 复用时不重复登记顺序，否则同一 id 会把 64 个槽位吃掉两次。
    pub fn publish(&self, mut page: Page) -> String {
        // 瞬态页面：同一工具只留最新一页（见 EPHEMERAL_TOOLS 的说明）。
        if EPHEMERAL_TOOLS.contains(&page.tool.as_str()) {
            let stale: Vec<String> = {
                let pages = self.pages.lock().unwrap();
                pages
                    .iter()
                    .filter(|(_, p)| p.tool == page.tool)
                    .map(|(key, _)| key.clone())
                    .collect()
            };
            if !stale.is_empty() {
                {
                    let mut pages = self.pages.lock().unwrap();
                    for key in &stale {
                        pages.remove(key);
                    }
                }
                {
                    let mut order = self.page_order.lock().unwrap();
                    order.retain(|key| !stale.contains(key));
                }
                // 绑在旧页面上的审批与任务都不再可达
                self.approvals
                    .lock()
                    .unwrap()
                    .retain(|_, approval| !stale.contains(&approval.page_id));
                self.jobs
                    .lock()
                    .unwrap()
                    .retain(|_, job| !stale.contains(&job.page_id));
            }
        }

        let digest = content_digest(&page);
        let mut id = format!("pg_{}", &digest[..16]);

        // 同一 id 但摘要不同 = 64 位前缀碰撞（极罕见）。宁可换个 id，也不能让
        // 两个不同内容共用一个链接 —— 那样审批票据会对错页面生效。
        {
            let pages = self.pages.lock().unwrap();
            if let Some(existing) = pages.get(&id) {
                if content_digest(existing) == digest {
                    // 完全相同的页面：直接复用（保持 createdAt 原值，链接稳定）。
                    return id;
                }
                let mut suffix = 2u32;
                loop {
                    let candidate = format!("pg_{}-{suffix}", &digest[..16]);
                    if !pages.contains_key(&candidate) {
                        id = candidate;
                        break;
                    }
                    suffix += 1;
                }
            }
        }

        page.page_id = id.clone();
        {
            let mut pages = self.pages.lock().unwrap();
            pages.insert(id.clone(), page);
        }
        let mut order = self.page_order.lock().unwrap();
        order.push(id.clone());
        while order.len() > max_pages() {
            let evicted = order.remove(0);
            self.pages.lock().unwrap().remove(&evicted);
            // 页面被挤出后，绑在它上面的审批与任务都不再可达。
            self.approvals.lock().unwrap().retain(|_, approval| approval.page_id != evicted);
            self.jobs.lock().unwrap().retain(|_, job| job.page_id != evicted);
        }
        id
    }

    /// 关闭一个页面并清掉绑定它的审批与任务，返回被清掉的条目数。
    ///
    /// 顺序很重要：先从 `pages` 移除，再清 `page_order`，最后清审批/任务 ——
    /// 反过来的话中途失败会留下"页面还在但审批已经没了"的中间态。
    pub fn close_page(&self, page_id: &str) -> usize {
        self.pages.lock().unwrap().remove(page_id);
        self.page_order.lock().unwrap().retain(|id| id != page_id);
        let before = self.approvals.lock().unwrap().len();
        self.approvals
            .lock()
            .unwrap()
            .retain(|_, approval| approval.page_id != page_id);
        let dropped = before - self.approvals.lock().unwrap().len();
        self.jobs.lock().unwrap().retain(|_, job| job.page_id != page_id);
        dropped
    }

    pub fn page(&self, page_id: &str) -> Option<Page> {
        self.pages.lock().unwrap().get(page_id).cloned()
    }

    pub fn replace_page(&self, page: Page) {
        let id = page.page_id.clone();
        self.pages.lock().unwrap().insert(id, page);
    }

    pub fn page_index(&self) -> Vec<serde_json::Value> {
        let pages = self.pages.lock().unwrap();
        let order = self.page_order.lock().unwrap();
        order
            .iter()
            .rev()
            .filter_map(|id| pages.get(id))
            .map(|page| {
                serde_json::json!({
                    "pageId": page.page_id,
                    "title": page.title,
                    "subtitle": page.subtitle,
                    "domain": page.domain,
                    "tool": page.tool,
                    "kind": page.kind.as_str(),
                    "createdAt": page.created_at,
                    "itemCount": page.meta.total_items,
                })
            })
            .collect()
    }

    // approvals ------------------------------------------------------------

    pub fn create_approval(
        &self,
        page: &Page,
        action_id: &str,
        item_ids: Vec<String>,
    ) -> WsysResult<Approval> {
        let def = page
            .actions
            .get(action_id)
            .ok_or_else(|| WsysError::invalid(format!("页面不存在动作 {action_id}")))?;

        let mut total_bytes = 0u64;
        let mut total_files = 0u64;
        for id in &item_ids {
            let item = page
                .find_item(id)
                .ok_or_else(|| {
                    // `group:<id>@sel=...` 解析不到，几乎都是"把整组都标成了重复项"：
                    // 没有保留项就无法安全执行，必须说清楚而不是报"条目不存在"。
                    if id.contains("@sel=") {
                        WsysError::invalid(
                            "所选重复项覆盖了该组全部副本：必须至少保留一份作为「保留项」",
                        )
                    } else {
                        WsysError::invalid(format!("条目不存在: {id}"))
                    }
                })?;
            if !item.actions.iter().any(|a| a == action_id) {
                return Err(WsysError::invalid(format!("条目 {} 不支持动作 {action_id}", item.id)));
            }
            if !item.selectable {
                return Err(WsysError::invalid(format!(
                    "条目 {} 当前不可操作：{}",
                    item.id,
                    item.readonly_reason.clone().unwrap_or_else(|| "已锁定".into())
                )));
            }
            total_bytes += item.size.unwrap_or(0);
            total_files += item.file_count.unwrap_or(0);
        }
        if item_ids.is_empty() {
            return Err(WsysError::invalid("未选择任何条目"));
        }

        let level = def.level.escalate(total_bytes, total_files);
        let requires = crate::actions::controls::requires_for(level, def.needs_admin, def.backup);
        let created = now_ms();
        let approval = Approval {
            id: format!("ap_{}", &crate::paths::random_token()[..10]),
            page_id: page.page_id.clone(),
            action_id: action_id.to_string(),
            item_ids,
            level,
            requires: requires.clone(),
            item_count: 0,
            total_bytes,
            created_at_ms: created,
            expires_at_ms: created + approval_ttl().as_millis() as u64,
            state: ApprovalState::Pending,
            decided_at_ms: None,
            typed_text: None,
        };
        let approval = Approval { item_count: approval.item_ids.len(), ..approval };
        self.approvals
            .lock()
            .unwrap()
            .insert(approval.id.clone(), approval.clone());
        self.save_approvals();
        Ok(approval)
    }

    pub fn decide(
        &self,
        approval_id: &str,
        approve: bool,
        typed_text: Option<String>,
    ) -> WsysResult<Approval> {
        let mut approvals = self.approvals.lock().unwrap();
        let record = approvals
            .get_mut(approval_id)
            .ok_or_else(|| WsysError::new(crate::error::ErrorCode::ApprovalRequired, "审批单不存在"))?;
        let now = now_ms();
        if record.expired(now) && record.state == ApprovalState::Pending {
            return Err(WsysError::new(
                crate::error::ErrorCode::ApprovalExpired,
                "审批单已过期，请重新发起",
            ));
        }
        if record.state != ApprovalState::Pending {
            return Err(WsysError::new(
                crate::error::ErrorCode::ApprovalRequired,
                format!("审批单状态为 {:?}，不能重复裁决", record.state),
            ));
        }
        if approve {
            if let Some(expected) = record.requires.type_confirm.clone() {
                let provided = typed_text.unwrap_or_default();
                if provided.trim() != expected {
                    return Err(WsysError::invalid(format!(
                        "确认文字不匹配：需要输入「{expected}」"
                    )));
                }
                record.typed_text = Some(provided);
            }
            record.state = ApprovalState::Approved;
        } else {
            record.state = ApprovalState::Rejected;
        }
        record.decided_at_ms = Some(now);
        let cloned = record.clone();
        drop(approvals);
        self.save_approvals();
        Ok(cloned)
    }

    /// Consume an approved ticket for `(page, action, items)`.
    ///
    /// One-shot: a successful return marks the record `Consumed`, so a replayed
    /// request cannot execute twice.
    pub fn consume_approval(
        &self,
        approval_id: &str,
        page_id: &str,
        action_id: &str,
        item_ids: &[String],
    ) -> WsysResult<Approval> {
        let mut approvals = self.approvals.lock().unwrap();
        let record = approvals
            .get_mut(approval_id)
            .ok_or_else(|| WsysError::new(crate::error::ErrorCode::ApprovalRequired, "审批单不存在"))?;
        if record.expired(now_ms()) {
            return Err(WsysError::new(
                crate::error::ErrorCode::ApprovalExpired,
                "审批单已过期，请重新发起",
            ));
        }
        match record.state {
            ApprovalState::Approved => {}
            ApprovalState::Rejected => {
                return Err(WsysError::new(
                    crate::error::ErrorCode::ApprovalRejected,
                    "审批已被拒绝",
                ))
            }
            ApprovalState::Consumed => {
                return Err(WsysError::new(
                    crate::error::ErrorCode::ApprovalRequired,
                    "审批单已被使用（一次性）",
                ))
            }
            ApprovalState::Pending => {
                return Err(WsysError::new(
                    crate::error::ErrorCode::ApprovalRequired,
                    "审批尚未通过",
                ))
            }
        }
        if record.page_id != page_id || record.action_id != action_id {
            return Err(WsysError::invalid("审批单与本次请求的页面/动作不匹配"));
        }
        let expected: std::collections::BTreeSet<&String> = record.item_ids.iter().collect();
        let actual: std::collections::BTreeSet<&String> = item_ids.iter().collect();
        if expected != actual {
            return Err(WsysError::invalid("审批单与本次请求的条目集合不匹配"));
        }
        record.state = ApprovalState::Consumed;
        let cloned = record.clone();
        drop(approvals);
        self.save_approvals();
        Ok(cloned)
    }

    pub fn approval(&self, id: &str) -> Option<Approval> {
        self.approvals.lock().unwrap().get(id).cloned()
    }

    fn approvals_path() -> Option<std::path::PathBuf> {
        crate::paths::state_root().ok().map(|root| root.join("approvals.json"))
    }

    fn load_approvals(&self) {
        let Some(path) = Self::approvals_path() else { return };
        let Ok(bytes) = std::fs::read(&path) else { return };
        let Ok(list) = serde_json::from_slice::<Vec<Approval>>(&bytes) else {
            log::warn!("approvals.json 解析失败，按空处理");
            return;
        };
        let now = now_ms();
        let mut approvals = self.approvals.lock().unwrap();
        for record in list {
            // Keep recent history (audit value) but drop anything older than 1h.
            if now.saturating_sub(record.created_at_ms) < 60 * 60 * 1000 {
                approvals.insert(record.id.clone(), record);
            }
        }
    }

    fn save_approvals(&self) {
        let Some(path) = Self::approvals_path() else { return };
        let list: Vec<Approval> = self.approvals.lock().unwrap().values().cloned().collect();
        match serde_json::to_vec_pretty(&list) {
            Ok(bytes) => {
                if let Err(error) = crate::paths::atomic_write(&path, &bytes) {
                    log::warn!("写入 approvals.json 失败: {error}");
                }
            }
            Err(error) => log::warn!("序列化审批单失败: {error}"),
        }
    }

    // jobs -----------------------------------------------------------------

    pub fn create_job(&self, page_id: &str, action_id: &str, total: usize, dry_run: bool) -> String {
        let job_id = format!("job_{}", &crate::paths::random_token()[..10]);
        let record = JobRecord {
            job_id: job_id.clone(),
            page_id: page_id.to_string(),
            action_id: action_id.to_string(),
            state: JobState::Running,
            done: 0,
            total,
            dry_run,
            message: "执行中".to_string(),
            started_at_ms: now_ms(),
            finished_at_ms: None,
            results: Vec::new(),
            summary: None,
        };
        self.jobs.lock().unwrap().insert(job_id.clone(), record);
        let mut order = self.job_order.lock().unwrap();
        order.push(job_id.clone());
        while order.len() > max_jobs() {
            let evicted = order.remove(0);
            self.jobs.lock().unwrap().remove(&evicted);
        }
        job_id
    }

    pub fn job(&self, job_id: &str) -> Option<JobRecord> {
        self.jobs.lock().unwrap().get(job_id).cloned()
    }

    pub fn update_job<F: FnOnce(&mut JobRecord)>(&self, job_id: &str, update: F) {
        if let Some(record) = self.jobs.lock().unwrap().get_mut(job_id) {
            update(record);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::model::{Item, PageBuilder, PageKind, Section, Tier};

    fn store() -> Store {
        Store {
            pages: Mutex::new(BTreeMap::new()),
            page_order: Mutex::new(Vec::new()),
            approvals: Mutex::new(BTreeMap::new()),
            jobs: Mutex::new(BTreeMap::new()),
            job_order: Mutex::new(Vec::new()),
        }
    }

    fn page_with(size: u64) -> Page {
        PageBuilder::new("probe", "probe_tool", PageKind::Scan, "探针页")
            .action("reveal_path")
            .section(
                Section::new("s", "s", Tier::Blue)
                    .item(Item::new("item:1", "条目").bytes(size).path("C:\\Windows".to_string())),
            )
            .build()
            .expect("probe page")
    }

    #[test]
    fn g10_digest_ignores_page_id_and_created_at() {
        // 内容寻址要求：同一份数据 → 同一摘要。id 与时间戳是"身份"和"时刻"，不是内容。
        let mut a = page_with(100);
        let mut b = page_with(100);
        a.page_id = "pg_aaaaaaaaaaaaaaaa".to_string();
        b.page_id = "pg_bbbbbbbbbbbbbbbb".to_string();
        a.created_at = "2026-01-01T00:00:00Z".to_string();
        b.created_at = "2026-12-31T23:59:59Z".to_string();
        assert_eq!(content_digest(&a), content_digest(&b));
    }

    #[test]
    fn g10_digest_changes_when_visible_content_changes() {
        let a = page_with(100);
        let b = page_with(200);
        assert_ne!(
            content_digest(&a),
            content_digest(&b),
            "大小变了就是不同页面：用户看到的数字不同"
        );
    }

    #[test]
    fn g10_publish_reuses_the_id_for_identical_content() {
        let store = store();
        let id1 = store.publish(page_with(100));
        let id2 = store.publish(page_with(100));
        assert_eq!(id1, id2, "同内容必须复用同一个 pageId");
        assert_eq!(
            store.page_order.lock().unwrap().len(),
            1,
            "复用时不能重复登记顺序（否则同一 id 会吃掉两个槽位）"
        );
        assert_eq!(store.page( &id1).expect("页面应存在").page_id, id1);
    }

    #[test]
    fn g10_publish_keeps_different_content_apart() {
        let store = store();
        let id1 = store.publish(page_with(100));
        let id2 = store.publish(page_with(200));
        assert_ne!(id1, id2, "内容不同必须给不同的 pageId");
        assert!(store.page(&id1).is_some(), "旧页面要保留：用户可能还在看");
        assert!(store.page(&id2).is_some());
    }
}
