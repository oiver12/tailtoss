//! `tailtoss recv` — the headless half of receiving.
//!
//! This is a supervisor around `tailscale file get --loop`. It is deliberately separate
//! from `tailtoss daemon`: the receiver must keep working under `loginctl enable-linger`
//! with no graphical session, while the daemon needs a Wayland session for the clipboard
//! and the tray.

use std::time::Duration;

use tailtoss_core::error::Result;
use tailtoss_core::history::{self, Direction, Entry, Kind};
use tailtoss_core::tailscale::Health;
use tailtoss_core::{Config, Tailscale};

pub async fn run(cfg: Config) -> Result<()> {
    let ts = Tailscale::discover(&cfg)?;
    let dir = cfg.receive_dir_created()?;
    let conflict = cfg.receive.conflict.clone();

    tracing::info!(dir = %dir.display(), %conflict, "tailtoss receiver starting");

    loop {
        // `network-online.target` means nothing in a user manager, so wait on the
        // thing we actually care about instead.
        loop {
            match ts.health().await {
                Health::Ok => break,
                other => {
                    tracing::debug!(?other, "waiting for tailscale to be ready");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }

        let result = ts
            .receive_loop(&dir, &conflict, |line| {
                tracing::info!(target: "tailtoss::recv", "{line}");
                if let Some(entry) = parse_received(line) {
                    history::append(&entry);
                }
            })
            .await;

        match result {
            Ok(()) => tracing::warn!("receiver exited cleanly; restarting"),
            Err(e) => tracing::warn!(error = %e, "receiver failed; restarting in 5s"),
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Best-effort extraction of a received filename from `file get --verbose` output.
///
/// The exact wording is not contractual, so anything unrecognised is simply ignored:
/// the daemon's directory watcher is the authoritative source of "a file arrived".
/// This only enriches history with the sender when we can spot one.
fn parse_received(line: &str) -> Option<Entry> {
    let l = line.trim();
    let lower = l.to_ascii_lowercase();
    if !(lower.contains("received") || lower.contains("wrote")) {
        return None;
    }
    // e.g. `received file.txt from pop-os` / `wrote file.txt`
    let name = l
        .split_whitespace()
        .skip_while(|w| {
            let w = w.to_ascii_lowercase();
            w != "received" && w != "wrote"
        })
        .nth(1)?
        .trim_matches(|c| c == '"' || c == '\'')
        .to_string();
    if name.is_empty() {
        return None;
    }
    let mut e = Entry::now(Kind::File, Direction::Received, name);
    if let Some(idx) = l
        .split_whitespace()
        .position(|w| w.eq_ignore_ascii_case("from"))
        && let Some(sender) = l.split_whitespace().nth(idx + 1)
    {
        e = e.device(sender.trim_matches(|c| c == '"' || c == '\''));
    }
    Some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_name_and_sender() {
        let e = parse_received("received report.pdf from ipad").expect("parsed");
        assert_eq!(e.name, "report.pdf");
        assert_eq!(e.device.as_deref(), Some("ipad"));
    }

    #[test]
    fn ignores_unrelated_output() {
        assert!(parse_received("waiting for files").is_none());
        assert!(parse_received("").is_none());
    }
}
