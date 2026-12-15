# 通过 UI Automation 模拟用户在浏览器设置页操作，把启动页设成指定 URL。
#
# 为什么必须模拟用户：
#   * 组策略        —— 微软明确排除 Microsoft 帐户配置文件，写了不生效，还会让浏览器显示"由你的组织管理"
#   * 直接改文件     —— Secure Preferences 有 HMAC + encrypted_hash + enclave 三层保护，实测绕过全部失败
#   * CDP 调 API    —— 默认 profile 禁止远程调试；用短路径绕过会被当成新目录，重建整个 profile
#   * 模拟用户点击   —— 浏览器进程自己写，MAC 与 enclave 天然合法
#
# 退出码：0 成功 / 2 浏览器未安装 / 3 设置页结构不符 / 4 验证失败 / 5 其他错误
# 输出：最后一行是 JSON 结果

param(
    [Parameter(Mandatory=$true)][string]$Exe,
    [Parameter(Mandatory=$true)][string]$UserData,
    [Parameter(Mandatory=$true)][string]$Url,
    [Parameter(Mandatory=$true)][string]$SettingsUrl,
    [Parameter(Mandatory=$true)][string]$BrowserName,
    [int]$TimeoutSec = 90
)

$ErrorActionPreference = 'Stop'
# SendKeys 需要它；缺了会在导航那一步抛"找不到类型"。
Add-Type -AssemblyName System.Windows.Forms -ErrorAction SilentlyContinue

# 强制把窗口拿到前台。
#
# 为什么必须做：Chromium 的地址栏只认真正的按键（Enter），光用
# ValuePattern.SetValue 只改文本、不触发导航。而 SendKeys 发到的是"当前前台窗口"，
# 浏览器刚启动时可能被别的窗口盖住，Enter 就打偏了（实测导航后标题仍是 about:blank）。
#
# Windows 的前台锁定会拒绝 SetForegroundWindow，标准绕法是 AttachThreadInput
# 把自己的线程挂到目标窗口的输入队列上，改完再脱钩。
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class WsysForeground {
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, IntPtr dwExtraInfo);
    [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr hWnd, bool fAltTab);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool SystemParametersInfo(uint uiAction, uint uiParam, ref uint pvParam, uint fWinIni);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, IntPtr dwExtraInfo);
}
'@ -ErrorAction SilentlyContinue

# 用真实鼠标点击某个 UIA 元素。
#
# 为什么需要：Edge 设置页列表项末尾的「更多操作」是个 Button，但**不支持 InvokePattern**
# （GetCurrentPattern 抛 "Unsupported Pattern"），LegacyIAccessible 也不行。
# 只能拿到它的屏幕坐标，用 SetCursorPos + mouse_event 真点一下。
# 前提是窗口已经在前台，否则点到的会是别的窗口。
function Invoke-ByClick($Element) {
    try {
        $pt = $Element.GetClickablePoint()
        [void][WsysForeground]::SetCursorPos([int]$pt.X, [int]$pt.Y)
        Start-Sleep -Milliseconds 180
        [WsysForeground]::mouse_event(0x0002, 0, 0, 0, [IntPtr]::Zero)   # MOUSEEVENTF_LEFTDOWN
        Start-Sleep -Milliseconds 70
        [WsysForeground]::mouse_event(0x0004, 0, 0, 0, [IntPtr]::Zero)   # MOUSEEVENTF_LEFTUP
        return $true
    } catch {
        return $false
    }
}

