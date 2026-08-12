//! Subprocess helpers.
//!
//! Every command in tailtoss goes through `Command`/`OsStr` arguments — there is no
//! shell anywhere in the codebase, so filenames with spaces, quotes, newlines or
//! unicode are safe by construction.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::error::{Error, Result};

/// Look up an executable in PATH.
pub fn which(bin: &str) -> Option<PathBuf> {
    if bin.contains('/') {
        let p = PathBuf::from(bin);
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
}

pub struct Output {
    pub status: std::process::ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    pub fn stdout_str(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.stdout)
    }
    pub fn stderr_str(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.stderr)
    }
}

/// Run a command to completion with a hard timeout; kills the child on expiry.
pub async fn run_capture(cmd: &mut Command, timeout: Duration) -> Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd.spawn()?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(res) => {
            let o = res?;
            Ok(Output {
                status: o.status,
                stdout: o.stdout,
                stderr: o.stderr,
            })
        }
        Err(_) => Err(Error::Timeout(timeout)),
    }
}

/// Feed `input` to a command's stdin and capture its output, with a hard timeout.
pub async fn run_with_stdin(cmd: &mut Command, input: &[u8], timeout: Duration) -> Result<Output> {
    use tokio::io::AsyncWriteExt;

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().expect("stdin piped");
    let owned = input.to_vec();
    let writer = tokio::spawn(async move {
        let _ = stdin.write_all(&owned).await;
        let _ = stdin.shutdown().await;
    });

    let res = tokio::time::timeout(timeout, child.wait_with_output()).await;
    let _ = writer.await;
    match res {
        Ok(o) => {
            let o = o?;
            Ok(Output {
                status: o.status,
                stdout: o.stdout,
                stderr: o.stderr,
            })
        }
        Err(_) => Err(Error::Timeout(timeout)),
    }
}

/// Spawn a fire-and-forget GUI helper (xdg-open, gio, ...) and reap it in the background.
pub fn spawn_detached(program: &str, args: &[&OsStr]) {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match cmd.spawn() {
        Ok(mut child) => {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
        }
        Err(e) => tracing::warn!(%program, error = %e, "failed to spawn helper"),
    }
}

/// Open a path in the user's file manager / default handler.
pub fn open_path(p: &std::path::Path) {
    spawn_detached("xdg-open", &[p.as_os_str()]);
}
