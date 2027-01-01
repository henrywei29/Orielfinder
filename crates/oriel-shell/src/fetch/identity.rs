//! What the browser hands over with a download: cookies, User-Agent, the source page,
//! and sometimes the form submission. It lives in memory only. Nothing here can be
//! serialized, `Debug` prints no contents, and the memory is overwritten on release.
use super::{retry::http_date, Address, Error};
use std::{
    fmt,
    net::Ipv4Addr,
    sync::Mutex,
    time::{Duration, SystemTime},
};
use zeroize::{Zeroize, Zeroizing};

/// Servers refuse longer requests, so the browser keeps such a download.
pub(super) const MAX_REQUEST_HEADERS: usize = 32 * 1024;
/// Redirects may add cookies. A misbehaving site must not grow the list forever.
const MAX_COOKIES: usize = 300;

/// The fields that a browser reports for a stored cookie.
pub struct Cookie {
    pub name: Zeroizing<String>,
    pub value: Zeroizing<String>,
    pub domain: String,
    /// Only for `domain` itself, not for the hosts below it.
    pub host_only: bool,
    pub path: String,
    /// Only over HTTPS.
    pub secure: bool,
    pub expires: Option<SystemTime>,
}

/// The browser's side of one download. Never pass it on to another program.
pub struct Identity {
    agent: Option<String>,
    page: Option<Page>,
    cookies: Mutex<Vec<Cookie>>,
    form: Option<Box<Mutex<Option<FormSubmission>>>>,
}

/// The body can only leave the identity once, even if a caller retries.
pub struct FormSubmission {
    content_type: Zeroizing<String>,
    origin: Zeroizing<String>,
    pub(super) body: Zeroizing<Vec<u8>>,
}

impl FormSubmission {
    pub const MAX_BODY: usize = 2 * 1024 * 1024;

    pub fn new(
        content_type: Zeroizing<String>,
        origin: Zeroizing<String>,
        body: Zeroizing<Vec<u8>>,
    ) -> Result<Self, Error> {
        let media_type = content_type.split(';').next().unwrap_or_default().trim();
        if !media_type
            .split_once('/')
            .is_some_and(|(kind, subtype)| http_token(kind) && http_token(subtype))
            || media_type.eq_ignore_ascii_case("multipart/form-data")
            || !printable(&content_type)
            || !printable(&origin)
            || content_type.len() + origin.len() > MAX_REQUEST_HEADERS - 128
            || body.len() > Self::MAX_BODY
        {
            return Err(Error::InvalidResponse);
        }
        Ok(Self {
            content_type,
            origin,
            body,
        })
    }

    pub(super) fn add_headers(&self, headers: &mut String) {
        use fmt::Write;
        headers.push_str("Content-Type: ");
        headers.push_str(&self.content_type);
        headers.push_str("\r\n");
        if !self.origin.is_empty() {
            headers.push_str("Origin: ");
            headers.push_str(&self.origin);
            headers.push_str("\r\n");
        }
        let _ = write!(headers, "Content-Length: {}\r\n", self.body.len());
    }
}

fn http_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

struct Page(Address);

impl Drop for Page {
    fn drop(&mut self) {
        self.0.host.zeroize();
        self.0.target.zeroize();
    }
}

impl fmt::Debug for Cookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Cookie")
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity")
            .field("cookies", &self.cookies.lock().unwrap().len())
            .finish_non_exhaustive()
    }
}

/// A line break would start a header of its own, and WinHTTP garbles anything
/// outside ASCII.
fn printable(text: &str) -> bool {
    text.bytes().all(|b| (b' '..=b'~').contains(&b))
}

fn is_ip(host: &str) -> bool {
    host.starts_with('[') || host.parse::<Ipv4Addr>().is_ok()
}

fn is_below(host: &str, domain: &str) -> bool {
    !is_ip(host)
        && host
            .strip_suffix(domain)
            .is_some_and(|rest| rest.ends_with('.'))
}

fn path_of(address: &Address) -> &str {
    address.target.split('?').next().unwrap_or_default()
}

impl Cookie {
    fn is_valid(&self) -> bool {
        !self.name.is_empty()
            && !self.name.contains([';', '='])
            && !self.value.contains(';')
            && printable(&self.name)
            && printable(&self.value)
            && !self.domain.is_empty()
            && self.path.starts_with('/')
    }

    fn is_expired(&self, now: SystemTime) -> bool {
        self.expires.is_some_and(|at| at <= now)
    }

    fn belongs_to(&self, address: &Address) -> bool {
        let host =
            address.host == self.domain || !self.host_only && is_below(&address.host, &self.domain);
        let path = path_of(address)
            .strip_prefix(&self.path)
            .is_some_and(|rest| {
                rest.is_empty() || rest.starts_with('/') || self.path.ends_with('/')
            });
        host && path && (address.https || !self.secure)
    }

    fn is_same(&self, other: &Self) -> bool {
        self.name == other.name && self.domain == other.domain && self.path == other.path
    }

