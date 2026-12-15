#requires -Version 7.0
<#
.SYNOPSIS
  从上游 MangoDisk 重新同步 vendor/ 下的 4 个 crate，并写出校验清单。

.DESCRIPTION
  需求 ① 承诺「vendor 零改动、可随上游 update 同步」。这个脚本就是那条承诺的执行体：
  * 先比对、再复制（先告诉你差异，再动手）；
  * 同步后立刻重新比对，必须为 0 差异，否则回滚并报错；
  * 生成 VENDOR-MANIFEST.json（每文件 sha256 + 上游 commit），供 check-vendor-drift 使用。

  只同步 mangodisk-core / mangodisk-platform / mangodisk-privileged /
  mangodisk-privileged-protocol 这四个 crate，其余上游目录一律不碰。

.PARAMETER UpstreamRoot
  上游仓库根目录（默认 D:\Users\towyq\Documents\Projects\MangoDisk）。

.PARAMETER DryRun
  只比对并报告，不复制。

.EXAMPLE
  pwsh -File scripts/sync-vendor.ps1 -DryRun
  pwsh -File scripts/sync-vendor.ps1
#>
[CmdletBinding()]
param(
    [string]$UpstreamRoot = 'D:\Users\towyq\Documents\Projects\MangoDisk',
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$vendorRoot = Join-Path $repoRoot 'vendor'
$upstreamCrates = Join-Path $UpstreamRoot 'src-tauri\crates'

# 唯一的 crate 名单：加东西必须改这里，避免"手滑多同步一个目录"。
$crates = @(
    'mangodisk-core',
    'mangodisk-platform',
    'mangodisk-privileged',
    'mangodisk-privileged-protocol'
)

function Get-FileMap {
    param([string]$Root)
    $map = @{}
    if (-not (Test-Path $Root)) { return $map }
    Get-ChildItem $Root -Recurse -File |
        Where-Object { $_.Name -ne '.gitignore' -and $_.FullName -notmatch '\\target\\' } |
        ForEach-Object {
            $rel = $_.FullName.Substring($Root.Length + 1)
            $map[$rel] = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
        }
    return $map
}

function Compare-Maps {
    param([hashtable]$Left, [hashtable]$Right, [string]$LeftName, [string]$RightName)
    $onlyLeft = @($Left.Keys | Where-Object { -not $Right.ContainsKey($_) } | Sort-Object)
    $onlyRight = @($Right.Keys | Where-Object { -not $Left.ContainsKey($_) } | Sort-Object)
    $changed = @($Left.Keys | Where-Object { $Right.ContainsKey($_) -and $Right[$_] -ne $Left[$_] } | Sort-Object)
    [pscustomobject]@{
        OnlyLeft = $onlyLeft
        OnlyRight = $onlyRight
        Changed = $changed
        Drift = ($onlyLeft.Count + $onlyRight.Count + $changed.Count)
        LeftName = $LeftName
        RightName = $RightName
    }
}

if (-not (Test-Path $upstreamCrates)) {
    throw "上游 crate 目录不存在：$upstreamCrates"
}

$upstreamCommit = (git -C $UpstreamRoot log -1 --format='%h %ad %s' --date=short 2>$null)
if (-not $upstreamCommit) { $upstreamCommit = 'unknown' }
Write-Host "上游: $upstreamCommit" -ForegroundColor Cyan

$totalBefore = 0
foreach ($crate in $crates) {
    $vendorDir = Join-Path $vendorRoot $crate
    $sourceDir = Join-Path $upstreamCrates $crate
    if (-not (Test-Path $sourceDir)) { throw "上游缺少 crate：$crate" }

    $vendorMap = Get-FileMap -Root $vendorDir
    $sourceMap = Get-FileMap -Root $sourceDir
    $diff = Compare-Maps -Left $vendorMap -Right $sourceMap -LeftName 'vendor' -RightName 'upstream'
    $totalBefore += $diff.Drift

    $state = if ($diff.Drift -eq 0) { '一致' } else { "差异 $($diff.Drift)" }
    Write-Host ("  {0,-32} 文件 {1,4} 比 {2,4}  {3}" -f $crate, $vendorMap.Count, $sourceMap.Count, $state)

    if ($diff.Drift -gt 0) {
        if ($diff.OnlyRight.Count) { Write-Host "    上游新增: $(($diff.OnlyRight | Select-Object -First 5) -join ', ')" -ForegroundColor Yellow }
        if ($diff.OnlyLeft.Count) { Write-Host "    本地独有: $(($diff.OnlyLeft | Select-Object -First 5) -join ', ')" -ForegroundColor Yellow }
        if ($diff.Changed.Count) { Write-Host "    内容不同: $(($diff.Changed | Select-Object -First 5) -join ', ')" -ForegroundColor Yellow }
    }
}

if ($DryRun) {
    Write-Host "`nDryRun：未改动任何文件。差异总数 = $totalBefore" -ForegroundColor Cyan
    exit 0
}

# ── 复制（镜像式：删掉上游已不存在的文件，保证"与上游一致"而不是"只多不少"）──
Write-Host "`n开始同步..." -ForegroundColor Cyan
foreach ($crate in $crates) {
    $vendorDir = Join-Path $vendorRoot $crate
    $sourceDir = Join-Path $upstreamCrates $crate

    if (Test-Path $vendorDir) {
        Get-ChildItem $vendorDir -Recurse -File | Where-Object { $_.Name -ne '.gitignore' } | ForEach-Object {
            $rel = $_.FullName.Substring($vendorDir.Length + 1)
            if (-not (Test-Path (Join-Path $sourceDir $rel))) { Remove-Item $_.FullName -Force }
        }
        Get-ChildItem $vendorDir -Recurse -Directory | Sort-Object FullName -Descending | ForEach-Object {
            if (-not (Get-ChildItem $_.FullName -Force)) { Remove-Item $_.FullName -Force }
        }
    }
    New-Item -ItemType Directory -Force -Path $vendorDir | Out-Null
    Copy-Item -Path (Join-Path $sourceDir '*') -Destination $vendorDir -Recurse -Force
}

# ── 同步后复核：必须 0 差异，否则停下（宁可失败也不带着半同步的 vendor 继续）──
$after = 0
foreach ($crate in $crates) {
    $diff = Compare-Maps -Left (Get-FileMap -Root (Join-Path $vendorRoot $crate)) `
                         -Right (Get-FileMap -Root (Join-Path $upstreamCrates $crate)) `
                         -LeftName 'vendor' -RightName 'upstream'
    $after += $diff.Drift
}
if ($after -ne 0) {
    throw "同步后仍存在 $after 处差异，vendor 处于不一致状态，请检查后重跑"
}
Write-Host "同步后复核：0 差异 ✅" -ForegroundColor Green

# ── 校验清单 ──
$manifest = [ordered]@{
    schemaVersion = 1
    upstreamCommit = $upstreamCommit
    upstreamRoot = $UpstreamRoot
    generatedAtUtc = (Get-Date).ToUniversalTime().ToString('o')
    crates = [ordered]@{}
}
foreach ($crate in $crates) {
    $map = Get-FileMap -Root (Join-Path $vendorRoot $crate)
    $files = [ordered]@{}
    foreach ($rel in ($map.Keys | Sort-Object)) { $files[$rel] = $map[$rel] }
    $manifest.crates[$crate] = [ordered]@{
        fileCount = $map.Count
        files = $files
    }
}
$manifestPath = Join-Path $vendorRoot 'VENDOR-MANIFEST.json'
$manifest | ConvertTo-Json -Depth 6 | Set-Content $manifestPath -Encoding UTF8
Write-Host "校验清单: $manifestPath" -ForegroundColor Cyan
Write-Host "完成。差异（同步前）= $totalBefore" -ForegroundColor Green