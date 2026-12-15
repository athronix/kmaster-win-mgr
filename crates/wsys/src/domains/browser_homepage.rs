//! `browser_homepage` domain: 读取与修改各浏览器的**默认首页**。
//!
//! 为什么单独做：`mangodisk-core` 的 `SystemSettingsService` 管的是
//! `windows.*` 系统设置（注册表 / 组策略那一层），浏览器首页存在**各自的
//! 配置文件**里，跟系统设置是两套东西，塞进 settings 会让两边都变形。
//!
//! 支持的浏览器分两类：
//!
//! * **Chromium 系**（Chrome / Edge / Brave / Vivaldi / Opera）
//!   配置在 `<user-data-dir>/<Profile>/Preferences`，是 JSON。
//!   首页相关的键：`homepage`、`homepage_is_newtabpage`、`session.startup_urls`。
//! * **Firefox**：配置在 `Profiles/<xxx>/prefs.js`，是 `user_pref("k", v);` 形式的文本。
//!
//! 两条铁律：
//! 1. **只读扫描**（`browser_homepage_scan`），写入必须走审批（`browser_homepage_set`）。
//! 2. 写入前**必须备份**原文件 —— 首页是用户自己的配置，改坏了要能退回去。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    Item, Page, PageBuilder, PageKind, Section, SessionRef, SummaryCard, Tier, Warning,
};

const SCAN_HANDLE: &str = "homepageScanId";

/// 支持的浏览器。`rel` 相对 `%LOCALAPPDATA%`（`local = true`）或 `%APPDATA%`。
struct Spec {
    id: &'static str,
    name: &'static str,
    local: bool,
    rel: &'static str,
    process: &'static str,
    kind: Kind,
    /// HKLM 下的组策略键。Chromium 系的首页设置被 Secure Preferences 的 HMAC 保护，
    /// 直接改配置文件会被浏览器启动时重置；策略是另一层，优先级最高、运行中立即生效。
    policy: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chromium,
    Firefox,
}

const SPECS: &[Spec] = &[
    Spec {
        id: "chrome",
        name: "Google Chrome",
        local: true,
        rel: "Google\\Chrome\\User Data",
        process: "chrome",
        kind: Kind::Chromium,
        policy: Some("SOFTWARE\\Policies\\Google\\Chrome"),
    },
    Spec {
        id: "edge",
        name: "Microsoft Edge",
        local: true,
        rel: "Microsoft\\Edge\\User Data",
        process: "msedge",
        kind: Kind::Chromium,
        policy: Some("SOFTWARE\\Policies\\Microsoft\\Edge"),
    },
    Spec {
        id: "brave",
        name: "Brave",
        local: true,
        rel: "BraveSoftware\\Brave-Browser\\User Data",
        process: "brave",
        kind: Kind::Chromium,
        policy: Some("SOFTWARE\\Policies\\BraveSoftware\\Brave"),
    },
    Spec {
        id: "vivaldi",
        name: "Vivaldi",
        local: true,
        rel: "Vivaldi\\User Data",
        process: "vivaldi",
        kind: Kind::Chromium,
        policy: Some("SOFTWARE\\Policies\\Vivaldi"),
    },
    Spec {
        id: "opera",
        name: "Opera",
        local: false,
        rel: "Opera Software\\Opera Stable",
        process: "opera",
        kind: Kind::Chromium,
        policy: Some("SOFTWARE\\Policies\\Opera Software\\Opera"),
    },
    Spec {
        id: "firefox",
        name: "Mozilla Firefox",
        local: false,
        rel: "Mozilla\\Firefox",
        process: "firefox",
        kind: Kind::Firefox,
        policy: Some("SOFTWARE\\Policies\\Mozilla\\Firefox"),
    },
];

/// 一个浏览器的某个 profile 的首页现状。
struct Entry {
    browser_id: &'static str,
    browser_name: &'static str,
    profile: String,
    config_path: PathBuf,
    homepage: Option<String>,
    /// Chromium 的「启动时打开」列表（和 homepage 是两个不同的设置）
    startup_urls: Vec<String>,
    /// 浏览器进程是否在跑（在跑的话写了会被覆盖）
    running: bool,
    /// 组策略指定的启动页（如果设了）。策略不写进 Preferences，
    /// 所以首页读出来是空的、但浏览器实际会打开策略里的地址 ——
    /// 不读这个字段的话，页面会一直显示"未设置"。
    policy_urls: Option<Vec<String>>,
    /// 这些设置是否被浏览器的 HMAC 校验保护（Chromium 系会）
    ///
    /// 受保护时**改文件无效**：浏览器启动时校验 `Secure Preferences` 里的 MAC，
    /// 对不上就判为篡改，把值重置成默认。所以这种条目不能提供写入动作 ——
    /// 给一个点了没效果的按钮比不给更糟。
    secured: bool,
}

