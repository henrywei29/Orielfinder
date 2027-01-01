use super::{
    file, request,
    retry::{retry_after, Retries},
    Address, Answer, Clock, Connections, Control, Error, Identity, State,
};
use crate::http::Response;
use std::{
    ops::Range,
    path::Path,
    sync::{Condvar, Mutex},
    time::Duration,
};
use windows::Win32::Networking::WinHttp::{WINHTTP_QUERY_CONTENT_TYPE, WINHTTP_QUERY_RETRY_AFTER};

const SPLIT_AT: u64 = 8 * 1024 * 1024;
const BUFFER: usize = 256 * 1024;

pub(super) struct Transfer<'a, 'p> {
    pub start: Address,
    pub identity: Option<&'a Identity>,
    pub part: &'a Path,
    pub control: &'a Control,
    pub html: bool,
    pub state: Mutex<&'a mut State<'p>>,
}

impl Transfer<'_, '_> {
    pub fn receive(&mut self, clock: &dyn Clock) -> Result<(), Error> {
        if self.identity.is_some_and(Identity::is_form) {
            self.control.check()?;
            return self.attempt(clock, &mut None);
        }
        let mut retries = Retries::default();
        loop {
            self.control.check()?;
            let mut after = None;
            let result = self.attempt(clock, &mut after);
            self.control.check()?;
            if let Err(error) = result {
                let state = self.state.get_mut().unwrap();
                // The wait may be long, and frequent updates are skipped while data flows.
                state.streams = 0;
                state.report(true);
                if state.journal.as_ref().is_some_and(|j| !j.may_retry()) {
                    return Err(error);
                }
                let written = state.info.written();
                retries.delay(error, after, written, clock, self.control)?;
            } else {
                return Ok(());
            }
        }
    }

    fn attempt(&mut self, clock: &dyn Clock, after: &mut Option<Duration>) -> Result<(), Error> {
        if self.state.get_mut().unwrap().info.can_resume() {
            return self.fill_gaps(clock, after);
        }
        let reply = request::open(&self.start, None, self.identity, &self.control.requests[0])?;
        self.validate(&reply, false, clock, after)?;
        let info = reply.initial(&self.start)?;
        let connections = self.decide(&reply, info.total)?;
        let state = self.state.get_mut().unwrap();
        state.info = info;
        if let Some(file) = &state.file {
            // Only a fresh non-resumable transfer can retry from byte zero.
            file.set_len(0)?;
        } else {
            state.file = Some(file::open_part(self.part, None, state.journal.is_some())?);
        }
        state.checkpoint()?;
        let end = state.info.end;
        if let Some(total) = state.info.total {
            if connections == Connections::Several
                && state.info.can_resume()
                && total >= SPLIT_AT
                && state
                    .file
                    .as_ref()
                    .is_some_and(|f| file::set_sparse(f, true))
            {
                state.streams = 4;
                state.report(false);
                let quarter = total / 4;
                let parts = [
                    0..quarter,
                    quarter..2 * quarter,
                    2 * quarter..3 * quarter,
                    3 * quarter..total,
                ];
                return self.parallel(reply, &parts, Some(SplitDecision::new()), clock, after);
            }
        }
        state.streams = 1;
        state.report(false);
        let unknown = state.info.total.is_none();
        self.copy(&reply.response, 0, end)?;
        if unknown && end.is_some() && reply.response.request.read(&mut [0])? != 0 {
            return Err(Error::InvalidResponse);
        }
        Ok(())
    }

    fn decide(
        &self,
        reply: &request::DownloadResponse<'_>,
        total: Option<u64>,
    ) -> Result<Connections, Error> {
        let mut state = self.state.lock().unwrap();
        let Some(journal) = &mut state.journal else {
            return Ok(Connections::Several);
        };
        journal.answered(&Answer {
            total,
            content_type: reply.response.header(WINHTTP_QUERY_CONTENT_TYPE)?,
        })
    }

    fn validate(
        &self,
        reply: &request::DownloadResponse<'_>,
        resuming: bool,
        clock: &dyn Clock,
        after: &mut Option<Duration>,
    ) -> Result<(), Error> {
        if !matches!(reply.response.status, 200 | 206) {
            if let Some(value) = reply.response.header(WINHTTP_QUERY_RETRY_AFTER)? {
                *after = retry_after(&value, clock.now());
            }
        }
        reply.validate(self.html, resuming)
    }

    // Both a paused download and a failed body read leave exactly the written
    // ranges in State. Never subdivide them again or replay a completed range.
    fn fill_gaps(&mut self, clock: &dyn Clock, after: &mut Option<Duration>) -> Result<(), Error> {
        let info = &self.state.get_mut().unwrap().info;
        let gaps = info.missing();
        let total = info.total;
        let Some(range) = gaps.first() else {
            return Ok(());
        };
        // Refresh an expired URL and verify the version before starting peers.
        let first = self.open_range(0, range, clock, after)?;
        let connections = self.decide(&first, total)?;
        let mut first = Some(first);
        let parallel = connections == Connections::Several
            && gaps.len() > 1
            && self
                .state
                .lock()
                .unwrap()
                .file
                .as_ref()
                .is_some_and(|f| file::set_sparse(f, true));
        let limit = if parallel { 4 } else { 1 };
        for batch in gaps.chunks(limit) {
            let first = match first.take() {
                Some(reply) => reply,
                None => self.open_range(0, &batch[0], clock, after)?,
            };
            self.state.lock().unwrap().streams = batch.len();
            self.parallel(first, batch, None, clock, after)?;
        }
        Ok(())
    }

