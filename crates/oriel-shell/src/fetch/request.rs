use super::{identity::MAX_REQUEST_HEADERS, suggested_name, Address, Error, Identity, Resume};
use crate::http::{self, CancelToken, Proxy, RequestData, Response, Session};
use std::{ops::Range, time::SystemTime};
use windows::Win32::{
    Globalization::{MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS},
    Networking::WinHttp::*,
};
use zeroize::Zeroizing;

impl From<http::Error> for Error {
    fn from(error: http::Error) -> Self {
        match error {
            http::Error::Cancelled => Self::Cancelled,
            http::Error::Transient(_) => Self::Transient,
            http::Error::Network(_) => Self::Network,
            http::Error::TooLarge => Self::InvalidResponse,
        }
    }
}

pub(super) struct DownloadResponse<'a> {
    pub response: Response<'a>,
    pub address: Address,
    single: bool,
    form: bool,
    _session: Session,
}

// Preserve raw UTF-8 before Windows can interpret it as the local code page.
fn text_header(response: &Response<'_>, field: u32) -> Result<Option<String>, Error> {
    let Some(bytes) = response.wire_header(field)? else {
        return Ok(None);
    };
    let bytes = match String::from_utf8(bytes) {
        Ok(value) => return Ok(Some(value)),
        Err(error) => error.into_bytes(),
    };
    let mut wide = vec![0; bytes.len()];
    // SAFETY: both slices are live and sized explicitly, without a terminator.
    let len = unsafe { MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, &bytes, Some(&mut wide)) };
    if len == 0 {
        return Err(Error::InvalidResponse);
    }
    Ok(Some(String::from_utf16_lossy(&wide[..len as usize])))
}

pub(super) fn proxy_for(host: &str, testing: bool) -> Proxy {
    // Loopback requests must stay on this machine, even under a system proxy.
    if testing || host == "127.0.0.1" {
        Proxy::Direct
    } else {
        Proxy::System
    }
}

pub(super) fn open<'a>(
    start: &Address,
    range: Option<(&Range<u64>, &Resume)>,
    identity: Option<&Identity>,
    cancel: &'a CancelToken,
) -> Result<DownloadResponse<'a>, Error> {
    let proxy = proxy_for(&start.host, cfg!(test));
    let agent = identity.and_then(Identity::agent).unwrap_or("OrielFolder");
    let session = Session::open(agent, proxy, [10_000, 10_000, 30_000, 30_000])?;
    let resource = range.and_then(|(_, info)| info.resource.as_ref());
    let mut address = resource.unwrap_or(start).clone();
    let mut refreshing = range.is_some() && resource.is_none();
    let mut form = identity.map(Identity::take_form).transpose()?.flatten();
    let submitting = form.is_some();
    let mut single = submitting;
    if single && range.is_some() {
        return Err(Error::RestartRequired);
    }
    let mut hops = 0;
    loop {
        let mut headers = Zeroizing::new(String::with_capacity(MAX_REQUEST_HEADERS));
        headers.push_str("Accept-Encoding: identity\r\n");
        if let Some((bytes, info)) = range {
            headers.push_str(&format!(
                "Range: bytes={}-{}\r\n",
                bytes.start,
                bytes.end - 1
            ));
            // Only disclose the validator to the known endpoint. During renewal
            // the redirect chain is untrusted, even on the same host.
            if !refreshing {
                let tag = info.tag.as_deref().ok_or(Error::RestartRequired)?;
                headers.push_str(&format!("If-Range: {tag}\r\n"));
            }
        } else if !single {
            headers.push_str("Range: bytes=0-\r\n");
        }
        if let Some(form) = &form {
            form.add_headers(&mut headers);
        }
        if let Some(identity) = identity {
            // Every hop picks again, so a site only ever sees its own cookies.
            identity.add_headers(&address, SystemTime::now(), &mut headers)?;
        }
        let mut fields = Zeroizing::new(Vec::with_capacity(headers.len()));
        fields.extend(headers.encode_utf16());
        let response = session.request(
            &address.host,
            address.port,
            &address.target,
            address.https,
            cancel,
            RequestData {
                headers: Some(&fields),
                body: form.as_ref().map(|form| form.body.as_slice()),
            },
        )?;
        let redirect = matches!(response.status, 301 | 302 | 303 | 307 | 308);
        if let Some(identity) = identity.filter(|_| redirect) {
            for line in response.wire_headers(WINHTTP_QUERY_SET_COOKIE)? {
                let line = Zeroizing::new(line);
                if let Ok(line) = std::str::from_utf8(&line) {
                    identity.remember(line, &address, SystemTime::now());
                }
            }
        }
        if resource.is_some() {
            let expired = matches!(response.status, 401 | 403 | 404 | 410);
            if !refreshing && (expired || redirect) {
                refreshing = true;
                address = start.clone();
                continue;
            }
        } else if range.is_none() && response.status == 416 && !single {
            single = true;
            continue;
        }
        if !redirect {
            return Ok(DownloadResponse {
                response,
                address,
                single,
                form: submitting,
                _session: session,
            });
        }
        if hops == 10 {
            return Err(Error::RedirectLimit);
        }
        hops += 1;
        let location =
            text_header(&response, WINHTTP_QUERY_LOCATION)?.ok_or(Error::InvalidAddress)?;
        address = address.redirect(&location)?;
        if matches!(response.status, 301..=303) {
            form = None;
        }
    }
}

