# 上游调研：MangoDisk 可复用资产与隔离策略（Phase 1）

> 场景 A（新项目）。本文回答三件事：**能复用什么、以什么形态复用、如何让复用可持续**。
> 事实来源：`D:\Users\towyq\Documents\Projects\MangoDisk`（v2.1.2, `1292316`）第一手阅读 + `D:\dsh-workspace\MongoDisk-research\docs\*`。

---

## 1. 上游形态

| 事实 | 值 |
|---|---|
| 产品 | MangoDisk 2.1.2，Tauri 2 桌面应用（Rust 后端 + Vue 3 前端） |
| 许可 | **GPL-3.0-only**（`Cargo.toml:19`） |
| 业务内核 | `src-tauri/crates/mangodisk-core`（1.31 MB / 157 `.rs`，15 个域） |
| 平台层 | `src-tauri/crates/mangodisk-platform`（11 个 OS helper） |
| 规则库 | 260 条 filesystem TOML + 31 条 project-artifacts，编译期 `include!` 内嵌 |
| 命令面 | 131 个 Tauri 命令；**CLI 只有 `clean` 一条** |
| 会话模型 | 全部**进程内 static**（analysis 80 槽 / large-files 8 槽 / duplicates 单槽 / 各域单槽 plan） |

## 2. 隔离策略（关键决策）

### 2.1 结论：vendored subdirectory + workspace 继承 + sibling 布局 = **零改动复用**

三种可选隔离形态对比：

| 形态 | 改动量 | 上游同步成本 | 结论 |
|---|---|---|---|
| A. `git submodule` | 0 | 低，但需要上游仓库可访问、且要 submodule 工作流 | 可行，但对单人项目偏重 |
| B. `path` 依赖到源码目录 | 0 | **同步立即生效**，但本仓库不自洽（脱离该路径无法构建） | 只适合临时验证 |
| **C. vendored 目录 + workspace 继承 + sibling 布局** | **0 行代码改动** | 整目录替换 + 1 个记录文件 | **采用** |

C 的关键技巧有两条：

1. **sibling 布局**：把四个 crate 一起放进 `vendor/`，它们内部的
   `path = "../mangodisk-platform"`、`path = "../mangodisk-privileged-protocol"` 原样成立，
   不需要改任何 manifest。
2. **workspace 继承**：这些 manifest 用 `version.workspace` / `edition.workspace` /
   `rust-version.workspace` / `license.workspace`。根 `Cargo.toml` 的 `[workspace.package]`
   复制上游同名值（`2.1.2` / `2021` / `1.99.0` / `GPL-3.0-only`），于是子 crate 一个字都不用改。

因为这两点，**上游同步 = 整目录替换**，不存在三方合并冲突。

### 2.2 唯一的外部耦合

| 耦合 | 处置 |
|---|---|
| `mangodisk-privileged/build.rs` 读 `../../icons/windows/icon.ico` | 仓库根提供 `icons/windows/icon.ico` |
| `mangodisk-platform` 的 `linux-desktop-icons` 特性（默认可选） | 不启用；Linux 代码被 `cfg` 排除 |
| macOS 专属依赖（objc2/plist） | `target.'cfg(target_os="macos")'` 门控，Windows 不下载不编译 |
| `mangodisk-core/build.rs` 内嵌 `rules/**` | 随 crate 一起复制，规则更新无需改代码 |

### 2.3 Windows-only 的取舍

上游有大量 `#[cfg(target_os = "macos")]` / `linux` 实现。我们不删除它们（删了就要改代码，破坏零改动），
**只保证在 Windows 上不启用**，并用域层显式表达"该平台不支持"：

| 能力 | Windows 上游实现 | 本产品处置 |
|---|---|---|
| 应用残留（`leftovers`） | ❌（`supported=false`） | 工具返回**能力缺失页**，不伪装成功 |
| 应用优化/削瘦 | ❌（仅 macOS fat Mach-O） | 不注册工具 |
| Linux 桌面图标 / macOS 权限引导 | cfg 门控 | 不参与 Windows 构建 |
| Explorer 右键集成 | 需 `MangoDiskExplorer.dll`（由 app 的 build.rs 编出） | 暂不接入；`explorer_status` 列为规划中 |

## 3. 复用价值评分（对 MCP 产品）

| 资产 | 价值 | 说明 |
|---|---|---|
| `mangodisk-core` 业务域 | ★★★★★ | 291 条规则、全部保护路径、三段式 plan、`verify_absent` —— 这是"删了没事"的证明链 |
| `mangodisk-platform` helper | ★★★★★ | 注册表四视图、AppX PowerShell、服务/计划任务 COM、原生删除语义 |
| 内嵌规则库 | ★★★★★ | 单二进制自带，零资源分发 |
| 提权代理 / helper 协议 | ★★★★ | UAC 会话复用 + 值白名单，省掉重造 |
| Tauri 适配器（131 命令） | ★★ | 只作**参考**：用于核对 Core 的调用顺序与参数组合 |
| Vue 前端 | ★★★ | 只作**交互语义**参考（选择/确认/失败处理），不复制代码 |
| CLI（`clean`） | ★★ | 只作输出格式与退出码参考 |

## 4. 已知上游瑕疵（设计时必须绕开）

| # | 现象 | 我们的处置 |
|---|---|---|
| 1 | README 宣称「空间变化（两次扫描对比）」，代码只有 deep-clean 基线对比（`reporting/comparison.rs:11`） | 不实现该功能，也不在工具描述里承诺 |
| 2 | README 宣称「右键菜单管理」，实际只有一条 COM 命令（`EnumSubCommands` 返回 `E_NOTIMPL`） | 只暴露 `explorer_status`（规划中），不做菜单项管理 |
| 3 | `CleanupPlanService` 已实现但**无任何适配器接线** | 我们**不**直接依赖它；清理计划由 `actions` 的审批单承担 |
| 4 | `ScanItemStatus::ReviewOnly` / `StartupChangeSkipReason::RequiresElevation` 定义但从未产生 | 页面按"未出现即忽略"处理，不为其写分支 |
| 5 | 清理规则无中文名（文案在前端 locale） | 抽取 `cleanupRules.entries` 成 `data/zh-CN.cleanup.json`（261 条） |

## 5. 对 design 的硬约束（输入给 Phase 2）

1. **Core 必须运行在唯一长驻进程内**：会话是 static，跨进程即失效 → CLI 必须是瘦客户端，域扫描只能在服务进程执行。
2. **破坏性动作只能有一个入口**：Core 的 `execute_*` / `delete_*` 只允许被 `actions::runners` 调用。
3. **规则显示名要自带**：不引入前端，必须把中文词条作为数据文件内嵌。
4. **平台不支持要显式**：能力缺失返回页面而不是错误码，避免 agent 误判。
5. **许可传染**：本仓库必须 GPL-3.0-only；根 workspace 已声明。