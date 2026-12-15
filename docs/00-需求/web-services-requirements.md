# Web Services 需求文档

> 版本：v1.0
> 日期：2026-12-15
> 依据：`docs/00-需求/web-services-requirements.md`、`docs/02-设计/arch-review.md`、`hos-winvm-gmr/docs/REQUIREMENT-gmr.md`
> 状态：需求基线

---

## 1. 背景与定位

当前 `win-systemmgr-mcp` 以**单进程**形态提供三种适配器（MCP stdio、本地页面 HTTP、CLI），页面服务仅绑定 `127.0.0.1` 回环地址，面向本机浏览器。

新需求要求实现一个**远端 Web UI**：用户在鸿蒙端（HOS ArkUI 页面）远程管理 Windows 虚拟机上的系统管家。这不是新增一个 GUI，而是**复用 wsys 现有的 REST API 能力**，在远端以 web-services 方式呈现。

**定位**：wsys serve 作为服务端，鸿蒙端作为客户端，通过 REST API 完成「扫描 → 展示 → 审批 → 执行 → 进度」全链路。

---

## 2. 约束（硬性）

| # | 约束 | 说明 |
|---|---|---|
| C1 | **只消费 wsys serve REST API** | 端侧不得直连 MCP、不得调用 CLI、不得直接执行 PowerShell |
| C2 | **端点发现** | 通过固定配置 / 状态文件发现服务地址（VM `172.16.100.2`，端口 7711–7730 自动选，状态文件 `%LOCALAPPDATA%\win-systemmgr-mcp\server.json`） |
| C3 | **鉴权** | `/status`、`/api/status`、`/api/health` 免 token；其余 `/api/*` 需 `X-WSYS-Token`（32hex 进程随机）；`/view/{pageId}` 与 `/` 用 `?token=` |
| C4 | **进度展示** | 第一版用轮询 `GET /api/progress/{jobId}`（SSE 列为后续增强） |
| C5 | **审批交互** | 与 mcp-wrapper 一致：分级（影响说明 → 勾选 → 打字确认） |
| C6 | **不改造 wsys 服务端** | 服务端当前已提供全部所需端点，端侧只做消费 |
| C7 | **ArkTS 合规** | 禁 any/unknown/var/解构/#private，UI 状态用 V1 `@State`，build() 内无局部变量/语句 |

---

## 3. 服务端能力盘点（wsys serve 当前已提供）

### 3.1 端点清单

| 方法 | 路径 | token | 用途 | 端侧需求 |
|---|---|---|---|---|
| GET | `/status` | 免 | 服务状态（pid/port/pages/uptime） | ✅ F1 |
| GET | `/api/health` | 免 | 健康检查 | ✅ F1 |
| GET | `/api/actions` | 需 | 动作目录（含级别/impact/requires） | ✅ F2 |
| GET | `/api/pages` | 需 | 页面列表 | ✅ F3 |
| GET | `/api/page/{id}` | 需 | 单页 JSON（page-json/v1） | ✅ F4 |
| POST | `/api/approval` | 需 | 创建审批单 | ✅ F5 |
| POST | `/api/approval/{id}/decide` | 需 | 批准/拒绝 | ✅ F5 |
| POST | `/api/execute` | 需 | 触发执行 | ✅ F6 |
| GET | `/api/progress/{jobId}` | 需 | 轮询执行进度 | ✅ F6 |
| POST | `/api/tool` | 需 | 工具调用（生成新页面） | ✅ F3+ |
| POST | `/api/inspect` | 需 | 导航动作（打开/定位） | ✅ 可选 |
| POST | `/api/page` | 需 | 页面提交 | 可选 |
| POST | `/api/shutdown` | 需 | 关闭服务 | ❌ 不暴露 |

### 3.2 审批流时序（服务端已完整实现）

```
1. POST /api/approval {pageId, actionId, itemIds[]}
     ← {approvalId, action, level, requires, itemCount, totalBytes, needsTyping}
2. 端侧按 requires 渲染：影响说明(dialog) → 勾选(doubleConfirm) → 打字确认(typeConfirm)
3. POST /api/approval/{approvalId}/decide {decision, typedText?}
     ← {ok, approvedAt}
4. POST /api/execute {pageId, actionId, itemIds[], approvalId, dryRun?}
     ← {jobId}
5. GET /api/progress/{jobId}（轮询直到 done/failed）
     ← {state, done, total, results[]}
```

