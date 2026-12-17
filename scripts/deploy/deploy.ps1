# deploy.ps1 —— wsys 统一部署/运维入口（Windows PowerShell 原生版）
# [TEMPLATE] Windows PowerShell 7+ 原生入口模板（本机 host 象限 8 动作；远程/docker 请走 bash 路线）。
# [TEMPLATE] 与 bash 版共享契约：动作全集/占位 exit 2/dry-run 到 --yes/双判活/反代两段式/--via。
# [TEMPLATE] 定制点：项目名 wsys 三处文件名与进程匹配串(wecom_bot.main)；模块名；端口键；危险路径清单。
# [TEMPLATE] PS7 语法坑：switch -Regex 会执行所有匹配分支（用 if/elseif）；Write-Host 属 6 号信息流。
#
# 与 scripts/deploy/deploy.sh 语义对齐：
#   动作全集: (缺省)deploy | uninstall|undeploy | start | stop | restart | status | logs | health
#   参数风格: GNU 长选项（--deploy-mode host ...），动作词位置无关；也接受 -DeployMode 形式
#   默认值:   工程根 .env 的 DEPLOY_MODE/DEPLOY_HOST/DEPLOY_FROM/DEPLOY_DIR/SERVICE_MODE/DEPLOY_VERSION
#   契约:     .env 占位未填 → exit 2；破坏性 uninstall 默认 dry-run 预览、须 -Yes/--yes 双门槛
#
# 象限支持:  本机 host 象限全动作原生实现。
#            远程(ssh)/docker 象限本脚本不实现——有 Git Bash 时请用 deploy.sh（deploy.cmd 会自动优选），
#            或在纯 Windows 环境安装 WSL/Git Bash 后使用。
#
# 用法:
#   powershell -ExecutionPolicy Bypass -File deploy.ps1                       # 全部用 .env 默认
#   pwsh deploy.ps1 health --via https://data.sanway.tech/wsys/api
#   pwsh deploy.ps1 logs --follow
#   pwsh deploy.ps1 --deploy-mode docker undeploy --yes                       # docker → 提示走 bash
[CmdletBinding()]
param([Parameter(ValueFromRemainingArguments = $true)][string[]]$RawArgs)

$ErrorActionPreference = "Stop"
if ($PSVersionTable.PSVersion.Major -lt 7) {
    Write-Host "[ERROR] 需要 PowerShell 7+（Invoke-RestMethod -NoProxy 等特性）；当前 $($PSVersionTable.PSVersion)。请用 pwsh 启动，或经 deploy.cmd（自动优选 pwsh / Git Bash）。"
    exit 1
}

# ---------- 日志 ----------
function Write-Info($m) { Write-Host "[INFO]  $m" -ForegroundColor Cyan }
function Write-Ok($m)   { Write-Host "[OK]    $m" -ForegroundColor Green }
function Write-Warn($m) { Write-Host "[WARN]  $m" -ForegroundColor Yellow }
function Write-Err($m)  { Write-Host "[ERROR] $m" -ForegroundColor Red }
function Die($m)        { Write-Err $m; exit 1 }

# ---------- 参数解析（GNU 风格 + PS 风格 + 动作词位置无关）----------
$Action = "deploy"
$DeployMode = ""; $DeployHost = ""; $DeployFrom = ""; $DeployDir = ""
$ServiceMode = ""; $DeployVersion = ""
$Follow = $false; $Yes = $false; $DryRun = $false; $KeepData = $false; $Via = ""; $Wait = 10
$NoStart = $false; $ShowHelp = $false

