//! The tailtoss window: a drop zone, the device list, and recent transfers.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use cosmic::app::{Core, Task};
use cosmic::dialog::file_chooser;
use cosmic::iced::{Alignment, Length, Subscription, keyboard, window};
use cosmic::prelude::*;
use cosmic::widget::{self, button, container, dnd_destination, scrollable, text};
use tailtoss_core::clipboard::Clipboard;
use tailtoss_core::history::{self, Direction, Entry, Kind};
use tailtoss_core::tailscale::Health;
use tailtoss_core::{Config, Device, Tailscale, payload};

use crate::view;

/// Flags for `run_single_instance`. Arguments handed to an already-running instance
/// arrive through `dbus_activation` rather than starting a second window.
#[derive(Debug, Clone, Default)]
pub struct Flags;

impl cosmic::app::CosmicFlags for Flags {
    type SubCommand = String;
    type Args = Vec<String>;
}

pub struct App {
    pub core: Core,
    pub cfg: Config,
    pub devices: Vec<Device>,
    pub selected: Option<String>,
    pub history: Vec<Entry>,
    pub job: Job,
    pub dnd_hover: bool,
    pub banner: Option<String>,
    refreshing: bool,
}

#[derive(Debug, Clone)]
pub enum Job {
    Idle,
    Sending { name: String, sent: u64, total: u64 },
    Done(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum Message {
    Refresh,
    Devices(Result<Vec<Device>, String>),
    SelectDevice(String),
    SetDefault(String),
    DndEnter(Vec<String>),
    DndLeave,
    DndFinish(String, Vec<u8>),
    DndPortalKey(String),
    /// Files to send, from a drop, the file chooser or the clipboard.
    Paths(Result<Vec<PathBuf>, String>),
    PickFiles,
    Paste,
    SendFinished(Result<String, String>),
    OpenReceiveDir,
    DismissBanner,
    Tick,
}

impl App {
    /// The device a send would go to: the explicit selection, then the configured
    /// default, then the only online peer.
    pub fn target(&self) -> Option<&Device> {
        if let Some(id) = &self.selected
            && let Some(d) = self.devices.iter().find(|d| &d.id == id)
        {
            return Some(d);
        }
        if let Some(name) = self.cfg.default_device()
            && let Some(d) = self.devices.iter().find(|d| d.matches(name) && d.online)
        {
            return Some(d);
        }
        let online: Vec<&Device> = self.devices.iter().filter(|d| d.online).collect();
        (online.len() == 1).then(|| online[0])
    }

    fn refresh(&mut self) -> Task<Message> {
        if self.refreshing {
            return Task::none();
        }
        self.refreshing = true;
        let cfg = self.cfg.clone();
        Task::perform(
            async move {
                match Tailscale::discover(&cfg) {
                    Ok(ts) => match ts.health().await {
                        Health::Ok => ts.devices().await.map_err(|e| e.to_string()),
                        Health::NotRunning(s) => Err(format!(
                            "Tailscale is not running (BackendState={s}). Run `tailscale up`."
                        )),
                        Health::DaemonUnreachable(e) => {
                            Err(format!("Cannot reach the Tailscale daemon: {e}"))
                        }
                        Health::NotInstalled => Err("Tailscale is not installed.".into()),
                    },
                    Err(e) => Err(e.to_string()),
                }
            },
            |r| cosmic::Action::App(Message::Devices(r)),
        )
    }

    fn reload_history(&mut self) {
        self.history = history::read_last(self.cfg.ui.history_rows);
        self.history.reverse();
    }

    fn send(&mut self, paths: Vec<PathBuf>) -> Task<Message> {
        let Some(dev) = self.target().cloned() else {
            self.job = Job::Failed("Select a device first.".into());
            return Task::none();
        };
        if paths.is_empty() {
            return Task::none();
        }

        let name = paths[0]
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let label = if paths.len() == 1 {
            name.clone()
        } else {
            format!("{} files", paths.len())
        };
        let total: u64 = paths
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .sum();
        self.job = Job::Sending {
            name: label.clone(),
            sent: 0,
            total,
        };

        let cfg = Arc::new(self.cfg.clone());
        Task::perform(
            async move { send_files(&cfg, &dev, &paths, None, Kind::File, label).await },
            |r| cosmic::Action::App(Message::SendFinished(r)),
        )
    }

    /// True while a transfer is running, so a stray click or keystroke cannot start a
    /// second one over the top of the progress display.
    fn busy(&self) -> bool {
        matches!(self.job, Job::Sending { .. })
    }
}

impl cosmic::Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;

    const APP_ID: &'static str = "com.github.oliver.tailtoss";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<Self::Message>) {
        let cfg = Config::load();
        let mut app = App {
            core,
            cfg,
            devices: Vec::new(),
            selected: None,
            history: Vec::new(),
            job: Job::Idle,
            dnd_hover: false,
            banner: None,
            refreshing: false,
        };
        app.reload_history();
        app.set_header_title("tailtoss".into());
        let refresh = app.refresh();
        (app, refresh)
    }

