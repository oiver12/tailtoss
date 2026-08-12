//! Configuration: `~/.config/tailtoss/config.toml`.
//!
//! Loading never fails — a malformed file logs a warning and yields defaults, so a bad
//! config can never block a send. Writes go through `toml_edit` so hand-written
//! comments survive changes made from the tray or the window.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::paths;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub send: Send,
    pub receive: Receive,
    pub clipboard: ClipboardCfg,
    pub tray: Tray,
    pub ui: Ui,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub default_device: String,
    pub tailscale_bin: String,
    pub notifications: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Send {
    pub verify_target: bool,
    pub stall_timeout_secs: u64,
    pub total_timeout_secs: u64,
    pub progress_interval_ms: u64,
    pub clip_text_name: String,
    pub clip_image_name: String,
    pub large_file_warn_mib: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Receive {
    pub dir: String,
    pub conflict: String,
    pub clip_suffix: String,
    pub max_clip_bytes: u64,
    pub delete_clip_files: bool,
    pub notify: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardCfg {
    pub backend: String,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tray {
    pub enabled: bool,
    pub refresh_secs: u64,
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ui {
    pub refresh_secs: u64,
    pub history_rows: usize,
    pub sticky_target: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            default_device: String::new(),
            tailscale_bin: String::new(),
            notifications: "auto".into(),
        }
    }
}

impl Default for Send {
    fn default() -> Self {
        Self {
            verify_target: true,
            stall_timeout_secs: 20,
            total_timeout_secs: 0,
            progress_interval_ms: 250,
            clip_text_name: "tailtoss-{ts}.clip.txt".into(),
            clip_image_name: "tailtoss-{ts}.png".into(),
            large_file_warn_mib: 512,
        }
    }
}

impl Default for Receive {
    fn default() -> Self {
        Self {
            dir: "~/Downloads/Taildrop".into(),
            conflict: "rename".into(),
            clip_suffix: ".clip.txt".into(),
            max_clip_bytes: 1024 * 1024,
            delete_clip_files: true,
            notify: true,
        }
    }
}

impl Default for ClipboardCfg {
    fn default() -> Self {
        Self {
            backend: "auto".into(),
            timeout_secs: 5,
        }
    }
}

impl Default for Tray {
    fn default() -> Self {
        Self {
            enabled: true,
            refresh_secs: 15,
            icon: "tailtoss-symbolic".into(),
        }
    }
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            refresh_secs: 5,
            history_rows: 20,
            sticky_target: true,
        }
    }
}

pub const TEMPLATE: &str = include_str!("../../../resources/config.example.toml");

impl Config {
    pub fn path() -> PathBuf {
        paths::config_file()
    }

    /// Load, falling back to defaults on any error. Never panics, never fails.
    pub fn load() -> Self {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml_edit::de::from_str::<Config>(&text) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "could not parse config; using defaults");
                    Config::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "could not read config; using defaults");
                Config::default()
            }
        }
    }

    /// Like [`Config::load`], but reports why a file failed to parse (used by `doctor`).
    pub fn load_checked() -> (Self, Option<String>) {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml_edit::de::from_str::<Config>(&text) {
                Ok(c) => (c, None),
                Err(e) => (Config::default(), Some(e.to_string())),
            },
            _ => (Config::default(), None),
        }
    }

    /// Write the commented template if no config exists yet.
    pub fn write_defaults_if_missing() -> Result<PathBuf> {
        let path = Self::path();
        if !path.exists() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, TEMPLATE)?;
        }
        Ok(path)
    }

    /// Edit the config in place, preserving comments and formatting.
    pub fn update(f: impl FnOnce(&mut toml_edit::DocumentMut)) -> Result<PathBuf> {
        let path = Self::path();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => TEMPLATE.to_string(),
            Err(e) => return Err(e.into()),
        };
        let mut doc = text.parse::<toml_edit::DocumentMut>().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "config is malformed; rewriting from the template");
            TEMPLATE
                .parse::<toml_edit::DocumentMut>()
                .expect("template is valid TOML")
        });
        f(&mut doc);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, doc.to_string())?;
        Ok(path)
    }

    pub fn set_default_device(name: &str) -> Result<PathBuf> {
        Self::update(|doc| {
            doc["general"]["default_device"] = toml_edit::value(name);
        })
    }

    /// Receive directory with `~` expanded. Does not create it.
    pub fn receive_dir(&self) -> PathBuf {
        paths::expand_tilde(&self.receive.dir)
    }

    /// Receive directory, created if missing.
    pub fn receive_dir_created(&self) -> Result<PathBuf> {
        let d = self.receive_dir();
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }

    pub fn default_device(&self) -> Option<&str> {
        let d = self.general.default_device.trim();
        (!d.is_empty()).then_some(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_matches_defaults() {
        // The shipped template must deserialize to exactly the compiled defaults, so the
        // documentation a user reads is the behaviour they actually get.
        let parsed: Config = toml_edit::de::from_str(TEMPLATE).expect("template parses");
        assert_eq!(parsed, Config::default());
    }

    #[test]
    fn partial_config_merges_onto_defaults() {
        let c: Config = toml_edit::de::from_str("[general]\ndefault_device = \"ipad\"\n").unwrap();
        assert_eq!(c.general.default_device, "ipad");
        assert_eq!(c.send.stall_timeout_secs, 20);
        assert_eq!(c.receive.clip_suffix, ".clip.txt");
    }

    #[test]
    fn unknown_keys_are_ignored() {
        // A newer config must never brick an older binary.
        let c: Config = toml_edit::de::from_str("[general]\nfuture_option = 42\n").unwrap();
        assert_eq!(c, Config::default());
    }
}
