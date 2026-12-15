# 项目开发状态

> 最后更新：2026-12-14 ｜ 当前版本 0.1.0 ｜ 已完成变更 84 条（CL-001…CL-084）｜14/14 域 ｜ 上游可达零改动

## 一、总体状态

| 项 | 值 |
|---|---|
| 语言/构建 | Rust 2021，rustc 1.100.1（MSVC），workspace |
| 业务内核 | vendor 自 MangoDisk 2.1.2（4 个 crate，**901 文件逐字节一致**；`VENDOR-MANIFEST.json` 为基线） |
| 自有代码 | `crates/wsys`（lib + bin），约 10.0k 行；`scripts/` 2 个运维脚本 |
| 已实现域 | **14 / 14**（volumes / cleanup / analysis / large_files / apps / startup / settings / maintenance / privacy / duplicates / explorer / leftovers / history / session / conformance） |
| 已实现工具 | **32 / 32**（全部只读，全部产出审批页）✅ |
| 动作目录 | 22 个（已接 runner 16 个：open/reveal/cleanup/analysis_delete/large_files_delete/apps_remove_record/startup_*3/settings_*2/maintenance/privacy_*2/duplicates_delete/history_clear） |
| 契约测试 | 28 + 31 = **59 全绿**（含 **14 项**契约自检） |
| 质量门 | `cargo build` ✅ ｜ `cargo test` ✅ ｜ `cargo clippy -D warnings` ✅ ｜ `cargo build --release` ✅（14.34 MB，release 时间戳 20:06:23 已验证 32 工具） |
| 交付 | `wsys install` / `mcp-config` / `uninstall` + `docs/03-交付/INSTALL.md` |
| 上游同步 | `sync-vendor.ps1`（镜像式 + 同步后复核）/ `check-vendor-drift.ps1`（漂移 exit 1）；**合成升级演练通过**（2.1.2→2.1.3 零改动 + 42 测试全绿） |

## 二、验证记录（2026-12-07 真机）

| # | 验证 | 结果 |
|---|---|---|
| V1 | `wsys --version` | `win-systemmgr-mcp 0.1.0 (page-json 1.0)` |
| V2 | `wsys volumes_list --summary` | 真实读到 2 个卷（C: 250GB 用 236｜D: 225GB 用 169） |
| V3 | `wsys cleanup_scan --summary` | 78 项 / 17.9 GB；中文规则名（旧临时文件 20,365 文件等）；耗时 35s |
| V4 | 未授权访问 `/api/actions` | 401 ✅ |
| V5 | `/api/health` | `{"ok":true,...}` ✅ |
| V6 | 页面渲染 `/view/{id}` | 70,170 字节，含 `window.__WSYS__` 注入与渲染函数 ✅ |
| V7 | 审批流 | 建单 → L7（需 doubleConfirm）→ approve → execute(dryRun) → job done，逐项结果回填 ✅ |
| V8 | MCP stdio | initialize→2025-06-18；tools/list→7 个工具；tools/call→pageUrl（自动 7712 端口） ✅ |

## 三、已知限制（下一轮要先处理）

| # | 限制 | 影响 | 计划 |
|---|---|---|---|
| 1 | `wsys serve` 与 `wsys mcp` 同时运行仍会各自占端口（虽已能 ping 判活） | 两个进程各有自己的页面库 | CL-003 做「发现活服务则复用其端口」 |
| 2 | 域扫描是同步的（cleanup 35–60s） | MCP 客户端可能超时 | 改为「先返 jobId，页面轮询」 |
| 3 | 10 个域尚未实现（analysis/large_files/duplicates/apps/startup/settings/maintenance/privacy/explorer/leftovers） | 功能不完整 | 见任务树 T5.5–T5.13 |
| 4 | `cleanup` 未支持源级选择与关闭应用编排 | 丢失上游部分交互语义 | T5.2 续 |
| 5 | 提权动作在非管理员进程被拒 | 卸载/高危设置不可用 | 文档要求以管理员启动；后续自动探测并提示 |

## 四、下一步（按优先级）

1. **P0** 单实例服务发现（限制 #1）—— 否则真机上 UI 与 CLI 会打架；
2. **P0** 扫描异步化（限制 #2）—— 直接决定 MCP 可用性；
3. **P1** T5.6 large_files + T5.5 analysis（最常用、会话最典型的两个域）；
4. **P1** T5.8 apps + T5.9 startup（中等复杂度，动作最丰富）；
5. **P2** 其余域 + explorer。

## 五、索引同步

- `.dev/project-dir-file-index.md` ✅
- `.dev/docs-index.md` ✅
- `.dev/changed-log.md` ✅（CL-001）
- `.dev/changing-log.md` ✅（已迁移）
- `.dev/plan-action-tree-list.md` ✅
- `.dev/README.md` ✅