$posn = @($RawArgs)
$OptMap = @{
    "deploy-mode"="DeployMode"; "deploy-host"="DeployHost"; "deploy-from"="DeployFrom"
    "deploy-dir"="DeployDir"; "service-mode"="ServiceMode"; "deploy-version"="DeployVersion"
}
for ($i = 0; $i -lt $posn.Count; $i++) {
    $a = $posn[$i]
    if ($null -eq $a) { continue }
    $t = $a.TrimStart('-')
    if ($a -eq "-h" -or $a -eq "--help") { $ShowHelp = $true; continue }
    if ($a -eq "--key") { Die "--key 已废除：私钥统一由 ssh-agent / ~/.ssh/config 或 Pageant 管理" }
    if ($OptMap.ContainsKey($t)) {
        if ($i + 1 -ge $posn.Count) { Die "参数 $a 需要值" }
        Set-Variable -Name $OptMap[$t] -Value $posn[$i + 1]
        $i++
        continue
    }
    if ($t -eq "wait")    { if ($i + 1 -ge $posn.Count -or $posn[$i+1] -match '^-') { Die "--wait 需要秒数" }; $Wait = [int]$posn[$i + 1]; $i++; continue }
    if ($t -eq "via")     { if ($i + 1 -ge $posn.Count -or $posn[$i+1] -match '^-') { Die "--via 需要反代 base URL" }; $Via = $posn[$i + 1]; $i++; continue }
    if ($t -eq "follow")  { $Follow = $true; continue }
    if ($t -eq "yes")     { $Yes = $true; continue }
    if ($t -eq "dry-run") { $DryRun = $true; continue }
    if ($t -eq "keep-data") { $KeepData = $true; continue }
    if ($t -eq "no-start")  { $NoStart = $true; continue }
    if ($a -match '^-')      { Die "未知参数: $a（--help 查看用法）" }
    if ($a -eq "deploy")     { continue }
    if ($a -in @("uninstall", "undeploy")) {
        if ($Action -eq "deploy") { $Action = "uninstall" } else { Die "多个动作词: $Action + $a" }; continue
    }
    if ($a -in @("start", "stop", "restart", "status", "logs", "health")) {
        if ($Action -eq "deploy") { $Action = $a } else { Die "多个动作词: $Action + $a" }; continue
    }
    Die "无法识别的位置参数: $a"
}

# ---------- 路径与 .env 默认值 ----------
$ScriptDir = if ($PSCommandPath) {
    Split-Path -Parent $PSCommandPath
} else {
    Split-Path -Parent $MyInvocation.MyCommand.Path
}
if (-not $ScriptDir) { $ScriptDir = (Get-Location).Path }
$ProjectRoot = (Resolve-Path (Join-Path $ScriptDir "..\..")).Path

function Get-EnvValue($path, $key, $default = "") {
    # 优先级：.env > 环境变量 > 默认值
    # 先查 .env，再查环境变量，最后用默认值
    if (Test-Path $path) {
        foreach ($line in (Get-Content $path)) {
            if ($line -match "^\s*$([regex]::Escape($key))\s*=\s*(.*)$") {
                $v = if ($Matches[1]) { $Matches[1].Trim().Trim('"').Trim("'") } else { "" }
                if ($v) { return $v }   # .env 有值直接返回
            }
        }
    }
    # .env 无值，查环境变量
    $envVal = [Environment]::GetEnvironmentVariable($key)
    if ($envVal -and $envVal.Trim()) { return $envVal.Trim() }
    # 都没有，返回默认值
    return $default
}

$RealEnv = Join-Path $ProjectRoot ".env"
# 默认部署目录：%APPDATA%/kmaster-win-mgr
$defaultDeployDir = Join-Path $env:APPDATA "kmaster-win-mgr"
if (-not $DeployMode)  { $DeployMode  = Get-EnvValue $RealEnv "DEPLOY_MODE"   "host" }
if (-not $DeployHost)  { $DeployHost  = Get-EnvValue $RealEnv "DEPLOY_HOST"   "localhost" }
if (-not $DeployFrom)  { $DeployFrom  = Get-EnvValue $RealEnv "DEPLOY_FROM"   "local-repo" }
if (-not $DeployDir)   { $DeployDir   = Get-EnvValue $RealEnv "DEPLOY_DIR"    $defaultDeployDir }
if (-not $ServiceMode) { $ServiceMode = Get-EnvValue $RealEnv "SERVICE_MODE"  "nohup" }
if (-not $DeployVersion) { $DeployVersion = Get-EnvValue $RealEnv "DEPLOY_VERSION" "latest" }
if ($DeployMode -notin @("host", "docker")) { Die "DEPLOY_MODE 只能是 host|docker，当前: $DeployMode" }

