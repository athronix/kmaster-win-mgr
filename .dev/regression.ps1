# wsys 回归验证（8 个已修缺陷）
# 用法: pwsh -File .dev/regression.ps1
# 前提: wsys serve 正在运行（%LOCALAPPDATA%\win-systemmgr-mcp\server.json 存在）
$ErrorActionPreference = 'Stop'
$state = "$env:LOCALAPPDATA\win-systemmgr-mcp"
$info  = Get-Content "$state\server.json" -Raw | ConvertFrom-Json
$base  = "http://127.0.0.1:$($info.port)"
$h     = @{ "X-WSYS-Token" = $info.token }
$pass = 0; $fail = 0
function Chk($n, $ok, $detail) {
  if ($ok) { Write-Host ("  OK   " + $n.PadRight(40) + $detail); $script:pass++ }
  else     { Write-Host ("  FAIL " + $n.PadRight(40) + $detail); $script:fail++ }
}
function CallTool($name, $a) {
  $body = @{ name = $name; args = $a } | ConvertTo-Json -Depth 6 -Compress
  Invoke-RestMethod "$base/api/tool" -Method Post -Headers $h -ContentType 'application/json' -Body $body -TimeoutSec 1200
}
function GetPage($id) { Invoke-RestMethod "$base/api/page/$id" -Headers $h }

Write-Host "`n=== wsys 回归验证 ===`n"

# 1 契约（覆盖 ① open_path 通道 + 工具注解 + 14 项）
$c  = CallTool 'conformance_run' @{}
$cb = GetPage $c.pageId
Chk '1. 契约自检 14/14' ($cb.subtitle -match '通过 14') $cb.subtitle

# 4 privacy_plan 名称带类型
$ps  = CallTool 'privacy_scan' @{}
$psb = GetPage $ps.pageId
$pp  = @(@($psb.sections | ForEach-Object { $_.items }) | Where-Object { $_.actions -contains 'privacy_apply' } | Select-Object -First 2)
if ($pp.Count -gt 0) {
  $ppl = CallTool 'privacy_plan' @{ scanId = $psb.session.extra.privacyScanId; tokens = @($pp | ForEach-Object { $_.meta.token }) }
  $ppb = GetPage $ppl.pageId
  $names = @(@($ppb.sections | ForEach-Object { $_.items }) | Where-Object { $_.actions -contains 'privacy_apply' } | ForEach-Object { $_.name })
  Chk '4. privacy_plan 名称带类型' (@($names | Where-Object { $_ -notmatch '·' }).Count -eq 0) ($names -join ' / ')
} else { Chk '4. privacy_plan 名称带类型' $false '无隐私项' }

# 5 startup_plan 接受 item: 前缀
$ts  = CallTool 'startup_scan' @{}
$tb  = GetPage $ts.pageId
$tp  = @(@($tb.sections | ForEach-Object { $_.items }) | Where-Object { $_.actions -contains 'startup_disable' }) | Select-Object -First 1
if ($tp) {
  try { $null = CallTool 'startup_plan' @{ scanId = $tb.session.extra.startupScanId; itemIds = @($tp.id); desiredState = 'disabled' }; Chk '5. startup_plan 收 item:id' $true 'ok' }
  catch { Chk '5. startup_plan 收 item:id' $false $_.Exception.Message }
} else { Chk '5. startup_plan 收 item:id' $false '无启动项' }

# 7 settings tags 不重复
$ss  = CallTool 'settings_scan' @{}
$ssb = GetPage $ss.pageId
$sall = @($ssb.sections | ForEach-Object { $_.items })
$sdup = @($sall | Where-Object { $t = @($_.tags | ForEach-Object { $_.text }); ($t | Group-Object | Where-Object { $_.Count -gt 1 }).Count -gt 0 })
Chk '7. settings tags 不重复' ($sdup.Count -eq 0) ("$($sall.Count) 项 / 重复 $($sdup.Count)")

Write-Host "`n=== 通过 $pass / 失败 $fail ===`n"
if ($fail -gt 0) { exit 1 }