    fn open_range(
        &self,
        index: usize,
        range: &Range<u64>,
        clock: &dyn Clock,
        after: &mut Option<Duration>,
    ) -> Result<request::DownloadResponse<'_>, Error> {
        let info = self.state.lock().unwrap().info.clone();
        let reply = request::open(
            &self.start,
            Some((range, &info)),
            self.identity,
            &self.control.requests[index],
        )?;
        self.validate(&reply, true, clock, after)?;
        reply.matches(range, &info)?;
        if info.resource.as_ref() != Some(&reply.address) {
            self.state.lock().unwrap().info.resource = Some(reply.address.clone());
        }
        Ok(reply)
    }

    fn parallel(
        &self,
        first: request::DownloadResponse<'_>,
        ranges: &[Range<u64>],
        split: Option<SplitDecision>,
        clock: &dyn Clock,
        after: &mut Option<Duration>,
    ) -> Result<(), Error> {
        let split = split.as_ref();
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for (index, range) in ranges.iter().enumerate().skip(1) {
                workers.push(scope.spawn(move || {
                    let mut wait = None;
                    let reply = self.open_range(index, range, clock, &mut wait);
                    let result = if split
                        .is_some_and(|decision| !decision.accept(reply.is_ok(), self.control))
                    {
                        // No secondary writes until all three headers agree.
                        Ok(())
                    } else {
                        reply.and_then(|r| self.copy(&r.response, range.start, Some(range.end)))
                    };
                    self.state.lock().unwrap().streams -= 1;
                    (result, wait)
                }));
            }

            let head = &ranges[0];
            let mut result = self.copy(&first.response, head.start, Some(head.end));
            if result.is_ok() && split.is_some_and(|decision| !decision.wait()) {
                result = self.copy(&first.response, head.end, ranges.last().map(|r| r.end));
            }
            // Release the open-ended body at the boundary, even if other
            // streams are still receiving data.
            drop(first);
            self.state.lock().unwrap().streams -= 1;

            for worker in workers {
                let (outcome, wait) = worker.join().map_err(|_| Error::Network)?;
                if let Err(error) = outcome {
                    if result.as_ref().err().is_none_or(Error::retryable) {
                        result = Err(error);
                    }
                    *after = (*after).max(wait);
                }
            }
            result
        })
    }

    fn copy(
        &self,
        response: &Response<'_>,
        mut offset: u64,
        end: Option<u64>,
    ) -> Result<(), Error> {
        let mut buffer = vec![0; BUFFER];
        while end != Some(offset) {
            let remaining = end.map_or(BUFFER, |end| (end - offset).min(BUFFER as u64) as usize);
            // A synchronous read tries to fill the buffer, which can hide
            // seconds of incoming data on a slow connection.
            let count = if self.control.is_limited() {
                let available = response.request.available()?.min(remaining);
                if available == 0 {
                    0
                } else {
                    let capacity = self.control.allowance(available)?;
                    response.request.read(&mut buffer[..capacity])?
                }
            } else {
                response.request.read_available(&mut buffer[..remaining])?
            };
            self.control.check()?;
            if count == 0 {
                return if end.is_none() {
                    Ok(())
                } else {
                    Err(Error::Transient)
                };
            }
            self.state.lock().unwrap().write(offset, &buffer[..count])?;
            offset += count as u64;
        }
        Ok(())
    }
}

// Only the initial open-ended request can replace all other streams.
// None means a rejected header, Some(0) means all three were accepted.
struct SplitDecision {
    pending: Mutex<Option<usize>>,
    ready: Condvar,
}

impl SplitDecision {
    fn new() -> Self {
        Self {
            pending: Mutex::new(Some(3)),
            ready: Condvar::new(),
        }
    }

    fn accept(&self, valid: bool, control: &Control) -> bool {
        let mut pending = self.pending.lock().unwrap();
        let Some(count) = *pending else { return false };
        *pending = valid.then_some(count - 1);
        drop(pending);
        self.ready.notify_all();
        if !valid {
            // Interrupt peers still blocked in WinHttpReceiveResponse. The
            // fallback has no secondary writes, so only slot zero is needed.
            for token in &control.requests[1..] {
                token.cancel();
            }
            return false;
        }
        self.wait()
    }

    fn wait(&self) -> bool {
        let pending = self.pending.lock().unwrap();
        self.ready
            .wait_while(pending, |n| n.is_some_and(|count| count > 0))
            .unwrap()
            .is_some()
    }
}