impl DownloadResponse<'_> {
    pub fn validate(&self, html: bool, resuming: bool) -> Result<(), Error> {
        let response = &self.response;
        if resuming && response.status == 416 {
            return Err(Error::Changed);
        }
        if !matches!(response.status, 200 | 206) {
            return Err(Error::Http(response.status));
        }
        if !html
            && response
                .header(WINHTTP_QUERY_CONTENT_TYPE)?
                .is_some_and(|value| {
                    let kind = header_kind(&value);
                    kind.eq_ignore_ascii_case("text/html")
                        || kind.eq_ignore_ascii_case("application/xhtml+xml")
                })
        {
            let html_attachment = self.form
                && response
                    .header(WINHTTP_QUERY_CONTENT_DISPOSITION)?
                    .is_some_and(|value| header_kind(&value).eq_ignore_ascii_case("attachment"));
            if !html_attachment {
                return Err(Error::UseBrowser);
            }
        }
        if resuming && response.status == 200 {
            return Err(Error::Changed);
        }
        if response.content_length.is_none()
            && response.header(WINHTTP_QUERY_CONTENT_LENGTH)?.is_some()
        {
            return Err(Error::InvalidResponse);
        }
        Ok(())
    }

    pub fn initial(&self, source: &Address) -> Result<Resume, Error> {
        let response = &self.response;
        let partial = response.status == 206 && !self.single;
        let (total, end) = if response.status == 206 {
            let (range, total) = self.interval()?;
            if range.start != 0 || total.is_some_and(|n| n != range.end) {
                return Err(Error::InvalidResponse);
            }
            (total, Some(range.end))
        } else {
            (response.content_length, response.content_length)
        };
        let tag = response
            .header(WINHTTP_QUERY_ETAG)?
            .filter(|v| strong_tag(v));
        let disposition = text_header(response, WINHTTP_QUERY_CONTENT_DISPOSITION)?;
        let name = suggested_name(disposition.as_deref(), &self.address.target);
        let encoding = self.encoding()?;
        if let Some(value) = &encoding {
            let lower = name.to_ascii_lowercase();
            if !matches!(value.as_str(), "gzip" | "x-gzip")
                || !(lower.ends_with(".gz") || lower.ends_with(".tgz"))
            {
                return Err(Error::UseBrowser);
            }
        }
        Ok(Resume {
            total,
            end,
            partial,
            tag,
            name,
            encoding,
            source: Some(source.clone()),
            resource: Some(self.address.clone()),
            ..Resume::default()
        })
    }

    fn encoding(&self) -> Result<Option<String>, Error> {
        Ok(self
            .response
            .header(WINHTTP_QUERY_CONTENT_ENCODING)?
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| v != "identity"))
    }

    pub fn matches(&self, expected: &Range<u64>, info: &Resume) -> Result<(), Error> {
        // Only compare file identity after handling HTTP errors and login pages.
        if info
            .resource
            .as_ref()
            .is_some_and(|previous| !previous.same_path(&self.address))
        {
            return Err(Error::Changed);
        }
        let (range, size) = self.interval().map_err(|_| Error::Changed)?;
        if range != *expected
            || size != info.total
            || self.response.header(WINHTTP_QUERY_ETAG)? != info.tag
            || self.encoding()? != info.encoding
        {
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn interval(&self) -> Result<(Range<u64>, Option<u64>), Error> {
        let value = self
            .response
            .header(WINHTTP_QUERY_CONTENT_RANGE)?
            .ok_or(Error::InvalidResponse)?;
        let (unit, spec) = value.split_once(' ').ok_or(Error::InvalidResponse)?;
        let (span, total) = spec.split_once('/').ok_or(Error::InvalidResponse)?;
        let (first, last) = span.split_once('-').ok_or(Error::InvalidResponse)?;
        let number = |s: &str| s.parse::<u64>().map_err(|_| Error::InvalidResponse);
        let range = number(first)?..number(last)?.checked_add(1).ok_or(Error::InvalidResponse)?;
        let size = if total == "*" {
            None
        } else {
            Some(number(total)?)
        };
        if !unit.eq_ignore_ascii_case("bytes")
            || range.is_empty()
            || size.is_some_and(|n| range.end > n)
            || self
                .response
                .content_length
                .is_some_and(|n| n != range.end - range.start)
        {
            return Err(Error::InvalidResponse);
        }
        Ok((range, size))
    }
}

fn header_kind(value: &str) -> &str {
    value.split(';').next().unwrap_or_default().trim()
}

// Only forward a single quoted opaque value, never arbitrary server headers.
pub(super) fn strong_tag(value: &str) -> bool {
    value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .is_some_and(|s| s.bytes().all(|b| b == b'!' || (0x23..=0x7e).contains(&b)))
}
