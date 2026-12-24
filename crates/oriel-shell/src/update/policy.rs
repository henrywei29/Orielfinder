//! Pure URL validation and redirect policy for Release and Dev update endpoints.

use std::fmt;

pub const RELEASE_ALLOWED_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlPolicy {
    Release,
    DevLoopback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlError {
    Empty,
    InvalidChars,
    InvalidScheme,
    SchemeDowngrade,
    UserInfoNotAllowed,
    HostNotAllowed,
    PortNotAllowed,
    MissingPath,
    InvalidRedirect,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::Empty => "empty URL",
            Self::InvalidChars => "invalid characters in URL",
            Self::InvalidScheme => "disallowed URL scheme",
            Self::SchemeDowngrade => "HTTPS to HTTP redirect rejected",
            Self::UserInfoNotAllowed => "userinfo in URL is not allowed",
            Self::HostNotAllowed => "host is not in the update allowlist",
            Self::PortNotAllowed => "port is not allowed",
            Self::MissingPath => "URL path is required",
            Self::InvalidRedirect => "invalid redirect location",
        };
        f.write_str(msg)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

impl ParsedUrl {
    pub fn as_url_string(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        if self.https && self.port == 443 {
            format!("{scheme}://{}{}", self.host, self.path_and_query)
        } else {
            format!(
                "{scheme}://{}:{}{}",
                self.host, self.port, self.path_and_query
            )
        }
    }
}

impl UrlPolicy {
    pub fn validate_url(self, raw: &str) -> Result<ParsedUrl, UrlError> {
        if raw.is_empty() {
            return Err(UrlError::Empty);
        }
        if raw
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'#')
        {
            return Err(UrlError::InvalidChars);
        }
        let Some((scheme, rest)) = raw.split_once("://") else {
            return Err(UrlError::InvalidScheme);
        };
        let https = match self {
            Self::Release => {
                if !scheme.eq_ignore_ascii_case("https") {
                    return Err(UrlError::InvalidScheme);
                }
                true
            }
            Self::DevLoopback => {
                if !scheme.eq_ignore_ascii_case("http") {
                    return Err(UrlError::InvalidScheme);
                }
                false
            }
        };
        let Some(slash) = rest.find('/') else {
            return Err(UrlError::MissingPath);
        };
        let authority = &rest[..slash];
        let path_and_query = &rest[slash..];
        if authority.is_empty() || authority.contains('?') {
            return Err(UrlError::HostNotAllowed);
        }
        if authority.contains('@') {
            return Err(UrlError::UserInfoNotAllowed);
        }
        if authority.contains('[') || authority.contains(']') {
            return Err(UrlError::HostNotAllowed);
        }
        let (host_raw, port_raw) = match authority.split_once(':') {
            Some((h, p)) => {
                if p.contains(':') {
                    return Err(UrlError::PortNotAllowed);
                }
                (h, Some(p))
            }
            None => (authority, None),
        };
        let host = host_raw.to_ascii_lowercase();
        let port = match self {
            Self::Release => {
                if !RELEASE_ALLOWED_HOSTS.contains(&host.as_str()) {
                    return Err(UrlError::HostNotAllowed);
                }
                match port_raw {
                    None => 443,
                    Some(p) if parse_port(p) == Some(443) => 443,
                    Some(_) => return Err(UrlError::PortNotAllowed),
                }
            }
            Self::DevLoopback => {
                if host != "127.0.0.1" {
                    return Err(UrlError::HostNotAllowed);
                }
                match port_raw.and_then(parse_port) {
                    Some(p) => p,
                    None => return Err(UrlError::PortNotAllowed),
                }
            }
        };
        Ok(ParsedUrl {
            https,
            host,
            port,
            path_and_query: path_and_query.to_owned(),
        })
    }

    pub fn validate_redirect(
        self,
        current: &ParsedUrl,
        location: &str,
    ) -> Result<ParsedUrl, UrlError> {
        let loc = location.trim();
        if loc.is_empty() {
            return Err(UrlError::InvalidRedirect);
        }
        if loc
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'#')
        {
            return Err(UrlError::InvalidChars);
        }
        let resolved = if loc.starts_with("//") {
            let scheme = if current.https { "https:" } else { "http:" };
            format!("{scheme}{loc}")
        } else if loc.starts_with('/') {
            let scheme = if current.https { "https" } else { "http" };
            if current.https && current.port == 443 {
                format!("{scheme}://{}{loc}", current.host)
            } else {
                format!("{scheme}://{}:{}{loc}", current.host, current.port)
            }
        } else if let Some((scheme, _)) = loc.split_once("://") {
            if current.https && scheme.eq_ignore_ascii_case("http") {
                return Err(UrlError::SchemeDowngrade);
            }
            loc.to_owned()
        } else {
            return Err(UrlError::InvalidRedirect);
        };
        let parsed = self.validate_url(&resolved)?;
        if current.https && !parsed.https {
            return Err(UrlError::SchemeDowngrade);
        }
        Ok(parsed)
    }
}

fn parse_port(raw: &str) -> Option<u16> {
    if raw.is_empty() || raw.len() > 5 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u16>().ok().filter(|&p| p > 0)
}

