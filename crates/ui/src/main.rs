//! tailtoss-ui — the tailtoss window.
//!
//! A separate binary from `tailtoss` on purpose: the CLI that COSMIC shortcuts invoke
//! must not link the GUI stack, and a fault here must not affect sending.

mod app;
mod view;

use cosmic::app::Settings;
use cosmic::iced::{Limits, Size};

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("RUST_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_target(false)
        .init();

    let settings = Settings::default()
        .size(Size::new(560.0, 720.0))
        .size_limits(Limits::NONE.min_width(420.0).min_height(480.0));

    // Single instance: a second `tailtoss-ui` (from the tray, the launcher or the CLI)
    // activates this one over D-Bus instead of opening a duplicate window.
    cosmic::app::run_single_instance::<app::App>(settings, app::Flags)
}
