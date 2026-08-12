//! Shared core for the tailtoss CLI, daemon and window.
//!
//! Everything here is GUI-free and tray-free on purpose: the shortcut-bound CLI links
//! only this crate, so a fault in the tray or the window cannot affect it.

pub mod clipboard;
pub mod config;
pub mod error;
pub mod history;
pub mod notify;
pub mod paths;
pub mod payload;
pub mod proc;
pub mod tailscale;

pub use config::Config;
pub use error::{Error, Result, exit_code};
pub use tailscale::{Device, Health, Tailscale};
