//! Watches the receive directory and reacts to files Taildrop drops there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use notify::{
    EventKind, RecursiveMode, Watcher,
    event::{CreateKind, ModifyKind, RenameMode},
};
use tailtoss_core::clipboard::Clipboard;
use tailtoss_core::error::Result;
use tailtoss_core::history::{self, Direction, Entry, Kind};
use tailtoss_core::notify::{ActionSpec, Notification, Notifier};
use tailtoss_core::{Config, proc};
use tokio::sync::mpsc;

/// How long a file must stop growing before we consider it fully written.
const SETTLE_POLL: Duration = Duration::from_millis(150);
const SETTLE_MAX: Duration = Duration::from_secs(60);

pub async fn run(cfg: Arc<Config>, clip: Arc<Clipboard>, notifier: Option<Notifier>) -> Result<()> {
    let dir = cfg.receive_dir_created()?;
    tracing::info!(dir = %dir.display(), "watching for incoming files");

    // Files already present when we start are not announced: restarting the daemon
    // must not replay a backlog of stale notifications.
    let baseline: HashSet<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).collect())
        .unwrap_or_default();

    let (tx, mut rx) = mpsc::unbounded_channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(watch_err)?;
    watcher
        .watch(&dir, RecursiveMode::NonRecursive)
        .map_err(watch_err)?;

    // The watcher must stay alive for the whole task: dropping it cancels the inotify watch.
    let _watcher = watcher;

    let mut seen = baseline;
    while let Some(event) = rx.recv().await {
        let event = match event {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(error = %e, "watch error");
                continue;
            }
        };
        let interesting = matches!(
            event.kind,
            EventKind::Create(CreateKind::File | CreateKind::Any)
                | EventKind::Modify(ModifyKind::Name(RenameMode::To))
        );
        if !interesting {
            continue;
        }
        for path in event.paths {
            if !seen.insert(path.clone()) {
                continue;
            }
            if skip(&path) {
                continue;
            }
            let cfg = cfg.clone();
            let clip = clip.clone();
            let notifier = notifier.clone();
            tokio::spawn(async move { handle_file(path, cfg, clip, notifier).await });
        }
    }
    Ok(())
}

/// Ignore hidden files and the partial files download-style tools leave behind.
fn skip(p: &Path) -> bool {
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    name.starts_with('.') || name.ends_with(".partial") || name.ends_with(".crdownload")
}

/// Wait until the file stops growing, so we never read a half-written transfer.
async fn settle(path: &Path) -> Option<u64> {
    let start = std::time::Instant::now();
    let mut last = u64::MAX;
    let mut stable = 0;
    while start.elapsed() < SETTLE_MAX {
        let len = std::fs::metadata(path).ok()?.len();
        if len == last {
            stable += 1;
            if stable >= 2 {
                return Some(len);
            }
        } else {
            stable = 0;
            last = len;
        }
        tokio::time::sleep(SETTLE_POLL).await;
    }
    Some(last)
}

async fn handle_file(
    path: PathBuf,
    cfg: Arc<Config>,
    clip: Arc<Clipboard>,
    notifier: Option<Notifier>,
) {
    let Some(size) = settle(&path).await else {
        return;
    };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    let dir = cfg.receive_dir();

    let is_clip = name.ends_with(&cfg.receive.clip_suffix);
    if is_clip && size <= cfg.receive.max_clip_bytes {
        match std::fs::read(&path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                match clip.write_text(&text).await {
                    Ok(()) => {
                        history::append(
                            &Entry::now(Kind::ClipText, Direction::Received, name.clone())
                                .bytes(size),
                        );
                        if cfg.receive.delete_clip_files {
                            let _ = std::fs::remove_file(&path);
                        }
                        if cfg.receive.notify {
                            notify_clip(&notifier, &text, &dir).await;
                        }
                        return;
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "could not put the received text on the clipboard")
                    }
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "could not read clip file")
            }
        }
    }

    history::append(
        &Entry::now(Kind::File, Direction::Received, name.clone())
            .bytes(size)
            .path(path.display().to_string()),
    );
    if cfg.receive.notify {
        notify_file(&notifier, &name, size, &path, &dir).await;
    }
}

async fn notify_clip(notifier: &Option<Notifier>, text: &str, dir: &Path) {
    let Some(n) = notifier else { return };
    let preview: String = text.chars().take(120).collect();
    let dir = dir.to_path_buf();
    let text_owned = text.to_string();
    let n2 = n.clone();
    let _ = n
        .show_with_actions(
            &Notification::new("Clipboard received").body(preview),
            &[
                ActionSpec::new("open-folder", "Open folder"),
                ActionSpec::new("copy-again", "Copy again"),
            ],
            Box::new(move |key| {
                let dir = dir.clone();
                let text = text_owned.clone();
                let n2 = n2.clone();
                match key {
                    "copy-again" => {
                        tokio::spawn(async move {
                            let clip = Clipboard::long_lived(
                                &tailtoss_core::config::ClipboardCfg::default(),
                            );
                            if let Err(e) = clip.write_text(&text).await {
                                tracing::warn!(error = %e, "could not re-copy");
                            }
                            let _ = &n2;
                        });
                    }
                    _ => proc::open_path(&dir),
                }
            }),
        )
        .await;
}

async fn notify_file(notifier: &Option<Notifier>, name: &str, size: u64, path: &Path, dir: &Path) {
    let Some(n) = notifier else { return };
    let dir = dir.to_path_buf();
    let file = path.to_path_buf();
    let _ = n
        .show_with_actions(
            &Notification::new("File received")
                .body(format!("{name} · {}", crate::cmd::send::human_bytes(size))),
            &[
                ActionSpec::new("open-folder", "Open folder"),
                ActionSpec::new("open-file", "Open"),
            ],
            Box::new(move |key| match key {
                "open-file" => proc::open_path(&file),
                _ => proc::open_path(&dir),
            }),
        )
        .await;
}

fn watch_err(e: notify::Error) -> tailtoss_core::Error {
    tailtoss_core::Error::Io(std::io::Error::other(e.to_string()))
}
