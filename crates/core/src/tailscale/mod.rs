//! The entire tailtoss "backend": a wrapper around three `tailscale` subcommands.
//!
//! Nothing here implements transport, discovery or queueing — Tailscale owns all of
//! that. What this module does own is *failing fast*, because `tailscale file cp` to
//! an offline peer blocks indefinitely (verified: all target spellings ran to a 20s
//! timeout against an offline peer). Two independent guards prevent that from ever
//! reaching the user: a pre-flight `Online` check, and stall/total timers on the child.

pub mod progress;
pub mod status;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::proc;

pub use progress::Progress;
pub use status::{Device, RawStatus};

const STATUS_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Tailscale {
    bin: PathBuf,
    verify_target: bool,
    stall: Duration,
    total: Duration,
    progress_interval_ms: u64,
}

/// What the local tailscaled is doing. Used by `doctor` and the UI banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    Ok,
    NotInstalled,
    /// The CLI is present but the daemon could not be reached.
    DaemonUnreachable(String),
    /// Reachable, but not in the `Running` state (e.g. `NeedsLogin`, `Stopped`).
    NotRunning(String),
}

impl Tailscale {
    /// Resolution order: `$TAILTOSS_TAILSCALE_BIN`, then `general.tailscale_bin`, then PATH.
    pub fn discover(cfg: &Config) -> Result<Self> {
        let candidate = std::env::var("TAILTOSS_TAILSCALE_BIN")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let c = cfg.general.tailscale_bin.trim();
                (!c.is_empty()).then(|| c.to_string())
            })
            .unwrap_or_else(|| "tailscale".to_string());

        let bin = proc::which(&candidate).ok_or(Error::TailscaleMissing)?;

        let total = match cfg.send.total_timeout_secs {
            0 => Duration::ZERO, // computed per-transfer from the payload size
            n => Duration::from_secs(n),
        };
        Ok(Self {
            bin,
            verify_target: cfg.send.verify_target,
            stall: Duration::from_secs(cfg.send.stall_timeout_secs.max(1)),
            total,
            progress_interval_ms: cfg.send.progress_interval_ms,
        })
    }

    pub fn bin(&self) -> &Path {
        &self.bin
    }

    fn cmd(&self) -> Command {
        Command::new(&self.bin)
    }

    pub async fn status(&self) -> Result<RawStatus> {
        let mut c = self.cmd();
        c.arg("status").arg("--json");
        let out = proc::run_capture(&mut c, STATUS_TIMEOUT).await?;
        if !out.status.success() {
            return Err(Error::BackendNotRunning(
                out.stderr_str().trim().to_string(),
            ));
        }
        Ok(RawStatus::parse(&out.stdout_str())?)
    }

    pub async fn health(&self) -> Health {
        match self.status().await {
            Ok(s) if s.BackendState == "Running" => Health::Ok,
            Ok(s) => Health::NotRunning(s.BackendState),
            Err(Error::BackendNotRunning(e)) => Health::DaemonUnreachable(e),
            Err(e) => Health::DaemonUnreachable(e.to_string()),
        }
    }

    /// Peers on the tailnet, excluding this machine. Online first, then by name.
    pub async fn devices(&self) -> Result<Vec<Device>> {
        let s = self.status().await?;
        if s.BackendState != "Running" {
            return Err(Error::BackendNotRunning(s.BackendState));
        }
        let mut devs: Vec<Device> = s
            .Peer
            .values()
            .map(|p| Device::from_raw(p, false))
            .collect();
        devs.sort_by(|a, b| {
            b.online.cmp(&a.online).then_with(|| {
                a.label()
                    .to_ascii_lowercase()
                    .cmp(&b.label().to_ascii_lowercase())
            })
        });
        Ok(devs)
    }

    /// Devices that `tailscale file cp` will accept, per `--targets`.
    ///
    /// Output lines are `<ip>\t<hostname>[\t<offline; last seen ...>]`.
    pub async fn targets(&self) -> Result<Vec<(String, bool)>> {
        let mut c = self.cmd();
        c.arg("file").arg("cp").arg("--targets");
        let out = proc::run_capture(&mut c, STATUS_TIMEOUT).await?;
        if !out.status.success() {
            return Err(Error::SendFailed {
                code: out.status.code().unwrap_or(-1),
                stderr: out.stderr_str().trim().to_string(),
            });
        }
        Ok(out
            .stdout_str()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let mut parts = l.split('\t');
                let ip = parts.next().unwrap_or("").trim().to_string();
                let offline = l.contains("offline");
                (ip, !offline)
            })
            .collect())
    }

    /// Pick a target, failing fast and without touching the network.
    ///
    /// `want` wins, then the configured default, then a sole online peer.
    pub async fn resolve(&self, want: Option<&str>, cfg: &Config) -> Result<Device> {
        let devices = self.devices().await?;

        let dev = if let Some(w) = want.map(str::trim).filter(|s| !s.is_empty()) {
            devices
                .iter()
                .find(|d| d.matches(w))
                .cloned()
                .ok_or_else(|| Error::UnknownDevice(w.to_string()))?
        } else if let Some(d) = cfg.default_device() {
            devices
                .iter()
                .find(|x| x.matches(d))
                .cloned()
                .ok_or_else(|| Error::UnknownDevice(d.to_string()))?
        } else {
            let online: Vec<&Device> = devices.iter().filter(|d| d.online).collect();
            match online.len() {
                1 => online[0].clone(),
                0 => return Err(Error::NoDefaultDevice),
                n => return Err(Error::AmbiguousDevice(n)),
            }
        };

        // The fail-fast gate. `tailscale file cp` to an offline peer hangs forever,
        // so this local check is what keeps a keyboard shortcut from wedging.
        if !dev.online {
            return Err(Error::DeviceOffline {
                name: dev.label().to_string(),
                last_seen: dev.last_seen.as_deref().map(short_time),
            });
        }

        if self.verify_target {
            match self.targets().await {
                Ok(targets) => {
                    let ok = targets
                        .iter()
                        .any(|(ip, up)| *up && dev.ips.iter().any(|d| d.to_string() == *ip));
                    if !ok {
                        return Err(Error::NotATaildropTarget {
                            name: dev.label().to_string(),
                        });
                    }
                }
                // A --targets failure must not block a send that would otherwise work.
                Err(e) => {
                    tracing::warn!(error = %e, "could not verify Taildrop targets; sending anyway")
                }
            }
        }

        Ok(dev)
    }

    /// Send files. `name` renames the payload on the receiving side (single file only).
    pub async fn send(
        &self,
        dev: &Device,
        files: &[PathBuf],
        name: Option<&str>,
        progress: Option<mpsc::Sender<Progress>>,
    ) -> Result<SendReport> {
        if files.is_empty() {
            return Err(Error::NotAFile(PathBuf::new()));
        }
        let mut total_bytes = 0u64;
        for f in files {
            let md = std::fs::metadata(f).map_err(|_| Error::NotAFile(f.clone()))?;
            if md.is_dir() {
                return Err(Error::IsADirectory(f.clone()));
            }
            if !md.is_file() {
                return Err(Error::NotAFile(f.clone()));
            }
            total_bytes += md.len();
        }

        // Second guard: even if the peer goes offline mid-transfer, this bounds the wait.
        let total_deadline = if self.total.is_zero() {
            Duration::from_secs(120).max(Duration::from_secs(total_bytes / (200 * 1024) + 1))
        } else {
            self.total
        };

        let mut c = self.cmd();
        c.arg("file").arg("cp").arg("--verbose");
        if self.progress_interval_ms > 0 {
            c.arg("--update-interval")
                .arg(format!("{}ms", self.progress_interval_ms));
        } else {
            c.arg("--update-interval").arg("0");
        }
        if let Some(n) = name {
            if files.len() == 1 {
                c.arg("--name").arg(n);
            } else {
                tracing::warn!("--name is ignored when sending multiple files");
            }
        }
        // OsStr arguments: no shell, so spaces/quotes/newlines in filenames are safe.
        for f in files {
            c.arg(f.as_os_str());
        }
        c.arg(dev.target());

        c.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            // Own process group, so a timeout can take down the whole tree rather than
            // just the process we spawned, leaving grandchildren behind.
            .process_group(0);

        let started = Instant::now();
        let mut child = c.spawn()?;
        let mut stdout = child.stdout.take().expect("piped");
        let mut stderr = child.stderr.take().expect("piped");

        let (tx, mut rx) = mpsc::channel::<String>(64);
        let tx2 = tx.clone();
        tokio::spawn(async move { pump(&mut stdout, tx).await });
        tokio::spawn(async move { pump(&mut stderr, tx2).await });

        let mut tail = String::new();
        let mut last_activity = Instant::now();
        let mut last_progress: Option<Progress> = None;

        let outcome: Result<std::process::ExitStatus> = loop {
            let stall_left = self.stall.saturating_sub(last_activity.elapsed());
            let total_left = total_deadline.saturating_sub(started.elapsed());
            if stall_left.is_zero() {
                break Err(Error::Stalled(self.stall));
            }
            if total_left.is_zero() {
                break Err(Error::Timeout(total_deadline));
            }

            tokio::select! {
                biased;

                status = child.wait() => break status.map_err(Error::from),

                chunk = rx.recv() => match chunk {
                    Some(text) => {
                        last_activity = Instant::now();
                        for line in text.split(['\r', '\n']).filter(|l| !l.trim().is_empty()) {
                            if let Some(mut p) = progress::parse_progress_line(line) {
                                // A percentage-only line carries no byte total; scale it.
                                if p.total == Some(100) && total_bytes > 0 {
                                    p.sent = total_bytes * p.sent / 100;
                                    p.total = Some(total_bytes);
                                }
                                if let Some(sender) = &progress {
                                    let _ = sender.try_send(p.clone());
                                }
                                last_progress = Some(p);
                            } else {
                                push_tail(&mut tail, line);
                            }
                        }
                    }
                    // Both pipes closed; wait for the child to report its status.
                    None => match child.wait().await {
                        Ok(s) => break Ok(s),
                        Err(e) => break Err(e.into()),
                    },
                },

                _ = tokio::time::sleep(stall_left.min(total_left)) => {}
            }
        };

        let status = match outcome {
            Ok(s) => s,
            Err(e) => {
                terminate_group(&mut child).await;
                return Err(e);
            }
        };

        if !status.success() {
            return Err(Error::SendFailed {
                code: status.code().unwrap_or(-1),
                stderr: tail.trim().to_string(),
            });
        }

        let _ = last_progress;
        Ok(SendReport {
            files: files.len(),
            bytes: total_bytes,
            elapsed: started.elapsed(),
        })
    }

    /// Run `tailscale file get --loop`, invoking `on_line` for each verbose output line.
    ///
    /// Returns only on error; the caller is expected to restart it.
    pub async fn receive_loop(
        &self,
        dir: &Path,
        conflict: &str,
        mut on_line: impl FnMut(&str) + Send,
    ) -> Result<()> {
        let mut c = self.cmd();
        c.arg("file")
            .arg("get")
            .arg("--loop")
            .arg("--verbose")
            .arg(format!("--conflict={conflict}"))
            .arg(dir.as_os_str())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = c.spawn()?;
        let mut stdout = child.stdout.take().expect("piped");
        let mut stderr = child.stderr.take().expect("piped");
        let (tx, mut rx) = mpsc::channel::<String>(64);
        let tx2 = tx.clone();
        tokio::spawn(async move { pump(&mut stdout, tx).await });
        tokio::spawn(async move { pump(&mut stderr, tx2).await });

        loop {
            tokio::select! {
                status = child.wait() => {
                    let s = status?;
                    return Err(Error::SendFailed {
                        code: s.code().unwrap_or(-1),
                        stderr: format!("`tailscale file get --loop` exited ({s})"),
                    });
                }
                chunk = rx.recv() => match chunk {
                    Some(text) => {
                        for line in text.split(['\r', '\n']).filter(|l| !l.trim().is_empty()) {
                            on_line(line);
                        }
                    }
                    None => {
                        let s = child.wait().await?;
                        return Err(Error::SendFailed {
                            code: s.code().unwrap_or(-1),
                            stderr: "`tailscale file get --loop` closed its output".into(),
                        });
                    }
                },
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct SendReport {
    pub files: usize,
    pub bytes: u64,
    pub elapsed: Duration,
}

/// Stop a timed-out transfer: SIGTERM the process group, then SIGKILL what is left.
async fn terminate_group(child: &mut tokio::process::Child) {
    use rustix::process::{Pid, Signal, kill_process_group};

    let pid = child.id().and_then(|p| i32::try_from(p).ok());
    let group = pid.and_then(Pid::from_raw);

    if let Some(g) = group {
        let _ = kill_process_group(g, Signal::TERM);
    } else {
        let _ = child.start_kill();
    }

    if tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .is_err()
    {
        if let Some(g) = group {
            let _ = kill_process_group(g, Signal::KILL);
        }
        let _ = child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
    }
}

/// Forward raw chunks (not lines: the progress line repaints with `\r`).
async fn pump<R>(r: &mut R, tx: mpsc::Sender<String>)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut buf = [0u8; 4096];
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if tx
                    .send(String::from_utf8_lossy(&buf[..n]).into_owned())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

/// Keep the last ~8 KiB of non-progress output for error messages.
fn push_tail(tail: &mut String, line: &str) {
    tail.push_str(line);
    tail.push('\n');
    if tail.len() > 8192 {
        let cut = tail.len() - 8192;
        *tail = tail[cut..].to_string();
    }
}

/// Convenience: probe without a full `Tailscale` (used by `doctor`).
pub async fn health(cfg: &Config) -> Health {
    match Tailscale::discover(cfg) {
        Ok(ts) => ts.health().await,
        Err(_) => Health::NotInstalled,
    }
}

/// `2026-08-12T08:24:59.1Z` -> `2026-08-12 08:24`.
pub fn short_time(s: &str) -> String {
    match s.split_once('T') {
        Some((date, rest)) => format!("{date} {}", rest.get(..5).unwrap_or(rest)),
        None => s.to_string(),
    }
}

/// Format a `--name` template: `{ts}` -> `20260812-143355`.
pub fn format_name(template: &str) -> String {
    crate::payload::sanitize_name(&template.replace("{ts}", &crate::payload::timestamp()))
}