/// 检测这个 profile 的「首页 / 启动页」设置是否被 HMAC 保护。
///
/// Chromium 系（Chrome / Edge / Brave / Vivaldi）把这类安全相关设置记在
/// 同目录的 `Secure Preferences` 里，并在 `protection.macs` 下存一份校验值。
/// 实测本机 Edge：`protection.macs` 里明确含 `session` 和 `homepage`，
/// 而且还有 Windows 特有的 `*_edge_enclave` 加密字段 —— 外部改 `Preferences`
/// 之后，Edge 下次启动就把 `session` 整个重置成 `{"restore_on_startup":5}`
/// （5 = 打开新标签页），改动一点没留下。
fn is_secured(dir: &Path) -> bool {
    let secure = dir.join("Secure Preferences");
    let Ok(text) = std::fs::read_to_string(secure) else {
        // 没有这个文件：要么不是 Chromium，要么保护未启用
        return false;
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        // 文件在但读不懂 —— 保守地当成受保护，不冒险声称能改
        return true;
    };
    let Some(macs) = root.get("protection").and_then(|p| p.get("macs")) else {
        return false;
    };
    ["session", "homepage"]
        .iter()
        .any(|key| macs.get(*key).is_some())
}

fn base_dir(local: bool) -> Option<PathBuf> {
    let var = if local { "LOCALAPPDATA" } else { "APPDATA" };
    std::env::var_os(var).map(PathBuf::from)
}

/// 调一次 `reg.exe`，返回 (是否成功, 输出)。
#[cfg(windows)]
fn reg(args: &[&str]) -> Result<(bool, String), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("调用 reg.exe 失败：{e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    Ok((
        out.status.success(),
        if out.status.success() { stdout } else { stderr },
    ))
}

/// 读策略里的「启动时打开」列表。没设策略返回 None。
fn read_policy(key: &str) -> Option<Vec<String>> {
    let base = format!("HKLM\\{key}\\RestoreOnStartupURLs");
    let (ok, text) = reg(&["query", &base]).ok()?;
    if !ok {
        return None;
    }
    // 输出形如：
    // HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Edge\RestoreOnStartupURLs
    //    1    REG_SZ    https://www.baidu.com
    let urls: Vec<String> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let name = parts.next()?;
            if name.parse::<u32>().is_err() {
                return None; // 表头行、空行
            }
            let rest: Vec<&str> = parts.collect();
            // rest = ["REG_SZ", "https://..."]；URL 里可能有空格，一起拼回来
            if rest.len() < 2 {
                return None;
            }
            Some(rest[1..].join(" "))
        })
        .collect();
    if urls.is_empty() {
        None
    } else {
        Some(urls)
    }
}

/// 通过组策略把首页设成 `url`（写 HKLM，需要管理员）。
///
/// **为什么需要这条路**：Chromium 系把 `homepage` / `session` 记进
/// `Secure Preferences` 的 HMAC 校验里，直接改 `Preferences` 会被判为篡改、
/// 浏览器启动时重置。组策略是独立的一层，优先级最高、运行中立即生效，
/// 不受那层校验约束。
///
/// **副作用要讲清楚**：策略是"由管理员强制"的语义 —— 用户之后在浏览器设置里
/// 会看到「由你的组织管理」并且改不动。想还回控制权就调 `clear_policy`。
fn write_policy(key: &str, url: &str) -> Result<Vec<String>, String> {
    let base = format!("HKLM\\{key}");
    let mut steps = Vec::new();
    let run = |args: &[&str]| -> Result<(), String> {
        let (ok, text) = reg(args)?;
        if !ok {
            return Err(format!("reg {} 失败：{}", args.get(1).unwrap_or(&""), text.trim()));
        }
        Ok(())
    };
    run(&["add", &base, "/v", "RestoreOnStartup", "/t", "REG_DWORD", "/d", "4", "/f"])?;
    steps.push("RestoreOnStartup = 4（启动时打开指定页面）".to_string());
    run(&[
        "add",
        &format!("{base}\\RestoreOnStartupURLs"),
        "/v",
        "1",
        "/t",
        "REG_SZ",
        "/d",
        url,
        "/f",
    ])?;
    steps.push(format!("RestoreOnStartupURLs\\1 = {url}"));
    run(&["add", &base, "/v", "HomepageLocation", "/t", "REG_SZ", "/d", url, "/f"])?;
    steps.push(format!("HomepageLocation = {url}"));
    Ok(steps)
}

