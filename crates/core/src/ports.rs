//! Port mappings and the host addresses they live on.
//!
//! Two vocabularies meet here: sbxw's (sandbox port, host port, optional
//! `/etc/hosts` alias, `ip_per_app`: one loopback address per app) and sbx's
//! (publish spec `[[HOST_IP:]HOST_PORT:]SANDBOX_PORT[/PROTO]`, rows of `sbx ports`).

use crate::hosts::HostAlias;
use serde::{Deserialize, Serialize};

/// One mapping sbxw wants published: from `sbxw.toml`'s `[[ports]]`, or added
/// from the web UI's create dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WantedPort {
    pub host_port: u16,
    pub sandbox_port: u16,
    /// Hostname for `/etc/hosts`; empty for none.
    #[serde(default)]
    pub alias: String,
}

/// One mapping as `sbx ports <name>` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PortMapping {
    pub sandbox_port: u16,
    pub proto: String,
    pub host_ip: String,
    pub host_port: u16,
    /// Bound on the host now. sbx 0.55 also lists the mappings a stopped
    /// sandbox keeps, marked inactive: they bind again at its next start,
    /// but serve nothing meanwhile. Every row before 0.55 reads as active.
    pub active: bool,
}

impl PortMapping {
    /// Unpublish spec for exactly this binding. The host IP keeps one alias
    /// (127.0.0.2) from removing another on the same port pair.
    pub fn spec(&self) -> String {
        format!("{}:{}:{}", self.host_ip, self.host_port, self.sandbox_port)
    }
}

/// Host IP an app binds to: a distinct loopback per app (`ip_per_app`, from
/// 127.0.0.2 in declaration order), else 127.0.0.1.
pub fn host_ip_for(ip_per_app: bool, index: usize) -> String {
    if ip_per_app {
        format!("127.0.0.{}", 2 + index)
    } else {
        "127.0.0.1".into()
    }
}

/// `sbx create -p` spec per mapping, always `IP:HOST:SANDBOX` on loopback.
/// Order matters: it decides each app's
/// loopback IP in `ip_per_app` mode, so callers must keep it.
pub fn publish_specs(ports: &[WantedPort], ip_per_app: bool) -> Vec<String> {
    ports
        .iter()
        .enumerate()
        // Always with a host IP: a bare `HOST:SANDBOX` binds every interface,
        // putting a sandbox's dev server on the LAN.
        .map(|(i, p)| format!("{}:{}:{}", host_ip_for(ip_per_app, i), p.host_port, p.sandbox_port))
        .collect()
}

/// `/etc/hosts` entries for the mappings that name a hostname.
pub fn host_aliases(ports: &[WantedPort], ip_per_app: bool) -> Vec<HostAlias> {
    ports
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.alias.is_empty())
        .map(|(i, p)| HostAlias {
            hostname: p.alias.clone(),
            ip: host_ip_for(ip_per_app, i),
        })
        .collect()
}

/// Port half of an address ("127.0.0.1:7681" → "7681"). `rsplit` so an IPv6
/// literal yields the port, not the first hextet.
pub fn port_of(addr: &str) -> &str {
    addr.rsplit(':').next().unwrap_or("")
}

/// Host half of an address, brackets off (`[::1]:7681` → `::1`).
pub fn ip_of(addr: &str) -> &str {
    match addr.rsplit_once(':') {
        Some((host, _)) => host.trim_start_matches('[').trim_end_matches(']'),
        None => addr,
    }
}

/// Loopback name of the web UI, earned only by a 127.0.0.0/8 address:
/// `sbxw.localhost` on a LAN IP would claim another machine.
pub const WEB_HOSTNAME: &str = "sbxw.localhost";

pub fn web_alias(web_addr: &str) -> Option<HostAlias> {
    let ip = ip_of(web_addr);
    // A strict dotted quad: this IP is written to /etc/hosts as root, so a
    // "127." prefix followed by anything (a newline, a second entry) is not one.
    (crate::hosts::is_ipv4_literal(ip) && ip.starts_with("127.")).then(|| HostAlias {
        hostname: WEB_HOSTNAME.into(),
        ip: ip.to_string(),
    })
}

/// Is this `sbx port ls` row bound now? sbx 0.55 lists a stopped sandbox's
/// kept mappings as inactive. Its JSON has not been seen here, so every
/// plausible marker is read (`active: false`, `inactive: true`, a `status` or
/// `state` of `inactive` or `stopped`); a row with none is active, as every
/// row was before 0.55.
fn row_active(v: &serde_json::Value) -> bool {
    if v.get("active").and_then(|x| x.as_bool()) == Some(false) || v.get("inactive").and_then(|x| x.as_bool()) == Some(true) {
        return false;
    }
    !["status", "state"]
        .iter()
        .filter_map(|k| v.get(*k).and_then(|x| x.as_str()))
        .any(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "inactive" | "stopped"))
}

