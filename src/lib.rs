//! Reusable parts of gp-tui for the command-line frontend and the GPUI app.
//!
//! The binary still compiles these modules itself for now. A later wave will
//! extract them into a `gp-core` crate.

/// Version of the `gp-tui` package, shared with the GPUI shell.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod client;
pub mod clock;
pub mod config;
pub mod connection;
pub mod engine;
pub mod model;