# 把窗口带到前台，返回是否成功。
#
# Windows 的前台锁定（SPI_GETFOREGROUNDLOCKTIMEOUT）会阻止后台进程抢前台，
# 单靠 SetForegroundWindow 在这台机器上从来没成功过。四道保险一起上：
#   ① 临时把前台锁超时设成 0 —— 从根上解除限制，结束后立刻还原
#   ② 按一下 Alt 松开 —— 让系统认为"用户正在操作"
#   ③ SwitchToThisWindow —— 未文档化但绕行能力强
#   ④ AttachThreadInput + BringWindowToTop + SetForegroundWindow
function Set-WindowForeground($Handle) {
    if ($Handle -eq 0) { return $false }
    [void][WsysForeground]::ShowWindow($Handle, 9)   # SW_RESTORE

    # ① 临时解除前台锁（结束后还原）
    $oldTimeout = 0
    $hasOld = $false
    try {
        $hasOld = [WsysForeground]::SystemParametersInfo(0x2000, 0, [ref]$oldTimeout, 0)  # SPI_GETFOREGROUNDLOCKTIMEOUT
        $zero = 0
        if ($hasOld) {
            [void][WsysForeground]::SystemParametersInfo(0x2001, 0, [ref]$zero, 3)  # SPI_SETFOREGROUNDLOCKTIMEOUT, SPIF_SENDCHANGE
            Start-Sleep -Milliseconds 100
        }
    } catch { }

    try {
        # ② Alt 解锁
        [WsysForeground]::keybd_event(0x12, 0, 0, [IntPtr]::Zero)   # VK_MENU down
        Start-Sleep -Milliseconds 80
        [WsysForeground]::keybd_event(0x12, 0, 2, [IntPtr]::Zero)   # VK_MENU up
        Start-Sleep -Milliseconds 80

        # ③ SwitchToThisWindow
        try { [WsysForeground]::SwitchToThisWindow($Handle, $true) } catch { }
        Start-Sleep -Milliseconds 150

        # ④ 挂输入队列 + 置前
        $procId = 0
        $targetThread = [WsysForeground]::GetWindowThreadProcessId($Handle, [ref]$procId)
        $curThread = [WsysForeground]::GetCurrentThreadId()
        $attached = $false
        try {
            if ($targetThread -ne $curThread) {
                $attached = [WsysForeground]::AttachThreadInput($curThread, $targetThread, $true)
            }
            [void][WsysForeground]::BringWindowToTop($Handle)
            [void][WsysForeground]::SetForegroundWindow($Handle)
        } finally {
            if ($attached) { [void][WsysForeground]::AttachThreadInput($curThread, $targetThread, $false) }
        }
    } finally {
        # 还原前台锁
        if ($hasOld) {
            try {
                $restore = [uint32]$oldTimeout
                [void][WsysForeground]::SystemParametersInfo(0x2001, 0, [ref]$restore, 3)
            } catch { }
        }
    }

    Start-Sleep -Milliseconds 400
    return ([WsysForeground]::GetForegroundWindow() -eq $Handle)
}
$steps = New-Object System.Collections.Generic.List[string]
$sw = [System.Diagnostics.Stopwatch]::StartNew()

function Log-Step($msg) {
    $script:steps.Add($msg)
}

function Emit-Result($ok, $extra) {
    $obj = [ordered]@{
        ok = $ok
        browser = $BrowserName
        url = $Url
        steps = $script:steps
        elapsedMs = [int]$script:sw.Elapsed.TotalMilliseconds
    }
    if ($extra) { foreach ($k in $extra.Keys) { $obj[$k] = $extra[$k] } }
    $obj | ConvertTo-Json -Depth 6 -Compress | Write-Output
}

function Stop-Browser {
    $procs = @(Get-Process -Name $BrowserName -ErrorAction SilentlyContinue)
    if ($procs.Count -eq 0) { return 0 }
    $n = $procs.Count
    foreach ($p in $procs) { try { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } catch {} }
    # 等进程真正退干净 —— 没退干净的话"再启动"只是唤醒，不会触发 startup_urls
    for ($i = 0; $i -lt 20; $i++) {
        Start-Sleep -Milliseconds 500
        if (@(Get-Process -Name $BrowserName -ErrorAction SilentlyContinue).Count -eq 0) { break }
    }
    $left = @(Get-Process -Name $BrowserName -ErrorAction SilentlyContinue).Count
    Log-Step ("关闭 $BrowserName：{0} 个进程 → 剩余 {1}" -f $n, $left)
    return $left
}

