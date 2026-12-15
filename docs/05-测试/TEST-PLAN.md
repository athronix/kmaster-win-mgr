# 测试计划（Phase 4 / 6）

> 目标：**让「agent 不会误伤系统」这件事可被机器验证**，而不是靠人读代码。

## 1. 分层策略

| 层 | 范围 | 手段 | 现状 |
|---|---|---|---|
| L1 单元 | 风险派生、维度推断、动作目录自检、前置判别、词条 | `#[cfg(test)]` | 12 条 ✅ |
| L2 契约 | MCP 只读、悬空引用、审批一次性、升档、工具元数据 | `tests/contracts.rs` | 12 条 ✅ |
| L3 接口 | 鉴权、端点、错误码 | HTTP 探针（手工/脚本） | 6 项已验证 ✅ |
| L4 端到端 | 扫描 → 页面 → 审批 → 演练执行 → 结果回填 | 真机 | 1 条主链路 ✅ |
| L5 回归 | 上游同步后全量 | `cargo test` + L4 | 待 CI |

## 2. 契约测试清单（L2，必须全绿）

| # | 测试 | 守的是什么 |
|---|---|---|
| 1 | `g1_mcp_adapter_is_read_only` | MCP 源码不得出现 `actions::execute` 等破坏性符号 |
| 2 | `g3_dangling_action_reference_is_rejected` | 页面引用未知动作 → `build()` 失败（fail-closed） |
| 3 | `g3_duplicate_item_ids_are_rejected` | 条目 id 唯一 |
| 4 | `g4_every_catalog_action_is_complete` | 每个动作有 label/impact/steps，`dialog` 与级别一致 |
| 5 | `g6_execution_requires_an_approval` | 无审批单 → 拒绝执行 |
| 6 | `approval_is_one_shot_and_binds_the_item_set` | 一次性 + 页面/动作/条目集三元绑定 |
| 7 | `rejected_approval_cannot_execute` | 已拒绝不可执行 |
| 8 | `locked_items_cannot_be_approved` | 只读条目不得进入审批 |
| 9 | `large_selection_escalates_to_l8` | ≥200 MiB 自动升 L8（需双重确认） |
| 10 | `tool_list_is_read_only_and_annotated` | 每个工具 `readOnlyHint` / `_meta.risk=L0` |
| 11 | `planned_tools_are_not_callable` | 未实现工具不得出现在已实现清单 |
| 12 | `dims_are_filled_for_every_item` | 三层维度必须齐备 |

单元测试另含：L0/L10 确认步骤、`needsAdmin` 与级别解耦、维度推断、词条回退、前置判别。

## 3. 接口验证（L3，脚本化）

```powershell
$info = Get-Content "$env:LOCALAPPDATA\win-systemmgr-mcp\server.json" -Raw | ConvertFrom-Json
$h = @{ "X-WSYS-Token" = $info.token }

# 1) 健康检查（无需 token）
Invoke-RestMethod "http://127.0.0.1:$($info.port)/api/health"

# 2) 无 token → 必须 401
try { Invoke-WebRequest "http://127.0.0.1:$($info.port)/api/actions" } catch { $_.Exception.Response.StatusCode.value__ }

# 3) 动作目录
(Invoke-RestMethod "http://127.0.0.1:$($info.port)/api/actions" -Headers $h).actions.Count   # 期望 21

# 4) 无审批执行 → 必须 400 + APPROVAL_* 错误
Invoke-RestMethod "http://127.0.0.1:$($info.port)/api/execute" -Method Post -Headers $h -ContentType 'application/json' `
  -Body '{"pageId":"<id>","actionId":"cleanup_apply","itemIds":["rule:x"],"approvalId":"ap_fake","dryRun":true}'

# 5) 页面渲染
(Invoke-WebRequest "http://127.0.0.1:$($info.port)/view/<id>?token=$($info.token)" -UseBasicParsing).Content.Contains('window.__WSYS__')
```

| 项 | 期望 | 实测 |
|---|---|---|
| `/api/health` | `ok:true` | ✅ |
| 无 token | 401 | ✅ |
| `/api/actions` | 21 个动作 | ✅ |
| 无审批执行 | 拒绝 | ✅（测试 5） |
| `/view/{id}` | 含 bootstrap | ✅ |
| `/api/progress/{jobId}` | 有 results | ✅ |

## 4. 端到端验收（L4，人工）

```powershell
target\debug\wsys.exe cleanup_scan --summary   # → 打印摘要 + 页面 URL
```

1. 打开页面 URL：确认分区/条目/大小/标签/默认勾选正确；
2. 点「清理」→ 弹审批：级别 L7、需双重确认、影响说明完整；
3. 保持「演练模式」→ 执行 → 逐项出现 ✓ 与「演练：将删除 X」；
4. 关闭演练再执行一次：需额外勾选「真实改动」，L9/L10 还需打字确认；
5. 刷新页面：条目状态与上次结果一致（服务端已回填）。

已记录结果见 `.dev/project-dev-status.md` §二。

## 5. MCP 联调（L4）

```powershell
# initialize → tools/list → tools/call
$lines = @(
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"probe","version":"0"}}}',
  '{"jsonrpc":"2.0","method":"notifications/initialized"}',
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}',
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"volumes_list","arguments":{}}}'
)
[IO.File]::WriteAllText("$env:TEMP\mcp-in.txt", (($lines -join "`r`n") + "`r`n"))
Start-Process target\debug\wsys.exe -ArgumentList mcp -RedirectStandardInput "$env:TEMP\mcp-in.txt" `
  -RedirectStandardOutput "$env:TEMP\mcp-out.txt" -NoNewWindow -Wait
Get-Content "$env:TEMP\mcp-out.txt"
```

| 断言 | 期望 | 实测 |
|---|---|---|
| `initialize` | protocolVersion 2025-06-18 | ✅ |
| `tools/list` | 7 个工具 | ✅ |
| `tools/call` | `isError:false` + `pageUrl` | ✅ |
| 输出行数 | = 请求数（通知不回包） | 3 ✅ |

## 6. 回归门槛

每次变更必须全部通过，否则不合并：

```
cargo build -p wsys
cargo test  -p wsys          # 24 条
cargo clippy -p wsys --all-targets -- -D warnings
```

上游同步后额外人工跑 L4 主链路一次。

## 7. 尚未覆盖（诚实清单）

| 缺口 | 影响 | 计划 |
|---|---|---|
| 无 HTTP 层自动化测试 | 端点回归靠手工 | 引入 `tests/http.rs` 起真实 server |
| 无真实删除验证 | 只验证了演练 | 用测试目录 + `WSYS_TEST_ROOT` 做沙箱删除 |
| 无 MCP 客户端兼容性矩阵 | 只在自建探针上验证 | Claude Desktop / DSH 各跑一次 |
| 无并发/反复点击测试 | 同组并行锁未压测 | 页面脚本注入多点点击 |
| 无提权路径测试 | 需管理员会话 | 单独一轮以管理员运行 |