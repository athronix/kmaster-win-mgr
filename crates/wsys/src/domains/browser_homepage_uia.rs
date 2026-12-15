//! 通过 UI Automation 模拟用户在浏览器设置页上操作，把启动页设成指定 URL。
//!
//! # 为什么必须"模拟用户"
//!
//! Chromium 系浏览器把「首页 / 启动页」这类设置存在 `Secure Preferences` 里，
//! 外面套了三层保护（普通 HMAC + encrypted_hash + Edge 专有的 enclave blob），
//! 实测三种绕过方式全部失败：改值留 MAC 会被丢弃、改值删 MAC 会被判篡改、
//! 写组策略则被微软明确排除（"适用于使用 Microsoft 帐户登录的配置文件：否"）。
//!
//! 唯一可行的是让浏览器进程**自己**写 —— 它算出来的 MAC 天然合法。
//! 具体做法是驱动它的设置页：`chrome.settingsPrivate` 那条 CDP 路走不通
//! （默认 profile 禁止远程调试，短路径绕过会毁 profile），
//! 所以退到最朴素的 UI Automation：点单选按钮、填输入框、按确认。
//!
//! # 实测出来的四个坑（脚本里都有注释）
//!
//! 1. 必须加 `--force-renderer-accessibility`，否则 UIA 树里只有 Pane
//! 2. `exit_type` 是 `Crashed` 时，浏览器启动会弹"还原页面"并覆盖 startup_urls
//! 3. 浏览器关闭后可能驻留后台，没退干净就不是冷启动，配置不生效
//! 4. 列表项末尾的「更多操作」不支持 InvokePattern，只能用坐标点击
//!
//! # Chromium 与 Edge 的能力差异
//!
//! Edge 的设置页把 DOM 暴露到了 UIA（微软定制），Chrome 的 `chrome://settings`
//! 只暴露浏览器外壳（地址栏、标签栏），读不到任何一个设置控件。
//! 所以 Edge 能走完整自动化，Chrome 只能把设置页打开到用户面前。

use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    Item, Page, PageBuilder, PageKind, Section, SessionRef, Tier, Warning,
};

/// 支持的浏览器。`exe` 是绝对路径（可能为空，表示没装），
/// `user_data` 是 profile 根目录，脚本要读它下面的 `Default\Secure Preferences`。
pub(crate) struct Target {
    pub id: &'static str,
    pub name: &'static str,
    pub exe: &'static str,
    pub user_data_rel: &'static str,
    pub local: bool,
    pub process: &'static str,
    pub settings_url: &'static str,
    /// Chrome 的 WebUI 不暴露 UIA，只能把设置页打开给人看
    pub can_automate: bool,
}

pub(crate) const TARGETS: &[Target] = &[
    Target {
        id: "edge",
        name: "Microsoft Edge",
        exe: r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        user_data_rel: r"Microsoft\Edge\User Data",
        local: true,
        process: "msedge",
        settings_url: "edge://settings/startHomeTNP",
        can_automate: true,
    },
    Target {
        id: "chrome",
        name: "Google Chrome",
        exe: r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        user_data_rel: r"Google\Chrome\User Data",
        local: true,
        process: "chrome",
        settings_url: "chrome://settings/onStartup",
        can_automate: false,
    },
];

pub(crate) fn input_spec() -> Value {
    json!({
        "type": "object",
        "properties": {
            "browser": {
                "type": "string",
                "enum": ["edge", "chrome", "all"],
                "description": "目标浏览器：edge / chrome / all。默认 edge"
            },
            "url": {
                "type": "string",
                "description": "要设为启动页的网址，必须 http:// 或 https:// 开头，例如 https://www.baidu.com"
            }
        },
        "required": ["url"]
    })
}

/// 解析 `%LOCALAPPDATA%`（或 `%APPDATA%`）拼出 profile 根目录。
pub(crate) fn user_data_dir(t: &Target) -> Option<std::path::PathBuf> {
    let base = if t.local {
        std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
    } else {
        std::env::var_os("APPDATA").map(std::path::PathBuf::from)
    }?;
    Some(base.join(t.user_data_rel))
}

/// 读 `Default\Secure Preferences` 里 `session` 段，返回 `(restore_on_startup, startup_urls)`。
pub(crate) fn read_startup(t: &Target) -> Option<(Option<u64>, Vec<String>)> {
    let path = user_data_dir(t)?.join("Default").join("Secure Preferences");
    let text = std::fs::read_to_string(&path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let session = v.get("session")?;
    let restore = session.get("restore_on_startup").and_then(Value::as_u64);
    let urls = session
        .get("startup_urls")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Some((restore, urls))
}

/// `restore_on_startup` 的四个取值（官方文档）。
fn restore_label(v: Option<u64>) -> &'static str {
    match v {
        Some(5) => "打开新标签页",
        Some(1) => "还原上次会话",
        Some(4) => "打开指定页面",
        Some(6) => "还原上次会话 + 打开指定页面",
        _ => "未设置",
    }
}