# exit_type='Crashed' 会让浏览器下次启动弹"还原页面"并恢复上次会话，把 startup_urls 覆盖掉。
# 我们自己强杀进程就会留下这个标记，必须在启动前改回 Normal。
function Repair-ExitType {
    $pref = Join-Path $UserData 'Default\Preferences'
    if (-not (Test-Path $pref)) { return $false }
    try {
        $raw = [System.IO.File]::ReadAllText($pref, [System.Text.Encoding]::UTF8)
        if ($raw -match '"exit_type"\s*:\s*"Crashed"') {
            $raw = $raw -replace '"exit_type"\s*:\s*"Crashed"', '"exit_type":"Normal"'
            [System.IO.File]::WriteAllText($pref, $raw, (New-Object System.Text.UTF8Encoding($false)))
            Log-Step "修复 exit_type: Crashed → Normal"
            return $true
        }
        Log-Step "exit_type 无需修复"
        return $false
    } catch {
        Log-Step ("exit_type 修复失败: " + $_.Exception.Message)
        return $false
    }
}

function Get-SecurePrefsPath {
    return (Join-Path $UserData 'Default\Secure Preferences')
}

function Read-StartupPrefs {
    $p = Get-SecurePrefsPath
    if (-not (Test-Path $p)) { return $null }
    try {
        $j = [System.IO.File]::ReadAllText($p, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
        return [ordered]@{
            restore_on_startup = $j.session.restore_on_startup
            startup_urls = @($j.session.startup_urls)
        }
    } catch { return $null }
}

# 按进程 ID 精确匹配窗口。
#
# 为什么不用标题匹配：同一台机器上跑着好几个 Chromium 系应用（Chrome、各种 Electron），
# 它们的窗口 ClassName 都是 Chrome_WidgetWin_1。实测用 `-match 'Edge|Chrome'` 兜底时，
# 抓到了一个 Chrome 窗口（DSH 的 GUI），然后在那个窗口里找浏览器设置控件，必然失败。
# 进程 ID 是唯一的，Start-Process -PassThru 给的正是我们刚启动的那个 browser 进程。
function Find-BrowserWindow($TargetPid) {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes -ErrorAction Stop
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $cond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ClassNameProperty, "Chrome_WidgetWin_1")
    $wins = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $cond)
    if ($TargetPid -gt 0) {
        for ($i = 0; $i -lt $wins.Count; $i++) {
            if ($wins[$i].Current.ProcessId -eq $TargetPid) { return $wins[$i] }
        }
    }
    # 退一步：只认标题里明确写着设置页的窗口
    for ($i = 0; $i -lt $wins.Count; $i++) {
        $n = $wins[$i].Current.Name
        if ($n -and ($n -match '设置|Settings')) { return $wins[$i] }
    }
    return $null
}

function Find-By-Names($root, $controlType, $names) {
    $cond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $controlType)
    $els = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
    for ($i = 0; $i -lt $els.Count; $i++) {
        $n = $els[$i].Current.Name
        foreach ($want in $names) {
            if ($n -eq $want) { return $els[$i] }
        }
    }
    return $null
}

