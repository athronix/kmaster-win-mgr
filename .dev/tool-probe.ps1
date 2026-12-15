param(
  [string]$Tool,
  [string]$ArgsJson = "{}",
  [int]$WaitSec = 0
)
$root="D:\Users\towyq\Documents\Projects\win-systemmgr-mcp"
$state="$env:LOCALAPPDATA\win-systemmgr-mcp"
$info = Get-Content "$state\server.json" -Raw | ConvertFrom-Json
$base = "http://127.0.0.1:$($info.port)"
$h = @{ "X-WSYS-Token" = $info.token }
$body = @{ name = $Tool; args = ($ArgsJson | ConvertFrom-Json) } | ConvertTo-Json -Depth 8 -Compress
$sw = [Diagnostics.Stopwatch]::StartNew()
try {
  $resp = Invoke-RestMethod "$base/api/tool" -Method Post -Headers $h -ContentType 'application/json' -Body $body -TimeoutSec 600
} catch {
  Write-Host ("TOOL_ERROR: " + $_.ErrorDetails.Message)
  exit 1
}
$sw.Stop()
$pageId = $resp.pageId
$b = Invoke-RestMethod "$base/api/page/$pageId" -Headers $h
Write-Host ("PAGE_ID=" + $pageId)
Write-Host ("ELAPSED=" + [math]::Round($sw.Elapsed.TotalSeconds,1) + "s")
Write-Host ("TITLE=" + $b.title)
Write-Host ("SUBTITLE=" + $b.subtitle)
Write-Host ("KIND=" + $b.kind + "  TOOL=" + $b.tool)
Write-Host ("PAGE_ACTIONS=" + ((($b.actions.PSObject.Properties | ForEach-Object { $_.Name }) -join ',')))
Write-Host ("NOTES=" + ((@($b.capability.notes) -join ' | ')))
Write-Host ("SUMMARY=" + (($b.summary | ForEach-Object { $_.label + '=' + $_.value }) -join ', '))
Write-Host ("SESSION_EXTRA=" + ($b.session.extra | ConvertTo-Json -Compress -Depth 4))
$its = @($b.sections | ForEach-Object { $_.items })
Write-Host ("TOTAL_ITEMS=" + $its.Count)
Write-Host "SECTIONS:"
$b.sections | ForEach-Object {
  $withAct = @($_.items | Where-Object { $_.actions.Count -gt 0 }).Count
  Write-Host ("  [" + $_.title + "] " + $_.items.Count + " 项, 有动作 " + $withAct + ", tier=" + $_.tier + ", actions=[" + (($_.actions) -join ',') + "]")
}
Write-Host "SAMPLE_ITEMS:"
$its | Select-Object -First 4 | ForEach-Object {
  Write-Host ("  - " + $_.name)
  Write-Host ("      detail=" + $_.detail)
  Write-Host ("      path=" + $_.path + "  size=" + $_.size + "  actions=[" + (($_.actions) -join ',') + "]")
  if($_.readonlyReason){ Write-Host ("      readonly=" + $_.readonlyReason) }
  if($_.tags){ Write-Host ("      tags=[" + (($_.tags | ForEach-Object { $_.text }) -join ',') + "]") }
}
Write-Host ("VIEW_URL=" + $base + "/view/" + $pageId + "?token=" + $info.token)
