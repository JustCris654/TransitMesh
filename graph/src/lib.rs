//! Regional graph service. See `docs/contracts.md`, section "Graph API".
//!
//! Loads one GTFS or NeTEx feed at startup, groups its trips into RAPTOR patterns and
//! answers transit data queries over HTTP. No street data, no search.

pub mod api;
pub mod bicycles;
pub mod calendar;
pub mod config;
pub mod feed;
pub mod geometry;
pub mod gtfs;
pub mod mobility;
mod netex;
pub mod query;
pub mod realtime;

pub use api::{app, AppState};
pub use feed::{Feed, FeedMeta};
pub use gtfs::LoadError;

pub const SERVICE_NAME: &str = "graph";
pub const DEFAULT_ADDR: &str = "0.0.0.0:8081";
pub const DEFAULT_GTFS_PATH: &str = "data/gtfs/actv_aut.zip";
pub const DEFAULT_FEED_ID: &str = "actv-aut";

/// Resident and peak memory of this process in kB (`VmRSS`, `VmHWM`), Linux only.
pub fn memory_kb() -> Option<(u64, u64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
    };
    Some((field("VmRSS:")?, field("VmHWM:")?))
}

/// Loading frees about as much heap as the feed keeps (CSV rows, raw stop
/// times); glibc keeps it mapped unless asked to return it.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn release_freed_memory() {
    extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: malloc_trim only releases free heap pages; it has no preconditions.
    unsafe {
        malloc_trim(0);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn release_freed_memory() {}
