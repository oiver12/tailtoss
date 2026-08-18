//! Deserialization of `tailscale status --json`.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// Parsed `tailscale status --json`.
#[allow(non_snake_case)]
#[derive(Debug, Clone)]
pub struct RawStatus {
    pub BackendState: String,
    pub Me: Option<RawPeer>,
    pub Peer: std::collections::HashMap<String, RawPeer>,
}

impl RawStatus {
    /// `Self` is a Rust keyword, so the field is renamed on the way in.
    pub fn parse(s: &str) -> serde_json::Result<Self> {
        #[allow(non_snake_case)]
        #[derive(Deserialize)]
        struct Helper {
            #[serde(default)]
            BackendState: String,
            #[serde(default, rename = "Self")]
            Me: Option<RawPeer>,
            #[serde(default)]
            Peer: std::collections::HashMap<String, RawPeer>,
        }
        let h: Helper = serde_json::from_str(s)?;
        Ok(RawStatus {
            BackendState: h.BackendState,
            Me: h.Me,
            Peer: h.Peer,
        })
    }
}

#[allow(non_snake_case)]
#[derive(Debug, Clone, Deserialize)]
pub struct RawPeer {
    #[serde(default)]
    pub ID: String,
    #[serde(default)]
    pub HostName: String,
    #[serde(default)]
    pub DNSName: String,
    #[serde(default)]
    pub OS: String,
    #[serde(default)]
    pub TailscaleIPs: Vec<IpAddr>,
    #[serde(default)]
    pub Online: bool,
    #[serde(default)]
    pub LastSeen: Option<String>,
}

/// A peer on the tailnet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub host_name: String,
    pub dns_name: String,
    /// MagicDNS name up to the first dot, e.g. `pop-os`.
    pub short_name: String,
    pub ips: Vec<IpAddr>,
    pub os: String,
    pub online: bool,
    pub last_seen: Option<String>,
    pub is_self: bool,
    /// Filled in by `targets()` when `send.verify_target` is on.
    #[serde(default)]
    pub taildrop_ok: Option<bool>,
}

impl Device {
    pub fn from_raw(p: &RawPeer, is_self: bool) -> Self {
        let dns_name = p.DNSName.trim_end_matches('.').to_string();
        let short_name = dns_name.split('.').next().unwrap_or(&dns_name).to_string();
        let short_name = if short_name.is_empty() {
            p.HostName.clone()
        } else {
            short_name
        };
        Self {
            id: p.ID.clone(),
            host_name: p.HostName.clone(),
            dns_name,
            short_name,
            ips: p.TailscaleIPs.clone(),
            os: p.OS.clone(),
            online: p.Online,
            last_seen: p.LastSeen.clone(),
            is_self,
            taildrop_ok: None,
        }
    }

    /// Best display name for the device.
    pub fn label(&self) -> &str {
        if !self.short_name.is_empty() {
            &self.short_name
        } else {
            &self.host_name
        }
    }

    /// The `<target>:` argument for `tailscale file cp`.
    ///
    /// An IPv4 address is preferred over the MagicDNS name: `file cp` resolves its
    /// target through DNS, and this machine's tailscale health check has reported
    /// unreachable DNS servers. The IP works regardless of MagicDNS state.
    pub fn target(&self) -> String {
        if let Some(v4) = self.ips.iter().find(|i| i.is_ipv4()) {
            return format!("{v4}:");
        }
        if let Some(ip) = self.ips.first() {
            return format!("{ip}:");
        }
        format!("{}:", self.dns_name)
    }

    /// Case-insensitive match against every name and address the device answers to.
    pub fn matches(&self, needle: &str) -> bool {
        let n = needle.trim().trim_end_matches(':').to_ascii_lowercase();
        if n.is_empty() {
            return false;
        }
        self.short_name.to_ascii_lowercase() == n
            || self.host_name.to_ascii_lowercase() == n
            || self.dns_name.to_ascii_lowercase() == n
            || self.id.to_ascii_lowercase() == n
            || self.ips.iter().any(|i| i.to_string() == n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../../../tests/fixtures/status-offline.json");

    #[test]
    fn parses_real_status() {
        let s = RawStatus::parse(SAMPLE).expect("parses");
        assert_eq!(s.BackendState, "Running");
        assert_eq!(s.Peer.len(), 2);
        let me = s.Me.expect("has Self");
        assert_eq!(me.DNSName, "pop-os-1.tailnet-demo.ts.net.");
    }

    #[test]
    fn device_prefers_ipv4_target() {
        let s = RawStatus::parse(SAMPLE).unwrap();
        let d = s
            .Peer
            .values()
            .map(|p| Device::from_raw(p, false))
            .find(|d| d.short_name == "pop-os")
            .unwrap();
        assert_eq!(d.target(), "100.85.51.107:");
        assert_eq!(d.dns_name, "pop-os.tailnet-demo.ts.net");
        assert!(!d.online);
    }

    #[test]
    fn matching_is_forgiving() {
        let s = RawStatus::parse(SAMPLE).unwrap();
        let d = s
            .Peer
            .values()
            .map(|p| Device::from_raw(p, false))
            .find(|d| d.short_name == "pop-os")
            .unwrap();
        for needle in [
            "pop-os",
            "POP-OS",
            "pop-os:",
            "pop-os.tailnet-demo.ts.net",
            "100.85.51.107",
        ] {
            assert!(d.matches(needle), "should match {needle}");
        }
        assert!(!d.matches("pop-os-1"));
        assert!(!d.matches(""));
    }
}
