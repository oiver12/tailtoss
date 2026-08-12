//! `tailtoss daemon` — the tray and the receive-directory watcher.
//!
//! Everything here is a convenience. The tray is known to be flaky on COSMIC, so a
//! tray failure is logged and the daemon carries on: the watcher, clipboard sync and
//! notifications keep working, and the window and CLI are separate processes entirely.

mod actions;
mod tray;
mod watcher;

use std::sync::Arc;
use std::time::Duration;

use tailtoss_core::clipboard::Clipboard;
use tailtoss_core::error::Result;
use tailtoss_core::notify::{Notification, Notifier, Urgency};
use tailtoss_core::{Config, Tailscale};
use tokio::sync::mpsc;

pub use actions::TrayCmd;

/// How long the tray may fail before we tell the user something is wrong.
const TRAY_COMPLAIN_AFTER: Duration = Duration::from_secs(60);

pub async fn run(cfg: Config) -> Result<()> {
    let cfg = Arc::new(cfg);
    let notifier = Notifier::connect().await.ok();
    if notifier.is_none() {
        tracing::warn!("no notification service; continuing without notifications");
    }
    // The daemon outlives every notification, so it may serve the clipboard in-process.
    let clip = Arc::new(Clipboard::long_lived(&cfg.clipboard));

    let ts = match Tailscale::discover(&cfg) {
        Ok(ts) => Some(ts),
        Err(e) => {
            tracing::warn!(error = %e, "tailscale not found; sending will not work until it is");
            None
        }
    };

    let (tx, mut rx) = mpsc::unbounded_channel::<TrayCmd>();

    // Watcher first: it is the part that must never be lost to a tray problem.
    {
        let cfg = cfg.clone();
        let clip = clip.clone();
        let notifier = notifier.clone();
        tokio::spawn(async move {
            if let Err(e) = watcher::run(cfg, clip, notifier).await {
                tracing::error!(error = %e, "receive watcher stopped");
            }
        });
    }

    if cfg.tray.enabled {
        tray::spawn(cfg.clone(), ts.clone(), tx.clone(), notifier.clone());
    } else {
        tracing::info!("tray disabled in config");
    }

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(tailtoss_core::Error::Io)?;

    tracing::info!("tailtoss daemon ready");
    loop {
        tokio::select! {
            Some(cmd) = rx.recv() => {
                let cfg = cfg.clone();
                let ts = ts.clone();
                let clip = clip.clone();
                let notifier = notifier.clone();
                if matches!(cmd, TrayCmd::Quit) {
                    tracing::info!("quit requested from the tray");
                    break;
                }
                tokio::spawn(async move { actions::handle(cmd, cfg, ts, clip, notifier).await });
            }
            _ = sigterm.recv() => { tracing::info!("SIGTERM"); break; }
            _ = tokio::signal::ctrl_c() => { tracing::info!("interrupted"); break; }
        }
    }
    Ok(())
}

/// Tell the user once that the tray is not coming up, without being a nag.
pub(crate) async fn complain_about_tray(notifier: &Option<Notifier>, detail: &str) {
    let Some(n) = notifier else { return };
    let _ = n
        .show(
            &Notification::new("tailtoss tray unavailable")
                .body(format!(
                    "{detail}\nAdd the Status Area applet to your panel, or keep using the window and \
                     the tailtoss command — both work without the tray."
                ))
                .urgency(Urgency::Normal),
        )
        .await;
}
