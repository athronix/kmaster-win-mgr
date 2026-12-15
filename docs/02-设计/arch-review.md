# 架构 Review

> 版本：v1.0
> 日期：2026-12-15
> 对比基准：
> - 参考调研：`D:\dsh-workspace\MongoDisk-research\docs\04-MCP-Server设计方案.md`（推荐 B+ 方案）
> - 初始设计：`docs/02-设计/TECHNICAL-SOLUTION.md`、`INTERFACE-page-json-v1.md`、`REQUIREMENT-v1.md`
> - 新需求：`docs/00-需求/web-services-requirements.md`（远端 Web UI，web-services 方式）

---

## 1. 三方对比总览

### 1.1 方案选型对比

| 维度 | 参考调研 B+ | 初始设计（实际实现） | 新需求（web-services） |
|---|---|---|---|
| **进程模型** | 单进程：MCP + CLI + 预留 D 抽象 | 单进程：MCP + 页面 HTTP + CLI（三适配器同栈） | 单进程服务端 + 远端客户端（HOS ArkUI） |
| **Core 复用** | in-process 直调 `mangodisk-core` | in-process 直调 vendored `mangodisk-core` | 不变，服务端仍 in-process |
| **传输** | stdio（主）+ Streamable HTTP（次，仅 loopback） | stdio（MCP）+ tiny_http loopback（页面服务）+ CLI 走 HTTP | 服务端 HTTP 不变；端侧走 REST over LAN |
| **会话模型** | 进程内 static 会话，域级索引 | 进程内 Store（页面 64 槽 LRU + 审批单落盘 + job 64 槽） | 服务端不变；端侧无会话，纯消费 REST |
| **交付物** | MCP Server + CLI 并生 | MCP + 页面服务 + CLI（同一二进制三入口） | 服务端不变；端侧新增 HOS 页面模块 |
| **安全模型** | 启动门 + 路径门 + 计划门 + 范围门 + 权限门 + 隐私门 + 脱敏门 + 审计门 + 速率门 + 传输门 | 传输门（loopback+token）+ 授权门（一次性审批单+三元绑定+TTL）+ 提权门 + 规模门 + 路径门 + 渲染门 + 审计门 | 服务端安全不变；端侧需配合（token 管理、转义渲染） |

### 1.2 关键决策对照

| 决策点 | 参考调研 B+ | 初始设计 | 实际实现 | 新需求影响 |
|---|---|---|---|---|
| **会话共享** | 进程内 static，MCP 必须常驻 | 单进程共享 Store，agent 扫描人立即可见 | ✅ 单进程，Store 全局共享 | ✅ 不变，REST 消费同一 Store |
| **CLI 定位** | CLI 是兄弟交付物，非 MCP 的父亲 | CLI 走 HTTP 到服务进程，会话留在服务端 | ✅ CLI 是 thin client，POST /api/tool | ✅ 不变 |
| **导航动作分离** | 未明确 | 导航（open/reveal）走 /api/inspect，不进执行目录 | ✅ 已分离，conformance 检查 | ✅ 端侧可选实现 |
| **dryRun 默认** | 默认 true | 默认 true | ✅ 默认 true | ✅ 端侧需理解 dryRun 语义 |
| **未实现工具** | 不注册 | 不注册 | ✅ 已实现 34 个工具 | ✅ 端侧按 /api/actions 拉取 |
| **HTTP 传输** | 预留 Streamable HTTP（loopback+token） | 页面服务绑定 loopback + token | ✅ tiny_http，loopback + X-WSYS-Token | **需扩展**：当前仅 loopback，需支持 LAN 绑定 |

---

## 2. 当前架构实现评估

### 2.1 架构图（实际实现）

