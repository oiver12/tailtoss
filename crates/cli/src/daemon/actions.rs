//! Work requested from the tray. Tray callbacks must never block, so they only ever
//! enqueue one of these and return immediately.

use std::sync::Arc;

use tailtoss_core::clipboard::Clipboard;
use tailtoss_core::history::Kind;
use tailtoss_core::notify::{Notification, Notifier, Urgency};
use tailtoss_core::{Config, Tailscale, payload, proc};

use crate::cmd::send;

#[derive(Debug, Clone)]
pub enum TrayCmd {
    SendClipboardText,
    SendClipboardImage,
    SendLastFile,
    SetDefault(String),
    OpenWindow,
    OpenReceiveDir,
    Refresh,
    Quit,
}

pub async fn handle(
    cmd: TrayCmd,
    cfg: Arc<Config>,
    ts: Option<Tailscale>,
    clip: Arc<Clipboard>,
    notifier: Option<Notifier>,
) {
    let outcome = match cmd {
        TrayCmd::SendClipboardText => send_clip_text(&cfg, ts.as_ref(), &clip).await,
        TrayCmd::SendClipboardImage => send_clip_image(&cfg, ts.as_ref(), &clip).await,
        TrayCmd::SendLastFile => send::last(&cfg, None).await,
        TrayCmd::SetDefault(name) => Config::set_default_device(&name).map(|_| ()),
        TrayCmd::OpenWindow => crate::cmd::ui::open(),
        TrayCmd::OpenReceiveDir => match cfg.receive_dir_created() {
            Ok(dir) => {
                proc::open_path(&dir);
                Ok(())
            }
            Err(e) => Err(e),
        },
        TrayCmd::Refresh | TrayCmd::Quit => Ok(()),
    };

    if let Err(e) = outcome {
        tracing::warn!(error = %e, "tray action failed");
        if let Some(n) = &notifier {
            let mut body = e.to_string();
            if let Some(hint) = e.hint() {
                body.push('\n');
                body.push_str(hint);
            }
            let _ = n
                .show(
                    &Notification::new("tailtoss")
                        .body(body)
                        .urgency(Urgency::Critical),
                )
                .await;
        }
    }
}

async fn send_clip_text(
    cfg: &Config,
    ts: Option<&Tailscale>,
    clip: &Clipboard,
) -> tailtoss_core::Result<()> {
    let ts = ts.ok_or(tailtoss_core::Error::TailscaleMissing)?;
    let text = clip.read_text().await?;
    if text.trim().is_empty() {
        return Err(tailtoss_core::Error::ClipboardEmpty);
    }
    let dev = crate::cmd::target::resolve(ts, cfg, None).await?;
    let staged = payload::stage_text(&text, &cfg.send.clip_text_name)?;
    let name = staged.file_name();
    send::send_for_daemon(
        cfg,
        ts,
        &dev,
        &[staged.path().to_path_buf()],
        Some(&name),
        Kind::ClipText,
    )
    .await
}

async fn send_clip_image(
    cfg: &Config,
    ts: Option<&Tailscale>,
    clip: &Clipboard,
) -> tailtoss_core::Result<()> {
    let ts = ts.ok_or(tailtoss_core::Error::TailscaleMissing)?;
    let png = clip.read_image().await?;
    let dev = crate::cmd::target::resolve(ts, cfg, None).await?;
    let staged = payload::stage_png(&png, &cfg.send.clip_image_name)?;
    let name = staged.file_name();
    send::send_for_daemon(
        cfg,
        ts,
        &dev,
        &[staged.path().to_path_buf()],
        Some(&name),
        Kind::ClipImage,
    )
    .await
}
