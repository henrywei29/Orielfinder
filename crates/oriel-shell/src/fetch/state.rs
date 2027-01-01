use super::{file::FileId, Address, Error};
use std::{
    fmt,
    fs::File,
    io::Write,
    ops::Range,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Written,
    Unsupported,
}

pub struct Completed {
    pub bytes: u64,
    pub suggested_name: String,
    pub mark: Mark,
}

impl fmt::Debug for Completed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Completed")
            .field("bytes", &self.bytes)
            .field("mark", &self.mark)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub enum Outcome {
    Complete(Completed),
    Paused(Box<Resume>),
}

#[derive(Clone, Default)]
pub struct Resume {
    pub(super) source: Option<Address>,
    pub(super) resource: Option<Address>,
    pub(super) total: Option<u64>,
    pub(super) end: Option<u64>,
    pub(super) partial: bool,
    pub(super) tag: Option<String>,
    pub(super) encoding: Option<String>,
    pub(super) ranges: Vec<Range<u64>>,
    pub(super) length: u64,
    pub(super) id: Option<FileId>,
    pub(super) name: String,
}

impl fmt::Debug for Resume {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resume")
            .field("total", &self.total)
            .field("ranges", &self.ranges)
            .field("can_resume", &self.can_resume())
            .finish_non_exhaustive()
    }
}

impl Resume {
    pub fn can_resume(&self) -> bool {
        self.partial && self.total.is_some() && self.tag.is_some()
    }

    pub fn total(&self) -> Option<u64> {
        self.total
    }
    pub fn completed_ranges(&self) -> &[Range<u64>] {
        &self.ranges
    }

    pub(super) fn written(&self) -> u64 {
        self.ranges.iter().map(|r| r.end - r.start).sum()
    }

    pub(super) fn covers(&self, total: u64) -> bool {
        if total == 0 {
            self.ranges.is_empty()
        } else {
            self.ranges.len() == 1 && self.ranges[0] == (0..total)
        }
    }

    pub(super) fn missing(&self) -> Vec<Range<u64>> {
        let mut cursor = 0;
        let mut gaps = Vec::new();
        for r in &self.ranges {
            if cursor < r.start {
                gaps.push(cursor..r.start);
            }
            cursor = r.end;
        }
        if let Some(total) = self.total {
            if cursor < total {
                gaps.push(cursor..total);
            }
        }
        gaps
    }

    // Merge adjacent writes immediately. Even with out-of-order completions
    // there is at most one growing interval per connection.
    fn record(&mut self, mut range: Range<u64>) {
        let index = self.ranges.partition_point(|r| r.end < range.start);
        while index < self.ranges.len() && self.ranges[index].start <= range.end {
            let other = self.ranges.remove(index);
            range = range.start.min(other.start)..range.end.max(other.end);
        }
        self.ranges.insert(index, range);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub streams: usize,
    pub can_resume: bool,
}

pub(super) struct State<'a> {
    pub info: Resume,
    pub file: Option<File>,
    pub streams: usize,
    pub callback: &'a mut (dyn FnMut(Progress) + Send),
    pub last: Option<Instant>,
    pub journal: Option<&'a mut dyn super::Journal>,
    pub saved: Option<Instant>,
}

impl State<'_> {
    pub fn write(&mut self, offset: u64, bytes: &[u8]) -> Result<(), Error> {
        use std::io::{Seek, SeekFrom};
        let file = self.file.as_mut().ok_or(Error::TemporaryChanged)?;
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(bytes)?;
        self.info.record(offset..offset + bytes.len() as u64);
        if self.journal.is_some()
            && self
                .saved
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            self.checkpoint()?;
        }
        self.report(false);
        Ok(())
    }

    pub fn checkpoint(&mut self) -> Result<(), Error> {
        if let (Some(file), Some(journal)) = (&self.file, &mut self.journal) {
            super::file::checkpoint(file, &mut self.info)?;
            journal.checkpoint(file, &self.info)?;
            self.saved = Some(Instant::now());
        }
        Ok(())
    }

    pub fn report(&mut self, final_report: bool) {
        if !final_report
            && self
                .last
                .is_some_and(|last| last.elapsed() < Duration::from_millis(100))
        {
            return;
        }
        self.last = Some(Instant::now());
        (self.callback)(Progress {
            downloaded: self.info.written(),
            total: self.info.total,
            streams: self.streams,
            can_resume: self.info.can_resume(),
        });
    }
}