- 审批单：pending → approved/rejected → consumed（一次性）；TTL 10 分钟
- 过期返回 `APPROVAL_EXPIRED`；拒绝后执行返回 `APPROVAL_REJECTED`

### 3.3 安全模型（服务端已实现，端侧需配合）

| 层 | 措施 | 端侧影响 |
|---|---|---|
| 传输 | 仅 loopback + token | 端侧需配置正确的 baseUrl 与 token |
| 授权 | 一次性审批单 + 三元绑定 + TTL | 端侧需在 TTL 内完成 decide → execute |
| 提权 | 服务端二次判定 | 端侧需展示「需提权」提示 |
| 规模 | 单次 ≤50 GiB | 端侧需展示规模信息 |
| 路径 | 不接受任意路径 | 端侧无需处理 |
| 渲染 | 全字段 HTML 转义 | 端侧 ArkUI 需自行渲染，注意转义 |

---

## 4. 功能切片（端侧，彼此独立）

### F1 · 连接与健康检查

| 项目 | 内容 |
|---|---|
| **依赖 API** | `GET /status`、`GET /api/health` |
| **功能** | 检查 wsys 服务是否可达、版本是否匹配、运行时长 |
| **端侧实现** | `ConnectionService` → 调 `/api/health` → 展示「已连接/未连接」状态卡 |
| **配置** | baseUrl + port + token（从配置或状态文件获取） |
| **优先级** | P0 |

### F2 · 动作目录

| 项目 | 内容 |
|---|---|
| **依赖 API** | `GET /api/actions` |
| **功能** | 拉取动作目录，按级别/影响展示，供用户了解可执行操作 |
| **端侧实现** | `ActionsService` → 拉取目录 → 按级别分组展示 |
| **配置** | 无需额外配置 |
| **优先级** | P1 |

### F3 · 页面列表

| 项目 | 内容 |
|---|---|
| **依赖 API** | `GET /api/pages`、`POST /api/tool` |
| **功能** | 列出已有结果页；支持通过工具调用生成新页面 |
| **端侧实现** | `PagesService` → 拉取列表 → 展示可点击的页面条目 |
| **配置** | 无需额外配置 |
| **优先级** | P1 |

### F4 · 页面详情渲染

| 项目 | 内容 |
|---|---|
| **依赖 API** | `GET /api/page/{id}` |
| **功能** | 拉取 page-json/v1，渲染为 ArkUI 卡片：标题、摘要、分区、条目、勾选框 |
| **端侧实现** | `PageRenderService` → 解析 page-json → 按 tier 着色渲染 |
| **关键约束** | 渲染逻辑与 report.html 对齐（tier 配色、勾选交互、分区折叠） |
| **优先级** | P0 |

### F5 · 审批流

| 项目 | 内容 |
|---|---|
| **依赖 API** | `POST /api/approval`、`POST /api/approval/{id}/decide` |
| **功能** | 用户勾选条目 → 创建审批单 → 按 requires 分级确认 → 提交决定 |
| **端侧实现** | `ApprovalService` → 创建审批单 → 渲染分级确认 UI → 提交 decide |
| **分级渲染** | ① dialog：显示影响说明；② doubleConfirm：L7+ 二次确认；③ typeConfirm：L9+ 输入「确认」 |
| **优先级** | P0 |

### F6 · 执行与进度

| 项目 | 内容 |
|---|---|
| **依赖 API** | `POST /api/execute`、`GET /api/progress/{jobId}` |
| **功能** | 触发执行 → 轮询进度 → 展示完成/失败结果 |
| **端侧实现** | `ExecuteService` → 调 execute → 轮询 progress → 展示进度条 + 结果 |
| **轮询策略** | 间隔 250ms（与 mcp-wrapper 一致）；可配置 pollIntervalMs |
| **优先级** | P0 |

---

## 5. 配置模型

### 5.1 端侧配置（gmr.config.json）

