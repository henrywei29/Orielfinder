//! Blocking direct downloads. Call on a worker, with a fresh control for each run.
mod address;
mod attachment;
mod control;
mod file;
mod identity;
mod name;
mod persisted;
mod queued;
mod request;
mod retry;
mod state;
mod transfer;

use address::Address;
pub use attachment::{check_external_attachment, check_published_attachment, stamp_oriel_download};
pub use control::Control;
pub use identity::{Cookie, FormSubmission, Identity};
pub use name::safe_leaf;
use name::suggested_name;
pub use persisted::{protect, unprotect};
pub use queued::{download_queued, host, probe_public, url_leaf, Answer, Connections, Journal};
use retry::{Clock, RealClock};
use state::State;
pub use state::{Completed, Mark, Outcome, Progress, Resume};
use std::{fmt, io, path::Path, sync::Mutex, time::SystemTime};
use transfer::Transfer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Ask for a valid public HTTP(S) address.
    InvalidAddress,
    /// Stop following redirects and ask for a fresh link.
    RedirectLimit,
    /// Reject malformed or inconsistent responses.
    InvalidResponse,
    /// Leave login pages and unsupported encodings to a browser.
    UseBrowser,
    /// Report the status. Automatic HTTP retries, if applicable, are exhausted.
    Http(u32),
    /// A temporary failure is returned to the caller once retries run out.
    Transient,
    /// Report a transport failure that should not be retried automatically.
    Network,
    /// Let the caller schedule a later attempt at or after this time.
    RetryAt(SystemTime),
    /// Preserve the part and ask before starting a new version.
    Changed,
    /// No reliable validator or range support. Start afresh with a new part.
    RestartRequired,
    /// Stop using a replaced or truncated part.
    TemporaryChanged,
    /// Choose a new temporary path.
    TemporaryExists,
    /// Keep both files and ask for another destination.
    NameTaken,
    /// Keep the part unpublished until all bytes are accounted for.
    Incomplete,
    /// Ask the user to free space.
    DiskFull,
    /// Check permissions and sharing before trying again.
    PermissionDenied,
    /// Windows attachment policy or the scanner blocked the published file.
    AttachmentBlocked,
    /// Report the local I/O failure separately from transport errors.
    Io(io::ErrorKind),
    /// Leave cleanup of the temporary file to the caller.
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "download failed ({self:?})")
    }
}

/// What to request. Only a browser's download carries an identity.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub url: &'a str,
    pub identity: Option<&'a Identity>,
}

impl<'a> From<&'a str> for Source<'a> {
    fn from(url: &'a str) -> Self {
        Self {
            url,
            identity: None,
        }
    }
}

/// The caller chooses both paths. A suggested name is metadata only.
/// On cancellation or failure no existing file is removed.
pub fn download(
    url: &str,
    part: &Path,
    destination: &Path,
    resume: Option<&Resume>,
    control: &Control,
    progress: impl FnMut(Progress) + Send,
) -> Result<Outcome, Error> {
    run(
        url.into(),
        part,
        destination,
        resume,
        control,
        progress,
        &RealClock,
    )
}

fn run(
    source: Source<'_>,
    part: &Path,
    destination: &Path,
    resume: Option<&Resume>,
    control: &Control,
    mut progress: impl FnMut(Progress) + Send,
    clock: &dyn Clock,
) -> Result<Outcome, Error> {
    let mut state = State {
        info: resume.cloned().unwrap_or_default(),
        file: None,
        streams: 0,
        callback: &mut progress,
        last: None,
        journal: None,
        saved: None,
    };
    let result = (|| {
        let start = Address::parse(source.url)?;
        if let Some(info) = resume {
            if !info.can_resume() {
                return Err(Error::RestartRequired);
            }
            if info.source.as_ref() != Some(&start) {
                return Err(Error::Changed);
            }
            state.file = Some(file::open(part, Some(info))?);
        }
        let html = destination
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("htm") || e.eq_ignore_ascii_case("html"));
        let mut transfer = Transfer {
            start,
            identity: source.identity,
            part,
            control,
            html,
            state: Mutex::new(&mut state),
        };
        let result = transfer.receive(clock);
        if control.paused() {
            if let Some(file) = &state.file {
                file::checkpoint(file, &mut state.info)?;
            }
            return Ok(Outcome::Paused(Box::new(state.info.clone())));
        }
        result?;
        control.check()?;
        let file = state.file.as_ref().ok_or(Error::Incomplete)?;
        let mark = file::publish(file, part, destination, &state.info)?;
        Ok(Outcome::Complete(Completed {
            bytes: state.info.written(),
            suggested_name: state.info.name.clone(),
            mark,
        }))
    })();
    state.streams = 0;
    state.report(true);
    result
}

#[cfg(all(test, not(feature = "release")))]
mod tests;