    /// Focusing an existing window when launched again (from the tray, the launcher or
    /// `tailtoss ui`). Wayland only allows this with an activation token, which the
    /// DBusActivatable desktop entry provides.
    fn dbus_activation(&mut self, _msg: cosmic::dbus_activation::Message) -> Task<Self::Message> {
        match self.core.main_window_id() {
            Some(id) => window::gain_focus(id),
            None => Task::none(),
        }
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        Subscription::batch([
            cosmic::iced::time::every(std::time::Duration::from_secs(
                self.cfg.ui.refresh_secs.max(2),
            ))
            .map(|_| Message::Tick),
            // Refresh on focus, so the list is never stale when you come back to it.
            cosmic::iced::event::listen_with(|event, status, _| match event {
                cosmic::iced::Event::Window(window::Event::Focused) => Some(Message::Refresh),
                // Ctrl+V sends the clipboard. Ignore it once a widget has claimed the
                // paste for itself, so a future text field keeps its own behaviour.
                cosmic::iced::Event::Keyboard(keyboard::Event::KeyPressed {
                    key,
                    modifiers,
                    ..
                }) if status == cosmic::iced::event::Status::Ignored
                    && modifiers.control()
                    && matches!(key.as_ref(), keyboard::Key::Character("v")) =>
                {
                    Some(Message::Paste)
                }
                _ => None,
            }),
        ])
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Tick | Message::Refresh => {
                self.cfg = Config::load();
                self.reload_history();
                return self.refresh();
            }
            Message::Devices(Ok(devices)) => {
                self.refreshing = false;
                self.banner = None;
                // Drop a selection whose device went away or offline.
                if let Some(id) = &self.selected
                    && !devices.iter().any(|d| &d.id == id && d.online)
                {
                    self.selected = None;
                }
                self.devices = devices;
            }
            Message::Devices(Err(e)) => {
                self.refreshing = false;
                self.devices.clear();
                self.banner = Some(e);
            }
            Message::SelectDevice(id) => self.selected = Some(id),
            Message::SetDefault(name) => {
                if let Err(e) = Config::set_default_device(&name) {
                    self.banner = Some(format!("Could not save the default device: {e}"));
                } else {
                    self.cfg = Config::load();
                }
            }
            Message::DndEnter(mimes) => {
                tracing::debug!(?mimes, "drag entered the drop zone");
                self.dnd_hover = true;
            }
            Message::DndLeave => self.dnd_hover = false,
            Message::DndPortalKey(key) => {
                self.dnd_hover = false;
                // A portal file transfer: resolve the key into real paths.
                return cosmic::command::file_transfer_receive(key).map(|res| {
                    cosmic::Action::App(Message::Paths(
                        res.map(|v| v.into_iter().map(PathBuf::from).collect())
                            .map_err(|e| e.to_string()),
                    ))
                });
            }
            Message::DndFinish(mime, data) => {
                self.dnd_hover = false;
                if mime == "text/uri-list" {
                    return Task::done(cosmic::Action::App(Message::Paths(parse_uri_list(&data))));
                }
                tracing::debug!(%mime, "ignoring drop of an unsupported type");
            }
            Message::Paths(Ok(paths)) => {
                let (files, dirs): (Vec<PathBuf>, Vec<PathBuf>) =
                    paths.into_iter().partition(|p| p.is_file());
                if !dirs.is_empty() {
                    self.job =
                        Job::Failed("Taildrop cannot send folders — compress them first.".into());
                }
                if !files.is_empty() {
                    return self.send(files);
                }
            }
            Message::Paths(Err(e)) => self.job = Job::Failed(e),
            Message::PickFiles => {
                if self.busy() {
                    return Task::none();
                }
                return Task::perform(pick_files(), |r| cosmic::Action::App(Message::Paths(r)));
            }
            Message::Paste => {
                if self.busy() {
                    return Task::none();
                }
                let Some(dev) = self.target().cloned() else {
                    self.job = Job::Failed("Select a device first.".into());
                    return Task::none();
                };
                self.job = Job::Sending {
                    name: "the clipboard".into(),
                    sent: 0,
                    total: 0,
                };
                let cfg = Arc::new(self.cfg.clone());
                return Task::perform(send_clipboard(cfg, dev), |r| {
                    cosmic::Action::App(Message::SendFinished(r))
                });
            }
            Message::SendFinished(Ok(msg)) => {
                self.job = Job::Done(msg);
                self.reload_history();
            }
            Message::SendFinished(Err(e)) => {
                self.job = Job::Failed(e);
                self.reload_history();
            }
            Message::OpenReceiveDir => {
                if let Ok(dir) = self.cfg.receive_dir_created() {
                    tailtoss_core::proc::open_path(&dir);
                }
            }
            Message::DismissBanner => self.banner = None,
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let spacing = cosmic::theme::spacing();
        let mut content = widget::column::with_capacity(8)
            .spacing(spacing.space_s)
            .padding(spacing.space_s);

        if let Some(b) = &self.banner {
            content = content.push(widget::warning(b.clone()).on_close(Message::DismissBanner));
        }

        // The drop zone accepts plain URI lists; on_file_transfer additionally registers
        // the portal MIME, which is what a drag out of COSMIC Files may offer instead.
        content = content.push(
            dnd_destination(view::drop_zone(self), vec![Cow::Borrowed("text/uri-list")])
                .on_file_transfer(Message::DndPortalKey)
                .on_enter(|_, _, mimes| Message::DndEnter(mimes))
                .on_leave(|| Message::DndLeave)
                .on_finish(|mime, data, _action, _x, _y| Message::DndFinish(mime, data))
                .preferred_action(cosmic::iced::clipboard::dnd::DndAction::Copy),
        );

        content = content.push(match &self.job {
            Job::Done(m) => text::body(m.clone()),
            Job::Failed(e) => text::body(format!("⚠ {e}")),
            _ => text::body(String::new()),
        });

        content = content.push(
            widget::row::with_capacity(4)
                .align_y(Alignment::Center)
                .push(text::title4("Devices").apply(container).width(Length::Fill))
                .push(button::text("Refresh").on_press(Message::Refresh)),
        );

        if self.devices.is_empty() {
            content = content.push(text::caption("No other devices on this tailnet."));
        } else {
            let mut list = widget::column::with_capacity(8).spacing(spacing.space_xxs);
            for d in &self.devices {
                list = list.push(view::device_row(self, d));
            }
            content = content.push(list);
        }

        content = content.push(
            widget::row::with_capacity(4)
                .align_y(Alignment::Center)
                .push(text::title4("Recent").apply(container).width(Length::Fill))
                .push(button::text("Open received folder").on_press(Message::OpenReceiveDir)),
        );

        if self.history.is_empty() {
            content = content.push(text::caption("Nothing sent or received yet."));
        } else {
            let mut list = widget::column::with_capacity(8).spacing(spacing.space_xxs);
            for e in &self.history {
                list = list.push(view::history_row(e));
            }
            content = content.push(list);
        }

        scrollable(content).height(Length::Fill).into()
    }
}

