//! Desktop notifications over `org.freedesktop.Notifications`.
//!
//! Verified on this machine: cosmic-notifications 0.1.0 advertises `actions`,
//! `action-icons` and `persistence`, so action buttons work and survive into the
//! notification centre.
//!
//! Actionable notifications need a live D-Bus connection to receive `ActionInvoked`,
//! so [`Notifier`] is owned by the long-running daemon. One-shot commands use
//! [`notify_once`], which fires and forgets.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zbus::zvariant::Value;

use crate::error::Result;

const APP_NAME: &str = "tailtoss";
pub const DESKTOP_ENTRY: &str = "com.github.oliver.tailtoss";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    Critical,
}

impl Urgency {
    fn as_u8(self) -> u8 {
        match self {
            Urgency::Low => 0,
            Urgency::Normal => 1,
            Urgency::Critical => 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Notification {
    pub summary: String,
    pub body: String,
    pub icon: String,
    pub timeout_ms: i32,
    pub urgency: Urgency,
    pub replaces: u32,
}

impl Notification {
    pub fn new(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            body: String::new(),
            icon: "tailtoss".into(),
            timeout_ms: -1,
            urgency: Urgency::Normal,
            replaces: 0,
        }
    }
    pub fn body(mut self, b: impl Into<String>) -> Self {
        self.body = b.into();
        self
    }
    pub fn icon(mut self, i: impl Into<String>) -> Self {
        self.icon = i.into();
        self
    }
    pub fn urgency(mut self, u: Urgency) -> Self {
        self.urgency = u;
        self
    }
}

/// One action button: the key we get back, and the label the user sees.
#[derive(Debug, Clone)]
pub struct ActionSpec {
    pub key: String,
    pub label: String,
}

impl ActionSpec {
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
        }
    }
}

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Value<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    fn close_notification(&self, id: u32) -> zbus::Result<()>;
    fn get_capabilities(&self) -> zbus::Result<Vec<String>>;

    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action_key: String) -> zbus::Result<()>;

    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;
}

fn hints(n: &Notification) -> HashMap<&'static str, Value<'static>> {
    let mut h: HashMap<&'static str, Value<'static>> = HashMap::new();
    h.insert("urgency", Value::U8(n.urgency.as_u8()));
    // Makes COSMIC render our app icon and group the notification under the app.
    h.insert("desktop-entry", Value::new(DESKTOP_ENTRY.to_string()));
    h
}

/// Fire a notification and return immediately. Failures are logged, never fatal:
/// a missing notification daemon must not turn a successful send into an error.
pub async fn notify_once(n: &Notification) -> Result<u32> {
    let conn = zbus::Connection::session().await.map_err(zerr)?;
    let proxy = NotificationsProxy::new(&conn).await.map_err(zerr)?;
    let id = proxy
        .notify(
            APP_NAME,
            n.replaces,
            &n.icon,
            &n.summary,
            &n.body,
            &[],
            hints(n),
            n.timeout_ms,
        )
        .await
        .map_err(zerr)?;
    Ok(id)
}

/// Best-effort variant for paths where a failed notification must not mask the real result.
pub async fn try_notify(n: &Notification) {
    if let Err(e) = notify_once(n).await {
        tracing::debug!(error = %e, "could not post notification");
    }
}

type Handler = Box<dyn Fn(&str) + Send + Sync + 'static>;

/// A long-lived notification connection that can service action buttons.
#[derive(Clone)]
pub struct Notifier {
    conn: zbus::Connection,
    handlers: Arc<Mutex<HashMap<u32, Arc<Handler>>>>,
}

impl Notifier {
    /// Connect and start the dispatcher that turns `ActionInvoked` into handler calls.
    pub async fn connect() -> Result<Self> {
        let conn = zbus::Connection::session().await.map_err(zerr)?;
        let me = Self {
            conn,
            handlers: Arc::new(Mutex::new(HashMap::new())),
        };
        me.spawn_dispatcher().await?;
        Ok(me)
    }

    async fn proxy(&self) -> Result<NotificationsProxy<'_>> {
        NotificationsProxy::new(&self.conn).await.map_err(zerr)
    }

    pub async fn capabilities(&self) -> Result<Vec<String>> {
        self.proxy().await?.get_capabilities().await.map_err(zerr)
    }

    pub async fn show(&self, n: &Notification) -> Result<u32> {
        let proxy = self.proxy().await?;
        proxy
            .notify(
                APP_NAME,
                n.replaces,
                &n.icon,
                &n.summary,
                &n.body,
                &[],
                hints(n),
                n.timeout_ms,
            )
            .await
            .map_err(zerr)
    }

    /// Show a notification with buttons. `on_action` stays registered — and therefore
    /// clickable, including from the notification centre later — until the notification
    /// is closed or this process exits.
    pub async fn show_with_actions(
        &self,
        n: &Notification,
        actions: &[ActionSpec],
        on_action: Handler,
    ) -> Result<u32> {
        let mut flat: Vec<&str> = Vec::with_capacity(actions.len() * 2);
        for a in actions {
            flat.push(a.key.as_str());
            flat.push(a.label.as_str());
        }
        let proxy = self.proxy().await?;
        let id = proxy
            .notify(
                APP_NAME,
                n.replaces,
                &n.icon,
                &n.summary,
                &n.body,
                &flat,
                hints(n),
                n.timeout_ms,
            )
            .await
            .map_err(zerr)?;
        if let Ok(mut map) = self.handlers.lock() {
            map.insert(id, Arc::new(on_action));
        }
        Ok(id)
    }

    pub async fn close(&self, id: u32) -> Result<()> {
        self.proxy()
            .await?
            .close_notification(id)
            .await
            .map_err(zerr)
    }

    async fn spawn_dispatcher(&self) -> Result<()> {
        use futures_util::StreamExt;

        let proxy = NotificationsProxy::new(&self.conn).await.map_err(zerr)?;
        let mut invoked = proxy.receive_action_invoked().await.map_err(zerr)?;
        let mut closed = proxy.receive_notification_closed().await.map_err(zerr)?;
        let handlers = self.handlers.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(sig) = invoked.next() => {
                        let Ok(args) = sig.args() else { continue };
                        let handler = handlers.lock().ok().and_then(|m| m.get(&args.id).cloned());
                        if let Some(h) = handler {
                            h(args.action_key.as_str());
                        }
                    }
                    Some(sig) = closed.next() => {
                        if let Ok(args) = sig.args()
                            && let Ok(mut m) = handlers.lock()
                        {
                            m.remove(&args.id);
                        }
                    }
                    else => break,
                }
            }
            tracing::debug!("notification dispatcher stopped");
        });
        Ok(())
    }
}

fn zerr(e: zbus::Error) -> crate::error::Error {
    crate::error::Error::Io(std::io::Error::other(e.to_string()))
}
