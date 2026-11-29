use std::collections::{HashMap, HashSet};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
    pub in_use: bool,
    pub is_saved: bool,
}

impl WifiNetwork {
    pub fn is_secured(&self) -> bool {
        let s = self.security.trim();
        !s.is_empty() && s != "--"
    }

    pub fn signal_icon(&self) -> &'static str {
        match self.signal {
            75..=100 => "󰤨",
            50..=74 => "󰤥",
            25..=49 => "󰤢",
            1..=24 => "󰤟",
            _ => "󰤯",
        }
    }
}

#[derive(Debug, Clone)]
pub struct WifiSnapshot {
    pub enabled: bool,
    pub networks: Vec<WifiNetwork>,
}

/// Split an `nmcli -t` line by unescaped `:`, unescaping `\:` and `\\`.
pub fn split_nmcli_terse(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if next == ':' || next == '\\' {
                    cur.push(chars.next().unwrap());
                    continue;
                }
            }
            cur.push(c);
        } else if c == ':' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

fn parse_saved_wifi_names(stdout: &str) -> HashSet<String> {
    let mut saved = HashSet::new();
    for line in stdout.lines() {
        let parts = split_nmcli_terse(line);
        if parts.len() >= 2 && parts[1] == "802-11-wireless" && !parts[0].is_empty() {
            saved.insert(parts[0].clone());
        }
    }
    saved
}

fn parse_wifi_list(stdout: &str, saved: &HashSet<String>) -> Vec<WifiNetwork> {
    let mut by_ssid: HashMap<String, WifiNetwork> = HashMap::new();

    for line in stdout.lines() {
        let parts = split_nmcli_terse(line);
        if parts.len() < 4 {
            continue;
        }
        let in_use = parts[0].trim() == "*";
        let ssid = parts[1].trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let signal: u8 = parts[2].trim().parse().unwrap_or(0);
        let security = parts[3].trim().to_string();
        let is_saved = saved.contains(&ssid);

        by_ssid
            .entry(ssid.clone())
            .and_modify(|existing| {
                existing.in_use |= in_use;
                if signal > existing.signal {
                    existing.signal = signal;
                }
                if !existing.is_secured() && !security.is_empty() && security != "--" {
                    existing.security = security.clone();
                }
            })
            .or_insert(WifiNetwork {
                ssid,
                signal,
                security,
                in_use,
                is_saved,
            });
    }

    let mut list: Vec<WifiNetwork> = by_ssid.into_values().collect();
    list.sort_by(|a, b| {
        b.in_use
            .cmp(&a.in_use)
            .then_with(|| b.is_saved.cmp(&a.is_saved))
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    list
}

fn format_cmd_error(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        stderr
            .lines()
            .next()
            .unwrap_or(&stderr)
            .trim_start_matches("Error: ")
            .to_string()
    } else {
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !stdout.is_empty() {
            stdout
        } else {
            format!("nmcli exited with status {:?}", output.status.code())
        }
    }
}

pub fn list_wifi_networks(rescan: bool) -> Result<WifiSnapshot, String> {
    let radio_out = Command::new("nmcli")
        .args(["radio", "wifi"])
        .output()
        .map_err(|e| format!("Could not run nmcli. {e}"))?;
    if !radio_out.status.success() {
        return Err(format_cmd_error(&radio_out));
    }
    let enabled = String::from_utf8_lossy(&radio_out.stdout)
        .trim()
        .eq_ignore_ascii_case("enabled");

    if !enabled {
        return Ok(WifiSnapshot {
            enabled: false,
            networks: Vec::new(),
        });
    }

    let saved = Command::new("nmcli")
        .args(["-t", "-f", "NAME,TYPE", "connection", "show"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_saved_wifi_names(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let rescan_arg = if rescan { "yes" } else { "no" };
    let list_out = Command::new("nmcli")
        .args([
            "-t",
            "-f",
            "IN-USE,SSID,SIGNAL,SECURITY",
            "device",
            "wifi",
            "list",
            "--rescan",
            rescan_arg,
        ])
        .output()
        .map_err(|e| format!("Could not scan for Wi-Fi. {e}"))?;

    if !list_out.status.success() {
        return Err(format_cmd_error(&list_out));
    }

    let stdout = String::from_utf8_lossy(&list_out.stdout);
    let networks = parse_wifi_list(&stdout, &saved);

    Ok(WifiSnapshot { enabled, networks })
}

pub fn set_wifi_enabled(enabled: bool) -> Result<(), String> {
    let state = if enabled { "on" } else { "off" };
    let out = Command::new("nmcli")
        .args(["radio", "wifi", state])
        .output()
        .map_err(|e| format!("Could not toggle Wi-Fi. {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format_cmd_error(&out))
    }
}

pub fn connect_wifi(ssid: &str, password: Option<&str>, is_saved: bool) -> Result<(), String> {
    if let Some(pwd) = password {
        let out = Command::new("nmcli")
            .args(["device", "wifi", "connect", ssid, "password", pwd])
            .output()
            .map_err(|e| format!("Could not connect to Wi-Fi. {e}"))?;
        return if out.status.success() {
            Ok(())
        } else {
            Err(format_cmd_error(&out))
        };
    }

    if is_saved {
        let out = Command::new("nmcli")
            .args(["connection", "up", "id", ssid])
            .output()
            .map_err(|e| format!("Could not activate saved connection. {e}"))?;
        if out.status.success() {
            return Ok(());
        }
    }

    let out = Command::new("nmcli")
        .args(["device", "wifi", "connect", ssid])
        .output()
        .map_err(|e| format!("Could not connect to Wi-Fi. {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format_cmd_error(&out))
    }
}

pub fn disconnect_wifi(ssid: &str) -> Result<(), String> {
    let out = Command::new("nmcli")
        .args(["connection", "down", "id", ssid])
        .output()
        .map_err(|e| format!("Could not disconnect from Wi-Fi. {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format_cmd_error(&out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_escaped_colons_in_terse_output() {
        let line = r"*:My\:Home\:WiFi:82:WPA2";
        let fields = split_nmcli_terse(line);
        assert_eq!(fields, vec!["*", "My:Home:WiFi", "82", "WPA2"]);
    }

    #[test]
    fn parses_dedupes_and_sorts_wifi_list() {
        let saved: HashSet<String> = ["Office5G".to_string(), "HomeNet".to_string()]
            .into_iter()
            .collect();
        let raw = "\
:CafeFree:90:--
:Office5G:45:WPA2
*:HomeNet:60:WPA2
:HomeNet:78:WPA2
::99:WPA2
:Guest:50:WPA2
";
        let list = parse_wifi_list(raw, &saved);
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].ssid, "HomeNet");
        assert!(list[0].in_use);
        assert_eq!(list[0].signal, 78);

        assert_eq!(list[1].ssid, "Office5G");
        assert!(list[1].is_saved);

        assert_eq!(list[2].ssid, "CafeFree");
        assert!(!list[2].is_secured());

        assert_eq!(list[3].ssid, "Guest");
        assert!(list[3].is_secured());
    }
}
