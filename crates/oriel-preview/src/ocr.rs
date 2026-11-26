//! OCR text layer rules (08 §8, D4): language choice, the OCR render size, word boxes
//! → selectable [`TextChar`]s in displayed-page points, and the per-page request state
//! (only the current page is recognised; newest page wins). Platform-independent: the
//! `Windows.Media.Ocr` worker lives in `oriel-shell::ocr`.
use crate::pdf::{fit_page, Rotation, TextChar};
use std::collections::HashMap;

/// Files above this size are not recognised (legacy `OcrService`).
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
/// PDF pages are rendered for OCR at 2 pixels per point (legacy).
pub const PIXELS_PER_POINT: f32 = 2.0;
/// Upper bound for the OCR bitmap side when the engine's limit is not known yet.
pub const DEFAULT_MAX_SIDE: u32 = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrError {
    InvalidSource,
    InvalidPage,
    FileTooLarge,
    NoLanguage,
    Failed,
}

/// The two failure texts of the live layer (08 §8.2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Notice {
    NoLanguage,
    Failed,
}

impl OcrError {
    pub fn notice(self) -> Notice {
        match self {
            Self::NoLanguage => Notice::NoLanguage,
            _ => Notice::Failed,
        }
    }

    /// Stable id for logs (never content).
    pub fn id(self) -> &'static str {
        match self {
            Self::InvalidSource => "invalid_source",
            Self::InvalidPage => "invalid_page",
            Self::FileTooLarge => "file_too_large",
            Self::NoLanguage => "no_language",
            Self::Failed => "failed",
        }
    }
}

