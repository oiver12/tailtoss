//! Wayland clipboard access.
//!
//! Two tiers, in this order:
//!
//! 1. the `wl-paste` / `wl-copy` binaries — verified working against cosmic-comp;
//! 2. `wl-clipboard-rs` in-process, speaking wlr/ext `data-control` directly.
//!
//! Both read the selection with **no focused window**, which is the whole point: the
//! tray and the shortcut-bound CLI have no window to own the clipboard.
//!
//! Writes prefer `wl-copy` because it forks a real background process that keeps
//! serving the selection after we exit. `wl-clipboard-rs` only spawns a *thread*
//! (`Options::foreground(false)`), so the selection would vanish the moment a one-shot
//! command returned — see [`Clipboard::long_lived`].

use std::io::Read;
use std::time::Duration;

use tokio::process::Command;

use crate::config::ClipboardCfg;
use crate::error::{Error, Result};
use crate::proc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    WlPaste,
    Native,
}

/// Preferred image formats, best first. Anything else is re-encoded to PNG.
const IMAGE_MIMES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/bmp",
    "image/webp",
    "image/tiff",
];
const TEXT_MIMES: &[&str] = &[
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
    "text/html",
];

#[derive(Debug, Clone)]
pub struct Clipboard {
    order: Vec<Backend>,
    timeout: Duration,
    long_lived: bool,
}

impl Clipboard {
    /// A read-only clipboard for short-lived processes (the CLI).
    pub fn new(cfg: &ClipboardCfg) -> Self {
        Self {
            order: Self::order(cfg),
            timeout: Duration::from_secs(cfg.timeout_secs.max(1)),
            long_lived: false,
        }
    }

    /// A clipboard for a process that stays alive (the daemon), which may also write
    /// through the in-process backend.
    pub fn long_lived(cfg: &ClipboardCfg) -> Self {
        Self {
            long_lived: true,
            ..Self::new(cfg)
        }
    }

    fn order(cfg: &ClipboardCfg) -> Vec<Backend> {
        match cfg.backend.trim().to_ascii_lowercase().as_str() {
            "wl-paste" | "wl-clipboard" => vec![Backend::WlPaste],
            "native" | "wl-clipboard-rs" => vec![Backend::Native],
            _ => vec![Backend::WlPaste, Backend::Native],
        }
    }