/// 撤掉 `write_policy` 加的三个值，把控制权还给浏览器设置界面。
///
/// 只删这三个值，**不删整个策略子树** —— 用户可能还有别的策略
/// （扩展白名单、代理设置之类）挂在同一个键下面。
fn clear_policy(key: &str) -> Result<Vec<String>, String> {
    let base = format!("HKLM\\{key}");
    let targets = [
        (base.clone(), "RestoreOnStartup"),
        (format!("{base}\\RestoreOnStartupURLs"), "1"),
        (base.clone(), "HomepageLocation"),
    ];
    let mut steps = Vec::new();
    for (path, name) in targets {
        let (ok, _) = reg(&["delete", &path, "/v", name, "/f"])?;
        if ok {
            steps.push(format!("已删除 {name}"));
        }
    }
    if steps.is_empty() {
        return Err("没有找到本工具设置过的策略值（可能已经撤销过了）".to_string());
    }
    Ok(steps)
}

/// 按浏览器 id 找它的组策略键。
fn policy_key(browser_id: &str) -> Option<&'static str> {
    SPECS
        .iter()
        .find(|spec| spec.id == browser_id)
        .and_then(|spec| spec.policy)
}

/// 供 actions 层调用：通过组策略设置首页（需要管理员，调用方负责提权）。
pub fn apply_policy(browser_id: &str, url: &str) -> Result<Vec<String>, String> {
    let key = policy_key(browser_id)
        .ok_or_else(|| format!("{browser_id} 没有组策略路径，无法用这种方式设置"))?;
    write_policy(key, url)
}

/// 供 actions 层调用：撤销本工具设的组策略。
pub fn revert_policy(browser_id: &str) -> Result<Vec<String>, String> {
    let key = policy_key(browser_id).ok_or_else(|| format!("{browser_id} 没有组策略路径"))?;
    clear_policy(key)
}

/// 供扫描用：这个浏览器当前是否已经被组策略指定了启动页。
pub fn policy_homepage(browser_id: &str) -> Option<Vec<String>> {
    policy_key(browser_id).and_then(read_policy)
}

