//! Result-page layer: data model, dimension inference, in-memory store and the
//! local HTTP server that renders and executes actions.

pub mod dims;
pub mod hardlink;
pub mod http;
pub mod model;
pub mod nav;
pub mod shell;
pub mod store;

pub use model::{
    format_bytes, format_count, ActionDef, CapabilityInfo, Dim, Dims, Item, Level, Meta, Page,
    PageBuilder, PageKind, Requires, Section, SessionRef, SummaryCard, Tag, Tier, Warning, SCHEMA,
};

use std::sync::atomic::{AtomicU64, Ordering};

static PAGE_COUNTER: AtomicU64 = AtomicU64::new(1);

/// `pg_` + 8 hex chars. Monotonic within a process and salted with the pid so two
/// processes never collide on an id that a stale URL might still reference.
pub fn new_page_id() -> String {
    let seq = PAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = blake3::Hasher::new();
    hasher.update(&std::process::id().to_le_bytes());
    hasher.update(&seq.to_le_bytes());
    hasher.update(&crate::paths::now_iso().into_bytes());
    let digest = hasher.finalize();
    format!("pg_{}", &digest.to_hex()[..8])
}