//! The send commands. Each is self-contained: no daemon, no window, no IPC.

use std::path::{Path, PathBuf};

use tailtoss_core::clipboard::Clipboard;
use tailtoss_core::error::{Error, Result};
use tailtoss_core::history::{self, Direction, Entry, Kind};
use tailtoss_core::notify::{Notification, Urgency, try_notify};
use tailtoss_core::{Config, Device, Tailscale, payload};

use super::target;

pub async fn files(
    cfg: &Config,
    to: Option<&str>,
    paths: &[PathBuf],
    name: Option<&str>,
) -> Result<()> {
    let ts = Tailscale::discover(cfg)?;
    // Check the files first: a bad path is the user's to fix, and reporting "device
    // offline" for a typo'd filename would send them chasing the wrong problem.
    for p in paths {
        let md = std::fs::metadata(p).map_err(|_| Error::NotAFile(p.clone()))?;
        if md.is_dir() {
            return Err(Error::IsADirectory(p.clone()));
        }
    }
    let dev = target::resolve(&ts, cfg, to).await?;
    send(cfg, &ts, &dev, paths, name, Kind::File).await
}

pub async fn clipboard_text(cfg: &Config, to: Option<&str>) -> Result<()> {
    let ts = Tailscale::discover(cfg)?;
    let clip = Clipboard::new(&cfg.clipboard);

    let text = clip.read_text().await?;
    if text.trim().is_empty() {
        return Err(Error::ClipboardEmpty);
    }

    // Resolve the target *after* reading the clipboard so an empty clipboard fails
    // before we bother the user with a device picker.
    let dev = target::resolve(&ts, cfg, to).await?;
    let staged = payload::stage_text(&text, &cfg.send.clip_text_name)?;
    let name = staged.file_name();
    send(
        cfg,
        &ts,
        &dev,
        &[staged.path().to_path_buf()],
        Some(&name),
        Kind::ClipText,
    )
    .await
}

pub async fn clipboard_image(cfg: &Config, to: Option<&str>) -> Result<()> {
    let ts = Tailscale::discover(cfg)?;
    let clip = Clipboard::new(&cfg.clipboard);

    let png = clip.read_image().await?;
    let dev = target::resolve(&ts, cfg, to).await?;
    let staged = payload::stage_png(&png, &cfg.send.clip_image_name)?;
    let name = staged.file_name();
    send(
        cfg,
        &ts,
        &dev,
        &[staged.path().to_path_buf()],
        Some(&name),
        Kind::ClipImage,
    )
    .await
}

pub async fn last(cfg: &Config, to: Option<&str>) -> Result<()> {
    let previous = history::read_last(50)
        .into_iter()
        .rev()
        .find(|e| e.dir == Direction::Sent && e.ok && e.path.is_some())
        .ok_or_else(|| Error::NotAFile(PathBuf::new()))?;

    let path = PathBuf::from(previous.path.expect("filtered above"));
    if !path.is_file() {
        return Err(Error::NotAFile(path));
    }
    files(cfg, to, &[path], None).await
}

async fn send(
    cfg: &Config,
    ts: &Tailscale,
    dev: &Device,
    paths: &[PathBuf],
    name: Option<&str>,
    kind: Kind,
) -> Result<()> {
    let label = describe(paths);
    let result = ts.send(dev, paths, name, None).await;

    let bytes = result.as_ref().map(|r| r.bytes).unwrap_or(0);
    let mut entry = Entry::now(kind, Direction::Sent, name.unwrap_or(&label).to_string())
        .device(dev.label())
        .bytes(bytes);
    if kind == Kind::File && paths.len() == 1 {
        entry = entry.path(paths[0].display().to_string());
    }

    match &result {
        Ok(report) => {
            history::append(&entry);
            if cfg.general.notifications != "never" {
                try_notify(
                    &Notification::new(format!("Sent to {}", dev.label()))
                        .body(format!("{label} · {}", human_bytes(report.bytes))),
                )
                .await;
            }
            println!(
                "Sent {label} to {} ({})",
                dev.label(),
                human_bytes(report.bytes)
            );
        }
        Err(e) => {
            history::append(&entry.failed(e));
            if cfg.general.notifications != "never" {
                try_notify(
                    &Notification::new(format!("Could not send to {}", dev.label()))
                        .body(e.to_string())
                        .urgency(Urgency::Critical),
                )
                .await;
            }
        }
    }
    result.map(|_| ())
}

fn describe(paths: &[PathBuf]) -> String {
    match paths {
        [one] => file_name(one),
        many => format!("{} files", many.len()),
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string()
}

pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// Re-exported for the daemon, which sends through the same path.
pub async fn send_for_daemon(
    cfg: &Config,
    ts: &Tailscale,
    dev: &Device,
    paths: &[PathBuf],
    name: Option<&str>,
    kind: Kind,
) -> Result<()> {
    send(cfg, ts, dev, paths, name, kind).await
}
