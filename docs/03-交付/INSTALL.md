# 安装与接入

本文是 `win-systemmgr-mcp`（命令 `wsys`）的安装、接入、卸载说明。
只做三步：**放一个 exe → 加一段 MCP 配置 → 重启客户端**。

全部操作都不写注册表、不建服务、不改系统设置。卸载就是把这两件事反过来。

---

## 一、前置条件

| 项 | 要求 |
|---|---|
| 系统 | Windows 10 / 11（x64）。本项目只做 Windows |
| 运行库 | 无需额外安装（单文件 exe，静态链接 STL） |
| 权限 | 常规安装**不需要**管理员。部分动作（禁用服务、写 HKLM）执行时需要，页面会标「需管理员」 |

---

## 二、安装

```powershell
# 1. 先看它会做什么（不改任何文件）
.\wsys.exe install --dry-run

# 2. 真装：复制到 %LOCALAPPDATA%\win-systemmgr-mcp\bin\ 并加入用户 PATH
.\wsys.exe install

# 想自己管 PATH、不修改环境变量：
.\wsys.exe install --no-path
```

安装只做两件事：

1. 把 `wsys.exe` 复制到 `%LOCALAPPDATA%\win-systemmgr-mcp\bin\wsys.exe`；
2. （可选）把这个目录追加到**用户** PATH。

> 为什么装在状态目录里而不是 Program Files：本产品会在这里维护审批记录、页面缓存与安装产物，集中一处便于卸载与排障，也避免写系统目录。

---

## 三、接入 MCP 客户端

```powershell
wsys mcp-config
```

输出一段可直接粘贴的 JSON，其中 `command` 是**当前 exe 的真实绝对路径**：

```json
{
  "mcpServers": {
    "win-systemmgr-mcp": {
      "command": "C:\\Users\\<你>\\AppData\\Local\\win-systemmgr-mcp\\bin\\wsys.exe",
      "args": ["mcp"]
    }
  }
}
```

常见配置文件位置：

| 客户端 | 路径 |
|---|---|
| Claude Desktop | `%APPDATA%\Claude\claude_desktop_config.json` |
| Cursor | `%USERPROFILE%\.cursor\mcp.json` |
| VS Code | `.vscode\mcp.json`（工作区级） |

改完**重启客户端**。

> `command` 必须是绝对路径。抄文档里的示例路径是安装后最常见的失败原因，所以这里用命令生成，不写死。

---

## 四、验证装好了

```powershell
wsys --version          # win-systemmgr-mcp 0.1.0 (page-json 1.0)
wsys tools              # 应列出 32 个只读工具
wsys volumes_list       # 生成一个结果页，输出 pageUrl
```

本机实测基线（release 14.34 MB）：

| 项 | 结果 |
|---|---|
| 工具数 | 32（CLI 与 MCP 通道一致） |
| 动作数 | 23 |
| 冷启动 time-to-ready | **0.69 s** |
| 自检 `conformance_run` | 14 / 14 |

MCP 通道自检（不依赖任何客户端）：

```powershell
'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"probe","version":"0"}}}',
'{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' | wsys mcp
```

应看到 `initialize` 结果与 26 个工具。

---

## 五、第一次用：三种形态

| 形态 | 命令 | 是否需要审批 |
|---|---|---|
| 扫描（MCP 工具 / CLI） | `wsys cleanup_scan` | 不需要：只读 |
| **演练** | `wsys preview --page <id> --action cleanup_apply --items <a,b>` | 不需要：不落地 |
| **申请审批** | `wsys request --page <id> --action cleanup_apply --items <a,b> --open` | 生成审批单并把页面交给人 |
| **真实执行** | 只能由**人在页面上**点击 | 需要：审批 + （L6+）原生确认框 |

命令行**没有**"直接执行"的能力，这是刻意的：能执行破坏性动作的只有那个页面。

---

## 六、状态与数据在哪

| 内容 | 位置 |
|---|---|
| 安装的 exe | `%LOCALAPPDATA%\win-systemmgr-mcp\bin\wsys.exe` |
| 服务信息（端口/token） | `%LOCALAPPDATA%\win-systemmgr-mcp\server.json` |
| 审批记录 | `%LOCALAPPDATA%\win-systemmgr-mcp\approvals.json` |
| 页面缓存 | 内存（最多 64 页，LRU） |

这些路径**被自身保护**：清理/分析/重复文件扫描都会把它们排除，任何时候都不会被本工具删掉。

---

## 七、卸载

```powershell
wsys uninstall          # 预览：会删什么
wsys uninstall --yes    # 真删 bin/
```

卸载后请手动移除用户 PATH 里的条目——我们不擅自改 PATH 之外的东西。

`approvals.json` 等记录默认保留，便于审计；要彻底清干净，删除整个 `%LOCALAPPDATA%\win-systemmgr-mcp` 目录即可。

---

## 八、挂接真实 MCP 客户端的验证

本机已实测（CL-027）。用一个标准 stdio JSON-RPC 客户端把完整会话走通：

```powershell
node scripts\mcp-probe.js .\target\release\wsys.exe
```

覆盖 initialize → tools/list → 只读调用 → 带参调用 → 未知工具 → 缺参数 → 连续调用，**16/16 通过**。
MCP 模式下冷启动 **0.1 s**，工具返回含 `pageUrl` 与 page-json 摘要。

已挂接 **Claude Desktop**（配置在 `%APPDATA%\Claude\claude_desktop_config.json`，原配置已备份）。
改完配置文件需**重启客户端**才会加载新 MCP。