pub fn set(args: &Value) -> WsysResult<Page> {
    let url = args
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| WsysError::invalid("缺少 url：要设为启动页的网址"))?
        .to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(WsysError::invalid(
            "url 必须以 http:// 或 https:// 开头（浏览器只接受网页地址作为启动页）",
        ));
    }

    let which = args
        .get("browser")
        .and_then(Value::as_str)
        .unwrap_or("edge");
    let picked: Vec<&Target> = match which {
        "all" => TARGETS.iter().collect(),
        "edge" => TARGETS.iter().filter(|t| t.id == "edge").collect(),
        "chrome" => TARGETS.iter().filter(|t| t.id == "chrome").collect(),
        other => {
            return Err(WsysError::invalid(format!(
                "browser 只能是 edge / chrome / all，收到 {other}"
            )))
        }
    };

    let mut section = Section::new(
        "targets",
        "目标浏览器",
        Tier::Orange,
    )
    .desc(format!(
        "要把启动页设为 {url}。执行时会关闭对应浏览器，做完自动再关一次，\
         期间不能正常浏览。"
    ));

    let mut any_automate = false;
    for t in &picked {
        let exe_ok = std::path::Path::new(t.exe).exists();
        let ud = user_data_dir(t);
        let ud_ok = ud.as_ref().is_some_and(|p| p.exists());
        let current = read_startup(t);

        let mut item = Item::new(t.id, t.name);

        if !exe_ok {
            item = item
                .detail("未安装：找不到可执行文件")
                .readonly("浏览器不存在，没有可操作的对象");
            section = section.item(item);
            continue;
        }
        if !ud_ok {
            item = item
                .detail("找不到 profile 目录")
                .readonly("profile 目录不存在，无法确认当前设置");
            section = section.item(item);
            continue;
        }

        let (restore, urls) = current.unwrap_or((None, Vec::new()));
        let already = urls.iter().any(|u| u.trim_end_matches('/') == url.trim_end_matches('/'));
        let detail = format!(
            "当前：{} / [{}]",
            restore_label(restore),
            urls.join(", ")
        );

        if !t.can_automate {
            // 这里**不给 action**，是刻意的。
            //
            // 脚本第一步就是"杀掉该浏览器的所有进程"。对 Chrome 来说，
            // 那会把用户正在用的所有窗口（包括跑着别的活儿的）一起关掉，
            // 而后续的自动点击又做不到 —— 只造成破坏、不解决问题。
            //
            // 所以标成只读，让人自己打开设置页手动加。
            item = item
                .detail(format!(
                    "{detail}\n{} 的设置页不向 UI Automation 暴露内容（只有浏览器外壳可读），\
                     无法自动点击。需要你在设置页里手动选「打开特定网页或一组网页」→「添加新网页」。",
                    t.name
                ))
                // tag 用「建议手动」而不是「需手动」：`dims::infer_action` 只认
                // 建议* / 可* / 无需* 开头的 tag 当分组名，其它文本会掉进
                // `actions.is_empty()` 的兜底分支，被归到「无需操作」——
                // 对"需要你自己动手"这件事是彻底的误导。
                .tag("建议手动", Tier::Orange)
                .readonly(
                    "Chrome 的设置页不暴露 UI Automation 控件，工具无法代为完成；\
                     而自动化流程会先杀掉所有 Chrome 进程，只会造成破坏",
                );
        } else if already {
            item = item
                .detail(format!("{detail}\n已经是目标网址，无需修改"))
                .tag("已符合", Tier::Green)
                .readonly("配置已经对了");
        } else {
            any_automate = true;
            item = item
                .detail(format!(
                    "{detail}\n将模拟你在设置页上的操作：关闭浏览器 → 带无障碍参数重启 → \
                     打开设置页 → 选「打开自定义网站」→ 清空旧条目 → 添加 {url} → 关闭 → 验证"
                ))
                .tag("可自动", Tier::Orange)
                .action("browser_homepage_uia_apply");
        }
        section = section.item(item);
    }

    let mut builder = PageBuilder::new(
        "browser",
        "browser_homepage_uia",
        PageKind::Scan,
        "设置浏览器启动页",
    )
    .subtitle(format!("目标网址：{url}"))
    // 执行通道（`/api/execute` 的 body）只带 pageId / actionId / itemIds / dryRun，
    // 没有传额外参数的位置，所以目标网必须从 session.extra 里取。
    .session(SessionRef {
        scan_id: None,
        revision: Some(format!("uia-{}", chrono::Local::now().timestamp_millis())),
        plan_id: None,
        expires_at: None,
        extra: {
            let mut m = std::collections::BTreeMap::new();
            m.insert("targetUrl".to_string(), json!(url));
            m.insert(
                "browserIds".to_string(),
                json!(picked.iter().map(|t| t.id).collect::<Vec<_>>()),
            );
            m
        },
    })
    .section(section);

    if any_automate {
        // `Warning` 的第一个参数会作为加粗前缀显示在页面上，所以这里写的是
        // 给人看的中文短标签，不是内部 code。
        builder = builder.warning(Warning::new(
            "会关闭浏览器",
            "这个动作会强行关闭目标浏览器（包括它正在跑的所有标签页和后台进程），\
             过程中窗口会闪烁、焦点会被抢走，全程约 30~60 秒。\
             做完会再关一次并修正崩溃标记，所以结束后要自己重新打开浏览器。",
        ));
    }
    if picked.iter().any(|t| !t.can_automate) {
        builder = builder.warning(Warning::new(
            "Chrome 需要手动",
            "Chrome 的设置页在 UI Automation 里读不到任何控件 —— 这是 Chrome WebUI 的无障碍实现问题，\
             同样的页面 Edge 可以（微软自己改造过）。组策略对它也无效（实测写入后两次冷启动都不生效）。\
             所以 Chrome 这一项工具帮不上，只能你自己在设置页里加。",
        ));
    }
    builder = builder.note(
        "为什么不直接改配置文件：浏览器把这几项设置用 HMAC + 加密哈希 + enclave 三层保护起来，\
         外部改值会被判篡改并还原。只有浏览器进程自己写出来的才被认。",
    );

    builder.build().map_err(WsysError::internal)
}