```
┌─────────────────────────────────────────────────────────┐
│  wsys.exe（单进程）                                       │
│                                                          │
│  ┌──────────┐  ┌─────────────────────────────────────┐  │
│  │ MCP stdio │  │ tiny_http 页面服务 (127.0.0.1:PORT)│  │
│  │ (mcp.rs)  │  │                                     │  │
│  │ 只读工具   │  │ GET  /view/{id}      渲染页         │  │
│  │ ↓         │  │ GET  /api/page/{id} 读页            │  │
│  │ domains   │  │ POST /api/approval   建审批单        │  │
│  └─────┬─────┘  │ POST /api/approval/{id}/decide      │  │
│        │        │ POST /api/execute     执行           │  │
│        │        │ GET  /api/progress/{jobId} 轮询      │  │
│        │        │ POST /api/tool       工具调用        │  │
│        │        │ POST /api/inspect    导航动作        │  │
│        │        └───────────────┬─────────────────────┘  │
│        │                      │ Page / ExecuteParams    │
│        ▼                      ▼                          │
│  ┌──────────────┐  ┌──────────────────────────────┐     │
│  │ page::store   │  │ actions::execute             │     │
│  │ 页面 LRU 64   │  │ 审批消费→复算级别→提权→      │     │
│  │ 审批单落盘     │  │ 前置校验→runner              │     │
│  │ job 64         │  └──────────────┬─────────────┘     │
│  └──────────────┘                  │                    │
│                                    ▼                    │
│                    mangodisk-core（vendored，未修改）    │
│                    15 域 / 291 规则 / plan / TTL        │
└─────────────────────────────────────────────────────────┘
         ▲                            ▲
         │ stdio JSON-RPC             │ HTTP loopback + token
   agent / IDE                    本机浏览器
```

### 2.2 与参考调研 B+ 的契合度

| 参考调研要求 | 实际实现 | 契合度 | 评价 |
|---|---|---|---|
| **in-process Core** | ✅ vendored 直调 | 完全 | 零 IPC 开销，会话天然共享 |
| **MCP 常驻** | ✅ `wsys mcp` stdio 常驻 | 完全 | 会话留在进程内，scan_id 不丢 |
| **CLI 并生** | ✅ CLI 走 HTTP 到服务进程 | 完全 | CLI 是 thin client，会话留在服务端 |
| **三段式确认** | ✅ 审批单 + 一次性消费 + TTL | 完全 | 比调研更严格（多了三元绑定+cookie 闸） |
| **dryRun 默认 true** | ✅ | 完全 | 与调研一致 |
| **安全模型** | ✅ 传输/授权/提权/规模/路径/渲染/审计 | 基本 | 缺调研的「启动门」「范围门」「隐私门」「速率门」（详见 §3） |
| **预留 D 抽象** | ❌ 未做 CorePort trait | **缺失** | 当前直接调 Core，无 IPC 抽象层 |
| **资源（Resources）** | ✅ mcp.rs 暴露 resources | 完全 | 与调研 §6.5 对齐 |
| **进度/取消** | ✅ jobId 轮询 + 进度回调 | 基本 | 无 SSE，用轮询（调研建议同步+异步混合） |

### 2.3 与初始设计的一致性

| 设计决策 | 实际实现 | 一致性 |
|---|---|---|
| D1 vendored + workspace 继承 | ✅ | 一致 |
| D2 page-json 作为唯一跨层结构 | ✅ page-json/v1 | 一致 |
| D3 风险级别服务端派生 | ✅ controls::requires_for | 一致 |
| D4 动作目录全局注册表 | ✅ catalog.rs | 一致 |
| D5 审批单落盘、页面不落盘 | ✅ | 一致 |
| D6 dryRun 默认 true | ✅ | 一致 |
| D7 未实现工具不注册 | ✅ | 一致 |
| D8 中文规则名内嵌 | ✅ data/zh-CN.*.json | 一致 |
| D9 审计 JSONL | ✅ audit.jsonl | 一致 |
| D10 CLI 走 HTTP | ✅ | 一致 |

**结论**：初始设计的 10 项 ADR 决策全部落地，实现与设计高度一致。

---

## 3. 架构批评与不足

### 3.1 与参考调研的差距

#### 批评 1：缺少「启动门」——无 `--allow-write` 开关

**调研要求**：无 `--allow-write` 时所有写工具返回 `WRITE_DISABLED`。