> 注意：MCP 通道下 `analysis_scan` 的 `path` 是必填，省略会报错而不是默认扫全盘。

## 九、排障（原八）

| 现象 | 原因 / 处理 |
|---|---|
| 客户端里看不到工具 | ① 配置里 `command` 不是绝对路径；② 没重启客户端；③ 手工跑一次 `wsys tools` 看是否有输出 |
| `status` 报 `BUSY` | 有另一个实例持有页面服务，等它退出或先 `wsys page list` 确认 |
| 页面打不开 | 端口占用：服务会在 7711–7730 之间挑第一个空闲端口，`wsys status` 会显示实际端口 |
| 某动作标「需管理员」 | 该动作要写 HKLM 或操作服务；用管理员身份重跑工具即可，页面会重新生成 |
| 演练显示「计划未被消耗」 | 正常：演练不落地、不消耗计划，可反复演练 |
| 真实执行没反应 | L6+ 需要在**桌面**上点一下原生确认框；如果被其它窗口盖住，看任务栏 |

---

## 九、已知限制（实测，不是猜测）

### 1. ~~首次冷启动可能很慢~~ → 已修复（并更正上一版错误归因）

上一版本文写的是"首次启动要采集应用清单，实测 613 s"。**那个归因是错的。**

实测服务 time-to-ready 只有 **3.97 s**。真正的 600 秒卡顿来自：页面服务**串行处理请求**，
一个长扫描会把后续所有请求堵在队列里（CL-019 已改为每请求一线程）。

现在：冷启动 ~4 s；长扫描进行中其它请求 **0.07–0.15 s** 正常返回。

| 现象 | 处理 |
|---|---|
| 冷启动约 4 秒 | 正常（Core 初始化 + 端口绑定） |
| 想更快 | 让 `wsys serve` 常驻（登录自启），其余命令复用同一服务 |

### 1b. 端口全被占用时（7711–7730）

如果上一次的实例没退出、或别的程序占了这段端口，现在会在 **4 秒内**明确报错并指出原因
（`无法绑定 127.0.0.1:7711-7730 … os error 10048`），不再干等。
处理：结束占用进程，或手动 `wsys serve` 看完整输出。

### 2. 扫描被强行中断会留下 Core 操作锁

若某个扫描（如 `cleanup_scan`）进程被强杀，`mangodisk-core` 的互斥锁会残留，之后所有同类操作都报：

```
[BUSY] another MangoDisk operation is already running; requested=cleanup_scan lock=operation-kind-cleanup_scan.lock
```

处理：确认没有正在跑的扫描后，清掉残留锁

```powershell
Remove-Item "$env:LOCALAPPDATA\win-systemmgr-mcp\core-data\runtime\operation-*.lock" -Force
```

（这些锁属于 Core，本产品不去自动删它们——**自动清锁会让"真的有并行扫描"变成数据竞争**。）

### 3. ~~短命 CLI 命令在"没有服务"时可能卡住~~ → 已修复（CL-026）

冷启动曾出现 600 s 卡死：自动拉起的服务留在调用方进程树里，壳退出时要等它。
现已改用 PowerShell `Start-Process` 启动（唯一实测真正脱离的方式），**冷启动 608.9 s → 4.8 s**。
下面保留推荐做法，只为说明"常驻更省事"：

### 3b. 短命 CLI 命令在"没有服务"时可能卡住（历史记录）

若你在**会等待所有子进程结束**的壳里（PowerShell、CI 步骤、某些任务运行器）第一次运行
`wsys <工具>`，自动拉起的服务会成为该壳的后代，壳会一直等它退出 → 命令卡到超时（实测 600 s）。

**正确用法（也就是推荐用法）**：

```powershell
# 先起一次常驻服务
Start-Process wsys -ArgumentList serve -WindowStyle Hidden
# 之后所有命令都是毫秒级
wsys volumes_list
```

* **MCP 客户端不受影响**：客户端只等 `wsys mcp` 进程本身，不等它的后代（实测 `tools/list` = 32）。
* 机制与试过的方案记录在 `.dev/changed-log.md` CL-025 与风险 R8；**没有标成已修复**。

### 3b. 页面服务依附于启动它的进程树

自动拉起的服务随调用方进程树的存活期结束而退出。若你希望页面在指令结束后仍然可访问，
请显式常驻：`wsys serve`（后台）或配一个登录自启项。

> 曾尝试让服务脱离父进程的 job object（`CREATE_BREAKAWAY_FROM_JOB`），但实测会导致调用方
> 一直挂住不返回，比"服务寿命短"更糟，因此未采用。

---

## 十、能力边界（提前说清）

| 限制 | 说明 |
|---|---|
| 删除不进回收站 | Core 没有回收站通道，删除是永久的；页面会标 `L7/L8` 并要求二次确认 |
| 应用卸载未接入 | `apps` 页面对卸载项是只读的——需要外部安装器编排，尚未实现，因此不给假按钮 |
| 应用残留扫描不支持 | Windows 上没有可靠的"残留"判定依据，`leftovers_scan` 给的是能力说明页，不是"你很干净" |
| 隐私清除粒度 | Core 只返回聚合计数，无逐条回执；结果文案如实说明 |
| 升级跟随上游 | `vendor/` 与上游逐字节一致，换新版只需跑 `scripts/sync-vendor.ps1` 再重编译（见 `vendor/UPSTREAM.md`） |