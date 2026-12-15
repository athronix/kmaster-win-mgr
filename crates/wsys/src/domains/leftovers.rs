//! `leftovers` domain: application leftovers from uninstalled programs.
//!
//! On Windows `ApplicationLeftoverService::scan()` reports `supported=false` with
//! an empty candidate list, because there is no trustworthy catalog of "what an
//! uninstalled program left behind" without guessing. The honest page is therefore
//! a **capability report**, not an empty result that looks like "your machine is
//! clean".
//!
//! This module exists so the feature is *visible and explainable* instead of
//! silently missing from the tool list — an agent asked "clean leftovers" gets a
//! page that says why it cannot, plus where to go instead.

use mangodisk_core::{ApplicationLeftoverScanResult, ApplicationLeftoverService};
use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{
    format_bytes, format_count, Item, Page, PageBuilder, PageKind, Section, SessionRef,
    SummaryCard, Tier, Warning,
};

pub fn scan(args: &Value) -> WsysResult<Page> {
    // Windows 上 Core 的 `scan()` 要跑 **39 秒**才返回 `supported=false` ——
    // 那 39 秒是在枚举卸载残留候选，然后发现"留下的目录和用户自己的数据
    // 无法可靠区分"。平台能力是编译期已知的，没必要每次都陪着空等。
    //
    // 默认直接给能力报告（0 秒）；`probe=true` 可以强制真扫，
    // 万一将来 Core 支持了这个平台，用它验证。
    let probe = args.get("probe").and_then(|v| v.as_bool()).unwrap_or(false);
    #[cfg(windows)]
    {
        if !probe {
            return Ok(unsupported_page());
        }
    }
    let _ = probe;
    let result = ApplicationLeftoverService::scan().map_err(WsysError::from_core)?;
    build_page(&result)
}

/// 「本平台不支持」的能力报告页 —— 不依赖 Core，因此是即时返回的。
///
/// 内容和 `build_page` 的 `!supported` 分支保持一致（那是真扫过一次之后的
/// 结论文案）；之所以单独写一份，是因为构造一个 `ApplicationLeftoverScanResult`
/// 既要等 Core 跑完、又要依赖它的内部字段。
fn unsupported_page() -> Page {
    PageBuilder::new("leftovers", "leftovers_scan", PageKind::Scan, "应用残留")
        .subtitle("当前平台不支持残留扫描")
        .summary(SummaryCard::new("supported", "平台支持", "否", Tier::Gray))
        .session(SessionRef {
            scan_id: None,
            revision: None,
            plan_id: None,
            expires_at: None,
            extra: std::collections::BTreeMap::from([(
                "supported".to_string(),
                json!(false),
            )]),
        })
        .warning(Warning::new(
            "unsupported",
            "Windows 上没有可靠的「残留」判定依据：卸载后留下的目录与用户自己创建的数据无法区分，猜测式清理会误删",
        ))
        .note("这一页不扫描磁盘（因此是即时返回的）。要看真扫的结论，用 probe=true。")
        .section(
            Section::new("capability", "能力说明", Tier::Gray)
                .item(
                    Item::new("leftovers:capability", "本平台不支持应用残留扫描")
                        .detail("本机不提供这项数据；这是设计取舍，不是故障")
                        .tag("不可用", Tier::Gray)
                        .readonly("无需操作"),
                )
                .item(
                    Item::new("leftovers:alternative-1", "改用「应用管理」清理残留登记项")
                        .detail("已卸载程序留下的注册表登记项可以在应用页面上清理（L6，一次确认 + 备份）")
                        .tag("建议", Tier::Blue)
                        .readonly("这是信息提示"),
                )
                .item(
                    Item::new("leftovers:alternative-2", "用「磁盘分析」逐目录确认")
                        .detail("对 %APPDATA% / %LOCALAPPDATA% / Program Files 做空间分析，看清每个目录的大小再决定")
                        .tag("建议", Tier::Blue)
                        .readonly("这是信息提示"),
                ),
        )
        .build()
        .expect("能力报告页的字段都是常量，构建不会失败")
}

fn build_page(result: &ApplicationLeftoverScanResult) -> WsysResult<Page> {
    let mut builder = PageBuilder::new(
        "leftovers",
        "leftovers_scan",
        PageKind::Scan,
        "应用残留",
    )
    .subtitle(if result.supported {
        format!(
            "{} 个候选 · {} 个文件 · 约 {}",
            format_count(result.candidates.len() as u64),
            format_count(result.total_file_count),
            format_bytes(result.total_bytes)
        )
    } else {
        "当前平台不支持残留扫描".to_string()
    })
    .summary(SummaryCard::new(
        "supported",
        "平台支持",
        if result.supported { "是" } else { "否" },
        if result.supported { Tier::Green } else { Tier::Gray },
    ))
    .session(SessionRef {
        scan_id: None,
        revision: Some(format!("leftovers-{}", result.scanned_at_ms)),
        plan_id: None,
        expires_at: None,
        extra: std::collections::BTreeMap::from([(
            "supported".to_string(),
            json!(result.supported),
        )]),
    });

    if !result.supported {
        // The important part: say what the user should do instead.
        builder = builder
            .warning(Warning::new(
                "unsupported",
                "Windows 上没有可靠的「残留」判定依据：卸载后留下的目录与用户自己创建的数据无法区分，猜测式清理会误删",
            ))
            .section(
                Section::new("capability", "能力说明", Tier::Gray)
                    .item(
                        Item::new("leftovers:capability", "本平台不支持应用残留扫描")
                            .detail("本机不提供这项数据；这是设计取舍，不是故障")
                            .tag("不可用", Tier::Gray)
                            .readonly("无需操作"),
                    )
                    .item(
                        Item::new("leftovers:alternative-1", "改用「应用管理」清理残留登记项")
                            .detail("已卸载程序留下的注册表登记项可以在应用页面上清理（L6，一次确认 + 备份）")
                            .tag("建议", Tier::Blue)
                            .readonly("这是信息提示"),
                    )
                    .item(
                        Item::new("leftovers:alternative-2", "用「磁盘分析」逐目录确认")
                            .detail("对 %APPDATA% / %LOCALAPPDATA% / Program Files 做空间分析，看清每个目录的大小再决定")
                            .tag("建议", Tier::Blue)
                            .readonly("这是信息提示"),
                    ),
            );
    } else {
        builder = builder.warning(Warning::new(
            "not-wired",
            "该平台支持残留扫描，但本构建尚未接入清除动作通道",
        ));
    }

    if result.access_limited {
        builder = builder.warning(Warning::new(
            "access-limited",
            "部分位置无权限读取，结果可能不完整（请以管理员身份重新运行）",
        ));
    }

    builder.build().map_err(WsysError::internal)
}