**当前实现**：写动作无启动级开关。只要进程启动，所有写动作都可用（仍需审批单，但缺少一层启动级禁用能力）。

**影响**：无法在「只读部署模式」下启动服务，比如只给 agent 扫描能力、不给写能力。

**建议**：增加 `--allow-write` / `--allow-system` 启动参数，未开启时写动作返回 `WRITE_DISABLED`。

**优先级**：P2

#### 批评 2：缺少「范围门」——无 `--deny-roots` / `--allow-roots`

**调研要求**：配置排除根目录，对删除目标做前缀校验。

**当前实现**：仅 cleanup 域有 `excludePaths` 参数，但这是工具级而非服务级。无全局的 `--deny-roots` 配置。

**影响**：无法在服务级禁止删除某些关键目录（如用户文档目录），只能依赖各域的扫描逻辑。

**建议**：增加服务级 `--deny-roots` 参数，在 `actions::execute` 的规模校验后增加一次路径前缀校验。

**优先级**：P2

#### 批评 3：缺少「隐私门」和「脱敏门」

**调研要求**：`privacy_details` 默认不返回 label；所有 path 字段默认裁剪为「相对+末段」。

**当前实现**：`privacy_details` 返回完整 label（URL/域名等私密数据）。path 字段直接返回全路径。

**影响**：日志和审计中可能泄露私密数据。

**建议**：增加 `--include-full-paths` 开关，默认裁剪 path；`privacy_details` 默认不返回 label，需显式开启。

**优先级**：P1

#### 批评 4：缺少「速率门」

**调研要求**：每域单飞；全局并发 ≤2 个写操作。

**当前实现**：无域级并发控制。多个写操作可同时执行（依赖 Core 的 fs2 文件锁，但跨域无限制）。

**影响**：可能出现多个写操作同时跑，增加系统负载和数据竞争风险。

**建议**：在 `actions::execute` 入口加域级 `tokio::sync::Mutex`，冲突返回 `BUSY {retryAfterMs}`。

**优先级**：P2

#### 批评 5：未预留 D 抽象（CorePort trait）

**调研要求**：所有工具实现成「调用 `CorePort` trait」，v1 直接调 Core，v2 可替换为 IPC 客户端。

**当前实现**：直接 `use mangodisk_core::*`，无抽象层。

**影响**：若未来需要 daemon 化（方案 D），需要重写所有域代码，而非替换一个 trait 实现。

**建议**：引入 `CorePort` trait，所有域调用经 trait 而非直接 Core。v1 实现 `InProcessCorePort`，v2 可加 `IpcCorePort`。

**优先级**：P2（当前无 daemon 需求，但预留成本低）

### 3.2 与新需求（web-services）的差距

#### 批评 6：HTTP 绑定仅限 loopback，不支持 LAN

**新需求**：鸿蒙端通过 `https://172.16.100.2:7720` 访问 wsys serve。

**当前实现**：`tiny_http` 绑定 `127.0.0.1`，外部不可达。

**影响**：**这是阻断性问题**——当前架构无法支持远端 Web UI。

**建议**：
1. 增加 `--bind` 启动参数，默认 `127.0.0.1`，可配置为 LAN 地址
2. 增加 HTTPS 支持（当前仅 HTTP）
3. 端点发现：端侧通过状态文件 `server.json` 获取端口，服务端需在 `server.json` 中写入实际绑定地址
4. 安全加固：LAN 绑定后需加强 token 强度、增加请求频率限制、考虑 mTLS

**优先级**：**P0（阻断）**

#### 批评 7：HTTP 传输安全不足

**新需求**：端侧通过 HTTPS 访问，token 走 header。

**当前实现**：仅 HTTP + `X-WSYS-Token` header。无 HTTPS、无 token 过期机制、无请求频率限制。

**影响**：LAN 内明文传输，token 可被嗅探。

**建议**：
1. 增加 HTTPS 支持（自签名证书或系统证书）
2. token 增加过期时间（当前进程级随机，进程存活期间有效）
3. 增加请求频率限制（防暴力枚举 token）
4. 考虑增加 mTLS（客户端证书双向认证）

