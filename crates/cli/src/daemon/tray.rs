//! The StatusNotifierItem tray.
//!
//! COSMIC's Status Area hosts `org.kde.StatusNotifierWatcher`, so the item registers
//! the same way it would under KDE. Tray support there is young, so every failure path
//! here is non-fatal: registration is retried with backoff, `watcher_offline` keeps the
//! item registered across a panel restart, and the daemon runs on regardless.

use std::sync::Arc;
use std::time::Duration;

use ksni::menu::{RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{MenuItem, Tray, TrayMethods};
use tailtoss_core::notify::Notifier;
use tailtoss_core::{Config, Device, Tailscale, paths};
use tokio::sync::mpsc::UnboundedSender;

use super::TrayCmd;

pub struct TailtossTray {
    cfg: Arc<Config>,
    devices: Vec<Device>,
    default_device: Option<String>,
    problem: Option<String>,
    tx: UnboundedSender<TrayCmd>,
}

impl TailtossTray {
    fn online(&self) -> Vec<&Device> {
        self.devices.iter().filter(|d| d.online).collect()
    }

    /// The device a quick action would use, if it is unambiguous.
    fn current_target(&self) -> Option<&Device> {
        if let Some(name) = &self.default_device
            && let Some(d) = self.devices.iter().find(|d| d.matches(name))
        {
            return Some(d);
        }
        let online = self.online();
        (online.len() == 1).then(|| online[0])
    }

    fn summary(&self) -> String {
        if let Some(p) = &self.problem {
            return p.clone();
        }
        match self.current_target() {
            Some(d) if d.online => format!("Sending to {}", d.label()),
            Some(d) => format!("{} is offline", d.label()),
            None => {
                let n = self.online().len();
                if n == 0 {
                    "No devices online".into()
                } else {
                    format!("{n} devices online — pick one")
                }
            }
        }
    }

    fn send(&self, cmd: TrayCmd) {
        if self.tx.send(cmd).is_err() {
            tracing::warn!("daemon is no longer accepting tray commands");
        }
    }
}

impl Tray for TailtossTray {
    // COSMIC's status area gives a left click straight to the menu, which is what a
    // menu-only applet like this one wants.
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "tailtoss".into()
    }

    fn title(&self) -> String {
        "tailtoss".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn icon_name(&self) -> String {
        self.cfg.tray.icon.clone()
    }

    /// Point the host at whichever icon directory actually has our SVG — including the
    /// repo's `resources/`, so an uninstalled dev build still shows an icon.
    fn icon_theme_path(&self) -> String {
        paths::icon_theme_path(&self.cfg.tray.icon)
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    }

    /// Last-resort icon: if theme lookup fails (a known COSMIC flake) an embedded
    /// pixmap still renders something clickable instead of an invisible gap.
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![embedded_icon()]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "tailtoss".into(),
            description: self.summary(),
            icon_name: self.cfg.tray.icon.clone(),
            icon_pixmap: Vec::new(),
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let target = self.current_target().map(|d| d.label().to_string());
        let ready = target.is_some() && self.problem.is_none();
        let suffix = target
            .as_deref()
            .map(|t| format!(" → {t}"))
            .unwrap_or_default();

        let mut items: Vec<MenuItem<Self>> = Vec::new();

        if let Some(p) = &self.problem {
            items.push(
                StandardItem {
                    label: p.clone(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            items.push(MenuItem::Separator);
        }

        items.push(
            StandardItem {
                label: format!("Send clipboard text{suffix}"),
                icon_name: "edit-paste-symbolic".into(),
                enabled: ready,
                activate: Box::new(|t: &mut Self| t.send(TrayCmd::SendClipboardText)),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: format!("Send clipboard image{suffix}"),
                icon_name: "image-x-generic-symbolic".into(),
                enabled: ready,
                activate: Box::new(|t: &mut Self| t.send(TrayCmd::SendClipboardImage)),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Send last file again".into(),
                icon_name: "document-send-symbolic".into(),
                enabled: ready,
                activate: Box::new(|t: &mut Self| t.send(TrayCmd::SendLastFile)),
                ..Default::default()
            }
            .into(),
        );

        items.push(MenuItem::Separator);
        items.push(self.target_submenu());
        items.push(MenuItem::Separator);

        items.push(
            StandardItem {
                label: "Open tailtoss window".into(),
                icon_name: "window-new-symbolic".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayCmd::OpenWindow)),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Open receive folder".into(),
                icon_name: "folder-download-symbolic".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayCmd::OpenReceiveDir)),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Refresh devices".into(),
                icon_name: "view-refresh-symbolic".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayCmd::Refresh)),
                ..Default::default()
            }
            .into(),
        );

        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: "Quit tailtoss".into(),
                icon_name: "application-exit-symbolic".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayCmd::Quit)),
                ..Default::default()
            }
            .into(),
        );
        items
    }

    fn watcher_online(&self) {
        tracing::info!("StatusNotifier watcher online — tray icon should be visible");
    }

    /// Keep the item registered when the panel restarts: COSMIC brings the watcher
    /// back and we want the icon to reappear without restarting the daemon.
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        tracing::warn!(
            ?reason,
            "StatusNotifier watcher went offline; staying registered"
        );
        true
    }
}

