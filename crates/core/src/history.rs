//! Append-only transfer log shared by every tailtoss process.
//!
//! A single `write()` of a short line to an `O_APPEND` file is atomic on Linux, which
//! is what lets the CLI, the daemon and the window all append without any locking.

use std::io::{Seek, SeekFrom, Write};

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::paths;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    ClipText,
    ClipImage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Sent,
    Received,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    /// Unix seconds.
    pub ts: i64,
    pub kind: Kind,
    pub dir: Direction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    pub name: String,
    #[serde(default)]
    pub bytes: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Absolute path, when the entry refers to a file still on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl Entry {
    pub fn now(kind: Kind, dir: Direction, name: impl Into<String>) -> Self {
        Self {
            ts: unix_now(),
            kind,
            dir,
            device: None,
            name: name.into(),
            bytes: 0,
            ok: true,
            error: None,
            path: None,
        }
    }
    pub fn device(mut self, d: impl Into<String>) -> Self {
        self.device = Some(d.into());
        self
    }
    pub fn bytes(mut self, b: u64) -> Self {
        self.bytes = b;
        self
    }
    pub fn path(mut self, p: impl Into<String>) -> Self {
        self.path = Some(p.into());
        self
    }
    pub fn failed(mut self, e: impl std::fmt::Display) -> Self {
        self.ok = false;
        self.error = Some(e.to_string());
        self
    }
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

const MAX_BYTES: u64 = 256 * 1024;
const KEEP: usize = 200;

/// Append an entry. Never fails the caller: a broken history must not break a send.
pub fn append(e: &Entry) {
    if let Err(err) = try_append(e) {
        tracing::warn!(error = %err, "could not write history");
    }
}

fn try_append(e: &Entry) -> Result<()> {
    let path = paths::history_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut line = serde_json::to_string(e)?;
    line.push('\n');

    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    f.write_all(line.as_bytes())?;

    let len = f.seek(SeekFrom::End(0))?;
    drop(f);
    if len > MAX_BYTES {
        compact(KEEP)?;
    }
    Ok(())
}

/// Most recent entries, newest last. Malformed lines are skipped, never fatal.
pub fn read_last(n: usize) -> Vec<Entry> {
    let path = paths::history_file();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut all: Vec<Entry> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    if all.len() > n {
        all.drain(..all.len() - n);
    }
    all
}

/// Rewrite the log keeping only the last `keep` entries.
pub fn compact(keep: usize) -> Result<()> {
    let path = paths::history_file();
    let entries = read_last(keep);
    let tmp = path.with_extension("jsonl.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        for e in &entries {
            let mut line = serde_json::to_string(e)?;
            line.push('\n');
            f.write_all(line.as_bytes())?;
        }
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    Ok(())
}