```json
{
  "baseUrl": "https://172.16.100.2",
  "port": 7720,
  "token": "<占位，生产取 keystore>",
  "timeoutMs": 10000,
  "pollIntervalMs": 250,
  "endpoints": {
    "STATUS":    { "path": "/status",            "method": "GET",   "auth": false },
    "HEALTH":    { "path": "/api/health",        "method": "GET",   "auth": false },
    "ACTIONS":   { "path": "/api/actions",       "method": "GET",   "auth": true  },
    "PAGES":     { "path": "/api/pages",         "method": "GET",   "auth": true  },
    "PAGE_BY_ID":{ "path": "/api/page/{id}",     "method": "GET",   "auth": true  },
    "APPROVAL":  { "path": "/api/approval",      "method": "POST",  "auth": true  },
    "DECIDE":    { "path": "/api/approval/{id}/decide", "method": "POST", "auth": true },
    "EXECUTE":   { "path": "/api/execute",       "method": "POST",  "auth": true  },
    "PROGRESS":  { "path": "/api/progress/{jobId}", "method": "GET", "auth": true  },
    "TOOL":      { "path": "/api/tool",          "method": "POST",  "auth": true  },
    "INSPECT":   { "path": "/api/inspect",       "method": "POST",  "auth": true  }
  }
}
```

### 5.2 端点发现策略

| 策略 | 说明 | 优先级 |
|---|---|---|
| 固定配置 | 端侧配置文件写死 baseUrl + port | P0（第一版） |
| 状态文件 | Windows 侧写 `%LOCALAPPDATA%\win-systemmgr-mcp\server.json`，端侧读取 | P1（后续增强） |
| 端口扫描 | 7711–7730 自动探测可用端口 | P2（可选） |

---

## 6. 端侧技术要求

### 6.1 ArkTS 合规

| 约束 | 说明 |
|---|---|
| 禁 `any` / `unknown` | 类型必须明确 |
| 禁 `var` | 用 `let` / `const` |
| 禁解构 | 不使用解构赋值 |
| 禁 `#private` | 用常规私有方法 |
| UI 状态用 `@State` | V1 装饰器 |
| build() 内纯渲染 | 无局部变量/语句，逻辑提到 private 方法 |

### 6.2 分层

```
配置层  gmr/config/ConfigLoader.ets    从 rawfile 读取 + 校验
模型层  gmr/model/Types.ets            page-json/v1 类型、ApiKey、错误码
传输层  gmr/api/ApiClient.ets          @ohos.net.http 封装：端点解析 + token + 错误映射
服务层  gmr/service/*.ets              六个独立功能切片
页面层  pages/Index.ets                ArkUI 主页面
```

### 6.3 错误处理

| 情况 | 端侧错误码 |
|---|---|
| 401 / 缺 token | `E_AUTH` |
| 404 | `E_NOT_FOUND` |
| `APPROVAL_EXPIRED` | `E_APPROVAL_EXPIRED` |
| `APPROVAL_REJECTED` | `E_APPROVAL_REJECTED` |
| 超时 | `E_TIMEOUT` |
| 连接失败 | `E_NETWORK` |
| 其他 | `E_INTERNAL` |

`ApiResult<T>` 统一结构（`ok` / `data` / `errorCode` / `message`），service 不抛异常到 UI。

### 6.4 可测性

- service 与 ApiClient 解耦，可注入 mock
- `ConfigLoader.parseAndValidate` 为纯函数，便于单测
- `scripts/static_check.py`：JSON/json5 合法、ArkTS 禁用语法、索引存在、文档-代码一致性

---

## 7. 非功能需求

| 维度 | 要求 |
|---|---|
| **性能** | 页面列表/详情拉取 ≤2s（局域网）；进度轮询间隔 250ms 可配置 |
| **可靠性** | 审批单 TTL 10 分钟；超时后提示重新发起；执行失败后展示逐项结果 |
| **安全** | token 不硬编码（生产取 keystore）；ArkUI 渲染时全字段转义 |
| **可维护** | 端点配置驱动，API 变更只改配置不碰页面代码；六个切片独立可替换 |
| **诚实标注** | 本机无 DevEco SDK 时，`@ohos.net.http` 签名需 DevEco d.ts 核对，代码中标注，不臆造 |

---

## 8. 明确不做

| 不做 | 理由 |
|---|---|
| 不做产品界面本体 | 各自为独立模块 |
| 不做 mcp-wrapper | 各自为独立模块 |
| 不做智能助手 | 各自为独立模块 |
| 不做 wsys 服务端改造 | 服务端已提供全部所需端点 |
| 第一版不做 SSE | 用轮询替代，降低复杂度 |
| 第一版不做 keystore 集成 | token 配置占位并标注 |
| 不做多机管理 | 单 VM 场景，多机为后续扩展 |