impl TailtossTray {
    fn target_submenu(&self) -> MenuItem<Self> {
        let devices = self.devices.clone();
        if devices.is_empty() {
            return SubMenu {
                label: "Send to".into(),
                submenu: vec![
                    StandardItem {
                        label: "No devices found".into(),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into();
        }

        let online: Vec<Device> = devices.iter().filter(|d| d.online).cloned().collect();
        let offline: Vec<Device> = devices.iter().filter(|d| !d.online).cloned().collect();

        let mut sub: Vec<MenuItem<Self>> = Vec::new();

        if online.is_empty() {
            sub.push(
                StandardItem {
                    label: "No devices online".into(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        } else {
            let selected = self
                .current_target()
                .and_then(|cur| online.iter().position(|d| d.id == cur.id))
                .unwrap_or(0);
            let names: Vec<String> = online.iter().map(|d| d.label().to_string()).collect();
            sub.push(
                RadioGroup {
                    selected,
                    select: Box::new(move |t: &mut Self, idx| {
                        if let Some(name) = names.get(idx) {
                            t.default_device = Some(name.clone());
                            t.send(TrayCmd::SetDefault(name.clone()));
                        }
                    }),
                    options: online
                        .iter()
                        .map(|d| RadioItem {
                            label: d.label().to_string(),
                            ..Default::default()
                        })
                        .collect(),
                }
                .into(),
            );
        }

        // Offline devices are shown but greyed: seeing *why* you cannot send beats a
        // device silently missing from the list.
        for d in &offline {
            sub.push(
                StandardItem {
                    label: format!("{} — offline", d.label()),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        SubMenu {
            label: "Send to".into(),
            submenu: sub,
            ..Default::default()
        }
        .into()
    }
}

/// A 16x16 ARGB32 square in the COSMIC accent blue, used only when icon theme lookup fails.
fn embedded_icon() -> ksni::Icon {
    const W: i32 = 16;
    let mut data = Vec::with_capacity((W * W * 4) as usize);
    for y in 0..W {
        for x in 0..W {
            // A simple downward arrow glyph, so the fallback still reads as "send".
            let in_shaft = (6..10).contains(&x) && (2..9).contains(&y);
            let in_head = (3..13).contains(&x) && (9..13).contains(&y) && (x - 8).abs() <= 12 - y;
            if in_shaft || in_head {
                data.extend_from_slice(&[0xff, 0x3d, 0x8b, 0xd6]); // ARGB
            } else {
                data.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
            }
        }
    }
    ksni::Icon {
        width: W,
        height: W,
        data,
    }
}

/// Register the tray and keep it alive, retrying with backoff.
pub fn spawn(
    cfg: Arc<Config>,
    ts: Option<Tailscale>,
    tx: UnboundedSender<TrayCmd>,
    notifier: Option<Notifier>,
) {
    tokio::spawn(async move {
        let tray = TailtossTray {
            cfg: cfg.clone(),
            devices: Vec::new(),
            default_device: cfg.default_device().map(str::to_string),
            problem: (ts.is_none()).then(|| "tailscale not found".to_string()),
            tx,
        };

        let mut delay = Duration::from_secs(1);
        let mut complained = false;
        let started = std::time::Instant::now();

        let handle = loop {
            // `spawn` consumes the tray, so rebuild it for each attempt.
            let attempt = TailtossTray {
                cfg: cfg.clone(),
                devices: tray.devices.clone(),
                default_device: tray.default_device.clone(),
                problem: tray.problem.clone(),
                tx: tray.tx.clone(),
            };
            match attempt.spawn().await {
                Ok(h) => break h,
                Err(e) => {
                    tracing::warn!(error = %e, "could not register the tray; retrying in {delay:?}");
                    if !complained && started.elapsed() >= super::TRAY_COMPLAIN_AFTER {
                        super::complain_about_tray(&notifier, &e.to_string()).await;
                        complained = true;
                    }
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(30));
                }
            }
        };

        tracing::info!("tray registered");

        // Keep the device list fresh; `tailscale status --json` costs ~9ms.
        let period = Duration::from_secs(cfg.tray.refresh_secs.max(5));
        loop {
            if let Some(ts) = &ts {
                let (devices, problem) = match ts.devices().await {
                    Ok(d) => (d, None),
                    Err(e) => (Vec::new(), Some(e.to_string())),
                };
                let default = Config::load().default_device().map(str::to_string);
                handle
                    .update(move |t: &mut TailtossTray| {
                        t.devices = devices;
                        t.problem = problem;
                        t.default_device = default;
                    })
                    .await;
            }
            if handle.is_closed() {
                tracing::warn!("tray handle closed; the daemon keeps running without a tray");
                return;
            }
            tokio::time::sleep(period).await;
        }
    });
}
