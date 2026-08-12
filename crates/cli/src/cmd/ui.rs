//! `tailtoss ui` — open (or focus) the window.

use std::ffi::OsStr;

use tailtoss_core::error::Result;
use tailtoss_core::proc;

/// Launch the window, or focus it if one is already open.
///
/// This simply spawns `tailtoss-ui`: libcosmic's single-instance support makes the new
/// process hand off to a running one (which focuses itself) and exit.
///
/// Note the app deliberately is **not** `DBusActivatable`, and no D-Bus service file is
/// installed. Activation would deadlock: dbus-daemon starts tailtoss-ui to acquire the
/// name, while libcosmic's single-instance check asks D-Bus about that same name and
/// waits for the activation it is itself supposed to complete.
pub fn open() -> Result<()> {
    let exe = sibling_binary("tailtoss-ui");
    proc::spawn_detached(exe.to_str().unwrap_or("tailtoss-ui"), &[] as &[&OsStr]);
    Ok(())
}

/// Prefer a `tailtoss-ui` sitting next to this executable, so a dev checkout runs the
/// build you just made rather than an older installed copy.
pub fn sibling_binary(name: &str) -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    proc::which(name).unwrap_or_else(|| std::path::PathBuf::from(name))
}
