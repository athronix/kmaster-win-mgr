# Vendored upstream record

| 项 | 值 |
|---|---|
| 上游项目 | MangoDisk（Tauri 2 桌面端，GPL-3.0-only） |
| 上游版本 | **2.1.2** |
| 上游 commit | `1292316 chore(release): bump version to 2.1.2` |
| 上游路径 | `D:\Users\towyq\Documents\Projects\MangoDisk` |
| 同步日期 | 2026-12-07 |
| 许可 | GPL-3.0-only（本仓库同许可，见根 `Cargo.toml`） |

## 复制清单（整目录，逐字节复制）

| 目标 | 来源 | 文件数 | 说明 |
|---|---|---|---|
| `vendor/mangodisk-core` | `src-tauri/crates/mangodisk-core` | 607 | 15 个业务域 + 291 条内嵌规则 |
| `vendor/mangodisk-platform` | `src-tauri/crates/mangodisk-platform` | 263 | 平台适配 + 11 个 helper |
| `vendor/mangodisk-privileged` | `src-tauri/crates/mangodisk-privileged` | 29 | Windows 服务（CPU 温度） |
| `vendor/mangodisk-privileged-protocol` | `src-tauri/crates/mangodisk-privileged-protocol` | 2 | 上述服务的 IPC 协议 |
| `icons/windows/icon.ico` | `src-tauri/icons/windows/icon.ico` | 1 | `mangodisk-privileged/build.rs` 的 `../../icons/windows/icon.ico` 需要 |

## 为什么能做到零改动

1. **sibling 布局**：四个 crate 在 `vendor/` 下保持与上游相同的相对位置，其内部
   `path = "../mangodisk-platform"` 等依赖无需改写。
2. **workspace 继承**：它们的 manifest 使用 `version.workspace`/`edition.workspace`/
   `rust-version.workspace`（以及 privileged 的 `license.workspace`）；根 `Cargo.toml` 提供
   与上游 **完全相同** 的 `[workspace.package]` 值。
3. **不启用的可选能力**：`mangodisk-platform` 的 `linux-desktop-icons` 特性默认关闭；
   macOS/Linux 专属代码由 `cfg` 排除，Windows 构建不展开。

## 唯一需要注意的上游耦合

- `vendor/mangodisk-privileged/build.rs` 读取 `../../icons/windows/icon.ico` 与同目录的
  `windows-service.manifest`。前者必须放在仓库根的 `icons/windows/icon.ico`。
- `vendor/mangodisk-core/build.rs` 在编译期内嵌 `rules/**`（291 条 TOML）。规则库更新
  不需要改代码，重新复制 `rules/` 即可。

## 同步步骤（每次上游发版）

```powershell
$src = "D:\Users\towyq\Documents\Projects\MangoDisk\src-tauri\crates"
foreach ($c in "mangodisk-core","mangodisk-platform","mangodisk-privileged","mangodisk-privileged-protocol") {
  Remove-Item "vendor\$c" -Recurse -Force
  Copy-Item "$src\$c" "vendor\$c" -Recurse
}
Copy-Item "D:\Users\towyq\Documents\Projects\MangoDisk\src-tauri\icons\windows\icon.ico" "icons\windows\icon.ico" -Force
# 规则文案同步（可选，仅为中文显示名）
# 重新从 src/locales/zh-CN.json 抽取 cleanupRules 到 crates/wsys/data/zh-CN.cleanup.json
cargo build -p wsys
```

预期 diff：**仅本文件 + 数据文件 + Cargo.lock**。

---

## 同步演练记录（CL-013，2026-12-07）

需求 ① 的核心承诺是「vendor 零改动、可随上游 update 同步」。这里记录**实测证据**，
不是保证，是跑过的结果。

### 一、当前一致性（静态）

| crate | vendor 文件数 | 上游文件数 | 仅本地 | 仅上游 | 内容不同 |
|---|---:|---:|---:|---:|---:|
| mangodisk-core | 607 | 607 | 0 | 0 | 0 |
| mangodisk-platform | 263 | 263 | 0 | 0 | 0 |
| mangodisk-privileged | 29 | 29 | 0 | 0 | 0 |
| mangodisk-privileged-protocol | 2 | 2 | 0 | 0 | 0 |
| **合计** | **901** | **901** | **0** | **0** | **0** |

逐文件 SHA-256 比对，上游 `1292316 chore(release): bump version to 2.1.2`（2026-11-27）。

### 二、工具（把承诺变成可重复执行）

| 脚本 | 作用 |
|---|---|
| `scripts/sync-vendor.ps1` | 比对 → 镜像复制 → **同步后复核必须 0 差异** → 写 `VENDOR-MANIFEST.json`。`-DryRun` 只报告。 |
| `scripts/check-vendor-drift.ps1` | 漂移检测：默认对照清单（离线可跑），`-AgainstUpstream` 直接比上游。有漂移 `exit 1`。 |

同步是**镜像式**的：上游删掉的文件本地也删，避免"只多不少"的假一致。

### 三、合成升级演练（动态，这是关键证据）

上游当前没有新提交（本地 = origin），于是造一次合成更新来验证更新路径：

1. 复制上游 4 个 crate 到临时目录；
2. 施加两处变更 —— `mangodisk-core` 版本 `2.1.2 → 2.1.3`、`lib.rs` 追加一个**公共函数**；
3. `sync-vendor.ps1 -UpstreamRoot <临时目录>` → 检出 2 处差异 → 同步 → 复核 0 差异；
4. `cargo build`：**自动重编 `mangodisk-core v2.1.3`**；
5. `cargo test -p wsys`：**42 个测试全绿**；
6. **我们的代码一行未改**（drill 期间没有任何非 vendor 文件被动过）；
7. 从真实上游还原 → 漂移检查 `exit 0` → 重新编译 + 42 测试全绿。

结论：**上游更新 = 跑一次 `sync-vendor.ps1` + 重编译**。不需要改 vendor，也不需要改我们的适配层
（除非上游改了**我们正在调用**的公开签名，那时改动只发生在 `crates/wsys/src/{domains,actions}`，
即我们自己的层，vendor 仍然零改动）。

### 四、边界（诚实说明）

* 演练用的是**加法式**变更（新增函数 + 版本号）。若上游**改签名/删函数**，我们必然要改适配层——
  那是正常维护，不是 vendor 改动；演练不能证明"永不改代码"，只能证明"vendor 永不需要改"。
* `version.workspace = true` 是上游的写法，我们 vendor 的 crate 依赖根 `Cargo.toml` 提供 workspace 字段；
  上游若改这些字段的含义，跟随成本在根 `Cargo.toml`（一处），不在 901 个文件里。
* 上游未提供 stable API 承诺：`mangodisk-core` 是桌面应用的内部 crate，semver 不构成契约。
