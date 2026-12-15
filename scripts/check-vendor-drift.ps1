#requires -Version 7.0
<#
.SYNOPSIS
  检测 vendor/ 与「校验清单」或「上游仓库」之间的漂移。

.DESCRIPTION
  需求 ① 的守护者：vendor 必须与上游逐字节一致。任何本地改动都是技术债，
  必须在 CI / 提交前被发现。

  三种模式：
  * 默认：对照 VENDOR-MANIFEST.json（不依赖上游仓库是否在场，离线可跑）；
  * -AgainstUpstream：直接与上游仓库逐文件比对（更严格，需要上游在场）；
  * -Quiet：只输出结论行。

  退出码：0 = 无漂移；1 = 有漂移（或清单缺失）；2 = 参数/环境错误。

.EXAMPLE
  pwsh -File scripts/check-vendor-drift.ps1
  pwsh -File scripts/check-vendor-drift.ps1 -AgainstUpstream -UpstreamRoot D:\src\MangoDisk
#>
[CmdletBinding()]
param(
    [switch]$AgainstUpstream,
    [string]$UpstreamRoot = 'D:\Users\towyq\Documents\Projects\MangoDisk',
    [switch]$Quiet
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$vendorRoot = Join-Path $repoRoot 'vendor'
$manifestPath = Join-Path $vendorRoot 'VENDOR-MANIFEST.json'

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

$problems = [System.Collections.Generic.List[string]]::new()

if ($AgainstUpstream) {
    $upstreamCrates = Join-Path $UpstreamRoot 'src-tauri\crates'
    if (-not (Test-Path $upstreamCrates)) {
        Write-Error "上游 crate 目录不存在：$upstreamCrates"
        exit 2
    }
    $crates = @(Get-ChildItem $vendorRoot -Directory |
        Where-Object { $_.Name -like 'mangodisk-*' } |
        Select-Object -ExpandProperty Name)
    foreach ($crate in $crates) {
        $vendorMap = Get-FileMap -Root (Join-Path $vendorRoot $crate)
        $sourceMap = Get-FileMap -Root (Join-Path $upstreamCrates $crate)
        foreach ($rel in $vendorMap.Keys) {
            if (-not $sourceMap.ContainsKey($rel)) {
                $problems.Add("本地独有：$crate/$rel（上游已删除？）")
            } elseif ($sourceMap[$rel] -ne $vendorMap[$rel]) {
                $problems.Add("内容不同：$crate/$rel")
            }
        }
        foreach ($rel in $sourceMap.Keys) {
            if (-not $vendorMap.ContainsKey($rel)) {
                $problems.Add("上游新增未同步：$crate/$rel")
            }
        }
    }
    $mode = "上游仓库 ($UpstreamRoot)"
}
else {
    if (-not (Test-Path $manifestPath)) {
        Write-Error "缺少校验清单：$manifestPath（先跑 scripts/sync-vendor.ps1）"
        exit 2
    }
    $manifest = Get-Content $manifestPath -Raw | ConvertFrom-Json
    foreach ($crate in $manifest.crates.PSObject.Properties.Name) {
        $expected = $manifest.crates.$crate.files
        $actual = Get-FileMap -Root (Join-Path $vendorRoot $crate)
        foreach ($rel in $expected.PSObject.Properties.Name) {
            if (-not $actual.ContainsKey($rel)) {
                $problems.Add("文件缺失：$crate/$rel")
            } elseif ($actual[$rel] -ne $expected.$rel) {
                $problems.Add("内容被改动：$crate/$rel")
            }
        }
        foreach ($rel in $actual.Keys) {
            if ($expected.PSObject.Properties.Name -notcontains $rel) {
                $problems.Add("清单外新增：$crate/$rel")
            }
        }
    }
    $mode = "校验清单 ($($manifest.upstreamCommit))"
}

if ($problems.Count -eq 0) {
    if (-not $Quiet) { Write-Host "vendor 无漂移（对照：$mode）" -ForegroundColor Green }
    exit 0
}

Write-Host "vendor 存在 $($problems.Count) 处漂移（对照：$mode）" -ForegroundColor Red
$problems | Select-Object -First 40 | ForEach-Object { Write-Host "  $_" -ForegroundColor Yellow }
if ($problems.Count -gt 40) { Write-Host "  … 其余 $($problems.Count - 40) 处省略" -ForegroundColor Yellow }
Write-Host "`nvendor 应当零改动。若确实需要改上游行为，请在上游提 PR 后重新同步。" -ForegroundColor Cyan
exit 1