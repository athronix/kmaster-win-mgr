//! `volumes` domain: disk inventory (read-only).

use serde_json::{json, Value};

use mangodisk_platform::Platform;

use crate::error::{WsysError, WsysResult};
use crate::page::model::{format_bytes, Item, Page, PageBuilder, PageKind, Section, Tier};

pub fn list(_args: &Value) -> WsysResult<Page> {
    let platform = mangodisk_platform::current_platform();
    let volumes = platform
        .volumes()
        .map_err(|e| WsysError::capability(format!("读取磁盘信息失败: {e}")))?;

    let mut system_mount = None;
    if let Ok(system) = platform.system_volume() {
        system_mount = Some(system.mount_point);
    }

    let mut section = Section::new("volumes", "磁盘", Tier::Blue)
        .desc("只读信息：容量、可用空间与文件系统");

    let mut total_all = 0u64;
    let mut free_all = 0u64;

    for volume in &volumes {
        total_all += volume.total_bytes;
        free_all += volume.available_bytes;
        let is_system = system_mount.as_deref() == Some(volume.mount_point.as_str());
        let used_ratio = if volume.total_bytes == 0 {
            0.0
        } else {
            volume.used_bytes as f64 / volume.total_bytes as f64
        };
        let tier = if used_ratio >= 0.9 {
            Tier::Red
        } else if used_ratio >= 0.75 {
            Tier::Orange
        } else {
            Tier::Green
        };

        let mut item = Item::new(format!("volume:{}", volume.mount_point), &volume.name)
            .detail(format!(
                "{} · 已用 {} / 共 {} · 可用 {}",
                volume.mount_point,
                format_bytes(volume.used_bytes),
                format_bytes(volume.total_bytes),
                format_bytes(volume.available_bytes)
            ))
            .bytes(volume.used_bytes)
            .path(volume.mount_point.clone())
            .tag(&format!("已用 {:.0}%", used_ratio * 100.0), tier)
            // 磁盘卷是**纯展示项**：页面上只有「查看」，
            // 不给动作按钮、不可勾选、也没有底部执行条。
            .display_only()
            .meta("mountPoint", json!(volume.mount_point))
            .meta("totalBytes", json!(volume.total_bytes))
            .meta("availableBytes", json!(volume.available_bytes));
        if is_system {
            item = item.tag("系统盘", Tier::Blue);
        }
        section = section.item(item);
    }

    if section.is_empty() {
        section = Section::new("volumes", "磁盘", Tier::Gray)
            .item(Item::new("volume:none", "未发现可用磁盘").readonly("系统未返回任何卷"));
    }

    PageBuilder::new("volumes", "volumes_list", PageKind::Info, "磁盘")
        .subtitle(format!("共 {} 个卷，可用 {}", volumes.len(), format_bytes(free_all)))
        .summary(crate::page::SummaryCard::new("volumes", "卷数量", volumes.len(), Tier::Blue))
        .summary(crate::page::SummaryCard::new("total", "总容量", format_bytes(total_all), Tier::Blue))
        .summary(crate::page::SummaryCard::new("free", "可用空间", format_bytes(free_all), Tier::Green))
        .section(section)
        .build()
        .map_err(WsysError::internal)
}

pub fn system(_args: &Value) -> WsysResult<Page> {
    let platform = mangodisk_platform::current_platform();
    let volume = platform
        .system_volume()
        .map_err(|e| WsysError::capability(format!("读取系统盘失败: {e}")))?;
    let used_ratio = if volume.total_bytes == 0 {
        0.0
    } else {
        volume.used_bytes as f64 / volume.total_bytes as f64
    };
    let tier = if used_ratio >= 0.9 { Tier::Red } else if used_ratio >= 0.75 { Tier::Orange } else { Tier::Green };
    PageBuilder::new("volumes", "volumes_system", PageKind::Info, "系统盘")
        .subtitle(format!("{} · 可用 {}", volume.mount_point, format_bytes(volume.available_bytes)))
        .section(
            Section::new("system", "系统盘", tier).item(
                Item::new("volume:system", &volume.name)
                    .detail(format!(
                        "{} · 已用 {} / 共 {}",
                        volume.mount_point,
                        format_bytes(volume.used_bytes),
                        format_bytes(volume.total_bytes)
                    ))
                    .bytes(volume.used_bytes)
                    .path(volume.mount_point.clone())
                    .tag(&format!("已用 {:.0}%", used_ratio * 100.0), tier)
                    // 同 volumes_list：纯展示项，无执行动作。
                    .display_only()
                    .meta("mountPoint", json!(volume.mount_point)),
            ),
        )
        .build()
        .map_err(WsysError::internal)
}