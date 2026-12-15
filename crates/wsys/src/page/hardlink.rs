//! 硬链接：把重复副本换成指向同一份数据的另一个目录项。
//!
//! 为什么这个动作比「删除重复副本」安全得多 ——
//! 删除会让一个路径彻底消失；硬链接之后**所有路径都还在**，内容一字不差，
//! 删掉其中任意一个也不影响其它（NTFS 维护链接计数，最后一个链接消失才释放数据）。
//!
//! 两个硬性限制，代码里都做了判断：
//! 1. **不能跨卷**。`C:\` 上的文件无法在 `D:\` 上建硬链接 —— 必须是同一个卷。
//! 2. 需要 NTFS/ReFS。FAT32、多数网络盘不支持。
//!
//! 建立顺序很关键：**先建临时链接，再替换**，任何一步失败都不丢文件。

use crate::error::{WsysError, WsysResult};

/// 判断两个路径是否在同一个卷上。
///
/// 用 `GetVolumePathNameW` 而不是比较盘符：挂载点（`C:\Mount\D\...`）和
/// 卷 GUID 路径都能正确处理。任一解析失败就按"不同卷"处理 —— 宁可不做，也不误删。
pub fn same_volume(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        let va = volume_root(a);
        let vb = volume_root(b);
        match (va, vb) {
            (Some(x), Some(y)) => x.eq_ignore_ascii_case(&y),
            _ => false,
        }
    }
    #[cfg(not(windows))]
    {
        // 非 Windows 上没有硬链接语义，一律拒绝。
        let _ = (a, b);
        false
    }
}

/// 取一个路径所属的卷根（如 `\\?\Volume{...}\` 或 `C:\`）。
#[cfg(windows)]
fn volume_root(path: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumePathNameW;

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // MAX_PATH 不够：长路径和挂载点都可能更长，给足缓冲。
    let mut buffer = vec![0u16; 1024];
    let ok = unsafe {
        GetVolumePathNameW(
            wide.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

#[cfg(not(windows))]
fn volume_root(_path: &str) -> Option<String> {
    None
}

/// 把 `path` 替换成指向 `keep` 的硬链接。
///
/// 顺序：**先建临时链接 → 删原文件 → 把临时链接改名到目标位置**。
/// 这样任何一个环节失败，至少还有一份能用的路径，不会出现"原文件没了、链接也没成"。
pub fn replace_with_hardlink(keep: &str, path: &str) -> Result<(), String> {
    if !std::path::Path::new(keep).exists() {
        return Err("保留项已不存在".to_string());
    }
    if !std::path::Path::new(path).exists() {
        return Err("该副本已不存在".to_string());
    }
    if !same_volume(keep, path) {
        return Err("与保留项不在同一个卷，无法硬链接".to_string());
    }

    let temp = format!("{path}.wsys-hl-tmp");
    let _ = std::fs::remove_file(&temp); // 清掉上次残留

    create_hard_link(keep, &temp)?;

    // 临时链接已建好，数据有了第二个目录项；此时删原路径是安全的。
    if let Err(error) = std::fs::remove_file(path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("删除原副本失败：{error}"));
    }

    // 把临时链接搬到正式位置。
    if let Err(error) = std::fs::rename(&temp, path) {
        // 改名失败：至少把临时链接留下，用户还能拿到数据。
        return Err(format!(
            "链接已建立但改名失败（数据在 {temp}）：{error}"
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn create_hard_link(existing: &str, new: &str) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::CreateHardLinkW;

    let existing_wide: Vec<u16> = existing.encode_utf16().chain(std::iter::once(0)).collect();
    let new_wide: Vec<u16> = new.encode_utf16().chain(std::iter::once(0)).collect();
    let ok = unsafe {
        CreateHardLinkW(
            new_wide.as_ptr(),
            existing_wide.as_ptr(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        let error = std::io::Error::last_os_error();
        return Err(format!("创建硬链接失败：{error}"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn create_hard_link(_existing: &str, _new: &str) -> Result<(), String> {
    Err("当前平台不支持硬链接".to_string())
}

/// 供动作层做「能不能硬链接」的预检，返回一句话原因。
pub fn precheck(keep: &str, path: &str) -> WsysResult<()> {
    if !same_volume(keep, path) {
        return Err(WsysError::invalid(format!(
            "{path} 与保留项不在同一个卷，无法硬链接"
        )));
    }
    Ok(())
}