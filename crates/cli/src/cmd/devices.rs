//! `tailtoss devices` and `tailtoss set-default`.

use tailtoss_core::error::{Error, Result};
use tailtoss_core::tailscale::short_time;
use tailtoss_core::{Config, Tailscale};

pub async fn list(cfg: &Config, json: bool) -> Result<()> {
    let ts = Tailscale::discover(cfg)?;
    let devices = ts.devices().await?;

    if json {
        println!("{}", serde_json::to_string_pretty(&devices)?);
        return Ok(());
    }

    if devices.is_empty() {
        println!("No other devices on this tailnet.");
        return Ok(());
    }

    let default = cfg.default_device();
    let width = devices.iter().map(|d| d.label().len()).max().unwrap_or(0);
    for d in &devices {
        let mark = if default.is_some_and(|x| d.matches(x)) {
            "*"
        } else {
            " "
        };
        let state = if d.online {
            "online".to_string()
        } else {
            match &d.last_seen {
                Some(s) => format!("offline, last seen {}", short_time(s)),
                None => "offline".to_string(),
            }
        };
        println!(
            "{mark} {:width$}  {:<7} {:<28} {}",
            d.label(),
            d.os,
            d.ips.first().map(|i| i.to_string()).unwrap_or_default(),
            state,
            width = width
        );
    }
    if default.is_none() {
        println!("\nNo default device set. Use `tailtoss set-default <device>`.");
    }
    Ok(())
}

pub async fn set_default(cfg: &Config, device: &str) -> Result<()> {
    let ts = Tailscale::discover(cfg)?;
    let devices = ts.devices().await?;
    let dev = devices
        .iter()
        .find(|d| d.matches(device))
        .ok_or_else(|| Error::UnknownDevice(device.to_string()))?;

    // Store the stable MagicDNS short name rather than whatever spelling was typed.
    let path = Config::set_default_device(dev.label())?;
    println!("Default device is now {} ({})", dev.label(), path.display());
    Ok(())
}