    /// Reads a `Set-Cookie` line. A site can only set cookies for itself or for the
    /// domain above it.
    fn parse(line: &str, from: &Address, now: SystemTime) -> Option<Self> {
        let mut parts = line.split(';');
        let (name, value) = parts.next()?.split_once('=')?;
        let path = path_of(from);
        let folder = path.rfind('/').filter(|end| *end > 0);
        let mut cookie = Self {
            name: Zeroizing::new(name.trim().to_owned()),
            value: Zeroizing::new(value.trim().to_owned()),
            domain: from.host.clone(),
            host_only: true,
            path: folder.map_or("/", |end| &path[..end]).to_owned(),
            secure: false,
            expires: None,
        };
        let mut max_age = None;
        for part in parts {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "domain" => {
                    let domain = value.trim_start_matches('.').to_ascii_lowercase();
                    if domain.is_empty() {
                        continue;
                    }
                    // Without a dot it would cover a whole top-level domain.
                    if is_below(&from.host, &domain) && domain.contains('.') {
                        cookie.domain = domain;
                    } else if domain != from.host {
                        return None;
                    }
                    cookie.host_only = is_ip(&from.host);
                }
                "path" if value.starts_with('/') => cookie.path = value.to_owned(),
                "secure" => cookie.secure = true,
                "max-age" => max_age = value.parse::<i64>().ok(),
                // Old servers write 09-Jun-2027 instead of 09 Jun 2027.
                "expires" => cookie.expires = http_date(&value.replace('-', " ")),
                _ => {}
            }
        }
        if let Some(seconds) = max_age {
            let left = Duration::from_secs(seconds.max(0).unsigned_abs());
            cookie.expires = now.checked_add(left);
        }
        (cookie.is_valid() && (from.https || !cookie.secure)).then_some(cookie)
    }
}

impl Identity {
    /// Unusable parts are left out. The site then answers as if they were missing.
    pub fn new(agent: &str, page: &str, cookies: Vec<Cookie>) -> Self {
        let cookies = cookies
            .into_iter()
            .filter_map(|mut cookie| {
                let domain = cookie.domain.trim_start_matches('.').to_ascii_lowercase();
                cookie.domain = domain;
                cookie.is_valid().then_some(cookie)
            })
            .collect();
        Self {
            agent: (!agent.is_empty() && printable(agent)).then(|| agent.to_owned()),
            page: page_address(page).map(Page),
            cookies: Mutex::new(cookies),
            form: None,
        }
    }

    pub fn with_form(mut self, form: FormSubmission) -> Self {
        self.form = Some(Box::new(Mutex::new(Some(form))));
        self
    }

    pub fn is_form(&self) -> bool {
        self.form.is_some()
    }

    pub(super) fn take_form(&self) -> Result<Option<FormSubmission>, Error> {
        self.form
            .as_ref()
            .map(|form| form.lock().unwrap().take().ok_or(Error::UseBrowser))
            .transpose()
    }

    pub(super) fn agent(&self) -> Option<&str> {
        self.agent.as_deref()
    }

    /// Appends what this address may see. `headers` already has its full capacity:
    /// growing it would leave a copy of the cookies behind.
    pub(super) fn add_headers(
        &self,
        address: &Address,
        now: SystemTime,
        headers: &mut Zeroizing<String>,
    ) -> Result<(), Error> {
        let referer = self.page.as_ref().and_then(|page| page.referer(address));
        let cookies = self.cookies.lock().unwrap();
        let mut chosen: Vec<_> = cookies
            .iter()
            .filter(|c| c.belongs_to(address) && !c.is_expired(now))
            .collect();
        chosen.sort_by_key(|c| std::cmp::Reverse(c.path.len()));

        let referer_length = referer
            .as_ref()
            .map_or(0, |r| r.len() + "Referer: \r\n".len());
        let cookie_length: usize = chosen
            .iter()
            .map(|c| c.name.len() + c.value.len() + "=; ".len())
            .sum();
        let length = headers.len() + referer_length + cookie_length + "Cookie: \r\n".len();
        if length > MAX_REQUEST_HEADERS {
            return Err(Error::UseBrowser);
        }

        if let Some(referer) = &referer {
            for part in ["Referer: ", referer.as_str(), "\r\n"] {
                headers.push_str(part);
            }
        }
        for (index, cookie) in chosen.iter().enumerate() {
            let before = if index == 0 { "Cookie: " } else { "; " };
            for part in [before, cookie.name.as_str(), "=", cookie.value.as_str()] {
                headers.push_str(part);
            }
        }
        if !chosen.is_empty() {
            headers.push_str("\r\n");
        }
        Ok(())
    }

    /// Keeps a cookie that a redirect set, for the rest of this download.
    pub(super) fn remember(&self, line: &str, from: &Address, now: SystemTime) {
        let Some(cookie) = Cookie::parse(line, from, now) else {
            return;
        };
        let mut cookies = self.cookies.lock().unwrap();
        if let Some(index) = cookies.iter().position(|c| c.is_same(&cookie)) {
            // An unencrypted answer may be forged.
            if cookies[index].secure && !from.https {
                return;
            }
            cookies.remove(index);
        }
        if !cookie.is_expired(now) && cookies.len() < MAX_COOKIES {
            cookies.push(cookie);
        }
    }
}

fn page_address(page: &str) -> Option<Address> {
    let (scheme, rest) = page.split_once("://")?;
    let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let host = authority.rsplit('@').next()?;
    let clean = Zeroizing::new(format!("{scheme}://{host}{path}"));
    Address::parse(&clean).ok()
}

impl Page {
    /// The browsers' own default: the whole address within one site, only the site's
    /// name elsewhere, and nothing at all from HTTPS to HTTP.
    fn referer(&self, address: &Address) -> Option<Zeroizing<String>> {
        let page = &self.0;
        if page.https && !address.https {
            return None;
        }
        let origin = page.origin();
        let path = if origin == address.origin() {
            page.target.as_str()
        } else {
            "/"
        };
        Some(Zeroizing::new(format!("{origin}{path}")))
    }
}

#[cfg(all(test, not(feature = "release")))]
mod tests;
