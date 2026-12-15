//! 导出：把任意结果页落成 CSV / HTML 文件。
//!
//! 为什么是 action 而不是 tool：**写文件也是修改**。哪怕只是新增一个文件，
//! 它也会出现在磁盘上、可能覆盖同名文件 —— 所以它必须走「页面审批后执行」。
//!
//! 导出源永远取自**页面存储里的页面**（由 `pageId` 指定），不是调用方传来的数据：
//! 这样导出的内容一定和用户在页面上看到的一致，不能让调用方塞进来一份"看起来像结果"的假数据。

use serde_json::{json, Value};

use crate::error::{WsysError, WsysResult};
use crate::page::model::{format_bytes, Item, Page, PageBuilder, PageKind, Section, Tier};

pub const ACTION: &str = "export_report";

/// 支持的格式。CSV 给表处理用，HTML 给分享/归档用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    Html,
}

impl Format {
    pub fn parse(raw: Option<&str>) -> WsysResult<Self> {
        match raw.map(str::to_ascii_lowercase).as_deref() {
            Some("csv") | None => Ok(Format::Csv),
            Some("html") => Ok(Format::Html),
            Some(other) => Err(WsysError::invalid(format!(
                "format 只能是 csv 或 html（收到 {other}）"
            ))),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Html => "html",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Csv => "CSV",
            Format::Html => "HTML",
        }
    }
}

/// 生成"确认导出"页面。工具只做这一件事：让用户看清导什么、导到哪。
pub fn plan(args: &Value) -> WsysResult<Page> {
    let page_id = args
        .get("pageId")
        .and_then(|value| value.as_str())
        .ok_or_else(|| WsysError::invalid("缺少 pageId（要导出的结果页）"))?
        .to_string();

    let source = crate::page::store::global()
        .page(&page_id)
        .ok_or_else(|| {
            WsysError::new(
                crate::error::ErrorCode::SessionExpired,
                "要导出的页面不存在或已被挤出（页面最多 64 个）",
            )
        })?;

    let format = Format::parse(args.get("format").and_then(|value| value.as_str()))?;
    let rows = row_count(&source);
    let dir = export_dir()?;

    let mut builder = PageBuilder::new("export", "export_plan", PageKind::Detail, "导出报告")
        .subtitle(format!(
            "{} · {} 行 · 导出到 {}",
            format.label(),
            rows,
            dir.display()
        ))
        .summary(privacy_card("rows", "行数", rows))
        .note("导出只新增文件，不改动系统；同名文件会覆盖（文件名带时间戳，正常情况下不会冲突）。")
        .action(ACTION);

    let mut section = Section::new("source", "导出内容", Tier::Blue);
    section = section.item(
        Item::new("export:source", format!("来源页面：{}", source.title))
            .detail(format!("{} · {} · 共 {} 行", source.domain, source.tool, rows))
            .tag("只读", Tier::Gray)
            .selected_by_default(true)
            .action(ACTION)
            .meta("sourcePageId", json!(page_id))
            .meta("format", json!(format.extension())),
    );
    builder = builder.section(section);

    builder.build().map_err(WsysError::internal)
}

fn privacy_card(key: &str, label: &str, value: u64) -> crate::page::model::SummaryCard {
    crate::page::model::SummaryCard::new(key, label, value, Tier::Blue)
}

fn row_count(page: &Page) -> u64 {
    page.sections.iter().map(|section| section.items.len() as u64).sum()
}

pub fn export_dir() -> WsysResult<std::path::PathBuf> {
    let dir = crate::paths::state_root()?.join("exports");
    std::fs::create_dir_all(&dir)
        .map_err(|error| WsysError::internal(format!("创建导出目录失败: {error}")))?;
    Ok(dir)
}

/// 渲染成 CSV。列固定，便于二次处理。
pub fn render_csv(page: &Page) -> String {
    let mut out = String::from("section,itemId,name,detail,sizeBytes,fileCount,tags,status\n");
    for section in &page.sections {
        for item in &section.items {
            out.push_str(&csv_field(&section.title));
            out.push(',');
            out.push_str(&csv_field(&item.id));
            out.push(',');
            out.push_str(&csv_field(&item.name));
            out.push(',');
            out.push_str(&csv_field(item.detail.as_deref().unwrap_or("")));
            out.push(',');
            out.push_str(&item.size.unwrap_or(0).to_string());
            out.push(',');
            out.push_str(&item.file_count.unwrap_or(0).to_string());
            out.push(',');
            out.push_str(&csv_field(
                &item
                    .tags
                    .iter()
                    .map(|tag| tag.text.clone())
                    .collect::<Vec<_>>()
                    .join(" / "),
            ));
            out.push(',');
            out.push_str(&csv_field(item.status.as_deref().unwrap_or("")));
            out.push('\n');
        }
    }
    out
}

