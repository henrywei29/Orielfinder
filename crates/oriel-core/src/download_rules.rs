//! Shared with settings import so that even imported rules store only host names.
use serde_json::Value;
use std::{collections::HashSet, net::IpAddr, path::PathBuf};
use windows::Win32::Globalization::{IdnToAscii, IDN_USE_STD3_ASCII_RULES};

pub const WM_DOWNLOAD_RELOAD: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 124;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuleError {
    Empty,
    Wildcard,
    SingleLabel,
    InvalidHost,
    NoFolder,
    InvalidFolder,
    Duplicate,
}

pub fn normalize_host(input: &str) -> Result<String, RuleError> {
    use RuleError::*;
    let input = input.trim();
    if input.is_empty() {
        return Err(Empty);
    }
    let address = match input.split_once("://") {
        Some((scheme, address))
            if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") =>
        {
            address
        }
        Some(_) => return Err(InvalidHost),
        None => input,
    };
    let authority = address.split(['/', '?', '#']).next().ok_or(InvalidHost)?;
    if authority.contains('\\') || authority.chars().any(char::is_control) {
        return Err(InvalidHost);
    }
    let host_port = authority.rsplit('@').next().ok_or(InvalidHost)?;
    if host_port.contains('*') {
        return Err(Wildcard);
    }
    if let Ok(ip) = host_port.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }
    let host = match host_port
        .rsplit_once(':')
        .filter(|_| !host_port.ends_with(']'))
    {
        Some((host, port)) => {
            if !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err() {
                return Err(InvalidHost);
            }
            host
        }
        None => host_port,
    };
    if let Some(ip) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return ip
            .parse::<std::net::Ipv6Addr>()
            .map(|ip| ip.to_string())
            .map_err(|_| InvalidHost);
    }
    if host.is_empty() || host.len() > 1024 {
        return Err(InvalidHost);
    }
    let wide: Vec<_> = host.encode_utf16().collect();
    let mut ascii = [0; 256];
    // SAFETY: windows-rs passes both live slices with their exact lengths.
    let len = unsafe { IdnToAscii(IDN_USE_STD3_ASCII_RULES, &wide, Some(&mut ascii)) };
    if len <= 0 {
        return Err(InvalidHost);
    }
    let name = String::from_utf16(&ascii[..len as usize]).map_err(|_| InvalidHost)?;
    let name = name.to_ascii_lowercase();
    let mut name = name.strip_suffix('.').unwrap_or(&name);
    while let Some(rest) = name.strip_prefix("www.") {
        name = rest;
    }
    if !name.contains('.') {
        return Err(SingleLabel);
    }
    if name.len() > 253 || name.split('.').any(str::is_empty) {
        return Err(InvalidHost);
    }
    Ok(name.to_owned())
}

/// Whether `host` is `site` itself or one of its subdomains. Both are normalized.
pub fn covers(site: &str, host: &str) -> bool {
    let is_ip = |name: &str| name.parse::<IpAddr>().is_ok();
    let is_subdomain = || {
        host.strip_suffix(site)
            .is_some_and(|rest| rest.ends_with('.'))
            && !is_ip(host)
            && !is_ip(site)
    };
    host == site || is_subdomain()
}

/// Sites whose downloads stay with the browser. Only their names are kept.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ExcludedSites(Vec<String>);

impl ExcludedSites {
    pub fn from_value(value: &Value) -> Self {
        let parsed;
        let value = match value.as_str() {
            Some(text) => {
                parsed = serde_json::from_str(text).unwrap_or(Value::Null);
                &parsed
            }
            None => value,
        };
        let mut sites = Self::default();
        for site in value.as_array().into_iter().flatten() {
            if let Some(host) = site.as_str().and_then(|site| normalize_host(site).ok()) {
                sites.set(&host, true);
            }
        }
        sites
    }

    pub fn entries(&self) -> &[String] {
        &self.0
    }

    pub fn contains(&self, host: &str) -> bool {
        self.0.iter().any(|site| covers(site, host))
    }

    /// To take over a site again, every entry that covers it has to go.
    pub fn set(&mut self, host: &str, excluded: bool) {
        if !excluded {
            self.0.retain(|site| !covers(site, host));
        } else if !self.contains(host) {
            self.0.push(host.to_owned());
        }
    }

    pub fn to_json(&self) -> String {
        Value::from(self.0.clone()).to_string()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
    host: String,
    folders: Vec<PathBuf>,
    enabled: bool,
}

impl Rule {
    pub fn new(site: &str, folders: Vec<PathBuf>, enabled: bool) -> Result<Self, RuleError> {
        let host = normalize_host(site)?;
        if folders.is_empty() {
            return Err(RuleError::NoFolder);
        }
        let mut seen = HashSet::new();
        let mut unique = Vec::new();
        for folder in folders {
            let text = folder.to_str().ok_or(RuleError::InvalidFolder)?;
            if !folder.is_absolute() || text.contains('\0') {
                return Err(RuleError::InvalidFolder);
            }
            let key = text
                .trim_end_matches(['/', '\\'])
                .replace('/', "\\")
                .to_lowercase();
            if seen.insert(key) {
                unique.push(folder);
            }
        }
        Ok(Self {
            host,
            folders: unique,
            enabled,
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Rules(Vec<Rule>);

impl Rules {
    pub fn entries(&self) -> &[Rule] {
        &self.0
    }

    pub fn add(&mut self, rule: Rule) -> Result<(), RuleError> {
        if self.0.iter().any(|r| r.host == rule.host) {
            return Err(RuleError::Duplicate);
        }
        self.0.push(rule);
        Ok(())
    }

    pub(crate) fn toggle_site(&mut self, host: &str, master: bool) -> Option<()> {
        let rule = self.0.iter_mut().find(|rule| rule.host == host)?;
        // Every site switch is shown as off while the master switch is off, so clicking
        // one always turns that site on instead of flipping a stored `true` to `false`.
        rule.enabled = !master || !rule.enabled;
        Some(())
    }

    pub fn matching(&self, site: &str) -> Option<&Rule> {
        let host = normalize_host(site).ok()?;
        self.0
            .iter()
            .filter(|r| r.enabled && covers(&r.host, &host))
            .max_by_key(|r| r.host.len())
    }

    pub fn to_json(&self) -> String {
        Value::Array(
            self.0
                .iter()
                .map(|r| serde_json::json!([r.host, r.folders, r.enabled]))
                .collect(),
        )
        .to_string()
    }

    pub fn from_json(json: &str) -> Self {
        let Ok(Value::Array(rows)) = serde_json::from_str(json) else {
            return Self::default();
        };
        Self::from_rows(&rows)
    }

    pub(crate) fn from_value(value: &Value) -> Self {
        match value {
            Value::String(json) => Self::from_json(json),
            Value::Array(rows) => Self::from_rows(rows),
            _ => Self::default(),
        }
    }

    fn from_rows(rows: &[Value]) -> Self {
        let mut rules = Self::default();
        for row in rows {
            let Ok((site, folders, enabled)) =
                serde_json::from_value::<(String, Vec<PathBuf>, bool)>(row.clone())
            else {
                continue;
            };
            if let Ok(rule) = Rule::new(&site, folders, enabled) {
                // First valid occurrence wins, including when it is disabled.
                let _ = rules.add(rule);
            }
        }
        rules
    }
}

#[cfg(test)]
mod tests;
