//! 唤起系统程序的薄封装（只读语义：打开/定位，不改文件）。
//!
//! 为什么单独一个模块：这些调用会**启动外部进程**（资源管理器、默认应用），
//! 属于"有可观察副作用但不动数据"的操作。集中在一处，便于审计与替换，
//! 也避免每个域各写一遍 `Command::new("explorer.exe")`。
//!
//! 所有"打开"都带**窗口激活**：唤起之后把新窗口提到最前并聚焦。
//! 没有这一步，用户点了「查看」只会看到浏览器还是原来的样子 ——
//! 新窗口被压在后面，看着像没反应。

use crate::error::{WsysError, WsysResult};

/// 在资源管理器中打开目录；`select=true` 时定位并选中该路径。
pub fn open_in_explorer(path: &str, select: bool, title_hint: Option<&str>) -> WsysResult<()> {
    if path.trim().is_empty() {
        return Err(WsysError::invalid("没有可打开的路径"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let before = windows_snapshot();
        let mut command = std::process::Command::new("explorer.exe");
        let is_shell_ns = path.to_ascii_lowercase().starts_with("shell:")
            || path.starts_with("::{");
        if select && !is_shell_ns {
            command.arg(format!("/select,{path}"));
        } else {
            // shell 命名空间（shell:RecycleBinFolder 等）要原样传给 explorer。
            command.arg(path);
        }
        command.creation_flags(CREATE_NO_WINDOW);
        command
            .spawn()
            .map_err(|e| WsysError::internal(format!("调用资源管理器失败: {e}")))?;

        // 资源管理器可能是**已有进程开新窗口**（此时新 hwnd 会被差集找到），
        // 也可能复用已有窗口导航（此时没有新 hwnd）→ 退化为按路径匹配标题。
        activate_new_window(&before, Some(path), title_hint);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (select, title_hint);
        Err(WsysError::invalid("当前平台不支持打开资源管理器"))
    }
}

/// 用系统默认应用打开文件。
///
/// 用 `cmd /c start` 而不是 `Command::new(path)`：后者对含空格/中文的路径
/// 依赖 Windows 的引号解析，行为不稳定；`start` 是系统提供的标准入口。
pub fn open_with_default(path: &str, title_hint: Option<&str>) -> WsysResult<()> {
    if path.trim().is_empty() {
        return Err(WsysError::invalid("没有可打开的文件路径"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let before = windows_snapshot();
        std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| WsysError::internal(format!("调用默认应用失败: {e}")))?;

        // 默认应用是新进程，必然产生新顶层窗口；标题通常含文件名，用 path 作 hint。
        activate_new_window(&before, Some(path), title_hint);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = title_hint;
        Err(WsysError::invalid("当前平台不支持用默认应用打开"))
    }
}

// ── 窗口激活 ────────────────────────────────────────────────────────────────

#[cfg(windows)]
fn windows_snapshot() -> std::collections::HashSet<isize> {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};

    unsafe extern "system" fn collect(hwnd: HWND, lparam: isize) -> i32 {
        // SAFETY: lparam 是调用方传入的 `&mut Vec<isize>`，生命周期覆盖整个枚举过程。
        let out = unsafe { &mut *(lparam as *mut Vec<isize>) };
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            out.push(hwnd as isize);
        }
        1
    }

    let mut found: Vec<isize> = Vec::new();
    // SAFETY: 回调签名与 EnumWindows 约定一致；found 在调用期间存活。
    unsafe {
        EnumWindows(Some(collect), &mut found as *mut Vec<isize> as isize);
    }
    found.into_iter().collect()
}

/// 把启动后**新出现**的顶层可见窗口提到最前。
///
/// `hint_path` 用于兜底：资源管理器可能复用已有窗口（没有新 hwnd），
/// 此时退化为找标题含该路径的窗口。
#[cfg(windows)]
fn activate_new_window(
    before: &std::collections::HashSet<isize>,
    hint_path: Option<&str>,
    title_hint: Option<&str>,
) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible,
    };

    unsafe extern "system" fn collect(hwnd: HWND, lparam: isize) -> i32 {
        // SAFETY: lparam 是调用方传入的 `&mut Vec<(isize, String)>`。
        let out = unsafe { &mut *(lparam as *mut Vec<(isize, String)>) };
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        let mut buf = vec![0u16; len.max(0) as usize + 1];
        let written = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        let title = if written > 0 {
            String::from_utf16_lossy(&buf[..written as usize])
        } else {
            String::new()
        };
        out.push((hwnd as isize, title));
        1
    }

    // 新窗口通常在启动后几十到几百毫秒内出现；最多等 3 秒。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut target: Option<isize> = None;

    while std::time::Instant::now() < deadline {
        let mut windows: Vec<(isize, String)> = Vec::new();
        // SAFETY: 同 windows_snapshot。
        unsafe {
            EnumWindows(Some(collect), &mut windows as *mut Vec<(isize, String)> as isize);
        }

        // 匹配必须是**精确**的：只激活标题里带目标名字的窗口。
        //
        // 早先用"任意新出现的窗口"，结果激活了一个无关的 "Update" 提示框
        // —— 用户点「查看」却被带到一个莫名窗口，比不激活更糟。
        if let Some(path) = hint_path {
            let leaf = path
                .rsplit(['\\', '/'])
                .find(|part| !part.is_empty())
                .unwrap_or(path);
            let stem = leaf.rsplit_once('.').map(|(s, _)| s).unwrap_or(leaf);

            // ① 标题含完整文件名/路径
            target = windows
                .iter()
                .filter(|(_, title)| {
                    !title.is_empty() && (title.contains(leaf) || title.contains(path))
                })
                .map(|(hwnd, _)| *hwnd)
                .next();

            // ② 标题含去掉扩展名的名字（Typora 这类编辑器会省略 .txt）
            if target.is_none() && stem.len() >= 3 {
                target = windows
                    .iter()
                    .filter(|(_, title)| !title.is_empty() && title.contains(stem))
                    .map(|(hwnd, _)| *hwnd)
                    .next();
            }
        }

        // ③ 条目显示名：`shell:RecycleBinFolder` 打开的窗口标题是「回收站」，
        // 路径完全对不上，只能靠名字匹配。
        if target.is_none() {
            if let Some(name) = title_hint {
                let name = name.trim();
                if name.chars().count() >= 2 {
                    target = windows
                        .iter()
                        .filter(|(_, title)| !title.is_empty() && title.contains(name))
                        .map(|(hwnd, _)| *hwnd)
                        .next();
                }
            }
        } else {
            // 没有目标名可匹配时才退回"任意新窗口"。
            target = windows
                .iter()
                .filter(|(hwnd, title)| !before.contains(hwnd) && !title.is_empty())
                .map(|(hwnd, _)| *hwnd)
                .next();
        }

        if target.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }

    if let Some(hwnd) = target {
        force_foreground(hwnd);
    }
}

