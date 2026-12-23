#![forbid(unsafe_code)]

//! `paperlink` links a read-only scientific research codebase to a separate
//! LaTeX or Typst manuscript repository.

pub mod cli;
pub mod config;
pub mod discover;
pub mod error;
pub mod git;
pub mod glob_resolve;
pub mod hash;
pub mod init;
pub mod interactive;
pub mod manifest;
pub mod metrics;
pub mod render;
pub mod status;
pub mod sync;
pub mod templates;
pub mod time_util;
pub mod verify;
pub mod watch;

pub use error::{PaperlinkError, Result};

/// Crate version recorded in generated headers and `MANIFEST.json`.
pub const PAPERLINK_VERSION: &str = env!("CARGO_PKG_VERSION");
