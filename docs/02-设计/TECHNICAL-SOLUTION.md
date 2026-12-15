# 技术方案（Phase 2.2）

> 上游契约：`docs/02-设计/INTERFACE-page-json-v1.md`。本文只讲**为什么这样拆**与**数据怎么流**，
> 接口细节一律以契约为准。

---

## 1. 总体架构

```
┌──────────────────────────────────────────────────────────────────────┐
│ 一个进程 (wsys.exe)                                                   │
│                                                                      │
│  ┌────────────┐   ┌──────────────────────────────────────────────┐   │
│  │ MCP stdio  │   │ 页面服务 (tiny_http, 127.0.0.1:7711+)         │   │
│  │ (mcp.rs)   │   │  GET  /view/{id}   渲染                          │   │
│  │            │   │  GET  /api/page   读页                            │   │
│  │ 只读工具    │   │  POST /api/approval   建审批单                    │   │
│  │ ↓          │   │  POST /api/approval/{id}/decide  批准/拒绝         │   │
│  │ domains    │   │  POST /api/execute    执行（唯一入口）             │   │
│  └─────┬──────┘   └──────────────┬───────────────────────────────┘   │
│        │                          │                                  │
│        │  Page                    │  ExecuteParams                   │
│        ▼                          ▼                                  │
│  ┌──────────────────┐   ┌──────────────────────┐                     │
│  │ page::PageBuilder│   │ actions::execute      │                    │
│  │ 归一化/维度/分区   │   │ 审批消费→复算级别→     │                    │
│  └──────────────────┘   │ 提权门→前置校验→runner │                    │
│                          └──────────┬───────────┘                     │
│                                     │                                 │
│  ┌──────────────────────────────────▼───────────────────────────────┐ │
│  │ mangodisk-core (vendored, 未修改)                                  │ │
│  │ 15 域 / 291 条内嵌规则 / 三段式 plan / 保护路径 / 验证             │ │
│  └──────────────────────────────────┬───────────────────────────────┘ │
│                                     │                                 │
│  ┌──────────────────────────────────▼───────────────────────────────┐ │
│  │ mangodisk-platform (vendored)  注册表 / AppX / 服务 / COM / 提权    │ │
│  └──────────────────────────────────────────────────────────────────┘ │
└──────────────────────────────────────────────────────────────────────┘
        ▲                                        ▲
        │ JSON-RPC (stdio)                       │ HTTP (loopback+token)
   agent / IDE                             人的浏览器
```

### 1.1 为什么是单进程

| 备选 | 问题 |
|---|---|
| 每工具一进程（CLI 包装） | Core 会话是 `static`（analysis 80 槽 / duplicates 单槽 / plan 单槽），跨进程即失效：扫描产的 `scan_id`、plan、cleaner 预览缓存全部丢失 |
| daemon + 多客户端 | 正确但要多一套 IPC 协议与生命周期；本产品 v1 不需要多客户端 |
| **单进程：MCP + 页面服务同栈** | 会话天然共享；agent 触发的扫描，人立即能在页面看到并审批执行 |

代价：MCP 客户端必须容忍"页面服务同时占用一个回环端口"（已在文档与 `session_status` 中体现）。

### 1.2 职责边界（谁不许做什么）

| 模块 | 可以做 | 绝对不许 |
|---|---|---|
| `mcp.rs` | 读工具、发布页面 | 引用 `actions::*`、调用任何 `execute_*`/`delete_*` |
| `domains::*` | 调 Core 的**只读** scan/inspect/list、组页面 | 调任何变更 API |
| `page::http` | 建审批单、裁决、触发执行、跑工具 | 自己实现风险判断（必须走 `controls`） |
| `actions::runners` | **唯一**允许调 Core 变更 API 的地方 | 绕过 `actions::execute` 的校验 |
| `assets/report.html` | 渲染、收集选择、驱动确认步骤 | 硬编码任何风险规则（全从 `/api/actions` 读） |

## 2. 数据流

### 2.1 只读链路（agent 主导）

```
agent ──tools/call{cleanup_scan}──▶ mcp.rs
                                     └─ domains::cleanup::scan()  ← Core 只读扫描
                                          └─ PageBuilder::build()  (6 条归一化)
                                               └─ store::publish() → pageId
        ◀─ { pageId, pageUrl, itemCount, actions[] } ─┘
agent ──把 pageUrl 交给用户──▶ 浏览器 /view/{pageId}
```

### 2.2 决策与执行链路（人主导）

```
浏览器 ──POST /api/approval{pageId,actionId,itemIds}──▶ create_approval()
          ← { approvalId, level, requires, steps, totalBytes }
用户：读影响说明 → 勾选 → 打字（L9/L10）
浏览器 ──POST /api/approval/{id}/decide{approve,typedText}──▶ decide()
          ← { state: Approved }
浏览器 ──POST /api/execute{...,dryRun:false}──▶ 起线程 → actions::execute()
          ← { jobId }
浏览器 ──GET /api/progress/{jobId} (250ms)──▶ { state, done, total, results[] }
```

`actions::execute` 内部顺序（不可调换）：