/// 一次 `tasklist` 拿到所有在跑的进程名（小写、不含 .exe）。
///
/// 不用 `windows-sys` 的 Toolhelp32 是因为那要额外开 feature、还要处理
/// 快照句柄；首页扫描是低频操作，`tasklist` 一次 200 ms 完全可以接受。
fn running_processes() -> Vec<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = std::process::Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let Ok(output) = output else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines()
            .filter_map(|line| {
                // CSV 形如 "chrome.exe","1234","Console","1","123,456 K"
                let first = line.split(',').next()?;
                let name = first.trim().trim_matches('"');
                if name.is_empty() {
                    None
                } else {
                    Some(name.trim_end_matches(".exe").to_lowercase())
                }
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Chromium 的 profile 子目录：`Default`、`Profile 1`、`Profile 2`……
fn chromium_profiles(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let is_profile = name == "Default" || name.starts_with("Profile ");
        if !is_profile {
            continue;
        }
        let prefs = path.join("Preferences");
        if prefs.is_file() {
            out.push((name, prefs));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Firefox 的 profile 目录：`Profiles/<xxx>.default-release`。
fn firefox_profiles(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let profiles = root.join("Profiles");
    let Ok(entries) = std::fs::read_dir(&profiles) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let prefs = path.join("prefs.js");
        if prefs.is_file() {
            out.push((name, prefs));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// 从 Chromium 的 Preferences JSON 里读首页。
fn read_chromium(prefs: &Path) -> (Option<String>, Vec<String>) {
    let text = std::fs::read_to_string(prefs).unwrap_or_default();
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return (None, Vec::new());
    };
    let homepage = root
        .get("homepage")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .filter(|s| !s.is_empty());
    let urls = root
        .get("session")
        .and_then(|s| s.get("startup_urls"))
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    (homepage, urls)
}

/// 从 Firefox 的 prefs.js 里读 `browser.startup.homepage`。
fn read_firefox(prefs: &Path) -> Option<String> {
    let text = std::fs::read_to_string(prefs).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with("user_pref(") {
            continue;
        }
        if !line.contains("browser.startup.homepage") {
            continue;
        }
        // user_pref("browser.startup.homepage", "https://…");
        let Some(rest) = line.splitn(2, ',').nth(1) else {
            continue;
        };
        let value = rest.trim().trim_end_matches(';').trim().trim_matches('"');
        if !value.is_empty() {
            return Some(unescape_pref(value));
        }
    }
    None
}

fn unescape_pref(value: &str) -> String {
    value
        .replace("\\\"", "\"")
        .replace("\\\\", "\\")
        .replace("\\n", "\n")
}

fn escape_pref(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn collect_entries() -> Vec<Entry> {
    let running = running_processes();
    let mut out = Vec::new();
    for spec in SPECS {
        let Some(base) = base_dir(spec.local) else {
            continue;
        };
        let root = base.join(spec.rel);
        if !root.is_dir() {
            continue;
        }
        let is_running = running.iter().any(|p| p == spec.process);
        let profiles = match spec.kind {
            Kind::Chromium => chromium_profiles(&root),
            Kind::Firefox => firefox_profiles(&root),
        };
        for (profile, path) in profiles {
            let (homepage, startup_urls) = match spec.kind {
                Kind::Chromium => read_chromium(&path),
                Kind::Firefox => (read_firefox(&path), Vec::new()),
            };
            // Secure Preferences 和 Preferences 同级
            let profile_dir = path.parent().unwrap_or(&path).to_path_buf();
            let secured = matches!(spec.kind, Kind::Chromium) && is_secured(&profile_dir);
            let policy_urls = policy_homepage(spec.id);
            out.push(Entry {
                browser_id: spec.id,
                browser_name: spec.name,
                profile,
                config_path: path,
                homepage,
                startup_urls,
                running: is_running,
                policy_urls,
                secured,
            });
        }
    }
    out
}

fn entry_token(entry: &Entry) -> String {
    // 用浏览器 + profile 组成稳定 token（同一台机器上唯一）
    format!("{}::{}", entry.browser_id, entry.profile)
}

pub fn scan(args: &Value) -> WsysResult<Page> {
    // `url` 是"想把首页改成什么"。不传就只读展示现状（条目不挂动作）。
    // 为什么不用页面输入框：`/api/execute` 的 body 只有 pageId/actionId/itemIds/dryRun，
    // 没有传额外参数的通道；而"重扫时带上新 URL"和现有 scan→plan→execute 的
    // 节奏一致，也不引入新的请求字段。
    let target_url = args
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(url) = &target_url {
        if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("about:")) {
            return Err(WsysError::invalid(
                "url 必须是以 http:// 或 https:// 开头的网址（about: 开头的内置页也支持）",
            ));
        }
    }

    let entries = collect_entries();
    let scan_id = format!("homepage-{}", chrono::Local::now().timestamp_millis());

    let configured = entries.iter().filter(|e| e.homepage.is_some()).count();
    // 统计"正在运行"的浏览器数。原来漏了 `filter(|e| e.running)` ——
    // 结果这个数等于"有配置的浏览器数"，永远显示成"全部在运行"。
    // 实测：只开了 Chrome，页面却说"2 个浏览器正在运行"。
    let running = entries
        .iter()
        .filter(|e| e.running)
        .map(|e| e.browser_id)
        .collect::<std::collections::BTreeSet<_>>()
        .len();

    let mut builder = PageBuilder::new(
        "browser",
        "browser_homepage_scan",
        PageKind::Scan,
        "浏览器首页",
    )
    .subtitle(format!(
        "{} 个浏览器配置 · 已设首页 {} · 其中 {} 个浏览器正在运行",
        entries.len(),
        configured,
        running
    ))
    .summary(SummaryCard::new("entries", "配置", entries.len() as u64, Tier::Blue))
    .summary(SummaryCard::new("configured", "已设首页", configured as u64, Tier::Green))
    .summary(SummaryCard::new(
        "running",
        "运行中",
        running as u64,
        if running > 0 { Tier::Orange } else { Tier::Green },
    ))
    .session(SessionRef {
        scan_id: None,
        revision: Some(scan_id.clone()),
        plan_id: None,
        expires_at: None,
        extra: {
            // 输入框的初始值，优先级：
            //   1. 任务里明确指定要改成什么（`url` 参数）—— 那当然填它
            //   2. 现有配置里读到的第一个首页 —— 用户大概率是在它基础上改，
            //      让他从零敲一遍网址毫无意义
            //   3. 空
            //
            // 第 2 条这里有个坑要避开：`json!(target_url)` 会把值 move 走，
            // 所以先在 `prefill_owned` 里存一份。
            let prefill_owned = target_url.clone().or_else(|| {
                entries.iter().find_map(|entry| {
                    entry
                        .homepage
                        .clone()
                        .or_else(|| entry.policy_urls.as_ref().and_then(|urls| urls.first().cloned()))
                })
            });
            let from_existing = target_url.is_none() && prefill_owned.is_some();
            // 输入框里那个值是从哪来的，必须讲明白 ——
            // 尤其是"预填了现有首页"这种情况：用户看到框里有个地址，
            // 很容易以为"已经设成这个了"，其实只是把现在的值抄过来给他改。
            //
            //   task     = 任务/调用方指定的目标地址
            //   existing = 从浏览器现有配置里读出来的当前首页
            //   none     = 空的，什么都没预填
            let (value_source, hint) = if target_url.is_some() {
                (
                    "task",
                    "这个地址来自这次任务的指定。换成别的再点「应用」，会按新地址重新扫描一遍",
                )
            } else if from_existing {
                (
                    "existing",
                    "框里这个地址是「从浏览器现有配置里读出来的当前首页」，不是要改成的新值。\
                     它只是省得你重新敲；要换就改掉再点「应用」，不改就保持原样",
                )
            } else {
                (
                    "none",
                    "现在还没有目标地址。填一个再点「应用」，会带着它重新扫描一遍，条目上就会出现修改动作",
                )
            };
            std::collections::BTreeMap::from([
                (SCAN_HANDLE.to_string(), json!(scan_id)),
                ("targetUrl".to_string(), json!(target_url)),
                // 页面头部始终给一个地址输入框。
                //
                // 早先的做法是"请带上 url 参数重新调用扫描"—— 对 MCP 调用方没问题，
                // 但用户在浏览器里看结果页时根本没法带参数，只能干看着一堆只读条目。
                // 这里把"重扫需要哪些参数、现在该填什么"告诉前端，
                // 前端自己拼一次 /api/tool 就行，不用新增后端接口。
                (
                    "rescan".to_string(),
                    json!({
                        "tool": "browser_homepage_scan",
                        "field": "url",
                        "label": "浏览器首页地址",
                        "placeholder": "https://www.baidu.com",
                        "value": prefill_owned.unwrap_or_default(),
                        "valueSource": value_source,
                        "hint": hint
                    }),
                ),
            ])
        },
    })
    .note(match &target_url {
        Some(url) => format!(
            "目标首页：{url}。首页存在各浏览器自己的配置文件里，不在系统设置中。\
             修改前会自动备份原文件；浏览器正在运行的话，退出时可能用内存里的状态覆盖你的改动，建议先关闭。"
        ),
        None => "只读浏览：还没有指定目标地址，所以条目不提供修改动作。\
                 在下面输入想设成的首页地址并点「应用」，就会带着它重新扫描一遍。"
            .to_string(),
    });

    if entries.is_empty() {
        builder = builder.section(
            Section::new("empty", "结果", Tier::Green).item(
                Item::new("browser:none", "没有找到任何浏览器配置")
                    .tag("干净", Tier::Green)
                    .readonly("未检测到 Chrome / Edge / Brave / Vivaldi / Opera / Firefox 的用户数据目录"),
            ),
        );
        return builder.build().map_err(WsysError::internal);
    }

    let mut section = Section::new("browsers", "浏览器", Tier::Blue);
    for entry in &entries {
        let token = entry_token(entry);
        // 策略不写进 Preferences —— 设了组策略之后，文件里 homepage 还是空的，
        // 但浏览器实际会打开策略里的地址。不把策略读出来，页面会一直显示"未设置"。
        let current = if let Some(urls) = &entry.policy_urls {
            format!("{}（由组策略指定）", urls.join("、"))
        } else {
            entry
                .homepage
                .clone()
                .unwrap_or_else(|| "（未设置）".to_string())
        };
        let mut detail = format!("当前首页：{current}");
        if !entry.startup_urls.is_empty() {
            detail.push_str(&format!(
                " · 启动时打开 {} 个页面",
                entry.startup_urls.len()
            ));
        }
        if entry.running {
            detail.push_str(" · 浏览器正在运行");
        }

        let mut item = Item::new(format!("homepage:{token}"), format!("{} · {}", entry.browser_name, entry.profile))
            .detail(detail)
            .path(entry.config_path.to_string_lossy().to_string())
            .tag(entry.browser_id, Tier::Blue)
            .meta("token", json!(token))
            .meta("browserId", json!(entry.browser_id))
            .meta("profile", json!(entry.profile))
            .meta("configPath", json!(entry.config_path.to_string_lossy()))
            .meta("currentHomepage", json!(entry.homepage))
            .meta("startupUrls", json!(entry.startup_urls))
            .meta("requiresClose", json!(entry.running))
            .meta("homepageScanId", json!(scan_id))
            .meta("targetUrl", json!(target_url));

        // 「需先关闭」只在真的会写文件的时候才有意义。
        if entry.running && !entry.secured {
            item = item.tag("需先关闭", Tier::Orange);
        }
        if entry.secured {
            item = item.tag("受保护", Tier::Gray);
        }
        item = item.meta("policyUrls", json!(entry.policy_urls));

        // 只有指定了目标地址才给"设置"动作 —— 没指定时这一页是纯只读视图。
        if let Some(url) = &target_url {
            if entry.secured {
                // Chromium 系把首页/启动页记进 Secure Preferences 的 HMAC 校验，
                // 直接改 Preferences 会被浏览器启动时重置。改走组策略（需要管理员）。
                let already = entry
                    .policy_urls
                    .as_ref()
                    .map(|urls| urls.iter().any(|u| u == url))
                    .unwrap_or(false);
                item = item.meta("writeBlocked", json!("secure-preferences"));
                if already {
                    item = item.tag("已由策略设置", Tier::Green);
                } else {
                    item = item
                        .tag("需组策略", Tier::Orange)
                        .action("browser_homepage_policy");
                }
            } else if entry.homepage.as_deref() == Some(url.as_str()) {
                item = item.tag("已是该地址", Tier::Green).readonly("当前首页就是这个地址，无需改动");
            } else {
                item = item.action("browser_homepage_set");
            }
        }
        // 只要已经设过策略，就随时提供"撤销"入口 —— 那是把控制权还给用户的
        // 正向操作，不该依赖这次扫描有没有带 url。
        if entry.policy_urls.is_some() {
            item = item.action("browser_homepage_policy_clear");
        }
        section = section.item(item);
    }
    builder = builder.section(section);

    if entries.iter().any(|e| e.secured) {
        builder = builder.warning(Warning::new(
            "secured",
            "Chrome / Edge / Brave / Vivaldi 用 `Secure Preferences` 里的 HMAC 校验「首页 / 启动页」这类设置，\
             直接改配置文件会在它们下次启动时被重置（实测 Edge 约 1 分钟后就把 session 清回新标签页）。\
             所以这些浏览器改走「Windows 组策略」：策略写进 HKLM，优先级最高、运行中立即生效，\
             是唯一能真正落地的途径。代价是要管理员权限（会弹 UAC），而且策略是强制的 —— \
             设置后浏览器里会显示「由你的组织管理」、在设置界面改不动；要还回控制权请点「撤销首页组策略」。",
        ));
    }

    // 只有"会写文件且正在运行"的条目才需要这条警告 —— 走组策略的条目不受运行状态影响。
    if entries.iter().any(|e| e.running && !e.secured) {
        builder = builder.warning(Warning::new(
            "running",
            "有浏览器正在运行：写入配置文件后，退出浏览器时可能被内存状态覆盖。建议先关闭对应浏览器再执行。",
        ));
    }

    builder.build().map_err(WsysError::internal)
}

/// 把 Chromium 的 Preferences 里首页相关键改掉。返回备份路径。
fn write_chromium(prefs: &Path, url: &str) -> Result<PathBuf, String> {
    // 纵深防御：扫描页已经不给受保护的条目挂动作了，但执行通道仍可能带着
    // 一个旧的 approvalId 进来（比如页面在加这层检查之前生成的）。
    // 与其写进去等浏览器下次启动悄悄重置，不如当场拒绝并说清楚。
    let profile_dir = prefs.parent().unwrap_or(prefs);
    if is_secured(profile_dir) {
        return Err(
            "这个浏览器的首页设置受 HMAC 保护（Secure Preferences），直接改配置文件会被它\
             在下次启动时重置回默认。请用浏览器自己的设置界面改，或改用组策略（需管理员）。"
                .to_string(),
        );
    }
    let text = std::fs::read_to_string(prefs).map_err(|e| format!("读取配置失败：{e}"))?;
    let mut root: Value =
        serde_json::from_str(&text).map_err(|e| format!("配置不是合法 JSON：{e}"))?;
    let backup = backup_file(prefs)?;

    let obj = root
        .as_object_mut()
        .ok_or_else(|| "配置根节点不是对象".to_string())?;
    obj.insert("homepage".into(), json!(url));
    obj.insert("homepage_is_newtabpage".into(), json!(false));
    // 启动时也打开同一页 —— 否则用户改了"首页"却发现打开浏览器还是新标签页
    let session = obj
        .entry("session")
        .or_insert_with(|| json!({}));
    if let Some(session_obj) = session.as_object_mut() {
        session_obj.insert("startup_urls".into(), json!([url]));
        session_obj.insert("restore_on_startup".into(), json!(4)); // 4 = 打开指定页面
    }

    let pretty = serde_json::to_string_pretty(&root).map_err(|e| format!("序列化失败：{e}"))?;
    std::fs::write(prefs, pretty).map_err(|e| format!("写入配置失败：{e}"))?;
    Ok(backup)
}

/// 把 Firefox 的 prefs.js 里 `browser.startup.homepage` 改掉。返回备份路径。
fn write_firefox(prefs: &Path, url: &str) -> Result<PathBuf, String> {
    let text = std::fs::read_to_string(prefs).map_err(|e| format!("读取配置失败：{e}"))?;
    let backup = backup_file(prefs)?;
    let new_line = format!(
        "user_pref(\"browser.startup.homepage\", \"{}\");",
        escape_pref(url)
    );

    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in text.lines() {
        if line.trim().starts_with("user_pref(") && line.contains("browser.startup.homepage") {
            if !replaced {
                lines.push(new_line.clone());
                replaced = true;
            }
            // 重复的定义直接丢掉（prefs.js 里后出现的生效，留着会打架）
            continue;
        }
        lines.push(line.to_string());
    }
    if !replaced {
        lines.push(new_line);
    }
    let joined = if lines.is_empty() {
        String::new()
    } else {
        let mut s = lines.join("\n");
        s.push('\n');
        s
    };
    std::fs::write(prefs, joined).map_err(|e| format!("写入配置失败：{e}"))?;
    Ok(backup)
}

/// 备份到同目录，文件名带时间戳。返回备份文件的完整路径。
fn backup_file(path: &Path) -> Result<PathBuf, String> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".to_string());
    let backup = path.with_file_name(format!("{file_name}.wsys-backup-{stamp}"));
    std::fs::copy(path, &backup).map_err(|e| format!("备份失败：{e}"))?;
    Ok(backup)
}

/// 执行体：把选定条目的首页改成 `url`。
///
/// 由 `actions::runners` 调用，**只做文件写入** —— 审批 / 演练 / 页面会话
/// 那些门禁都在外层，不在这里重复实现。
pub fn apply(items: &[Item], url: &str) -> Vec<(String, String)> {
    let mut results = Vec::new();
    for item in items {
        let token = item
            .meta
            .get("token")
            .and_then(|v| v.as_str())
            .unwrap_or(&item.id)
            .to_string();
        let browser_id = item
            .meta
            .get("browserId")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let path = item
            .meta
            .get("configPath")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if path.is_empty() {
            results.push((token, "失败：条目上缺少配置文件路径".to_string()));
            continue;
        }
        let config = PathBuf::from(&path);
        let outcome = match SPECS.iter().find(|s| s.id == browser_id) {
            Some(spec) => match spec.kind {
                Kind::Chromium => write_chromium(&config, url),
                Kind::Firefox => write_firefox(&config, url),
            },
            None => Err(format!("未知浏览器：{browser_id}")),
        };
        match outcome {
            Ok(backup) => results.push((
                token,
                format!("已写入；原文件备份在 {}", backup.to_string_lossy()),
            )),
            Err(message) => results.push((token, format!("失败：{message}"))),
        }
    }
    results
}