/// `sbx ports N --format json` rows (`sbx port ls` since 0.54); `None` when
/// `raw` is not that. A bare array, or an object holding it under `ports`,
/// `mappings` or `items` (0.55's JSON is unverified). Drops the IPv6 mirror
/// sbx adds per IPv4 publish; keeps every distinct IPv4 binding, including
/// `ip_per_app` loopbacks, and inactive ones (see [`PortMapping::active`]).
pub fn parse_ports_json(raw: &str) -> Option<Vec<PortMapping>> {
    let rows = crate::table::json_rows(raw, &["ports", "mappings", "items"])?;
    let port = |v: &serde_json::Value, k: &str| {
        let x = v.get(k)?;
        x.as_u64().and_then(|n| u16::try_from(n).ok()).or_else(|| x.as_str()?.parse().ok())
    };
    let mut seen = std::collections::HashSet::new();
    Some(
        rows.iter()
            .filter_map(|v| {
                Some(PortMapping {
                    sandbox_port: port(v, "sandbox_port")?,
                    host_port: port(v, "host_port")?,
                    host_ip: v.get("host_ip").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or("0.0.0.0").to_string(),
                    proto: v.get("protocol").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or("tcp").to_string(),
                    active: row_active(v),
                })
            })
            .filter(|p| !p.host_ip.contains(':') && seen.insert((p.host_ip.clone(), p.host_port, p.sandbox_port, p.proto.clone())))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wp(host: u16, sbox: u16, alias: &str) -> WantedPort {
        WantedPort {
            host_port: host,
            sandbox_port: sbox,
            alias: alias.into(),
        }
    }

    #[test]
    fn specs_always_carry_a_loopback_ip() {
        let ports = [wp(4200, 4200, "myapp.local"), wp(8000, 8000, "")];
        assert_eq!(publish_specs(&ports, false), ["127.0.0.1:4200:4200", "127.0.0.1:8000:8000"]);
        assert_eq!(
            publish_specs(&ports, true),
            ["127.0.0.2:4200:4200", "127.0.0.3:8000:8000"]
        );
    }

    #[test]
    fn only_named_ports_get_an_alias_on_their_own_ip() {
        let ports = [wp(1, 1, ""), wp(2, 2, "b.local")];
        assert_eq!(
            host_aliases(&ports, true),
            [HostAlias {
                hostname: "b.local".into(),
                ip: "127.0.0.3".into()
            }]
        );
        assert_eq!(host_aliases(&ports, false)[0].ip, "127.0.0.1");
    }

    #[test]
    fn addresses_split_at_the_last_colon() {
        assert_eq!(port_of("127.0.0.1:7681"), "7681");
        assert_eq!(port_of("[::1]:7681"), "7681");
        assert_eq!(ip_of("[::1]:7681"), "::1");
        assert_eq!(ip_of("127.0.0.1:7681"), "127.0.0.1");
    }

    #[test]
    fn the_web_name_is_for_loopback_only() {
        assert!(web_alias("127.0.0.1:7681").is_some());
        assert!(web_alias("[::1]:7681").is_none());
        assert!(web_alias("192.168.1.2:7681").is_none());
    }

    #[test]
    fn a_web_addr_with_a_smuggled_line_earns_no_alias() {
        assert!(web_alias("127.0.0.1\n93.184.216.34 github.com:7681").is_none());
        assert!(web_alias("127.0.0.1 evil:7681").is_none());
        assert!(web_alias("127.evil:7681").is_none());
        assert_eq!(web_alias("127.0.0.5:7681").unwrap().ip, "127.0.0.5");
    }

    #[test]
    fn the_ports_json_uses_the_documented_fields() {
        let raw = r#"[{"host_ip":"127.0.0.2","host_port":4200,"sandbox_port":4200,"protocol":"tcp4"},
                     {"host_ip":"::1","host_port":4200,"sandbox_port":4200,"protocol":"tcp6"}]"#;
        let p = parse_ports_json(raw).unwrap();
        assert_eq!(p.len(), 1, "IPv6 bindings dropped");
        assert_eq!(p[0].spec(), "127.0.0.2:4200:4200");
        assert_eq!(parse_ports_json("[]").unwrap(), vec![]);
        assert!(parse_ports_json("HOST IP  HOST PORT  SANDBOX PORT\n").is_none());
        assert!(p[0].active, "a row with no marker is bound, as every row before sbx 0.55");
    }

    /// sbx 0.55 lists the mappings a stopped sandbox keeps, as inactive. Its
    /// JSON is unverified (no 0.55 output seen here): these rows are guesses
    /// at the marker, each read, and an object-wrapped list is read too.
    #[test]
    fn inactive_rows_of_sbx_0_55_are_kept_and_marked() {
        let raw = r#"[{"host_ip":"127.0.0.1","host_port":3000,"sandbox_port":3000,"protocol":"tcp4","status":"inactive"},
                     {"host_ip":"127.0.0.1","host_port":3001,"sandbox_port":3001,"protocol":"tcp4","active":false},
                     {"host_ip":"127.0.0.1","host_port":3002,"sandbox_port":3002,"protocol":"tcp4","state":"Stopped"},
                     {"host_ip":"127.0.0.1","host_port":3003,"sandbox_port":3003,"protocol":"tcp4","inactive":true},
                     {"host_ip":"127.0.0.1","host_port":3004,"sandbox_port":3004,"protocol":"tcp4","status":"active"}]"#;
        let p = parse_ports_json(raw).unwrap();
        assert_eq!(p.iter().map(|m| m.active).collect::<Vec<_>>(), [false, false, false, false, true]);
        let wrapped = format!(r#"{{"ports":{raw}}}"#);
        assert_eq!(parse_ports_json(&wrapped).unwrap(), p);
        assert!(parse_ports_json(r#"{"other":[]}"#).is_none());
    }
}