1. `consume_approval`（一次性 + TTL + 页面/动作/条目集三元绑定）；
2. 用**当前**条目集复算规模与级别；若高于审批时的级别 → `PLAN_STALE` 拒绝（不擅自放大影响）；
3. 提权门：`requires.elevate && !is_elevated()` → `ELEVATION_REQUIRED`；
4. 规模上限（默认 50 GiB，可配）→ `INVALID_INPUT`；
5. 6 个前置判别器；任一 fail → 拒绝；
6. 派发 runner；逐项结果；
7. 写 `audit.jsonl`；更新 job；回填页面条目状态。

### 2.3 CLI 链路

```
wsys cleanup_scan --open
   └─ ensure_server()  → 读 server.json；无则 spawn `wsys serve --detach` 并等就绪
   └─ POST /api/tool{name,args}  ← 在**服务进程**里执行域扫描（会话留在该进程）
   └─ GET  /api/page/{id}        打印 JSON / --summary 打印摘要 / --open 打开页面
```

`wsys apply` 与页面走**同一条**执行链：`/api/approval` → `/decide` → `/execute` → 轮询。
`--yes` 只是"关掉演练模式"，不等于跳过确认；L9/L10 仍要 `--typed`。

## 3. 关键设计决策（ADR 摘要）

| # | 决策 | 备选 | 理由 |
|---|---|---|---|
| D1 | vendored 目录 + workspace 继承 + sibling 布局 | submodule / path 依赖 | 零改动 + 整目录替换同步（见调研文档 §2） |
| D2 | 结果页 JSON 作为唯一跨层结构 | 每层各自 DTO | 渲染/执行/CLI 共用一份；契约可测 |
| D3 | 风险级别 → 确认步骤**服务端派生** | 前端写 `if level>=L8` | 页面不承载规则；改级别只改一处 |
| D4 | 动作目录是全局注册表，页面只引用 id | 页面内联动作定义 | 悬空引用可被 `build()` 拒绝 |
| D5 | 审批单落盘、页面不落盘 | 都落盘 / 都不落盘 | 页面指向内存会话，重启即失效；审批需要跨进程与 TTL |
| D6 | `dryRun` 默认 true | 默认 false | 与产品"默认只读"一致；误点代价为 0 |
| D7 | 未实现工具不注册 | 注册并返回"未实现" | agent 不该看到"看起来能用其实不能用"的工具 |
| D8 | 中文规则名作为数据文件内嵌 | 运行时读上游 locale | 单二进制分发；同步时只换数据 |
| D9 | 审计写 JSONL | 写 SQLite | 追加即可、可 tail、无并发写风险 |
| D10 | CLI 走 HTTP 而非直连 Core | CLI 内直连 | 会话必须留在服务进程 |

## 4. 模块清单与依赖方向

```
cli ──▶ client ──▶ (HTTP) ──▶ page::http ──▶ actions ──▶ runners ──▶ mangodisk-core
 │                                │              │
 │                                ├─▶ page::store
 │                                ├─▶ domains::*
mcp ──▶ domains ──▶ page::{model,dims,store}
```

- `error` / `paths` / `page::model` 是被所有人依赖的叶子模块；
- `actions` 不依赖 `domains`（域只读，动作只写，二者不互相调用）；
- `mcp` 不依赖 `actions`（编译期就用测试 G1 盯住）。

## 5. 安全设计

| 层 | 措施 |
|---|---|
| 传输 | 仅 loopback；`/api/*` 需 `X-WSYS-Token`；`/view` 用 `?token=`（浏览器无法带 header），token 进程级随机 |
| 授权 | 一次性审批单 + 三元绑定（page/action/itemSet）+ TTL 10 分钟 |
| 提权 | 服务端二次判定 `requires.elevate`；缺失即拒绝，不降级 |
| 规模 | 单次 ≤50 GiB；超限拒绝并提示分批 |
| 路径 | 不接受任意路径参数；删除类动作只接受扫描结果里的条目 id |
| 数据 | 终端/日志不打印条目 label；审计只记 id 与计数 |
| 渲染 | 全字段 HTML 转义；无 `eval`；无第三方脚本 |
| 审计 | `audit.jsonl` 追加：时间/页面/动作/级别/条目数/结果/释放字节 |

## 6. 上游同步策略

见 `vendor/UPSTREAM.md`。要点：整目录替换 → `cargo build` → 规则文案数据文件按需重抽 → 提交。
冲突面为零，因为本产品所有代码都在 `crates/wsys`。

## 7. 性能与容量

| 项 | 值/策略 |
|---|---|
| 扫描 | 复用 Core：清理扫描 worker = min(4, 可用并行度)；重复文件全量哈希 ≤4 线程 |
| 页面 | 内存保留 64 个页面，超出按插入序淘汰（强制刷新后旧页面返回 404） |
| 审批 | 落盘保留 1 小时内的记录 |
| 任务 | 内存保留 64 个 job |
| 首屏 | 静态 HTML 单文件内联，无外部请求 |

## 8. 测试策略（详见 `docs/05-测试/TEST-PLAN.md`）

| 层 | 手段 |
|---|---|
| 单元 | `page::dims`、`actions::controls`、`actions::catalog`、`prechecks` |
| 契约 | `tests/contracts.rs` 12 条（G1/G3/G4/G6 + 一次性 + 升档 + 工具元数据） |
| 接口 | 无 token 401；缺审批 400；跨条目集消费失败；过期审批失败 |
| 端到端 | `cleanup_scan --open` → 页面勾选 → 演练 → 结果回填 |
| 回归 | 每次上游同步后跑全量 |