//! Core admin API: graph self-registration (`docs/contracts.md` section 3.5,
//! design in `docs/internals/hot-reload.md`).
//!
//! A graph that starts announces itself to the core with
//! `POST /admin/graphs`; the core pulls the rest through the graph API,
//! rebuilds its planner and swaps it in. The same `POST` is repeated as a
//! heartbeat, and `DELETE /admin/graphs/{feed_id}` removes the graph.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// `POST /admin/graphs` body: who the graph is and where the core reaches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterRequest {
    /// The graph id; must equal what `{url}/v1/feed` reports.
    pub feed_id: String,
    /// Base URL the core uses for every graph call (no trailing `/v1`).
    pub url: String,
    /// Must equal what `{url}/v1/feed` reports.
    pub feed_version: String,
}

/// Outcome of a registration or removal for the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegisterStatus {
    /// A planner rebuild including this change is queued or running (202).
    Pending,
    /// Nothing to do: the graph is in the serving planner with this URL and
    /// `feed_version` (200).
    Active,
}

/// Answer to `POST /admin/graphs` and `DELETE /admin/graphs/{feed_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterResponse {
    pub feed_id: String,
    pub status: RegisterStatus,
    /// Version of the planner serving requests now; +1 at each swap, 0
    /// before the first planner is built.
    pub graphs_version: u64,
}

/// Where the core learned about a graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphSource {
    /// `TM_GRAPH_URL`, `TM_GRAPHS` or `TM_GRAPHS_FILE`.
    Static,
    /// `POST /admin/graphs`.
    Registered,
}

/// State of one registry entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryState {
    /// Waiting for (or inside) a planner rebuild.
    Pending,
    /// In the planner serving requests.
    Active,
    /// The last snapshot fetch or build for this entry failed (`error`).
    Failed,
    /// Static optional graph that did not answer before the startup deadline.
    Unavailable,
}

/// One graph the core knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryEntry {
    pub feed_id: String,
    pub url: String,
    pub source: GraphSource,
    pub state: RegistryState,
    /// Of the snapshot in use or being fetched; `null` before any answer.
    pub feed_version: Option<String>,
    /// First registration; `null` for static graphs.
    pub registered_at: Option<DateTime<Utc>>,
    /// Last successful registration, heartbeat or snapshot fetch.
    pub last_seen: Option<DateTime<Utc>>,
    /// Why the entry is `failed` (or a warning, such as no linked stop).
    pub error: Option<String>,
}

/// `GET /admin/graphs`: static graphs in configuration order, then
/// registered graphs in first-registration order (the planner's order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryResponse {
    pub graphs_version: u64,
    pub graphs: Vec<RegistryEntry>,
}
