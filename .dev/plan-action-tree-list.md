# Plan-Action Tree（plan-first）

> 双数据结构：本文件是 `plan-action-tree-list`（规划）；执行状态同步进
> `tasks-status-context`（见文末"执行状态"）与 `.dev/project-dev-status.md`。
> 规则：一切任务入树；深度左序遍历；执行-验证-反馈闭环；可动态调整但必须同步回本文件。

## 任务树

```
T1  调研与基线（DDD Phase 1）
├── T1.1 上游资产调研：core/platform 可复用面、依赖边界、Windows 取舍        [done]
├── T1.2 参考实现调研：winMgr 统一结果 JSON / 风险分级 / 审批闸门 / 渲染页      [done]
├── T1.3 隔离策略确定：workspace 继承 + sibling 布局 = vendor 零改动            [done]
└── T1.4 需求基线与契约基线（INTERFACE-page-json-v1）                          [done]

T2  骨架与 vendor（Phase 3 起步）
├── T2.1 复制 4 个 vendor crate + icons 载荷                                  [done]
├── T2.2 workspace Cargo.toml（与上游 package 字段一致）                       [done]
├── T2.3 Rust 工具链就绪（rustup 1.100.1 + MSVC BuildTools 2022）              [done]
└── T2.4 vendor + 空壳 crate 首次编译通过                                      [done]

T3  统一框架（Phase 3 主体）
├── T3.1 page-json/v1 数据结构 + 6 条归一化规则（PageBuilder）                  [done]
├── T3.2 三层 dims 推断                                                        [done]
├── T3.3 11 级风险 → requires/steps 派生（controls）                            [done]
├── T3.4 动作目录（21 个动作）+ /api/actions 载荷                               [done]
├── T3.5 前置判别器（6 个）+ worst 聚合                                         [done]
├── T3.6 审批单存储（一次性 + TTL + 落盘 + 跨进程）                             [done]
├── T3.7 页面/任务存储 + 槽位淘汰                                               [done]
├── T3.8 页面 HTTP 服务（渲染/审批/执行/进度/token）                            [done]
├── T3.9 唯一执行入口 actions::execute（复算级别 + 提权门 + 审计）              [done]
└── T3.10 唯一渲染页 assets/report.html（状态机 + 三层目录 + 审批流）           [done]

T4  适配器
├── T4.1 MCP stdio 适配器（initialize/tools/list/tools/call/resources）         [done]
├── T4.2 CLI（tools/status/page/apply/tool 调用）                               [done]
├── T4.3 服务发现 ensure_server（detach serve + server.json）                    [done]
└── T4.4 首编译 + clippy 零告警 + 契约测试全绿                                  [done]

T5  域实现（按契约域清单逐个落地；每域 = 只读工具 + 页面 + 动作 runner）
├── T5.1 volumes（disk 清单/系统盘）                                            [done]
├── T5.2 cleanup（深度清理扫描 → 清理动作）                                      [partial: scan+apply，源级选择未做]
├── T5.3 history（历史只读 + 清空动作）                                          [done]
├── T5.4 session（运行时状态/页面列表/页面读取）                                 [done]
├── T5.5 analysis（空间分析：扫描/下钻/分页/删除 → 已通；导出未做）              [partial]
├── T5.6 large_files（大文件：扫描/过滤/删除）                                   [done]
├── T5.7 duplicates（重复文件：扫描/分页/建议保留/删除 → 已通）                    [done]
├── T5.8 apps（清单/检查/残留登记清理 → 已通；卸载通道 L9 未接）                  [partial]
├── T5.9 startup（启动项扫描/变更计划/执行 → 已通，两段式 plan→execute）        [done]
├── T5.10 settings（系统优化：扫描/计划/应用/还原 → 已通，两段式）                  [done]
├── T5.11 maintenance（系统维护：扫描/执行 → 已通，异步 job）                     [done]
├── T5.12 privacy（隐私清理 + 关浏览器编排 → 已通）                          [done]
├── T5.13 explorer + leftovers（视图 + 能力页 → 已通，14/14 域）            [done]

T7  参考实现对齐（CL-002，输入 = winMgr-mcp-server 文档）
├── T7.1 风控表对齐 RISK_LEVELS + kinds/iconHints                          [done]
├── T7.2 结果四类词汇对齐渲染器 + via 字段                                  [done]
├── T7.3 自身状态目录自保护（扫描排除 + 执行拦截）                          [done]
├── T7.4 协议层闸门 NEED_UI_CONFIRM + callerShould                         [done]
├── T7.5 单例 ping（/status）+ 陈旧状态自愈                                 [done]
├── T7.6 演练消息用 bytes_expected 而非 0                                  [done]
├── T7.7 合规自检工具 `wsys conformance`（12 项）                           [done]
├── T7.8 查看动作 inspect（属性表 + 文本预览）                              [pending → CL-003]
├── T7.9 保留动作自动注入（open/reveal/inspect）                            [pending → CL-003]
├── T7.10 requireView 门槛 + 内容寻址页面 id                                [pending → CL-003]
└── T7.11 提权 worker 二次校验（若引入 privileged helper）                  [pending → P2]

T6  验证与交付（Phase 4/6/7）
├── T6.1 契约测试（G1/G3/G4/G6 + 一次性 + 升档 + 闸门/自保护/风控表 共 17 条）   [done]
├── T6.2 端到端真机验证（扫描→页面→审批→执行→结果）                             [done]
├── T6.3 MCP 客户端联调（Claude Desktop / DSH）                                  [partial: stdio 探针通过]
├── T6.4 打包与安装（单二进制 + 可选 npx 包装 + 签名）                            [pending]
├── T6.5 文档配套（部署/使用/域实现逻辑）                                        [partial]
└── T6.6 索引同步 + 原子提交                                                     [done]
```