/// 把窗口提到前台并聚焦。
///
/// Windows 有前台锁定策略：后台进程直接调 `SetForegroundWindow` 常被忽略。
/// 先用 `ShowWindow(SW_RESTORE)` 还原（最小化或后台都拉起来），
/// 再 `BringWindowToTop`；仍失败则 `AttachThreadInput` 借前台线程的输入队列重试。
#[cfg(windows)]
fn force_foreground(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
        SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    let w = hwnd as HWND;
    // SAFETY: hwnd 来自本模块的 EnumWindows 枚举结果，是有效窗口句柄。
    unsafe {
        if IsIconic(w) != 0 {
            ShowWindow(w, SW_RESTORE);
        } else {
            ShowWindow(w, SW_SHOW);
        }
        BringWindowToTop(w);
        if SetForegroundWindow(w) != 0 {
            return;
        }

        // 前台锁定：把当前线程挂到持有前台的线程上，借用它的输入队列再设一次。
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return;
        }
        let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let self_thread = GetCurrentThreadId();
        if fg_thread != 0 && fg_thread != self_thread {
            if AttachThreadInput(self_thread, fg_thread, 1) != 0 {
                BringWindowToTop(w);
                SetForegroundWindow(w);
                AttachThreadInput(self_thread, fg_thread, 0);
            }
        }
    }
}

