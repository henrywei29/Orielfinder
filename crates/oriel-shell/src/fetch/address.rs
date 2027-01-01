use super::Error;
use std::fmt::{self, Write};
use windows::Win32::Globalization::{IdnToAscii, IDN_USE_STD3_ASCII_RULES};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Address {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub target: String,
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.host)
    }
}

impl Address {
    pub fn parse(value: &str) -> Result<Self, Error> {
        let value = value.trim();
        if value.chars().any(|c| c.is_control() || c == '\\') {
            return Err(Error::InvalidAddress);
        }
        let (scheme, rest) = value.split_once("://").ok_or(Error::InvalidAddress)?;
        let https = scheme.eq_ignore_ascii_case("https");
        if !https && !scheme.eq_ignore_ascii_case("http") {
            return Err(Error::InvalidAddress);
        }
        let rest = rest.split('#').next().unwrap_or_default();
        let (authority, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        let (host, suffix) = if authority.starts_with('[') {
            let end = authority.find(']').ok_or(Error::InvalidAddress)?;
            authority[1..end]
                .parse::<std::net::Ipv6Addr>()
                .map_err(|_| Error::InvalidAddress)?;
            let (host, suffix) = authority.split_at(end + 1);
            (host.to_ascii_lowercase(), suffix)
        } else {
            let (host, suffix) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
            (ascii_host(host)?, suffix)
        };
        let port = if suffix.is_empty() {
            if https {
                443
            } else {
                80
            }
        } else {
            suffix
                .strip_prefix(':')
                .and_then(|p| p.parse().ok())
                .filter(|p| *p != 0)
                .ok_or(Error::InvalidAddress)?
        };
        let mut target = String::with_capacity(path.len());
        if !path.starts_with('/') {
            target.push('/');
        }
        // Preserve existing escapes and signed query delimiters verbatim.
        for byte in path.bytes() {
            if byte.is_ascii_graphic() {
                target.push(char::from(byte));
            } else {
                let _ = write!(target, "%{byte:02X}");
            }
        }
        Ok(Self {
            https,
            host,
            port,
            target,
        })
    }

    pub fn same_path(&self, other: &Self) -> bool {
        self.https == other.https
            && self.host == other.host
            && self.port == other.port
            && self.target.split('?').next() == other.target.split('?').next()
    }

    pub fn scheme(&self) -> &'static str {
        if self.https {
            "https"
        } else {
            "http"
        }
    }

    pub fn origin(&self) -> String {
        let usual = if self.https { 443 } else { 80 };
        let port = if self.port == usual {
            String::new()
        } else {
            format!(":{}", self.port)
        };
        format!("{}://{}{port}", self.scheme(), self.host)
    }

    pub fn redirect(&self, location: &str) -> Result<Self, Error> {
        if location.is_empty() || location.contains(['\r', '\n', '\0', '\\']) {
            return Err(Error::InvalidAddress);
        }
        let next = if location.starts_with("//") {
            Self::parse(&format!("{}:{location}", self.scheme()))?
        } else if location
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|s| s.contains(':'))
        {
            Self::parse(location)?
        } else {
            let target = self.relative_target(location);
            Self::parse(&format!("{}{target}", self.origin()))?
        };
        if self.https && !next.https {
            return Err(Error::InvalidAddress);
        }
        Ok(next)
    }

    /// RFC 3986, section 5.2. Windows has a class for this, but it crashes the process when
    /// used again after the last COM apartment ended, because Windows has unloaded it.
    fn relative_target(&self, reference: &str) -> String {
        let reference = reference.split('#').next().unwrap_or_default();
        if reference.is_empty() {
            return self.target.clone();
        }
        let base = self.target.split('?').next().unwrap_or_default();
        let (path, query) = reference.split_at(reference.find('?').unwrap_or(reference.len()));
        if path.is_empty() {
            return format!("{base}{query}");
        }
        let path = if path.starts_with('/') {
            without_dot_segments(path)
        } else {
            let folder = &base[..base.rfind('/').map_or(0, |slash| slash + 1)];
            without_dot_segments(&format!("{folder}{path}"))
        };
        format!("{path}{query}")
    }
}

fn without_dot_segments(path: &str) -> String {
    let mut kept = Vec::new();
    for segment in path.split('/').skip(1) {
        match segment {
            "." => {}
            ".." => {
                kept.pop();
            }
            _ => kept.push(segment),
        }
    }
    // "/a/.." names a folder, so its closing slash stays.
    if path.ends_with("/.") || path.ends_with("/..") {
        kept.push("");
    }
    format!("/{}", kept.join("/"))
}

fn ascii_host(host: &str) -> Result<String, Error> {
    let ascii = if host.is_ascii() {
        host.to_owned()
    } else {
        let wide: Vec<_> = host.encode_utf16().collect();
        let mut out = [0; 256];
        // SAFETY: both slices live for the call and carry their own lengths.
        let len = unsafe { IdnToAscii(IDN_USE_STD3_ASCII_RULES, &wide, Some(&mut out)) };
        if len <= 0 {
            return Err(Error::InvalidAddress);
        }
        String::from_utf16(&out[..len as usize]).map_err(|_| Error::InvalidAddress)?
    };
    if ascii.is_empty()
        || !ascii
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return Err(Error::InvalidAddress);
    }
    Ok(ascii.to_ascii_lowercase())
}
