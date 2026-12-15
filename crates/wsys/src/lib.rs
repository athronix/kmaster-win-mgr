//! win-systemmgr-mcp — Windows system manager with approval-gated MCP tools.
//!
//! One binary, three adapters over one execution core:
//!
//! ```text
//!   wsys mcp    MCP stdio server  ─┐
//!   wsys serve  page/approval HTTP ├─ both share the in-process Store and the
//!   wsys <tool> CLI thin client   ─┘  mangodisk-core sessions of the server
//! ```
//!
//! Business logic is vendored from MangoDisk (`vendor/mangodisk-*`) and is not
//! modified; everything product-specific lives in `crates/wsys`.

pub mod actions;
pub mod cli;
pub mod client;
pub mod domains;
pub mod error;
pub mod mcp;
pub mod page;
pub mod paths;

pub const APP_NAME: &str = "win-systemmgr-mcp";
pub const APP_IDENTIFIER: &str = "app.win-systemmgr.mcp";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Version of the result-page JSON contract (`page-json/v1`).
pub const PAGE_SCHEMA_VERSION: &str = "1.0";

pub fn banner() -> String {
    format!("{APP_NAME} {APP_VERSION} (page-json {PAGE_SCHEMA_VERSION})")
}

/// Initialize logging into `%LOCALAPPDATA%\win-systemmgr-mcp\wsys.log`.
///
/// A tiny hand-rolled logger keeps the dependency set small and avoids the
/// `env_logger`-style global configuration racing with the vendored crates.
pub fn init_logging() {
    use std::io::Write;
    use std::sync::Once;

    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let level = std::env::var("WSYS_LOG")
            .ok()
            .and_then(|raw| raw.parse::<log::LevelFilter>().ok())
            .unwrap_or(log::LevelFilter::Info);
        let path = paths::state_root().ok().map(|root| root.join("wsys.log"));
        struct FileLogger {
            path: Option<std::path::PathBuf>,
            level: log::LevelFilter,
        }
        impl log::Log for FileLogger {
            fn enabled(&self, metadata: &log::Metadata) -> bool {
                metadata.level() <= self.level
            }
            fn log(&self, record: &log::Record) {
                if !self.enabled(record.metadata()) {
                    return;
                }
                let line = format!(
                    "{} {:<5} {}: {}\n",
                    paths::now_iso(),
                    record.level(),
                    record.target(),
                    record.args()
                );
                if let Some(path) = &self.path {
                    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                        let _ = file.write_all(line.as_bytes());
                    }
                }
                if record.level() <= log::Level::Warn {
                    eprint!("{line}");
                }
            }
            fn flush(&self) {}
        }
        let logger = FileLogger { path, level };
        if log::set_boxed_logger(Box::new(logger)).is_ok() {
            log::set_max_level(level);
        }
    });
}