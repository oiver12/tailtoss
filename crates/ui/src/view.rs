//! View helpers kept apart from the state machine.

use cosmic::iced::{Alignment, Length, mouse};
use cosmic::widget::{self, button, container, icon, mouse_area, text};
use cosmic::{Apply, Element};
use tailtoss_core::Device;
use tailtoss_core::history::{Direction, Entry, Kind};

use crate::app::{App, Job, Message};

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

/// The drop zone: drop files on it, click it to pick some, or paste with Ctrl+V. Its
/// border and label change while a drag is hovering.
pub fn drop_zone(app: &App) -> Element<'_, Message> {
    let target = app.target().map(|d| d.label().to_string());

    let (title, subtitle) = match &app.job {
        Job::Sending {
            name, sent, total, ..
        } => {
            let pct = if *total > 0 {
                (*sent as f64 / *total as f64 * 100.0) as u32
            } else {
                0
            };
            (
                format!("Sending {name}…"),
                format!("{} of {} · {pct}%", human_bytes(*sent), human_bytes(*total)),
            )
        }
        _ if app.dnd_hover => (
            "Release to send".to_string(),
            match &target {
                Some(t) => format!("to {t}"),
                None => "pick a device first".to_string(),
            },
        ),
        _ => (
            "Drop files here".to_string(),
            match &target {
                Some(t) => format!("to send them to {t}"),
                None => "select a device below first".to_string(),
            },
        ),
    };

    let idle = !matches!(app.job, Job::Sending { .. }) && !app.dnd_hover;

    let mut inner = widget::column::with_capacity(8)
        .spacing(8)
        .align_x(Alignment::Center)
        .push(icon::from_name("document-send-symbolic").size(48))
        .push(text::title3(title))
        .push(text::caption(subtitle));

    // A real button, so the picker is visible rather than a card that happens to be
    // clickable. The surrounding mouse_area still makes the whole zone a click target.
    if idle {
        inner = inner
            .push(button::standard("Choose files…").on_press(Message::PickFiles))
            .push(text::caption("or press Ctrl+V to send the clipboard"));
    }

    if let Job::Sending { sent, total, .. } = &app.job
        && *total > 0
    {
        inner = inner.push(
            widget::progress_bar::determinate_linear(*sent as f32 / *total as f32)
                .girth(Length::Fixed(6.0))
                .width(Length::Fixed(240.0)),
        );
    }

    let zone = container(inner.apply(container).center_x(Length::Fill).padding(24))
        .class(if app.dnd_hover {
            cosmic::theme::Container::Primary
        } else {
            cosmic::theme::Container::Card
        })
        .width(Length::Fill)
        .height(Length::Fixed(200.0))
        .center_y(Length::Fill);

    // A mouse_area rather than a button, so the card keeps its own styling.
    mouse_area(zone)
        .on_press(Message::PickFiles)
        .interaction(mouse::Interaction::Pointer)
        .into()
}

pub fn device_row<'a>(app: &'a App, d: &'a Device) -> Element<'a, Message> {
    let selected = app.target().is_some_and(|t| t.id == d.id);
    let is_default = app.cfg.default_device().is_some_and(|n| d.matches(n));

    let dot = icon::from_name(if d.online {
        "user-available-symbolic"
    } else {
        "user-offline-symbolic"
    })
    .size(16);

    let subtitle = if d.online {
        d.os.clone()
    } else {
        match &d.last_seen {
            Some(s) => format!(
                "{} · offline since {}",
                d.os,
                tailtoss_core::tailscale::short_time(s)
            ),
            None => format!("{} · offline", d.os),
        }
    };

    let mut label = widget::column::with_capacity(8)
        .spacing(2)
        .push(text::body(d.label().to_string()))
        .push(text::caption(subtitle));
    if is_default {
        label = label.push(text::caption("default"));
    }

    let mut controls = widget::row::with_capacity(4)
        .spacing(8)
        .align_y(Alignment::Center);
    if d.online && !is_default {
        controls = controls.push(
            button::text("Make default").on_press(Message::SetDefault(d.label().to_string())),
        );
    }

    let content = widget::row::with_capacity(4)
        .spacing(12)
        .align_y(Alignment::Center)
        .push(dot)
        .push(label.apply(container).width(Length::Fill))
        .push(controls);

    let mut b = button::custom(content)
        .width(Length::Fill)
        .class(if selected {
            cosmic::theme::Button::Suggested
        } else {
            cosmic::theme::Button::MenuItem
        });
    if d.online {
        b = b.on_press(Message::SelectDevice(d.id.clone()));
    }
    b.into()
}

pub fn history_row(e: &Entry) -> Element<'_, Message> {
    let arrow = match e.dir {
        Direction::Sent => "go-up-symbolic",
        Direction::Received => "go-down-symbolic",
    };
    let kind = match e.kind {
        Kind::File => "file",
        Kind::ClipText => "clipboard text",
        Kind::ClipImage => "clipboard image",
    };
    let detail = if e.ok {
        format!("{kind} · {}", human_bytes(e.bytes))
    } else {
        e.error.clone().unwrap_or_else(|| "failed".into())
    };
    let who = match (&e.device, e.dir) {
        (Some(d), Direction::Sent) => format!("to {d}"),
        (Some(d), Direction::Received) => format!("from {d}"),
        (None, _) => String::new(),
    };

    widget::row::with_capacity(4)
        .spacing(10)
        .align_y(Alignment::Center)
        .push(icon::from_name(if e.ok { arrow } else { "dialog-error-symbolic" }).size(16))
        .push(
            widget::column::with_capacity(8)
                .spacing(2)
                .push(text::body(format!("{} {who}", e.name)))
                .push(text::caption(detail))
                .apply(container)
                .width(Length::Fill),
        )
        .into()
}