# 清空"启动时打开的页面"列表。
#
# 为什么要清：这个列表是**追加**语义。如果只调用添加，第二次执行会变成
# [baidu, bing]，浏览器每次启动开两个标签页，越用越多。
# 用户说的"把首页设成 X"是替换语义，所以要先清空。
#
# 每行末尾有个「更多操作」按钮（class 为空，可 Invoke），点开是弹出菜单，
# 菜单挂在 RootElement 下而不是窗口树里，所以两个作用域都要找。
function Clear-StartupList($Win) {
    $removed = 0
    for ($round = 0; $round -lt 15; $round++) {
        $dc = New-Object System.Windows.Automation.PropertyCondition(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::DataItem)
        $items = $Win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $dc)
        $row = $null
        for ($i = 0; $i -lt $items.Count; $i++) {
            # 列表行的 name 形如 "百度一下，你就知道 https://www.baidu.com/ 更多操作"
            if ($items[$i].Current.Name -match '更多操作\s*$') { $row = $items[$i]; break }
        }
        if (-not $row) {
            Log-Step ("第 " + ($round + 1) + " 轮: 共 " + $items.Count + " 个 DataItem，没有以「更多操作」结尾的行")
            break
        }
        Log-Step ("第 " + ($round + 1) + " 轮: 命中行 '" + $row.Current.Name + "'")

        $bc = New-Object System.Windows.Automation.PropertyCondition(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::Button)
        $moreBtn = $row.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $bc)
        if (-not $moreBtn) {
            Log-Step ("  行内没找到 Button（" + $row.Current.Name + "）")
            break
        }
        Log-Step ("  找到按钮 '" + $moreBtn.Current.Name + "'")
        # 先试 InvokePattern，不支持就退化成坐标点击
        $clicked = $false
        try {
            $moreBtn.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
            $clicked = $true
            Log-Step "  用 InvokePattern 点击成功"
        } catch {
            Log-Step ("  InvokePattern 不支持，改用坐标点击")
            $clicked = Invoke-ByClick $moreBtn
            if ($clicked) { Log-Step "  坐标点击已发送" }
        }
        if (-not $clicked) {
            Log-Step "  点击完全失败"
            break
        }
        Start-Sleep -Milliseconds 1100

        $rootEl = [System.Windows.Automation.AutomationElement]::RootElement
        $mc = New-Object System.Windows.Automation.PropertyCondition(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::MenuItem)
        $del = $null
        foreach ($scope in @($rootEl, $Win)) {
            $menuItems = $scope.FindAll([System.Windows.Automation.TreeScope]::Descendants, $mc)
            for ($j = 0; $j -lt $menuItems.Count; $j++) {
                $mn = $menuItems[$j].Current.Name
                if ($mn -eq '删除' -or $mn -eq '移除' -or $mn -eq 'Delete' -or $mn -eq 'Remove') {
                    $del = $menuItems[$j]; break
                }
            }
            if ($del) { break }
        }
        if (-not $del) {
            Log-Step ("点开「更多操作」但没找到「删除」菜单项（第 " + ($round + 1) + " 轮）")
            try { [System.Windows.Forms.SendKeys]::SendWait("{ESC}") } catch {}
            break
        }
        try {
            $del.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
        } catch { break }
        $removed++
        Start-Sleep -Milliseconds 1200
    }
    return $removed
}