**优先级**：**P0（阻断）**

#### 批评 8：端点发现依赖状态文件，无自动发现

**新需求**：端侧通过 `%LOCALAPPDATA%\win-systemmgr-mcp\server.json` 发现端口。

**当前实现**：`server.json` 存在，但端口是随机选择的（7711–7730），端侧需读取文件才知道。

**影响**：端侧无法在不读文件的情况下发现服务，跨平台（鸿蒙无法直接读 Windows 路径）时需固定配置。

**建议**：
1. 端侧第一版用固定配置（baseUrl + port），状态文件发现列为后续增强
2. 服务端在 `/api/health` 响应中返回当前端口，端侧可先探 `/api/health` 再获取端口
3. 或增加端口自动发现机制（如 7711–7730 顺序探测）

**优先级**：P1

#### 批评 9：页面渲染仅本机 HTML，无 ArkUI 适配层

**新需求**：端侧用 ArkUI 渲染 page-json/v1。

**当前实现**：`assets/report.html` 是完整 HTML 页面，浏览器直接打开。无 ArkUI 渲染逻辑。

**影响**：端侧需自行实现 page-json/v1 的 ArkUI 渲染，与 report.html 的渲染逻辑可能不一致。

**建议**：
1. 端侧实现独立的 ArkUI 渲染层，按 tier 配色、分区折叠、勾选交互与 report.html 对齐
2. 文档化 page-json/v1 的渲染规范，确保两端一致
3. 考虑将 report.html 的渲染逻辑提取为共享规范，两端各自实现

**优先级**：P1（端侧工作，服务端无改动）

### 3.3 架构层面的潜在风险

#### 风险 1：单进程既是 MCP 服务又是 HTTP 服务

**现状**：`wsys mcp` 同时启动 MCP stdio + HTTP 页面服务。

**风险**：
- MCP 客户端的 stdio 与 HTTP 服务在同一进程，HTTP 服务的异常可能影响 MCP 稳定性
- 端口占用：MCP 客户端可能因端口被占而无法启动

**当前缓解**：端口自动选择（7711–7730），`session_status` 展示当前端口。

**建议**：考虑将 HTTP 服务独立为可选模块，`wsys mcp` 默认只启 MCP，`wsys serve` 单独启 HTTP。CLI 可自动 spawn `wsys serve`。

**优先级**：P2

#### 风险 2：页面内存 LRU 64 槽，远端场景可能不够

**现状**：页面保留 64 个，超出按插入序淘汰。

**风险**：远端场景下，用户可能同时打开多个页面，64 槽可能不够。

**建议**：增加可配置上限（`WSYS_MAX_PAGES`），或考虑页面落盘（但需重新设计生命周期）。

**优先级**：P2

#### 风险 3：审批单 TTL 10 分钟，远端网络延迟可能不够

**现状**：审批单 TTL 10 分钟。

**风险**：远端网络（LAN/VPN）延迟较高，用户在页面上操作可能超过 10 分钟。

**建议**：增加可配置 TTL（`WSYS_APPROVAL_TTL_MS`），或对远端场景适当延长。

**优先级**：P2

---

## 4. 完善建议（按优先级）

### P0（阻断，必须完成）

| # | 事项 | 涉及模块 | 说明 |
|---|---|---|---|
| 1 | **支持 LAN 绑定** | `page/http.rs`、`cli.rs` | 增加 `--bind` 参数，默认 loopback，可配 LAN 地址 |
| 2 | **支持 HTTPS** | `page/http.rs` | 增加 HTTPS 支持（自签名证书或系统证书） |
| 3 | **token 安全加固** | `page/http.rs` | token 增加过期时间、请求频率限制 |
| 4 | **状态文件写入绑定地址** | `cli.rs` | `server.json` 中记录实际绑定地址，供端侧发现 |

### P1（重要，影响功能完整性）