# localhost 判定与远程/docker 降级
$isLocal = ($DeployHost -eq "localhost" -or $DeployHost -eq "127.0.0.1" -or [string]::IsNullOrWhiteSpace($DeployHost))
if (-not $isLocal) {
    Die "deploy.ps1 仅实现本机 host 象限。远程部署请用 Git Bash: bash scripts/deploy/deploy.sh --deploy-host $DeployHost（或安装 Git for Windows 后用 deploy.cmd）"
}
if ($DeployMode -eq "docker") {
    Die "deploy.ps1 不实现 docker 象限。请用 Git Bash: bash scripts/deploy/deploy.sh --deploy-mode docker"
}
if ($ServiceMode -eq "systemd") {
    Write-Warn "Windows 无 systemd，SERVICE_MODE 自动降级 nohup"
    $ServiceMode = "nohup"
}
if ($ServiceMode -eq "compose") {
    Die "compose 服务管理请走 docker 象限（Git Bash + deploy.sh --deploy-mode docker）"
}

# ~ 展开（本机语义 = %USERPROFILE%）
function Expand-Home($p) {
    if ($p -eq "~" -or $p -like "~\*" -or $p -like "~/*") {
        $h = if ($env:USERPROFILE) { $env:USERPROFILE } else { (Get-Location).Path }
        return ($h + $p.Substring(1)) -replace '/', '\'
    }
    if ([IO.Path]::IsPathRooted($p)) { return $p }
    return (Join-Path $ProjectRoot $p)
}
$Dir = Expand-Home $DeployDir

Write-Info "运维 [$DeployMode/本机] | 动作: $Action | 目录: $Dir | 管理: $ServiceMode | 来源: $DeployFrom | 版本: $DeployVersion"

$EnvInDir = Join-Path $Dir ".env"
$RunDir = Join-Path $Dir ".run"
$PidFile = Join-Path $RunDir "wsys.pid"
$LogFile = Join-Path $RunDir "wsys.log"
$WsysBin = Join-Path $Dir "wsys.exe"