/// 以管理员身份启动自身执行一个子命令（会弹 UAC）。
///
/// 用 `ShellExecuteW(.. "runas" ..)` 而不是 `Command`：只有 runas 动词会触发
/// UAC 提权，`Command::new` 只会以当前（非提权）身份继承运行。
///
/// 返回时提权进程**可能还没跑完**——调用方需要自己等待结果文件。
pub fn run_elevated(args: &[String]) -> WsysResult<()> {
    if args.is_empty() {
        return Err(WsysError::invalid("提权调用缺少参数"));
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
        use windows_sys::Win32::UI::Shell::{
            ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

        fn wide(text: &str) -> Vec<u16> {
            text.encode_utf16().chain(std::iter::once(0)).collect()
        }

        let exe = std::env::current_exe()
            .map_err(|e| WsysError::internal(format!("取自身路径失败: {e}")))?;
        let verb = wide("runas");
        let file = wide(&exe.to_string_lossy());
        // 参数按 Windows 习惯整体加引号，避免路径含空格时被拆开。
        let joined = args
            .iter()
            .map(|a| format!("\"{a}\""))
            .collect::<Vec<_>>()
            .join(" ");
        let params = wide(&joined);

        // 为什么用 ShellExecuteExW 而不是 ShellExecuteW：
        //
        // `ShellExecuteW` 只返回一个 `HINSTANCE`。对 `runas` 这种动词来说，
        // 这个返回值能告诉你的信息少得可怜 —— 它 >32 就"算成功"，
        // 可进程到底起没起、起来后是成功还是崩了，一概不知道。
        // 之前排查提权失败时就吃过这个亏：页面永远停在 executing，
        // 日志里什么都翻不出来，只能靠猜。
        //
        // `ShellExecuteExW` 配 `SEE_MASK_NOCLOSEPROCESS` 能拿到 `hProcess`，
        // 于是可以等它结束、读退出码 —— 失败时能明确区分「没起来」和「起来了但失败」。
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE as i32;

        let ok = unsafe { ShellExecuteExW(&mut info) };
        log::warn!(
            "run_elevated 诊断: ShellExecuteExW ok={} cbSize={} fMask=0x{:x} hProcess={:?} GetLastError={}",
            ok,
            info.cbSize,
            info.fMask,
            info.hProcess,
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        );
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            let code = err.raw_os_error().unwrap_or(0);
            return Err(WsysError::new(
                crate::error::ErrorCode::ElevationRequired,
                format!(
                    "发起提权失败：ShellExecuteExW 返回错误 {code}（{err}）。\
                     常见原因：在 UAC 对话框上点了「否」、直接关掉了它，\
                     或者当前会话不允许提权（例如通过某些远程桌面/无交互桌面连入）。\
                     可以先用「以管理员身份运行」重开本工具，再执行一次"
                ),
            ));
        }

        // 句柄为空说明系统没给进程控制权（理论上 SEE_MASK_NOCLOSEPROCESS
        // 会保证拿到，这里兜个底，不当作失败）。
        if info.hProcess.is_null() {
            log::warn!("run_elevated 诊断: hProcess 为空，系统没返回进程句柄 —— 走了兜底 Ok 分支");
            return Ok(());
        }

        // 等提权进程跑完。90 秒对任何本地动作都够；
        // 真正耗时的活（扫盘之类）不该走提权通道。
        let wait = unsafe { WaitForSingleObject(info.hProcess, 90_000) };
        let mut exit_code: u32 = 0;
        unsafe {
            GetExitCodeProcess(info.hProcess, &mut exit_code);
            CloseHandle(info.hProcess);
        }

        log::warn!(
            "run_elevated 诊断: 等待结束 wait={} exit_code={}",
            wait, exit_code
        );
        if wait == WAIT_TIMEOUT {
            return Err(WsysError::new(
                crate::error::ErrorCode::ElevationRequired,
                "提权进程 90 秒内没有结束，已放弃等待。\
                 如果它卡在 UAC 上，请确认那个确认框有正常弹出并点了「是」",
            ));
        }
        if wait != WAIT_OBJECT_0 {
            return Err(WsysError::new(
                crate::error::ErrorCode::ElevationRequired,
                format!("等待提权进程结束失败（WaitForSingleObject 返回 {wait}）"),
            ));
        }
        if exit_code != 0 {
            return Err(WsysError::new(
                crate::error::ErrorCode::ElevationRequired,
                format!(
                    "提权进程已结束但报告失败（退出码 {exit_code}）。\
                     说明提权本身成功了，是提权子进程执行动作时出错 —— \
                     具体原因看提权结果文件里的 error 字段"
                ),
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        Err(WsysError::invalid("当前平台不支持提权"))
    }
}
/// 在注册表编辑器里定位到某个键。
///
/// 注册表键不是文件路径，资源管理器打不开；`regedit /n` 也只能开新窗口，
/// Windows 没有公开的"定位到指定键"命令行。所以这里：
/// 键路径写入剪贴板 → 启动 regedit，用户 Ctrl+V 直接跳转。
pub fn open_registry(key: &str) -> WsysResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 用 PowerShell 写剪贴板，省掉 Win32 内存/数据交换的一整套 API。
        // 键路径可能含中文和空格，这里只做单引号转义。
        // Core 给的是 `machine:WeChat` / `user:WeChat` 这种标识，不是真实注册表路径。
        // 直接塞给用户既打不开也没法定位 —— 先在三个 Uninstall 根下探出实际键。
        let resolved = resolve_uninstall_key(key).unwrap_or_else(|| key.to_string());
        let escaped = resolved.replace('\'', "''");
        let _ = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!("Set-Clipboard -Value '{escaped}'"),
            ])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status();
        std::process::Command::new("regedit.exe")
            .arg("/n")
            .spawn()
            .map_err(|error| {
                WsysError::new(
                    crate::error::ErrorCode::Internal,
                    format!("无法启动注册表编辑器：{error}"),
                )
            })?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = key;
        Err(WsysError::invalid("当前平台没有注册表"))
    }
}