    fn require_wayland() -> Result<()> {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Err(Error::ClipboardUnavailable);
        }
        Ok(())
    }

    /// MIME types currently on the clipboard.
    pub async fn list_types(&self) -> Result<Vec<String>> {
        Self::require_wayland()?;
        let mut last = Error::ClipboardUnavailable;
        for backend in &self.order {
            let r = match backend {
                Backend::WlPaste => self.list_types_wl().await,
                Backend::Native => list_types_native().await,
            };
            match r {
                Ok(v) => return Ok(v),
                // A definite answer: do not waste time on the other backend.
                Err(e @ (Error::ClipboardEmpty | Error::ClipboardNoMime(_))) => return Err(e),
                Err(e) => {
                    tracing::debug!(?backend, error = %e, "clipboard backend failed; trying the next");
                    last = e;
                }
            }
        }
        Err(last)
    }

    pub async fn read_text(&self) -> Result<String> {
        let types = self.list_types().await?;
        if types.is_empty() {
            return Err(Error::ClipboardEmpty);
        }
        let mime = TEXT_MIMES
            .iter()
            .find(|m| types.iter().any(|t| t.eq_ignore_ascii_case(m)))
            .copied()
            .or_else(|| {
                types
                    .iter()
                    .any(|t| t.starts_with("text/"))
                    .then_some("text/plain")
            })
            .ok_or(Error::ClipboardNoMime("text"))?;

        let bytes = self.read_mime(mime).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Read an image and return it as PNG bytes, re-encoding when necessary.
    pub async fn read_image(&self) -> Result<Vec<u8>> {
        let types = self.list_types().await?;
        if types.is_empty() {
            return Err(Error::ClipboardEmpty);
        }
        let mime = IMAGE_MIMES
            .iter()
            .find(|m| types.iter().any(|t| t.eq_ignore_ascii_case(m)))
            .map(|s| s.to_string())
            .or_else(|| types.iter().find(|t| t.starts_with("image/")).cloned())
            .ok_or(Error::ClipboardNoMime("image"))?;

        let bytes = self.read_mime(&mime).await?;
        if bytes.is_empty() {
            return Err(Error::ClipboardEmpty);
        }
        if mime.eq_ignore_ascii_case("image/png") {
            return Ok(bytes);
        }
        // Re-encode so the receiving device always gets a viewable .png.
        tokio::task::spawn_blocking(move || to_png(&bytes))
            .await
            .map_err(|e| Error::Io(std::io::Error::other(e)))?
    }

    /// Read one MIME type verbatim. Prefer [`Clipboard::read_text`] or
    /// [`Clipboard::read_image`] when any representation will do; this is for callers
    /// that need a specific one, such as the `text/uri-list` a file manager offers
    /// after a copy.
    pub async fn read_mime(&self, mime: &str) -> Result<Vec<u8>> {
        Self::require_wayland()?;
        let mut last = Error::ClipboardUnavailable;
        for backend in &self.order {
            let r = match backend {
                Backend::WlPaste => self.read_mime_wl(mime).await,
                Backend::Native => read_mime_native(mime.to_string()).await,
            };
            match r {
                Ok(v) => return Ok(v),
                Err(e @ (Error::ClipboardEmpty | Error::ClipboardNoMime(_))) => return Err(e),
                Err(e) => {
                    tracing::debug!(?backend, error = %e, "clipboard read failed; trying the next backend");
                    last = e;
                }
            }
        }
        Err(last)
    }

    /// Put text on the clipboard.
    pub async fn write_text(&self, s: &str) -> Result<()> {
        self.write_bytes(s.as_bytes(), "text/plain;charset=utf-8")
            .await
    }

    pub async fn write_bytes(&self, bytes: &[u8], mime: &str) -> Result<()> {
        Self::require_wayland()?;

        match self.write_wl(bytes, mime).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                if !self.long_lived {
                    // Without wl-copy's fork there is nothing left to serve the
                    // selection once this process exits, so report honestly.
                    return Err(e);
                }
                tracing::debug!(error = %e, "wl-copy failed; serving the clipboard in-process");
            }
        }

        let owned = bytes.to_vec();
        let mime = mime.to_string();
        tokio::task::spawn_blocking(move || {
            use wl_clipboard_rs::copy::{MimeType, Options, Source};
            let mut opts = Options::new();
            opts.foreground(false);
            opts.copy(
                Source::Bytes(owned.into_boxed_slice()),
                MimeType::Specific(mime),
            )
            .map_err(|e| Error::Io(std::io::Error::other(e.to_string())))
        })
        .await
        .map_err(|e| Error::Io(std::io::Error::other(e)))?
    }

    // ---- tier 1: the wl-clipboard binaries -------------------------------------

    async fn list_types_wl(&self) -> Result<Vec<String>> {
        let mut c = Command::new("wl-paste");
        c.arg("--list-types");
        let out = proc::run_capture(&mut c, self.timeout).await?;
        if !out.status.success() {
            return Err(classify_wl(&out.stderr_str(), "text"));
        }
        Ok(out
            .stdout_str()
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    async fn read_mime_wl(&self, mime: &str) -> Result<Vec<u8>> {
        let mut c = Command::new("wl-paste");
        c.arg("--no-newline").arg("--type").arg(mime);
        let out = proc::run_capture(&mut c, self.timeout).await?;
        if !out.status.success() {
            return Err(classify_wl(&out.stderr_str(), "text"));
        }
        Ok(out.stdout)
    }

    /// `wl-copy` forks a background process to keep serving the selection, and that
    /// process inherits our pipes. Waiting for the pipes to close therefore blocks
    /// until the clipboard is replaced — so wait only for the direct child to exit and
    /// give the fork null stdio to inherit.
    async fn write_wl(&self, bytes: &[u8], mime: &str) -> Result<()> {
        use tokio::io::AsyncWriteExt;

        let mut child = Command::new("wl-copy")
            .arg("--type")
            .arg(mime)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;

        let mut stdin = child.stdin.take().expect("stdin piped");
        stdin.write_all(bytes).await?;
        stdin.shutdown().await?;
        drop(stdin);

        let status = tokio::time::timeout(self.timeout, child.wait())
            .await
            .map_err(|_| Error::Timeout(self.timeout))??;

        if !status.success() {
            return Err(Error::Io(std::io::Error::other(format!(
                "wl-copy exited with {status}"
            ))));
        }
        Ok(())
    }
}

/// Distinguish "the clipboard is genuinely empty" from "the backend is broken".
///
/// Only the latter is worth retrying on the other backend; retrying an empty clipboard
/// just costs time and produces a second, more confusing error.
fn classify_wl(stderr: &str, kind: &'static str) -> Error {
    let s = stderr.to_ascii_lowercase();
    if s.contains("no suitable type") || s.contains("clipboard is empty") {
        if s.contains("no suitable type") {
            return Error::ClipboardNoMime(kind);
        }
        return Error::ClipboardEmpty;
    }
    Error::Io(std::io::Error::other(format!(
        "wl-paste failed: {}",
        stderr.trim()
    )))
}

// ---- tier 2: in-process data-control -------------------------------------------

async fn list_types_native() -> Result<Vec<String>> {
    tokio::task::spawn_blocking(|| {
        use wl_clipboard_rs::paste::{ClipboardType, Seat, get_mime_types};
        match get_mime_types(ClipboardType::Regular, Seat::Unspecified) {
            Ok(set) => Ok(set.into_iter().collect()),
            Err(e) => Err(map_paste_err(e, "text")),
        }
    })
    .await
    .map_err(|e| Error::Io(std::io::Error::other(e)))?
}

async fn read_mime_native(mime: String) -> Result<Vec<u8>> {
    tokio::task::spawn_blocking(move || {
        use wl_clipboard_rs::paste::{ClipboardType, MimeType, Seat, get_contents};
        match get_contents(
            ClipboardType::Regular,
            Seat::Unspecified,
            MimeType::Specific(&mime),
        ) {
            Ok((mut reader, _)) => {
                let mut buf = Vec::new();
                reader.read_to_end(&mut buf)?;
                Ok(buf)
            }
            Err(e) => Err(map_paste_err(e, "text")),
        }
    })
    .await
    .map_err(|e| Error::Io(std::io::Error::other(e)))?
}

fn map_paste_err(e: wl_clipboard_rs::paste::Error, kind: &'static str) -> Error {
    use wl_clipboard_rs::paste::Error as P;
    match e {
        P::ClipboardEmpty => Error::ClipboardEmpty,
        P::NoMimeType => Error::ClipboardNoMime(kind),
        P::MissingProtocol { .. } | P::WaylandConnection(_) | P::NoSeats | P::SeatNotFound => {
            Error::ClipboardUnavailable
        }
        other => Error::Io(std::io::Error::other(other.to_string())),
    }
}

fn to_png(bytes: &[u8]) -> Result<Vec<u8>> {
    let img = image::load_from_memory(bytes).map_err(|e| {
        Error::Io(std::io::Error::other(format!(
            "unsupported image data: {e}"
        )))
    })?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| Error::Io(std::io::Error::other(format!("could not encode PNG: {e}"))))?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_clipboard_is_not_a_backend_failure() {
        assert!(matches!(
            classify_wl("No suitable type of content copied", "text"),
            Error::ClipboardNoMime("text")
        ));
        assert!(matches!(
            classify_wl("the clipboard is empty", "text"),
            Error::ClipboardEmpty
        ));
        assert!(matches!(
            classify_wl("failed to connect to the compositor", "text"),
            Error::Io(_)
        ));
    }

    #[test]
    fn backend_order_follows_config() {
        let mut cfg = ClipboardCfg::default();
        assert_eq!(
            Clipboard::order(&cfg),
            vec![Backend::WlPaste, Backend::Native]
        );
        cfg.backend = "native".into();
        assert_eq!(Clipboard::order(&cfg), vec![Backend::Native]);
        cfg.backend = "wl-paste".into();
        assert_eq!(Clipboard::order(&cfg), vec![Backend::WlPaste]);
    }
}