# ---------- 通用工具 ----------
function Port-Probe($port) {
    try {
        $resp = Invoke-RestMethod -Uri "http://127.0.0.1:$port/api/health" -TimeoutSec 2 -NoProxy
        if ($resp.ok) { return $resp | ConvertTo-Json -Compress }
    } catch { }
    return $null
}
function Wait-Health($port, $secs) {
    for ($i = 0; $i -lt $secs; $i++) {
        $b = Port-Probe $port
        if ($b) { return $b }
        Start-Sleep -Seconds 1
    }
    return $null
}
function Get-PidAlive() {
    if (Test-Path $PidFile) {
        $p = (Get-Content $PidFile -Raw).Trim()
        if ($p -match '^\d+$' -and (Get-Process -Id ([int]$p) -ErrorAction SilentlyContinue)) { return [int]$p }
    }
    return $null
}
function Stop-Instance($port) {
    # 端口反查兜底：PID 文件可能失效，但端口上有响应就必须先停
    $alive = Get-PidAlive
    if ($alive) { Stop-Process -Id $alive -Force -ErrorAction SilentlyContinue; Write-Ok "已停止进程 PID $alive" }
    # 按二进制路径匹配残留进程（wsys.exe serve）
    Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like "*wsys.exe*serve*" -or $_.CommandLine -like "*wsys*serve*" } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue; Write-Ok "已清理残留实例 PID $($_.ProcessId)" }
    Remove-Item $PidFile -Force -ErrorAction SilentlyContinue
    # 等待端口释放（最多 10 秒）
    for ($_w = 0; $_w -lt 10; $_w++) {
        if ($port -and -not (Port-Probe $port)) { break }
        Start-Sleep -Seconds 1
    }
    # 端口仍被占时，用 netstat 反查 PID 强杀
    if ($port -and (Port-Probe $port)) {
        $tp = (netstat -ano 2>$null | Select-String ":$port " | Select-String "LISTEN" | ForEach-Object { ($_ -split '\s+')[-1] } | Select-Object -First 1)
        if ($tp -match '^\d+$') { Stop-Process -Id ([int]$tp) -Force -ErrorAction SilentlyContinue; Write-Ok "已按端口反查强杀 PID $tp" }
        # 再等 3 秒
        for ($_w2 = 0; $_w2 -lt 3; $_w2++) {
            if (-not (Port-Probe $port)) { break }
            Start-Sleep -Seconds 1
        }
    }
    if ($port -and (Port-Probe $port)) { Die "端口 $port 仍被占用，拒绝继续（避免双实例互踢）" }
}
function Start-Instance($dir, $bin) {
    New-Item -ItemType Directory -Path $RunDir -Force | Out-Null
    Write-Info "后台启动服务…"
    # 不带 RedirectStandardOutput/Error 避免 Windows PE 二进制阻塞
    # 日志由 wsys serve 自身写文件，不依赖 stdout/stderr 重定向
    $proc = Start-Process -FilePath $bin -ArgumentList "serve" `
        -WorkingDirectory $dir -PassThru -WindowStyle Hidden
    Set-Content -Path $PidFile -Value $proc.Id -Encoding ascii
    Write-Ok "已通过后台进程启动 (PID $($proc.Id))，日志目录: $RunDir"
}

$Port = Get-EnvValue $EnvInDir "WSYS_PORT" "7711"
$Nrp = Get-EnvValue $EnvInDir "NGINX_ROOT_PATH" ""

# ---------- health（含 --via 与 NGINX_ROOT_PATH 两段式，对齐 bash 语义）----------
function Do-Health() {
    if ($Via) {
        $base = $Via.TrimEnd('/')
        if ($base -notmatch '^https?://') { Die "--via 需要含 scheme 的 base URL，如 https://host/wsys/api" }
        Write-Info "经反代探测: $base/api/health"
        try {
            $r = Invoke-RestMethod -Uri "$base/api/health" -TimeoutSec 5
            if ($r.ok) { Write-Ok "反代链路健康: $($r | ConvertTo-Json -Compress)"; exit 0 }
            Die "反代探测返回非 ok 响应"
        } catch { Die "反代健康检查失败（$base/api/health）。排查: 1) nginx 前缀 location 与 proxy_pass 尾斜杠 2) 后端端口/防火墙 3) 证书" }
    }
    if ($Action -eq "health" -and -not (Test-Path $EnvInDir)) {
        Die "$EnvInDir 不存在或无 WSYS_PORT，无法健康检查（请确认已部署 / --deploy-dir 正确）"
    }
    $b = Wait-Health $Port $Wait
    if (-not $b) { Die "健康检查失败（127.0.0.1:$Port/api/health）。排查: powershell -File deploy.ps1 logs" }
    Write-Ok "本机服务健康 ($Port): $b"
    if ($Nrp) {
        Write-Info "检测到 NGINX_ROOT_PATH=$Nrp，验证本机 nginx 前缀链路"
        try {
            $r2 = Invoke-WebRequest -Uri "http://127.0.0.1$Nrp/api/health" -TimeoutSec 5 -UseBasicParsing -NoProxy
            if ($r2.Content -match '"ok"\s*:\s*true') { Write-Ok "反代链路健康 (127.0.0.1$Nrp/api/health): $($r2.Content)" }
            else { Die "源服务健康但反代链路失败（127.0.0.1$Nrp/api/health 未返回 ok:true）。若返回 HTML（nginx 默认页），说明前缀 location 未配置。参考 $Dir\scripts\deploy\nginx-proxy.conf（nginx 由运维手工维护，套件不改）" }
        } catch { Die "源服务健康但反代链路失败（127.0.0.1$Nrp/api/health）。请确认本机 nginx 前缀 location 已配置（参考 $Dir\scripts\deploy\nginx-proxy.conf）" }
    }
}

# ---------- deploy ----------
function Install-FromSdist() {
    # 全新安装：从项目根复制预构建二进制 + 部署脚本
    # 优先用 target-build/release/wsys.exe，回退到 target/release/wsys.exe
    $binSrc = $null
    foreach ($_c in @("target-build\release\wsys.exe", "target\release\wsys.exe")) {
        $full = Join-Path $ProjectRoot $_c
        if (Test-Path $full) { $binSrc = $full; break }
    }
    if (-not $binSrc) {
        Die "未找到 wsys 二进制。请先构建：cargo build --release -p wsys（或用 bash scripts/deploy/deploy.sh 构建）"
    }
    Write-Info "从预构建二进制安装: $binSrc"
    $tmp = Join-Path $env:TEMP ("wsys-deploy-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
    New-Item -ItemType Directory -Path $tmp -Force | Out-Null

    # 复制二进制
    Copy-Item $binSrc (Join-Path $tmp "wsys.exe") -Force

    # 复制部署脚本
    $scriptsSrc = Join-Path $ProjectRoot "scripts"
    if (Test-Path $scriptsSrc) { Copy-Item $scriptsSrc (Join-Path $tmp "scripts") -Recurse -Force }

    # 复制 .env.example
    $envExample = Join-Path $ProjectRoot ".env.example"
    if (Test-Path $envExample) { Copy-Item $envExample (Join-Path $tmp ".env.example") -Force }

    # 停旧实例（若有），保留 .env 与 data。
    # 注意：备份目录必须在 $tmp 之外 —— $tmp 之后会被 Move 成 $Dir，
    # 原先用 $tmp/.env.keep 会在 move 后失效（路径不存在）。
    $keep = Join-Path $env:TEMP ("wsys-keep-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $keep -Force | Out-Null
    $oldEnv = Join-Path $Dir ".env"
    $hasEnv = Test-Path $oldEnv
    $envBackup = Join-Path $keep ".env"
    if ($hasEnv) { Copy-Item $oldEnv $envBackup -Force }
    $oldData = Join-Path $Dir "data"
    $hasData = Test-Path $oldData
    $dataBackup = Join-Path $keep "data"
    if ($hasData) { Move-Item $oldData $dataBackup -Force }
    if (Test-Path $Dir) { Remove-Item $Dir -Recurse -Force }
    Move-Item $tmp $Dir
    if ($hasEnv) { Copy-Item $envBackup (Join-Path $Dir ".env") -Force }
    if ($hasData) { Move-Item $dataBackup (Join-Path $Dir "data") }
    Remove-Item $keep -Recurse -Force -ErrorAction SilentlyContinue

    # wsys 二进制自包含，无需 Python/venv
    Write-Ok "代码就位于 $Dir（wsys 二进制自包含，无需额外依赖）"
}

function Do-Deploy() {
    # 每次部署都从项目产物重新安装（升级也走这里）。
    # Windows 上运行中的 exe 会被文件锁占用，所以先停旧实例再覆盖；
    # Install-FromSdist 会保留已有的 .env 与 data/。
    Stop-Instance $Port
    Install-FromSdist
    if (-not (Test-Path $WsysBin)) { Die "wsys 二进制缺失: $WsysBin（请确认产物包含 wsys.exe）" }
    # 安装/复用后刷新读取（新 .env 可能刚由 example 生成）
    $global:Port = Get-EnvValue $EnvInDir "WSYS_PORT" "7711"
    $global:Nrp = Get-EnvValue $EnvInDir "NGINX_ROOT_PATH" ""
    if (-not (Test-Path $EnvInDir)) {
        $example = Join-Path $Dir ".env.example"
        if (-not (Test-Path $example)) { Die "缺少 .env 且无 .env.example 可生成，请手工创建 $EnvInDir" }
        Copy-Item $example $EnvInDir
        Write-Info "已从 .env.example 生成 $EnvInDir（使用默认值，无需二次填写）"
    }

    # wsys 无必填密钥，直接用默认值启动
    # 端口校验（wsys 无 WECOM 必填项，仅校验端口）
    if ($Port -notmatch '^\d+$' -or [int]$Port -lt 1 -or [int]$Port -gt 65535) { Die "WSYS_PORT 必须在 1-65535 之间，当前: $Port" }
    Write-Ok "配置就绪（默认值）| 端口: $Port"
    $dataDir = Get-EnvValue $EnvInDir "DATA_DIR" (Join-Path $Dir "data")
    New-Item -ItemType Directory -Path $dataDir -Force | Out-Null

    # 单实例保护：先停旧再启新（端口+PID 双判）
    Stop-Instance $Port
    Start-Instance $Dir $WsysBin
    $b = Wait-Health $Port 40
    if (-not $b) {
        Write-Err "健康检查失败。排查: powershell -File deploy.ps1 logs 或 Get-Content $LogFile.err -Tail 100"
        exit 1
    }
    Write-Ok "部署成功: $b"
    if ($Nrp) {
        Write-Ok "直连地址 → http://127.0.0.1:$Port/api/health ｜ 反代前缀 → <nginx入口>$Nrp/api/health（send/callback 同前缀）"
    } else {
        Write-Ok "健康地址 → http://127.0.0.1:$Port/api/health"
    }
}

# ---------- uninstall（dry-run 预览 → --yes 门槛 + 危险路径守护）----------
function Guard-Dir($p) {
    $full = (Resolve-Path $p -ErrorAction SilentlyContinue).Path
    if (-not $full) { $full = $p }
    $norm = ($full -replace '/', '\').TrimEnd('\').ToLowerInvariant()
    $danger = @()
    $root = [IO.Path]::GetPathRoot($norm); if ($root) { $danger += $root.TrimEnd('\').ToLowerInvariant() }
    if ($env:USERPROFILE) { $danger += ($env:USERPROFILE -replace '/', '\').TrimEnd('\').ToLowerInvariant() }
    $danger += @("c:\users", "c:\windows", "\") | Where-Object { $_ }
    if ($norm -in $danger -or [string]::IsNullOrWhiteSpace($norm)) {
        Die "拒绝卸载危险路径: $full（系统根/用户主目录/公共目录）。--deploy-dir 应指向部署目录本身。"
    }
    # 再兜一层：路径段数 <2 的极浅目录（如 c:\）一律拒绝
    if (($norm -split '\\').Count -lt 2) { Die "拒绝卸载过浅路径: $full" }
}
function Do-Uninstall() {
    if (-not (Test-Path $Dir)) { Write-Ok "目录不存在，视为已卸载: $Dir"; exit 0 }
    Guard-Dir $Dir
    Stop-Instance $Port
    if ($DryRun -or -not $Yes) {
        $what = if ($KeepData) { "保留 data/ 与 .env，仅替换代码目录" } else { "删除整个 $Dir（含 .env/data）" }
        Write-Info "[dry-run] 将停止服务并：$what"
        Write-Warn "预览模式，未做任何删除。确认执行请加 --yes"
        exit 0
    }
    if ($KeepData) {
        $keep = Join-Path $env:TEMP ("wecom-keep-" + (Get-Random))
        New-Item -ItemType Directory -Path $keep -Force | Out-Null
        foreach ($s in @(".env", "data")) {
            $src = Join-Path $Dir $s
            if (Test-Path $src) { Copy-Item $src (Join-Path $keep $s) -Recurse -Force }
        }
        Remove-Item $Dir -Recurse -Force
        foreach ($s in @(".env", "data")) {
            $src = Join-Path $keep $s
            if (Test-Path $src) { New-Item -ItemType Directory -Path $Dir -Force | Out-Null; Move-Item $src (Join-Path $Dir $s) -Force }
        }
        Remove-Item $keep -Recurse -Force -ErrorAction SilentlyContinue
        Write-Ok "已卸载并保留 .env/data: $Dir"
    } else {
        Remove-Item $Dir -Recurse -Force
        Write-Ok "host 卸载完成: $Dir"
    }
    exit 0
}

# ---------- start/stop/restart/status/logs ----------
function Do-Start() {
    if (-not (Test-Path $WsysBin)) { Die "未部署：缺少 $WsysBin（请先运行 deploy）" }
    if (Get-PidAlive) { Write-Ok "服务已在运行 (PID $(Get-PidAlive))"; exit 0 }
    if (Port-Probe $Port) { Die "端口 $Port 上已有服务响应，拒绝重复启动（企微长连接单机器人）" }
    Start-Instance $Dir $WsysBin
    if (-not (Wait-Health $Port 30)) { Write-Err "启动后健康检查失败，查看日志: $LogFile"; exit 1 }
}
function Do-Stop() { Stop-Instance $Port }
function Do-Restart() {
    Stop-Instance $Port
    # 确保端口完全释放后再启动
    for ($_w = 0; $_w -lt 10; $_w++) {
        if (-not (Port-Probe $Port)) { break }
        Start-Sleep -Seconds 1
    }
    if (Port-Probe $Port) { Die "重启前端口 $Port 仍被占用，拒绝启动" }
    Start-Instance $Dir $WsysBin
    if (-not (Wait-Health $Port 30)) { Die "重启后健康检查失败" }
}
function Do-Status() {
    $alive = Get-PidAlive
    $resp = Port-Probe $Port
    if ($resp) {
        Write-Host "状态: active"
        Write-Host "健康: $resp"
        if ($alive) { Write-Host "PID: $alive" }
        # 从 server.json 读取 token，输出带 token 的访问 URL
        $serverJson = Join-Path $env:LOCALAPPDATA "win-systemmgr-mcp\server.json"
        if (Test-Path $serverJson) {
            try {
                $srv = Get-Content $serverJson -Raw | ConvertFrom-Json
                $srvPort = $srv.port
                $srvToken = $srv.token
                $srvBind = $srv.bindAddr
                $scheme = if ($srv.https) { "https" } else { "http" }
                $url = "${scheme}://${srvBind}:${srvPort}/?token=${srvToken}"
                Write-Host ""
                Write-Host "访问 URL: $url" -ForegroundColor Green
            } catch {
                Write-Warn "读取 server.json 失败: $($_.Exception.Message)"
            }
        } else {
            Write-Warn "未找到 server.json（$serverJson），无法生成访问 URL"
        }
    }
    elseif ($alive) { Write-Host "状态: active(pid)"; Write-Host "PID: $alive（端口暂无健康响应，可能启动中）" }
    else { Write-Host "状态: inactive"; exit 0 }
}
function Do-Logs() {
    # wsys 日志写在 %LOCALAPPDATA%\win-systemmgr-mcp\ 下，优先查部署目录的 .run/wsys.log，
    # 再查系统日志目录
    $logPaths = @(
        (Join-Path $RunDir "wsys.log"),
        (Join-Path $env:LOCALAPPDATA "win-systemmgr-mcp\wsys.log"),
        (Join-Path $env:LOCALAPPDATA "win-systemmgr-mcp\audit.jsonl")
    )
    $foundLog = $null
    foreach ($_l in $logPaths) {
        if (Test-Path $_l) { $foundLog = $_l; break }
    }
    if (-not $foundLog) {
        Write-Warn "未找到日志文件（查过: $($logPaths -join ', ')）"
        Write-Info "wsys 日志目录: $env:LOCALAPPDATA\win-systemmgr-mcp\"
        exit 0
    }
    Write-Info "日志文件: $foundLog"
    if ($Follow) { Get-Content $foundLog -Wait -Tail 50 } else { Get-Content $foundLog -Tail 200 }
}

function Get-HelpLikeUsage {
    Write-Host "用法: deploy.ps1 [动作] [选项]
  动作(缺省 deploy): deploy | uninstall|undeploy | start | stop | restart | status | logs | health
  选项: --deploy-dir <路径|~/...>  --service-mode systemd|nohup  --wait <秒>  --via <反代base-url>
        --follow  --dry-run  --yes  --keep-data  --no-start
  说明: 本 ps1 实现本机 host 象限；远程/docker 请用 Git Bash 的 deploy.sh（deploy.cmd 自动优选）。"
}

# ---------- 分派 ----------
if ($ShowHelp) { Get-HelpLikeUsage; exit 0 }
try {
    switch ($Action) {
        "deploy"    { Do-Deploy }
        "uninstall" { Do-Uninstall }
        "start"     { Do-Start }
        "stop"      { Do-Stop }
        "restart"   { Do-Restart }
        "status"    { Do-Status }
        "logs"      { Do-Logs }
        "health"    { Do-Health }
    }
} catch {
    Write-Err "部署执行异常: $($_.Exception.Message)"
    Write-Err "行: $($_.InvocationInfo.Line)"
    Write-Err "脚本: $($_.InvocationInfo.ScriptName)"
    exit 1
}
exit 0