try {
    if (-not (Test-Path $Exe)) {
        Emit-Result $false @{ error = "浏览器不存在: $Exe"; errorCode = "NOT_INSTALLED" }
        exit 2
    }
    if (-not (Test-Path $UserData)) {
        Emit-Result $false @{ error = "User Data 目录不存在: $UserData"; errorCode = "NO_PROFILE" }
        exit 5
    }

    # ---------- 1. 关闭浏览器 ----------
    $left = Stop-Browser
    if ($left -gt 0) {
        Emit-Result $false @{
            error = "关闭 $BrowserName 后仍有 $left 个进程在运行（可能有后台驻留）。请手动完全退出后再试"
            errorCode = "NOT_EXITED"
        }
        exit 5
    }

    # ---------- 2. 修 exit_type ----------
    Repair-ExitType | Out-Null

    # ---------- 3. 记录改前值 ----------
    $before = Read-StartupPrefs
    Log-Step ("改前: restore={0} urls={1}" -f $before.restore_on_startup, ($before.startup_urls -join ','))

    # ---------- 4. 带无障碍参数启动 ----------
    # 没有 --force-renderer-accessibility 时，UIA 树里只有 Pane，读不到任何控件。
    #
    # URL 直接当参数传是有效的 —— 前提是浏览器进程已经全部退出（上面 Stop-Browser 已保证）。
    # 之前踩过的坑：浏览器还有后台驻留进程时，新进程只是把参数转发给已有实例，
    # 而那个实例会忽略 `edge://` 这类内置页 URL，结果打开一个空白页。
    $browserProc = Start-Process -FilePath $Exe -ArgumentList '--force-renderer-accessibility', $SettingsUrl -PassThru
    $targetPid = if ($browserProc) { $browserProc.Id } else { 0 }
    Log-Step ("启动 $BrowserName（带 --force-renderer-accessibility） pid=$targetPid")

    $swWait = [System.Diagnostics.Stopwatch]::StartNew()
    $win = $null
    while ($swWait.Elapsed.TotalSeconds -lt 20) {
        Start-Sleep -Milliseconds 800
        $win = Find-BrowserWindow $targetPid
        if ($win) { break }
    }
    if (-not $win) {
        Emit-Result $false @{ error = "20 秒内没找到浏览器窗口（pid=$targetPid）"; errorCode = "NO_WINDOW" }
        exit 3
    }
    Log-Step ("找到窗口: " + $win.Current.Name + "  (pid=" + $win.Current.ProcessId + ")")
    Start-Sleep -Seconds 4   # 等 WebUI 渲染完

    # ---------- 4b. 如果没直接停在设置页，用 UIA 地址栏导航兜底 ----------
    $editType = [System.Windows.Automation.ControlType]::Edit
    if ($win.Current.Name -notmatch '设置|Settings') {
        $condAddr = New-Object System.Windows.Automation.PropertyCondition(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $editType)
        $addrBox = $null
        $swAddr = [System.Diagnostics.Stopwatch]::StartNew()
        while ($swAddr.Elapsed.TotalSeconds -lt 12) {
            $edits = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condAddr)
            for ($i = 0; $i -lt $edits.Count; $i++) {
                if ($edits[$i].Current.ClassName -eq 'OmniboxViewViews') { $addrBox = $edits[$i]; break }
            }
            if ($addrBox) { break }
            Start-Sleep -Milliseconds 700
        }
        if (-not $addrBox) {
            Emit-Result $false @{ error = "找不到地址栏（OmniboxViewViews）"; errorCode = "NO_OMNIBOX" }
            exit 3
        }
        try {
            $hwnd = [IntPtr]$win.Current.NativeWindowHandle
            $gotFg = Set-WindowForeground $hwnd
            Log-Step ("窗口前置: " + $(if ($gotFg) { "成功" } else { "失败" }))
            Start-Sleep -Milliseconds 400
            $addrBox.SetFocus()
            Start-Sleep -Milliseconds 600
            $addrBox.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($SettingsUrl)
            Start-Sleep -Milliseconds 800
            [System.Windows.Forms.SendKeys]::SendWait("{ENTER}")
            Log-Step ("地址栏导航到 " + $SettingsUrl)
        } catch {
            Emit-Result $false @{ error = "导航设置页失败: " + $_.Exception.Message; errorCode = "NAV_FAILED" }
            exit 3
        }
        Start-Sleep -Seconds 5

        $win2 = Find-BrowserWindow $targetPid
        if ($win2) { $win = $win2 }
        Log-Step ("导航后标题: " + $win.Current.Name)
    } else {
        Log-Step "已直接停在设置页"
    }

    # ---------- 5. 定位控件 ----------
    $radio = [System.Windows.Automation.ControlType]::RadioButton
    $button = [System.Windows.Automation.ControlType]::Button
    $editT = [System.Windows.Automation.ControlType]::Edit

    # 5.1 左侧导航：Edge 是"启动、主页和新建选项卡页"，Chrome 是"启动时"
    $navNames = @('启动、主页和新建选项卡页', '启动时', 'On startup', 'Start, home, and new tabs')
    $nav = Find-By-Names $win $radio $navNames
    if ($nav) {
        try {
            $nav.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
            Log-Step ("点击左侧导航: " + $nav.Current.Name)
            Start-Sleep -Seconds 3
        } catch {
            Log-Step ("导航点击失败（可能已在目标页）: " + $_.Exception.Message)
        }
    } else {
        Log-Step "未找到左侧导航项（可能已直接停在目标页）"
    }

    # 5.2 启动行为：选"打开自定义网站" / "打开特定网页"
    $openNames = @('打开自定义网站', '打开特定网页或一组网页', 'Open these pages', 'Open a specific page or set of pages')
    $openOpt = Find-By-Names $win $radio $openNames
    if (-not $openOpt) {
        Emit-Result $false @{
            error = "设置页里找不到「打开自定义网站 / 打开特定网页」选项。界面上可能改版了"
            errorCode = "NO_OPTION"
        }
        exit 3
    }
    try {
        $openOpt.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        Log-Step ("选中: " + $openOpt.Current.Name)
    } catch {
        Emit-Result $false @{ error = "选中启动选项失败: " + $_.Exception.Message; errorCode = "SELECT_FAILED" }
        exit 3
    }
    Start-Sleep -Seconds 2

    # 5.3 先清空已有列表（替换语义，不是追加）
    $removedCount = Clear-StartupList $win
    Log-Step ("清空已有启动页: 删除 " + $removedCount + " 项")
    Start-Sleep -Seconds 1

    # 5.4 点「添加站点 / 添加新网页」
    $addNames = @('添加站点', '添加新网页', '添加新页面', 'Add new page', 'Add site')
    $addBtn = Find-By-Names $win $button $addNames
    if (-not $addBtn) {
        Emit-Result $false @{ error = "找不到「添加站点 / 添加新网页」按钮"; errorCode = "NO_ADD_BUTTON" }
        exit 3
    }
    try {
        $addBtn.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
        Log-Step ("点击: " + $addBtn.Current.Name)
    } catch {
        Emit-Result $false @{ error = "点击添加按钮失败: " + $_.Exception.Message; errorCode = "INVOKE_FAILED" }
        exit 3
    }
    Start-Sleep -Seconds 2

    # 5.4 填 URL：弹出的输入框 name 是"网站"或"输入 URL"
    $urlEdit = $null
    $cond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $editT)
    $edits = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
    for ($i = 0; $i -lt $edits.Count; $i++) {
        $n = $edits[$i].Current.Name
        if ($n -eq '网站' -or $n -eq '输入 URL' -or $n -eq 'Site' -or $n -eq 'Enter URL' -or $n -eq 'URL') {
            # 排除地址栏
            if ($edits[$i].Current.ClassName -ne 'OmniboxViewViews') { $urlEdit = $edits[$i]; break }
        }
    }
    if (-not $urlEdit) {
        Emit-Result $false @{ error = "找不到 URL 输入框"; errorCode = "NO_URL_INPUT" }
        exit 3
    }
    try {
        $urlEdit.SetFocus()
        Start-Sleep -Milliseconds 400
        $urlEdit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Url)
        Log-Step ("填入 URL: " + $Url)
    } catch {
        Emit-Result $false @{ error = "填 URL 失败: " + $_.Exception.Message; errorCode = "SETVALUE_FAILED" }
        exit 3
    }
    Start-Sleep -Milliseconds 800

    # 5.5 点「添加」确认
    $confirmNames = @('添加', 'Add', '完成', 'Done', '保存', 'Save')
    $confirm = Find-By-Names $win $button $confirmNames
    if (-not $confirm) {
        Emit-Result $false @{ error = "找不到确认按钮（添加/保存）"; errorCode = "NO_CONFIRM" }
        exit 3
    }
    try {
        $confirm.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
        Log-Step ("点击确认: " + $confirm.Current.Name)
    } catch {
        Emit-Result $false @{ error = "点击确认失败: " + $_.Exception.Message; errorCode = "CONFIRM_FAILED" }
        exit 3
    }
    Start-Sleep -Seconds 3

    # ---------- 6. 等落盘 ----------
    # Chromium 的 prefs 是延迟写的，一般几秒内。轮询直到 startup_urls 出现目标值。
    $target = $Url
    if (-not $target.EndsWith('/')) { $target = $target + '/' }
    $verified = $null
    $swFlush = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swFlush.Elapsed.TotalSeconds -lt 45) {
        Start-Sleep -Seconds 3
        $cur = Read-StartupPrefs
        if ($cur -and $cur.startup_urls -and ($cur.startup_urls -join ',') -match [regex]::Escape($target.TrimEnd('/'))) {
            $verified = $cur
            break
        }
    }
    if (-not $verified) { $verified = Read-StartupPrefs }

    # ---------- 7. 收尾：修 exit_type 并关闭 ----------
    Stop-Browser | Out-Null
    Repair-ExitType | Out-Null

    $ok = $false
    if ($verified -and $verified.startup_urls) {
        $joined = $verified.startup_urls -join ','
        if ($joined -match [regex]::Escape($target.TrimEnd('/'))) { $ok = $true }
    }
    Log-Step ("验证: restore={0} urls={1}" -f $verified.restore_on_startup, ($verified.startup_urls -join ','))

    Emit-Result $ok @{
        verified = $verified
        targetUrl = $Url
        errorCode = if ($ok) { $null } else { 'NOT_PERSISTED' }
        error = if ($ok) { $null } else { "设置没有落盘。当前 startup_urls = [" + ($verified.startup_urls -join ', ') + "]" }
    }
    if ($ok) { exit 0 } else { exit 4 }

} catch {
    try { Stop-Browser | Out-Null } catch {}
    Emit-Result $false @{ error = $_.Exception.Message; errorCode = 'EXCEPTION' }
    exit 5
}