/// Empty → `InvalidSource`, over 100 MB → `FileTooLarge`.
pub fn check_file_size(bytes: u64) -> Result<(), OcrError> {
    match bytes {
        0 => Err(OcrError::InvalidSource),
        n if n > MAX_FILE_BYTES => Err(OcrError::FileTooLarge),
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LanguagePick {
    /// Index into the available recogniser languages.
    Index(usize),
    UserProfile,
    None,
}

/// 08 §8.1: any `zh*` recogniser first (it also reads Latin text), else the user-profile
/// languages, else any `en*`, else none. `profile` is asked only when no `zh*` exists.
pub fn choose_language(available: &[&str], profile: impl FnOnce() -> bool) -> LanguagePick {
    let starts = |prefix: &str| {
        available.iter().position(|tag| {
            let tag = tag.to_ascii_lowercase();
            tag == prefix || tag.starts_with(&format!("{prefix}-"))
        })
    };
    if let Some(index) = starts("zh") {
        LanguagePick::Index(index)
    } else if profile() {
        LanguagePick::UserProfile
    } else {
        starts("en").map_or(LanguagePick::None, LanguagePick::Index)
    }
}

/// Pixel size of the OCR render of a page of `size` displayed points: 2 px / pt, scaled
/// down to `max_side` and the 16 MP render cap.
pub fn page_bound(size: [f32; 2], max_side: u32) -> Option<[u32; 2]> {
    let max_side = if max_side == 0 {
        DEFAULT_MAX_SIDE
    } else {
        max_side
    };
    let target = size.map(|v| v * PIXELS_PER_POINT);
    let scale = (max_side as f32 / target[0].max(target[1])).min(1.0);
    let bound = target.map(|v| (v * scale).floor().max(1.0) as u32);
    fit_page(size, bound, Rotation::R0)
}

/// One recognised word, box `[l, t, r, b]` in pixels of the recognised bitmap.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: [f32; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recognized {
    /// Lines in reading order, each a list of words.
    pub lines: Vec<Vec<Word>>,
    /// Pixel size of the bitmap the engine saw.
    pub size: [u32; 2],
}

impl Recognized {
    pub fn word_count(&self) -> usize {
        self.lines.iter().map(Vec::len).sum()
    }
}

/// CJK and full-width characters: no space is inserted between two of them.
fn wide(c: char) -> bool {
    matches!(u32::from(c),
        0x1100..=0x11FF | 0x2E80..=0x303F | 0x3040..=0x9FFF | 0xAC00..=0xD7AF
        | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// Words → the reader's selectable characters (displayed-page points from the
/// top-left, `page` = displayed page size). Each word's box is split evenly between its
/// characters, every character gets the line's vertical extent, a `' '` spans the gap
/// between two words (skipped between two CJK characters, as the engine reports one
/// word per CJK character) and a `'\n'` (no box) ends each line.
pub fn text_chars(recognized: &Recognized, page: [f32; 2]) -> Vec<TextChar> {
    let [w, h] = recognized.size.map(|v| v.max(1) as f32);
    let sx = page[0] / w;
    let sy = page[1] / h;
    let x = |v: f32| (v * sx).clamp(0.0, page[0]);
    let y = |v: f32| (v * sy).clamp(0.0, page[1]);
    let char_at = |unicode, bounds| TextChar {
        unicode: Some(unicode),
        bounds,
        generated: bounds.is_none(),
        unicode_error: false,
    };
    let mut out = Vec::new();
    for line in &recognized.lines {
        let words: Vec<_> = line
            .iter()
            .filter(|word| {
                word.rect.iter().all(|v| v.is_finite())
                    && word.text.chars().any(|c| !c.is_whitespace())
            })
            .collect();
        if words.is_empty() {
            continue;
        }
        let top = y(words.iter().map(|w| w.rect[1]).fold(f32::MAX, f32::min));
        let bottom = y(words.iter().map(|w| w.rect[3]).fold(f32::MIN, f32::max));
        if !out.is_empty() {
            out.push(char_at('\n', None));
        }
        let mut previous: Option<(char, f32)> = None;
        for word in words {
            let chars: Vec<char> = word.text.chars().filter(|c| !c.is_whitespace()).collect();
            let (left, right) = (x(word.rect[0]), x(word.rect[2]).max(x(word.rect[0])));
            if let Some((last, end)) = previous {
                if !(wide(last) && wide(chars[0])) {
                    let gap = (left > end).then_some([end, top, left, bottom]);
                    out.push(char_at(' ', gap));
                }
            }
            let step = (right - left) / chars.len() as f32;
            for (i, &c) in chars.iter().enumerate() {
                let l = left + step * i as f32;
                out.push(char_at(c, Some([l, top, l + step, bottom])));
            }
            previous = chars.last().map(|&c| (c, right));
        }
    }
    out
}

/// True when the PDFium text of a page has no visible character (scanned page).
pub fn textless(chars: &[TextChar]) -> bool {
    !chars
        .iter()
        .any(|ch| ch.unicode.is_some_and(|c| !c.is_whitespace()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PageState {
    Needed,
    Active(u64),
    Done,
    Failed,
}

/// What the owner must do after [`Pages::step`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Step {
    /// Cancel this job (another page became current).
    pub cancel: Option<u64>,
    /// Start this job for this page.
    pub start: Option<(u64, usize)>,
}

/// Per-document OCR state: pages flagged as text-less, one job at a time for the
/// current page, results cached for the life of the loaded document.
#[derive(Debug, Default)]
pub struct Pages {
    pages: HashMap<usize, PageState>,
    active: Option<(u64, usize)>,
    next: u64,
}

impl Pages {
    /// PDFium returned no text for `page` (images: page 0).
    pub fn flag(&mut self, page: usize) {
        self.pages.entry(page).or_insert(PageState::Needed);
    }

    /// Flagged and still waiting for its OCR text (the reader keeps it "fetching").
    pub fn waiting(&self, page: usize) -> bool {
        matches!(
            self.pages.get(&page),
            Some(PageState::Needed | PageState::Active(_))
        )
    }

    pub fn flagged(&self, page: usize) -> bool {
        self.pages.contains_key(&page)
    }

    /// The page being recognised.
    pub fn active(&self) -> Option<(u64, usize)> {
        self.active
    }

    pub fn failed(&self, page: usize) -> bool {
        self.pages.get(&page) == Some(&PageState::Failed)
    }

    /// Current page changed / became shown: cancel a job for another page; when `shown`
    /// (the page is on screen), start one for `current` if it is flagged and not
    /// recognised yet.
    pub fn step(&mut self, current: usize, shown: bool) -> Step {
        let mut step = Step::default();
        if let Some((job, page)) = self.active {
            if page == current {
                return step;
            }
            self.pages.insert(page, PageState::Needed);
            self.active = None;
            step.cancel = Some(job);
        }
        if shown && self.pages.get(&current) == Some(&PageState::Needed) {
            self.next += 1;
            let job = self.next;
            self.pages.insert(current, PageState::Active(job));
            self.active = Some((job, current));
            step.start = Some((job, current));
        }
        step
    }

    /// The job ended; `Some(page)` when it was the active one (stale results → `None`).
    pub fn finish(&mut self, job: u64, ok: bool) -> Option<usize> {
        let (active, page) = self.active?;
        if active != job {
            return None;
        }
        self.active = None;
        self.pages.insert(
            page,
            if ok {
                PageState::Done
            } else {
                PageState::Failed
            },
        );
        Some(page)
    }

    /// The active job was lost (host restart): the page needs OCR again.
    pub fn interrupt(&mut self) -> Option<u64> {
        let (job, page) = self.active.take()?;
        self.pages.insert(page, PageState::Needed);
        Some(job)
    }

    /// New document / reload: forget everything; returns the job to cancel.
    pub fn reset(&mut self) -> Option<u64> {
        self.pages.clear();
        self.active.take().map(|(job, _)| job)
    }
}

#[cfg(test)]
mod tests;
