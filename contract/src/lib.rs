//! Shared wire types for the TransitMesh MVP.
//!
//! `docs/contracts.md` is the normative description; these types mirror it
//! exactly and `tests/doc_examples.rs` checks every JSON example in that
//! document against them.

pub mod admin;
pub mod common;
pub mod graph;
pub mod http;
pub mod metrics;
pub mod mobility;
pub mod plan;
pub mod realtime;
pub mod wire;

pub use common::*;