/// Run one Taildrop send and record it in the history, exactly as the CLI does.
async fn send_files(
    cfg: &Config,
    dev: &Device,
    paths: &[PathBuf],
    name: Option<&str>,
    kind: Kind,
    label: String,
) -> Result<String, String> {
    let ts = Tailscale::discover(cfg).map_err(|e| e.to_string())?;
    let bytes = paths
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum::<u64>();

    let result = ts.send(dev, paths, name, None).await;

    let mut entry = Entry::now(kind, Direction::Sent, label.clone())
        .device(dev.label())
        .bytes(bytes);
    // Only a real file is worth recording a path for; staged payloads are gone by the
    // time anyone reads the history back.
    if kind == Kind::File && paths.len() == 1 {
        entry = entry.path(paths[0].display().to_string());
    }

    match result {
        Ok(_) => {
            history::append(&entry);
            Ok(format!("Sent {label} to {}", dev.label()))
        }
        Err(e) => {
            history::append(&entry.failed(&e));
            Err(e.to_string())
        }
    }
}

/// The portal file chooser. Cancelling is not a failure: it yields nothing to send.
async fn pick_files() -> Result<Vec<PathBuf>, String> {
    let dialog = file_chooser::open::Dialog::new()
        .title("Send files with tailtoss")
        .accept_label("Send");
    match dialog.open_files().await {
        Ok(response) => Ok(response
            .urls()
            .iter()
            .filter_map(|u| u.to_file_path().ok())
            .collect()),
        Err(file_chooser::Error::Cancelled) => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// MIME types a file manager offers after copying files. COSMIC Files and Nautilus
/// both prefix the payload with a `copy`/`cut` line, which the URI parser skips.
const COPIED_FILE_MIMES: [&str; 2] = ["x-special/gnome-copied-files", "text/uri-list"];

/// Send whatever is on the clipboard. Copied files go as they are; text and images are
/// staged into `$XDG_RUNTIME_DIR` first, because Taildrop only moves files.
async fn send_clipboard(cfg: Arc<Config>, dev: Device) -> Result<String, String> {
    let clip = Clipboard::new(&cfg.clipboard);
    let types = clip.list_types().await.map_err(|e| e.to_string())?;

    for mime in COPIED_FILE_MIMES {
        if !types.iter().any(|t| t.eq_ignore_ascii_case(mime)) {
            continue;
        }
        let data = clip.read_mime(mime).await.map_err(|e| e.to_string())?;
        let paths = parse_uri_list(&data)?;
        let files: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_file()).collect();
        if files.is_empty() {
            return Err("Taildrop cannot send folders — compress them first.".into());
        }
        let label = match files.as_slice() {
            [one] => one
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string(),
            many => format!("{} files", many.len()),
        };
        return send_files(&cfg, &dev, &files, None, Kind::File, label).await;
    }

    if types.iter().any(|t| t.starts_with("image/")) {
        let png = clip.read_image().await.map_err(|e| e.to_string())?;
        let staged =
            payload::stage_png(&png, &cfg.send.clip_image_name).map_err(|e| e.to_string())?;
        let name = staged.file_name();
        // `staged` lives until this function returns, so the file outlives the send.
        return send_files(
            &cfg,
            &dev,
            &[staged.path().to_path_buf()],
            Some(&name),
            Kind::ClipImage,
            name.clone(),
        )
        .await;
    }

    let text = clip.read_text().await.map_err(|e| e.to_string())?;
    if text.trim().is_empty() {
        return Err("There is nothing on the clipboard to send.".into());
    }
    let staged = payload::stage_text(&text, &cfg.send.clip_text_name).map_err(|e| e.to_string())?;
    let name = staged.file_name();
    send_files(
        &cfg,
        &dev,
        &[staged.path().to_path_buf()],
        Some(&name),
        Kind::ClipText,
        name.clone(),
    )
    .await
}

/// Parse a `text/uri-list` payload into local paths, ignoring comments and non-file URIs.
fn parse_uri_list(data: &[u8]) -> Result<Vec<PathBuf>, String> {
    let text = String::from_utf8_lossy(data);
    let mut out = Vec::new();
    let mut skipped_remote = false;
    for line in text.split(['\r', '\n']) {
        let line = line.trim().trim_end_matches('\0');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match url::Url::parse(line) {
            Ok(u) if u.scheme() == "file" => match u.to_file_path() {
                Ok(p) => out.push(p),
                Err(()) => skipped_remote = true,
            },
            // Some sources drop a bare path rather than a URI.
            Err(_) if line.starts_with('/') => out.push(PathBuf::from(line)),
            _ => skipped_remote = true,
        }
    }
    if out.is_empty() {
        return Err(if skipped_remote {
            "Only local files can be sent.".into()
        } else {
            "Nothing usable was dropped.".into()
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uri_lists() {
        let data = b"# comment\r\nfile:///tmp/a.txt\r\nfile:///tmp/with%20space.txt\r\n";
        let paths = parse_uri_list(data).expect("parsed");
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/tmp/a.txt"),
                PathBuf::from("/tmp/with space.txt")
            ]
        );
    }

    #[test]
    fn rejects_remote_uris() {
        assert!(parse_uri_list(b"https://example.com/x\r\n").is_err());
        assert!(parse_uri_list(b"").is_err());
    }

    /// What a file manager puts on the clipboard after a copy: a `copy`/`cut` verb
    /// line, then the URIs. The verb is not a URI and must simply be skipped.
    #[test]
    fn parses_gnome_copied_files() {
        let paths = parse_uri_list(b"copy\nfile:///tmp/a.txt\nfile:///tmp/b.txt").expect("parsed");
        assert_eq!(
            paths,
            vec![PathBuf::from("/tmp/a.txt"), PathBuf::from("/tmp/b.txt")]
        );
    }

    #[test]
    fn accepts_bare_paths() {
        assert_eq!(
            parse_uri_list(b"/tmp/a.txt").unwrap(),
            vec![PathBuf::from("/tmp/a.txt")]
        );
    }
}