fn csv_field(raw: &str) -> String {
    let needs_quote = raw.contains(',') || raw.contains('"') || raw.contains('\n');
    if needs_quote {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw.to_string()
    }
}

/// 渲染成 HTML：单文件、无外部依赖，可离线打开。
pub fn render_html(page: &Page) -> String {
    let mut out = String::new();
    out.push_str("<!doctype html><meta charset=\"utf-8\">");
    out.push_str(&format!("<title>{}</title>", escape_html(&page.title)));
    out.push_str(
        "<style>body{font:14px/1.6 system-ui,'Segoe UI',sans-serif;margin:24px;color:#111}\
h1{font-size:20px;margin:0 0 4px}h2{font-size:15px;margin:24px 0 8px;color:#333}\
.meta{color:#666;font-size:12px;margin-bottom:16px}\
table{border-collapse:collapse;width:100%}td,th{border-bottom:1px solid #eee;padding:6px 8px;text-align:left;vertical-align:top}\
th{background:#fafafa;font-weight:600}.num{text-align:right;white-space:nowrap}\
.tag{display:inline-block;background:#f2f2f2;border-radius:3px;padding:0 5px;font-size:11px;margin-right:4px}</style>",
    );
    out.push_str(&format!("<h1>{}</h1>", escape_html(&page.title)));
    out.push_str(&format!(
        "<div class=\"meta\">{} · {} · {} 项</div>",
        escape_html(&page.domain),
        escape_html(&page.tool),
        row_count(page)
    ));
    for section in &page.sections {
        out.push_str(&format!(
            "<h2>{}（{}）</h2><table><tr><th>名称</th><th>说明</th><th class=\"num\">大小</th><th class=\"num\">文件数</th></tr>",
            escape_html(&section.title),
            section.items.len()
        ));
        for item in &section.items {
            out.push_str(&format!(
                "<tr><td>{}</td><td>{}{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
                escape_html(&item.name),
                escape_html(item.detail.as_deref().unwrap_or("")),
                item.tags
                    .iter()
                    .map(|tag| format!(" <span class=\"tag\">{}</span>", escape_html(&tag.text)))
                    .collect::<String>(),
                item.size.map(format_bytes).unwrap_or_default(),
                item.file_count
                    .map(|count| count.to_string())
                    .unwrap_or_default()
            ));
        }
        out.push_str("</table>");
    }
    out
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::model::{Item, PageBuilder, PageKind, Section, Tier};

    fn sample() -> Page {
        PageBuilder::new("probe", "probe_tool", PageKind::Scan, "探针")
            .section(
                Section::new("s", "分区,带逗号", Tier::Blue)
                    .item(Item::new("item:1", "条目\"带引号\"").bytes(1024).files(3)),
            )
            .build()
            .expect("page")
    }

    #[test]
    fn csv_quotes_fields_with_separators_and_quotes() {
        let csv = render_csv(&sample());
        assert!(csv.starts_with("section,itemId,name,detail,sizeBytes"));
        // 分区名与条目名都含需转义字符，必须被引号包住且内部引号翻倍
        assert!(csv.contains("\"分区,带逗号\""), "含逗号的字段要加引号：{csv}");
        assert!(csv.contains("\"条目\"\"带引号\"\"\""), "内部引号要翻倍：{csv}");
        assert!(csv.contains(",1024,3,"), "数字列不该被引号包住：{csv}");
    }

    #[test]
    fn html_escapes_markup() {
        let html = render_html(&sample());
        assert!(html.contains("&quot;"), "引号要转义");
        assert!(!html.contains("<script"), "不该出现可执行标签");
    }

    #[test]
    fn format_parsing_is_strict() {
        assert_eq!(Format::parse(None).expect("默认 csv"), Format::Csv);
        assert_eq!(Format::parse(Some("HTML")).expect("大小写无关"), Format::Html);
        assert!(Format::parse(Some("pdf")).is_err(), "不支持的格式必须报错，不能静默降级");
    }
}