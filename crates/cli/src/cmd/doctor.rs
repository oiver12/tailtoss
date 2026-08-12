//! `tailtoss doctor` — turn every "graceful failure" requirement into something
//! you can actually look at.

use tailtoss_core::clipboard::Clipboard;
use tailtoss_core::error::Result;
use tailtoss_core::notify::Notifier;
use tailtoss_core::tailscale::Health;
use tailtoss_core::{Config, Tailscale, paths, proc};

const OK: &str = "\x1b[32m ok \x1b[0m";
const BAD: &str = "\x1b[31mfail\x1b[0m";
const WARN: &str = "\x1b[33mwarn\x1b[0m";

fn line(state: &str, label: &str, detail: impl std::fmt::Display) {
    println!("[{state}] {label:<26} {detail}");
}

pub async fn run(cfg: &Config) -> Result<()> {
    println!("tailtoss doctor\n");

    // --- Tailscale -----------------------------------------------------------
    let ts = match Tailscale::discover(cfg) {
        Ok(ts) => {
            line(OK, "tailscale binary", ts.bin().display());
            Some(ts)
        }
        Err(e) => {
            line(BAD, "tailscale binary", e);
            None
        }
    };

    if let Some(ts) = &ts {
        match ts.health().await {
            Health::Ok => line(OK, "tailscale daemon", "running and logged in"),
            Health::NotRunning(s) => line(
                BAD,
                "tailscale daemon",
                format!("BackendState={s}; try `tailscale up`"),
            ),
            Health::DaemonUnreachable(e) => {
                line(BAD, "tailscale daemon", format!("unreachable: {e}"))
            }
            Health::NotInstalled => line(BAD, "tailscale daemon", "not installed"),
        }

        match ts.devices().await {
            Ok(devices) => {
                let online = devices.iter().filter(|d| d.online).count();
                let state = if online > 0 { OK } else { WARN };
                line(
                    state,
                    "peers",
                    format!("{} total, {online} online", devices.len()),
                );
                if online == 0 {
                    println!("       No peer is online, so nothing can be sent right now.");
                    println!(
                        "       Taildrop has no store-and-forward: the other device must be up."
                    );
                }
                let default = cfg.default_device();
                match default {
                    Some(d) if devices.iter().any(|x| x.matches(d)) => {
                        line(OK, "default device", d)
                    }
                    Some(d) => line(BAD, "default device", format!("{d} is not on this tailnet")),
                    None if online == 1 => line(
                        OK,
                        "default device",
                        "unset (one peer online, will be used)",
                    ),
                    None => line(WARN, "default device", "unset (you will be prompted)"),
                }
            }
            Err(e) => line(BAD, "peers", e),
        }
    }

    // --- Receiving -----------------------------------------------------------
    let dir = cfg.receive_dir();
    if dir.is_dir() {
        line(OK, "receive directory", dir.display());
    } else {
        line(
            WARN,
            "receive directory",
            format!("{} does not exist yet", dir.display()),
        );
    }
    line(
        unit_state("tailtoss-recv.service"),
        "receiver service",
        "tailtoss-recv.service",
    );
    // What matters is whether the tray/clipboard daemon is actually up; how it gets
    // started (systemd unit or autostart entry) is only context.
    let running = daemon_running();
    let via_unit = unit_state("tailtoss-daemon.service") == OK;
    let autostart =
        paths::expand_tilde("~/.config/autostart/com.github.oliver.tailtoss.daemon.desktop");
    let start_mode = if via_unit {
        "starts via tailtoss-daemon.service"
    } else if autostart.is_file() {
        "starts at login via the autostart entry"
    } else {
        "not set to start automatically"
    };
    line(
        if running { OK } else { WARN },
        "tray/clipboard daemon",
        if running {
            format!("running; {start_mode}")
        } else {
            format!("not running; {start_mode}")
        },
    );

    // --- Desktop integration -------------------------------------------------
    match Notifier::connect().await {
        Ok(n) => match n.capabilities().await {
            Ok(caps) => {
                let actions = caps.iter().any(|c| c == "actions");
                line(
                    if actions { OK } else { WARN },
                    "notifications",
                    if actions {
                        "actions supported".to_string()
                    } else {
                        format!("no action buttons: {caps:?}")
                    },
                );
            }
            Err(e) => line(WARN, "notifications", e),
        },
        Err(e) => line(BAD, "notifications", e),
    }

    line(
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            OK
        } else {
            BAD
        },
        "wayland session",
        std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "WAYLAND_DISPLAY unset".into()),
    );

    let clip = Clipboard::new(&cfg.clipboard);
    match clip.list_types().await {
        Ok(types) if types.is_empty() => line(WARN, "clipboard", "readable, currently empty"),
        Ok(types) => line(
            OK,
            "clipboard",
            format!("{} type(s), e.g. {}", types.len(), types[0]),
        ),
        Err(e) => line(WARN, "clipboard", e),
    }

    line(
        sni_state(),
        "tray (StatusNotifier)",
        "org.kde.StatusNotifierWatcher",
    );

    for bin in ["wl-paste", "wl-copy", "xdg-open"] {
        match proc::which(bin) {
            Some(p) => line(OK, bin, p.display()),
            None => line(WARN, bin, "not found in PATH"),
        }
    }

    // --- Config --------------------------------------------------------------
    let (_, err) = Config::load_checked();
    match err {
        None => line(OK, "config", Config::path().display()),
        Some(e) => line(BAD, "config", format!("{}: {e}", Config::path().display())),
    }

    Ok(())
}

/// Is a `tailtoss daemon` process up?
///
/// Scans /proc rather than shelling out to `pgrep -f`: matching the full command line
/// also matches any shell that merely mentions "tailtoss daemon", which reports a
/// daemon that is not there.
fn daemon_running() -> bool {
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == me {
            continue;
        }
        // comm is the executable name, so a shell shows up as "bash", not "tailtoss".
        let comm = std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        if comm.trim() != "tailtoss" {
            continue;
        }
        let cmdline = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        if cmdline.split(|b| *b == 0).any(|arg| arg == b"daemon") {
            return true;
        }
    }
    false
}

fn unit_state(unit: &str) -> &'static str {
    let out = std::process::Command::new("systemctl")
        .args(["--user", "is-active", unit])
        .output();
    match out {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout);
            match s.trim() {
                "active" => OK,
                _ => WARN,
            }
        }
        Err(_) => WARN,
    }
}

/// Is anything hosting the StatusNotifier spec? If not, the tray silently will not appear.
fn sni_state() -> &'static str {
    let out = std::process::Command::new("busctl")
        .args(["--user", "list", "--no-pager"])
        .output();
    match out {
        Ok(o) if String::from_utf8_lossy(&o.stdout).contains("org.kde.StatusNotifierWatcher") => OK,
        Ok(_) => WARN,
        Err(_) => WARN,
    }
}

pub async fn clip_debug(cfg: &Config, image: bool) -> Result<()> {
    let clip = Clipboard::new(&cfg.clipboard);
    let types = clip.list_types().await?;
    println!("clipboard offers {} type(s):", types.len());
    for t in &types {
        println!("  {t}");
    }
    if image {
        let png = clip.read_image().await?;
        println!("\nimage: {} bytes of PNG", png.len());
    } else {
        let text = clip.read_text().await?;
        let preview: String = text.chars().take(200).collect();
        println!("\ntext ({} chars): {preview}", text.chars().count());
    }
    Ok(())
}
