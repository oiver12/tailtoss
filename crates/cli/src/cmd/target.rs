//! Choosing where to send.
//!
//! When no default is set the spec calls for a prompt — but these commands are bound to
//! keyboard shortcuts and usually run with no terminal at all. So there are two prompts:
//! a numbered list on a TTY, and a notification with one button per online device
//! otherwise (cosmic-notifications advertises `actions`, verified).

use std::io::{BufRead, IsTerminal, Write};
use std::time::Duration;

use tailtoss_core::error::{Error, Result};
use tailtoss_core::notify::{ActionSpec, Notification, Notifier};
use tailtoss_core::{Config, Device, Tailscale};

/// How long the notification picker waits for a click before giving up.
const PICK_TIMEOUT: Duration = Duration::from_secs(60);

/// Resolve the send target, prompting if the choice is genuinely ambiguous.
pub async fn resolve(ts: &Tailscale, cfg: &Config, want: Option<&str>) -> Result<Device> {
    match ts.resolve(want, cfg).await {
        Ok(d) => Ok(d),
        Err(e @ (Error::NoDefaultDevice | Error::AmbiguousDevice(_))) => {
            let online: Vec<Device> = ts
                .devices()
                .await?
                .into_iter()
                .filter(|d| d.online)
                .collect();
            match online.len() {
                0 => Err(e),
                _ if std::io::stdin().is_terminal() => prompt_tty(&online),
                _ => prompt_notification(&online).await,
            }
        }
        Err(e) => Err(e),
    }
}

fn prompt_tty(online: &[Device]) -> Result<Device> {
    let mut err = std::io::stderr();
    let _ = writeln!(err, "Several devices are online — which one?");
    for (i, d) in online.iter().enumerate() {
        let _ = writeln!(err, "  {}) {} ({})", i + 1, d.label(), d.os);
    }
    let _ = write!(err, "Choice [1-{}]: ", online.len());
    let _ = err.flush();

    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    let choice: usize = line.trim().parse().unwrap_or(0);
    online
        .get(choice.wrapping_sub(1))
        .cloned()
        .ok_or_else(|| Error::UnknownDevice(line.trim().to_string()))
}

/// Ask via notification buttons — the path a COSMIC shortcut actually takes.
async fn prompt_notification(online: &[Device]) -> Result<Device> {
    // The notification spec has no scrolling: keep the button row usable.
    let shown: Vec<&Device> = online.iter().take(4).collect();
    let actions: Vec<ActionSpec> = shown
        .iter()
        .enumerate()
        .map(|(i, d)| ActionSpec::new(i.to_string(), d.label()))
        .collect();

    let notifier = Notifier::connect().await?;
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let tx = std::sync::Mutex::new(Some(tx));

    let n = Notification::new("Send to which device?")
        .body("tailtoss has no default device set.")
        .urgency(tailtoss_core::notify::Urgency::Critical);

    let id = notifier
        .show_with_actions(
            &n,
            &actions,
            Box::new(move |key| {
                if let Ok(mut guard) = tx.lock()
                    && let Some(sender) = guard.take()
                {
                    let _ = sender.send(key.to_string());
                }
            }),
        )
        .await?;

    match tokio::time::timeout(PICK_TIMEOUT, rx).await {
        Ok(Ok(key)) => {
            let idx: usize = key.parse().unwrap_or(usize::MAX);
            shown
                .get(idx)
                .map(|d| (*d).clone())
                .ok_or(Error::NoDefaultDevice)
        }
        _ => {
            let _ = notifier.close(id).await;
            Err(Error::NoDefaultDevice)
        }
    }
}
