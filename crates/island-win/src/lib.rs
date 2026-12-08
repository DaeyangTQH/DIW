//! Windows-specific sources for the island.

#![cfg(windows)]

pub mod smtc;

pub use smtc::{MediaWatcher, Snapshot};
