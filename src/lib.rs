//! Shared core library for the GPUI desktop app.
//!
//! The package keeps the historical `gp-tui` name for now; a later wave will
//! extract these modules into a `gp-core` crate.

/// Version of the `gp-tui` package, shared with the GPUI shell.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod backend;
pub mod client;
pub mod clock;
pub mod config;
pub mod connection;
pub mod engine;
pub mod logtail;
pub mod model;
pub mod options;
pub mod platform;
pub mod redact;
pub mod session;
