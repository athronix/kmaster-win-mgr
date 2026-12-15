//! CorePort trait：所有域调用 Core 的抽象层。
//!
//! v1 实现 `InProcessCorePort`，直接调用 `mangodisk-core`。
//! v2 可添加 `IpcCorePort`，通过本地 socket / TCP 与常驻 daemon 通信。
//!
//! 这是方案 B → 方案 D 的预留抽象：替换一个 trait 实现，不需要重写任何域代码。
//! 参考：`D:\dsh-workspace\MongoDisk-research\docs\04-MCP-Server设计方案.md` §4.4

use std::sync::Arc;

/// Core 访问抽象。
///
/// 目前只声明了版本信息方法。实际域调用（scan/plan/execute）仍直接通过
/// `mangodisk_core::*` 调用，因为它们的签名复杂且类型化。
/// v2 实现 `IpcCorePort` 时，只需实现这个 trait，域代码不需要改动——
/// CorePort 是"边界抽象"，不是"全量代理"。
pub trait CorePort: Send + Sync {
    /// Core 的 schema 版本标识。
    fn schema_version(&self) -> String;

    /// Core 是否已初始化（ApplicationPaths 已配置）。
    fn is_initialized(&self) -> bool;
}

/// v1 实现：直接调用 `mangodisk-core`。
pub struct InProcessCorePort;

impl InProcessCorePort {
    pub fn new() -> Self {
        Self
    }
}

impl Default for InProcessCorePort {
    fn default() -> Self {
        Self::new()
    }
}

impl CorePort for InProcessCorePort {
    fn schema_version(&self) -> String {
        // Core 的 schema 版本通过 `mangodisk_core` 的模块导出
        // 如果没有直接的 version 函数，使用编译期常量
        env!("CARGO_PKG_VERSION").to_string()
    }

    fn is_initialized(&self) -> bool {
        // Core 的 ApplicationPaths 通过 OnceLock 配置
        // 检查 data/cache 目录是否已设置（通过尝试读取状态目录判断）
        crate::paths::state_root().map(|_| true).unwrap_or(false)
    }
}

/// 全局 CorePort 单例。
///
/// v1 使用 `InProcessCorePort`。v2 可替换为 `IpcCorePort`。
static CORE_PORT: std::sync::OnceLock<Arc<dyn CorePort>> = std::sync::OnceLock::new();

/// 获取全局 CorePort。
pub fn global() -> Arc<dyn CorePort> {
    CORE_PORT
        .get_or_init(|| Arc::new(InProcessCorePort::new()))
        .clone()
}

/// 获取 CorePort 的 schema 版本（便捷函数）。
pub fn schema_version() -> String {
    global().schema_version()
}

/// 检查 Core 是否已初始化（便捷函数）。
pub fn is_initialized() -> bool {
    global().is_initialized()
}
