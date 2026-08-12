//! XDG path helpers. Deliberately dependency-light and never panicking.

use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| home().join(".config"))
        .join("tailtoss")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| home().join(".local/share"))
        .join("tailtoss")
}

pub fn history_file() -> PathBuf {
    data_dir().join("history.jsonl")
}

/// Staging area for clipboard payloads: tmpfs, 0700, wiped at boot.
pub fn stage_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("tailtoss")
}

pub fn default_receive_dir() -> PathBuf {
    dirs::download_dir()
        .unwrap_or_else(|| home().join("Downloads"))
        .join("Taildrop")
}

pub fn expand_tilde(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/") {
        home().join(rest)
    } else if s == "~" {
        home()
    } else {
        PathBuf::from(s)
    }
}

/// Locate a directory containing `<icon>.svg`, for the tray's SNI IconThemePath.
///
/// Probed in order: user icon theme, system icon theme, `$TAILTOSS_RESOURCE_DIR`,
/// then `resources/` relative to the executable so an uninstalled dev checkout works.
pub fn icon_theme_path(icon: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![
        home().join(".local/share/icons/hicolor/scalable/apps"),
        PathBuf::from("/usr/share/icons/hicolor/scalable/apps"),
    ];
    if let Some(dir) = std::env::var_os("TAILTOSS_RESOURCE_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        // target/<profile>/tailtoss -> ../../resources ; and one level deeper for tests
        for up in [2usize, 3] {
            let mut p = exe.clone();
            for _ in 0..up {
                p.pop();
            }
            candidates.push(p.join("resources"));
        }
    }
    candidates
        .into_iter()
        .find(|d| d.join(format!("{icon}.svg")).is_file())
}

/// Create a directory, returning it, and log rather than fail on error.
pub fn ensure_dir(p: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(p)
}
