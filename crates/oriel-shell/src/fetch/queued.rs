use super::{
    file, name, request, Address, Control, Error, Identity, Mark, Progress, RealClock, Resume,
    Source, State, Transfer,
};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::Mutex,
};
use windows::Win32::Networking::WinHttp::WINHTTP_QUERY_CONTENT_TYPE;

pub fn host(url: &str) -> Result<String, Error> {
    Ok(Address::parse(url)?.host)
}

pub fn url_leaf(url: &str) -> Option<String> {
    let address = Address::parse(url).ok()?;
    name::leaf_from_target(&address.target)
}

/// Asks `url` without cookies, referrer or browser User-Agent, holding the open response
/// only for the duration of `on_answer` and never creating a local file.
pub fn probe_public(
    url: &str,
    hint: Option<&str>,
    control: &Control,
    on_answer: impl FnOnce(&Answer) -> Result<(), Error>,
) -> Result<(), Error> {
    control.check()?;
    let start = Address::parse(url)?;
    let hint = hint.and_then(super::safe_leaf);
    let html = allows_html_file(hint.as_deref(), None, None);
    let reply = request::open(&start, None, None, &control.requests[0])?;
    reply.validate(html, false)?;
    let info = reply.initial(&start)?;
    let answer = Answer {
        total: info.total,
        content_type: reply.response.header(WINHTTP_QUERY_CONTENT_TYPE)?,
    };
    on_answer(&answer)
}

fn allows_html_file(hint: Option<&str>, target: Option<&str>, identity: Option<&Identity>) -> bool {
    if identity.is_some_and(Identity::is_form) {
        // A form may return a login page. Only validate can check for an attachment.
        return false;
    }
    if let Some(name) = hint {
        return is_html_target(name);
    }
    if identity.is_some() {
        // Without a filename from the browser, the URL could point to a login page.
        return false;
    }
    target.is_some_and(is_html_target)
}

fn is_html_target(target: &str) -> bool {
    target.split('?').next().is_some_and(|s| {
        matches!(
            s.rsplit('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str(),
            "htm" | "html"
        )
    })
}

/// What the site says about a file before it sends the contents.
pub struct Answer {
    pub total: Option<u64>,
    pub content_type: Option<String>,
}

/// Called with the part pinned. Persist a rename intent before each atomic attempt.
pub trait Journal: Send {
    fn checkpoint(&mut self, part: &File, resume: &Resume) -> Result<(), Error>;
    fn publishing(&mut self, path: &Path, mark: Mark) -> Result<(), Error>;
    /// Called after rename and after releasing the handle used to publish.
    fn published(&mut self, _path: &Path, _resume: &Resume) -> Result<(), Error> {
        Ok(())
    }
    /// Called with every first answer, before a byte is written. It may block until
    /// somebody decides. An error leaves everything on disk as it was.
    fn answered(&mut self, _answer: &Answer) -> Result<Connections, Error> {
        Ok(Connections::Several)
    }
    fn may_retry(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connections {
    One,
    Several,
}

pub fn download_queued(
    source: Source<'_>,
    part: &Path,
    hint: Option<&str>,
    resume: Option<Resume>,
    control: &Control,
    mut progress: impl FnMut(Progress) + Send,
    journal: &mut dyn Journal,
) -> Result<PathBuf, Error> {
    let start = Address::parse(source.url)?;
    let mut state = State {
        file: None,
        info: Resume::default(),
        streams: 0,
        callback: &mut progress,
        last: None,
        journal: Some(journal),
        saved: Some(std::time::Instant::now()),
    };
    if let Some(info) = resume {
        if source.identity.is_some_and(Identity::is_form) || !info.can_resume() {
            return Err(Error::RestartRequired);
        }
        if info.source.as_ref() != Some(&start) {
            return Err(Error::Changed);
        }
        state.file = Some(file::open(part, Some(&info))?);
        state.info = info;
    }
    let hint = hint.and_then(super::safe_leaf);
    let html = allows_html_file(hint.as_deref(), Some(&start.target), source.identity);
    let result = Transfer {
        start,
        identity: source.identity,
        part,
        control,
        html,
        state: Mutex::new(&mut state),
    }
    .receive(&RealClock);
    state.streams = 0;
    state.report(true);
    // A failed or interrupted body is resumable too. Do not replace the last
    // durable snapshot if flushing the new bytes fails.
    state.checkpoint()?;
    result?;
    control.check()?;
    let State {
        file: Some(file),
        info,
        journal: Some(journal),
        ..
    } = state
    else {
        return Err(Error::Incomplete);
    };
    let mark = file::prepare(&file, part, &info, true)?;
    let leaf = hint.as_deref().unwrap_or(&info.name);
    for i in 0..=u32::MAX {
        let destination = part.with_file_name(numbered(leaf, i));
        journal.publishing(&destination, mark)?;
        control.check()?;
        file::hidden(&file, false)?;
        match file::rename(&file, &destination) {
            Ok(()) => {
                drop(file);
                journal.published(&destination, &info)?;
                return Ok(destination);
            }
            Err(error) => {
                file::hidden(&file, true)?;
                if error != Error::NameTaken {
                    return Err(error);
                }
            }
        }
    }
    Err(Error::NameTaken)
}

fn numbered(leaf: &str, index: u32) -> String {
    if index == 0 {
        return leaf.to_owned();
    }
    let suffix = format!(" ({index})");
    let (stem, ext) = leaf
        .rfind('.')
        .filter(|&i| i > 0 && leaf[i..].encode_utf16().count() + suffix.len() < 255)
        .map_or((leaf, ""), |i| leaf.split_at(i));
    let mut stem = stem.to_owned();
    while stem.encode_utf16().count() + suffix.len() + ext.encode_utf16().count() > 255 {
        stem.pop();
    }
    format!("{stem}{suffix}{ext}")
}