/// 把 `machine:WeChat` 解析成 `HKEY_LOCAL_MACHINE\...\Uninstall\WeChat`。
///
/// 32/64 位视图和 HKCU 都可能安放，逐个探测；探不到就返回 None，
/// 调用方退回原标识（至少还能让用户看到键名）。
#[cfg(windows)]
pub(crate) fn resolve_uninstall_key(key: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let raw = key
        .strip_prefix("machine:")
        .or_else(|| key.strip_prefix("user:"))
        .unwrap_or(key);
    if raw.is_empty() || raw.contains('\\') {
        // 已经是完整路径就不用解析
        return Some(key.to_string());
    }
    let escaped = raw.replace('\'', "''");
    let script = format!(
        "$n='{escaped}'; \
$roots=@('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall', \
'HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall', \
'HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall'); \
foreach($r in $roots){{ $p=Join-Path $r $n; if(Test-Path $p){{ \
$p -replace '^HKLM:','HKEY_LOCAL_MACHINE' -replace '^HKCU:','HKEY_CURRENT_USER'; break }} }}"
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

/// 用 ShellExecuteW 启动一个外部程序。
///
/// `verb` 传 `"runas"` 会触发 UAC 提权（regedit 这类清单要求管理员的程序必须这么启动，
/// 直接 `Command::spawn` 会得到 os error 740）。
pub fn shell_execute(verb: Option<&str>, file: &str, args: &str) -> WsysResult<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        fn wide(text: &str) -> Vec<u16> {
            text.encode_utf16().chain(std::iter::once(0)).collect()
        }
        let verb_w = verb.map(wide);
        let file_w = wide(file);
        let args_w = wide(args);
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                file_w.as_ptr(),
                if args.is_empty() { std::ptr::null() } else { args_w.as_ptr() },
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        let code = result as isize;
        if code <= 32 {
            // 5 = 拒绝访问（UAC 被取消），2 = 找不到文件
            let hint = match code {
                5 => "用户取消了 UAC 授权".to_string(),
                2 => format!("找不到程序 {file}"),
                3 => format!("找不到路径 {file}"),
                _ => format!("ShellExecuteW 返回 {code}"),
            };
            return Err(WsysError::new(
                crate::error::ErrorCode::ElevationRequired,
                format!("无法启动 {file}：{hint}"),
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (verb, file, args);
        Err(WsysError::invalid("当前平台不支持"))
    }
}
