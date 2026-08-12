//! Error type shared by every tailtoss process.
//!
//! Each variant maps to a stable process exit code (see [`exit_code`]) so that
//! COSMIC shortcuts and shell scripts can branch on failures.

use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("`tailscale` was not found in PATH")]
    TailscaleMissing,

    #[error("tailscale is not running (BackendState={0}); try `tailscale up`")]
    BackendNotRunning(String),

    #[error("no device matches {0:?}")]
    UnknownDevice(String),

    #[error("{0} devices are online; pass --to or set general.default_device")]
    AmbiguousDevice(usize),

    #[error("no default device; pass --to or set general.default_device")]
    NoDefaultDevice,

    #[error("{name} is offline{}", .last_seen.as_deref().map(|s| format!(" (last seen {s})")).unwrap_or_default())]
    DeviceOffline {
        name: String,
        last_seen: Option<String>,
    },

    #[error("{name} does not accept Taildrop files")]
    NotATaildropTarget { name: String },

    #[error("the clipboard is empty")]
    ClipboardEmpty,

    #[error("the clipboard has no {0} content")]
    ClipboardNoMime(&'static str),

    #[error("no Wayland clipboard available (WAYLAND_DISPLAY unset, or no data-control protocol)")]
    ClipboardUnavailable,

    #[error("transfer stalled: no progress for {0:?}")]
    Stalled(Duration),

    #[error("transfer timed out after {0:?}")]
    Timeout(Duration),

    #[error("`tailscale file cp` failed (exit {code}): {stderr}")]
    SendFailed { code: i32, stderr: String },

    #[error("{0} is not a regular file")]
    NotAFile(PathBuf),

    #[error("Taildrop cannot send folders: {0}")]
    IsADirectory(PathBuf),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Stable exit codes. Keep these frozen: users bind them in scripts.
pub fn exit_code(e: &Error) -> i32 {
    match e {
        Error::TailscaleMissing => 3,
        Error::BackendNotRunning(_) => 4,
        Error::UnknownDevice(_) | Error::AmbiguousDevice(_) | Error::NoDefaultDevice => 5,
        Error::DeviceOffline { .. } | Error::NotATaildropTarget { .. } => 6,
        Error::ClipboardEmpty | Error::ClipboardNoMime(_) | Error::ClipboardUnavailable => 7,
        Error::Stalled(_) | Error::Timeout(_) => 8,
        Error::SendFailed { .. } => 9,
        _ => 1,
    }
}

impl Error {
    /// A short, human-facing hint shown under the error in notifications and the UI.
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Error::TailscaleMissing => {
                Some("Install Tailscale, or set general.tailscale_bin in the config.")
            }
            Error::BackendNotRunning(_) => Some("Run `tailscale up` to log in."),
            Error::DeviceOffline { .. } => {
                Some("Taildrop has no store-and-forward: the device must be online.")
            }
            Error::NoDefaultDevice | Error::AmbiguousDevice(_) => {
                Some("Set one with `tailtoss set-default <device>`.")
            }
            Error::ClipboardEmpty => Some("Copy something first."),
            Error::IsADirectory(_) => Some("Compress the folder and send the archive."),
            _ => None,
        }
    }
}