| # | 事项 | 涉及模块 | 说明 |
|---|---|---|---|
| 5 | **隐私门** | `domains/privacy.rs` | `privacy_details` 默认不返回 label |
| 6 | **脱敏门** | `domains/*`、`page/http.rs` | path 字段默认裁剪，`--include-full-paths` 才给全路径 |
| 7 | **端侧 ArkUI 渲染规范** | `docs/` | 文档化 page-json/v1 渲染规范，确保两端一致 |
| 8 | **端点自动发现** | `page/http.rs`、端侧 | `/api/health` 返回端口，端侧可探测 |

### P2（优化，提升健壮性）

| # | 事项 | 涉及模块 | 说明 |
|---|---|---|---|
| 9 | **启动门** | `cli.rs`、`actions/mod.rs` | `--allow-write` / `--allow-system` 开关 |
| 10 | **范围门** | `actions/mod.rs` | `--deny-roots` 全局排除目录 |
| 11 | **速率门** | `actions/mod.rs` | 域级单飞，冲突返回 BUSY |
| 12 | **CorePort trait** | `domains/*` | 预留 D 抽象，v1 直调 Core，v2 可替换 |
| 13 | **HTTP 服务独立化** | `cli.rs` | `wsys mcp` 只启 MCP，`wsys serve` 单独启 HTTP |
| 14 | **页面槽位可配置** | `page/store.rs` | `WSYS_MAX_PAGES` 环境变量 |
| 15 | **审批 TTL 可配置** | `page/store.rs` | `WSYS_APPROVAL_TTL_MS` 环境变量 |

---

## 5. 演进路径建议

### 阶段 1：打通远端链路（P0）

```
wsys serve --bind 0.0.0.0 --https --cert <path> --key <path>
    ↓
端侧 ArkUI 通过 https://172.16.100.2:7720 访问
    ↓
F1 连接检查 → F4 页面渲染 → F5 审批 → F6 执行
```

**交付物**：
- wsys serve 支持 LAN 绑定 + HTTPS
- token 安全加固
- 端侧 F1/F4/F5/F6 切片实现

### 阶段 2：补安全门（P1）

```
启动门 --allow-write    → 只读部署模式
范围门 --deny-roots     → 全局排除目录
隐私门                   → 默认不返回 label
脱敏门                   → 默认裁剪 path
端点发现                 → /api/health 返回端口
```

**交付物**：
- 4 个安全门落地
- 端侧端点发现逻辑

### 阶段 3：健壮性优化（P2）

```
速率门    → 域级单飞
CorePort  → 预留 D 抽象
HTTP 独立 → MCP 与 HTTP 解耦
可配置化  → 页面槽位、TTL、日志级别
```

**交付物**：
- 健壮性优化落地
- CorePort trait 引入

---

## 6. 总结

### 6.1 当前架构的优点

1. **与参考调研 B+ 高度契合**：in-process Core、MCP 常驻、CLI 并生、三段式确认，核心决策全部落地
2. **与初始设计完全一致**：10 项 ADR 决策全部实现，无偏离
3. **安全模型扎实**：三重安全闸（cookie + 审批单 + 前置校验），运行时级别升级，规模上限保护
4. **单进程共享会话**：agent 扫描人立即可见，无需 IPC 协议
5. **页面-json 统一契约**：MCP / HTTP / CLI / 渲染四层共用一份结构

### 6.2 当前架构的不足

1. **阻断性**：HTTP 仅 loopback，无法支持远端 Web UI（P0）
2. **安全门缺失**：无启动门、范围门、隐私门、脱敏门、速率门（P1-P2）
3. **无 D 抽象**：直接调 Core，未来 daemon 化需重写（P2）
4. **HTTP 传输安全**：无 HTTPS、token 无过期、无频率限制（P0）

### 6.3 核心结论

当前架构在**本机场景**下是完整且健壮的，与参考调研 B+ 方案和初始设计高度一致。但面对**远端 Web UI** 的新需求，存在**阻断性不足**（HTTP 仅 loopback），需要优先解决 LAN 绑定和 HTTPS 问题。安全门方面，调研要求的多项措施尚未落地，需逐步补齐。

**建议**：按 P0 → P1 → P2 的优先级推进，先打通远端链路，再补安全门，最后做健壮性优化。