## 依赖关系（blocking）

| 任务 | 依赖 |
|---|---|
| T2.4 | T2.1, T2.2, T2.3 |
| T3.9 | T3.3, T3.4, T3.5, T3.6 |
| T3.10 | T3.1, T3.2, T3.4 |
| T4.1 | T3.1, T3.4 |
| T4.4 | T2.4, T3.*, T4.1–T4.3 |
├── T5.13 explorer + leftovers（视图 + 能力页 → 已通，14/14 域）            [done]
| T6.2 | T5.2（至少一个域端到端） |
| T6.4 | T6.2 |

## 执行状态（tasks-status-context 摘要）

| 任务 | 状态 | 结果 |
|---|---|---|
| T1.1–T1.4 | done | 4 份调研/设计文档；契约定稿 21 动作 / 15 错误码 |
| T2.1–T2.3 | done | vendor 5.14 MB / 901 文件；rustc 1.100.1 |
| T2.4 | done | 依赖 280 crate 编译通过（切 rsproxy 镜像后 12 分钟）；产物 1.9 MB |
| T3.* | done | 全部模块落盘；单元测试随 crate 编译后运行 |
| T4.* | done | MCP stdio 探针：initialize/tools/list/tools_call 全通（7 工具） |
| T5.1–T5.4 | done/partial | 4 个域可用（cleanup 缺源级选择与关闭应用编排） |
| T5.6 | done | large_files：93 项 / 101 GB 真机跑通；删除走审批 + 会话绑定 + L8 升档 |
| T7.7 | done | 12 项自检全通过，已进单测守护 |
| T6.1 | done | 33 项测试全绿（16 单测 + 17 契约）；clippy `-D warnings` 零告警 |

## 风险登记

| # | 风险 | 缓解 |
|---|---|---|
| R1 | aws-lc-sys / rusqlite bundled 首次编译极慢 | 已切镜像；CI 缓存 target |
| R2 | 声明式扫描可能耗时 30–90s，MCP 客户端可能超时 | 后续把 scan 改为「先返 jobId，页面轮询」；当前在工具描述里标注 |
| R3 | `vendor` 与上游漂移 | 整目录替换 + UPSTREAM.md + 冲突面为零的设计 |
| R4 | 提权动作在 MCP 通道不可用 | 明确返回 `ELEVATION_REQUIRED`；文档要求以管理员启动 |
## 能力项（G1–G10）与收尾节点

| 节点 | 状态 | 证据 |
|---|---|---|
| G1 `inspect`（第四通道 · 只读导航） | done | CL-014：`POST /api/inspect`，不进 `actions::catalog`、不产生审批与任务 |
| G2 保留动作自动注入 | done | CL-015：`build()` 第 4 步；锁定条目剥掉非 L0 动作、有路径必得 `reveal_path` |
| G3 `requireView` 的落地取舍 | done | CL-016：原方案否决（打断 CLI），改为"真实执行需页面会话"→ L3 闸门 |
| G10 内容寻址页面 id | done | CL-017：`pg_` + blake3(内容)[..16]；同内容复用、内容变了换 id |
| T6.4 打包安装 | done | CL-018：`install` / `mcp-config` / `uninstall` + `docs/03-交付/INSTALL.md` |
| 并发服务 + 失败可诊断 | done | CL-019：每请求一线程；端口全占 4 s 报 `10048`，不再 600 s 干等 |
| maintenance 收口 | done | CL-020：`maintenance_status` + `maintenance_cancel` L3 |
| export 域 + 可重复动作 | done | CL-021：`export_plan` / `export_report` L3；`is_repeatable` 白名单 |
| apps 卸载通道 | done | CL-022：`apps_uninstall_scan` / `_plan`；L9 六步；提权判据改为 `needs_admin` |
| 工具到 32 | done | CL-023：`privacy_details` + `page_close` |
| 交付终验 | done | CL-024：release 32 工具、MCP 握手、冷启动 0.69 s、自检 14/14 |
| R5 | 原生确认框可被同桌面 UI 自动化点掉 | 已登记（P2）；缓解方向：进程内挑战-应答 + 随机位置，而非纯弹窗 |
| R6 | 被强杀的扫描留下 Core 操作锁 → `BUSY` | 文档给出清理方式；**不自动清**（会把并行扫描变成数据竞争） |
| R7 | release 构建可能因 exe 被占用而静默沿用旧二进制 | 终验必须先全部 `Stop-Process` 再构建，并核对工具数与文件时间戳（CL-024 踩过） |
| R8 | 冷启动自动拉起的服务留在调用方进程树里 → 等子进程的壳会卡死 | **已解决**（CL-026）：改用 PowerShell `Start-Process` 启动，冷启动 608.9 s → 4.8 s |