pub fn resolve_manifest_url(
    is_release: bool,
    release_url: &str,
    dev_env_url: Option<&str>,
) -> Result<Option<ParsedUrl>, UrlError> {
    if is_release {
        UrlPolicy::Release.validate_url(release_url).map(Some)
    } else {
        match dev_env_url.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(None),
            Some(url) => UrlPolicy::DevLoopback.validate_url(url).map(Some),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_policy_accepts_exact_allowlisted_https_hosts() {
        for url in [
            "https://github.com/henrywei29/Orielfinder/releases/latest/download/update.json",
            "https://GITHUB.COM:443/owner/repo/releases/download/v2.0.1/setup.exe",
            "https://objects.githubusercontent.com/github-production-release-asset/foo?sig=1",
            "https://release-assets.githubusercontent.com/assets/setup.exe",
        ] {
            let parsed = UrlPolicy::Release.validate_url(url).expect(url);
            assert!(parsed.https);
            assert_eq!(parsed.port, 443);
        }
    }

    #[test]
    fn release_policy_rejects_http_subdomains_ports_userinfo_and_foreign_hosts() {
        for (url, expected) in [
            (
                "http://github.com/henrywei29/Orielfinder/releases/latest/download/update.json",
                UrlError::InvalidScheme,
            ),
            (
                "https://api.github.com/repos/henrywei29/Orielfinder/releases",
                UrlError::HostNotAllowed,
            ),
            (
                "https://evil.objects.githubusercontent.com/a.exe",
                UrlError::HostNotAllowed,
            ),
            (
                "https://github.com.evil.example/update.json",
                UrlError::HostNotAllowed,
            ),
            (
                "https://github.com:8443/update.json",
                UrlError::PortNotAllowed,
            ),
            (
                "https://user:pass@github.com/update.json",
                UrlError::UserInfoNotAllowed,
            ),
            (
                "https://user@github.com/update.json",
                UrlError::UserInfoNotAllowed,
            ),
            (
                "https://127.0.0.1:8080/update.json",
                UrlError::HostNotAllowed,
            ),
            ("https://github.com", UrlError::MissingPath),
            ("https://github.com/a#frag", UrlError::InvalidChars),
        ] {
            assert_eq!(
                UrlPolicy::Release.validate_url(url),
                Err(expected),
                "url={url}"
            );
        }
    }

    #[test]
    fn release_redirects_reject_downgrade_and_outside_allowlist() {
        let start = UrlPolicy::Release
            .validate_url(
                "https://github.com/henrywei29/Orielfinder/releases/latest/download/update.json",
            )
            .unwrap();
        let next = UrlPolicy::Release
            .validate_redirect(
                &start,
                "https://objects.githubusercontent.com/asset/123?token=abc",
            )
            .unwrap();
        assert_eq!(next.host, "objects.githubusercontent.com");

        let rel = UrlPolicy::Release
            .validate_redirect(
                &start,
                "/henrywei29/Orielfinder/releases/download/v2.0.1/update.json",
            )
            .unwrap();
        assert_eq!(rel.host, "github.com");

        assert_eq!(
            UrlPolicy::Release.validate_redirect(&start, "http://github.com/update.json"),
            Err(UrlError::SchemeDowngrade)
        );
        assert_eq!(
            UrlPolicy::Release.validate_redirect(&start, "https://evil.example/setup.exe"),
            Err(UrlError::HostNotAllowed)
        );
        assert_eq!(
            UrlPolicy::Release.validate_redirect(&start, "https://sub.github.com/setup.exe"),
            Err(UrlError::HostNotAllowed)
        );
    }

    #[test]
    fn dev_policy_only_accepts_loopback_http_with_explicit_port() {
        let ok = UrlPolicy::DevLoopback
            .validate_url("http://127.0.0.1:18080/update.json")
            .unwrap();
        assert!(!ok.https);
        assert_eq!(ok.host, "127.0.0.1");
        assert_eq!(ok.port, 18080);

        for bad in [
            "https://127.0.0.1:18080/update.json",
            "http://127.0.0.1/update.json",
            "http://127.0.0.1:0/update.json",
            "http://localhost:18080/update.json",
            "http://github.com:80/update.json",
            "http://user@127.0.0.1:18080/update.json",
            "http://127.0.0.1:18080",
        ] {
            assert!(UrlPolicy::DevLoopback.validate_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn resolve_manifest_url_ignores_env_in_release_and_requires_env_in_dev() {
        let rel = resolve_manifest_url(
            true,
            oriel_core::build_info::RELEASE_UPDATE_URL,
            Some("http://127.0.0.1:9999/evil.json"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(rel.host, "github.com");

        assert_eq!(
            resolve_manifest_url(false, oriel_core::build_info::RELEASE_UPDATE_URL, None),
            Ok(None)
        );
        assert_eq!(
            resolve_manifest_url(
                false,
                oriel_core::build_info::RELEASE_UPDATE_URL,
                Some("   ")
            ),
            Ok(None)
        );
        let dev = resolve_manifest_url(
            false,
            oriel_core::build_info::RELEASE_UPDATE_URL,
            Some("http://127.0.0.1:12345/update.json"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(dev.port, 12345);
    }
}
