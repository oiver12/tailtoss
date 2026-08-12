//! `tailtoss ui` — open (or focus) the window.

use std::ffi::OsStr;

use tailtoss_core::error::Result;
use tailtoss_core::proc;

pub const DESKTOP_ID: &str = "com.github.oliver.tailtoss";

/// Launch the window.
///
/// `gio launch` on the installed .desktop is preferred: the entry is `DBusActivatable`,
/// so an already-running instance is activated *with an XDG activation token* and can
/// actually raise itself. Wayland gives no other way to focus an existing window.
pub fn open() -> Result<()> {
    let desktop = tailtoss_core::paths::expand_tilde(&format!(
        "~/.local/share/applications/{DESKTOP_ID}.desktop"
    ));

    if desktop.is_file() && proc::which("gio").is_some() && launch_with_gio(&desktop) {
        return Ok(());
    }

    // Fallback: run the binary directly. libcosmic's single-instance support still
    // routes this to a running window; it just cannot raise it without a token.
    let exe = sibling_binary("tailtoss-ui");
    proc::spawn_detached(exe.to_str().unwrap_or("tailtoss-ui"), &[] as &[&OsStr]);
    Ok(())
}

/// Returns true if `gio launch` took the job.
///
/// Everything is spawned with null stdio and never waited on to completion: the window
/// outlives this process, and inheriting our pipes would keep a shortcut's stdout open
/// for as long as the window lives.
fn launch_with_gio(desktop: &std::path::Path) -> bool {
    let mut child = match std::process::Command::new("gio")
        .arg("launch")
        .arg(desktop)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!(error = %e, "could not run `gio launch`");
            return false;
        }
    };

    // gio returns as soon as it has launched or activated; only wait long enough to
    // notice an immediate failure.
    for _ in 0..5 {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return true,
            Ok(Some(status)) => {
                tracing::debug!(%status, "`gio launch` failed; falling back");
                return false;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(_) => return false,
        }
    }

    // Still going: it has done its part. Reap it in the background so the daemon,
    // which is long-lived, never accumulates zombies.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    true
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
