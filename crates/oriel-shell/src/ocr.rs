//! `Windows.Media.Ocr` service (08 §8.1, D4): one process-wide `oriel-ocr` MTA worker,
//! started lazily on the first job, one job at a time. Each owner (Quick Look HWND)
//! has at most one queued job — a newer one replaces it (newest page wins); a running
//! job stops at its cancel flag (`IAsyncOperation::Cancel`). Results go to the job's
//! callback on the worker thread (post to the owner's HWND, never touch UI state).
//! Never runs in the Low-IL PDF host (no WinRT apartment there). Not joined at exit:
//! the worker is abandoned, blocked in its queue wait or inside the engine.
use crate::thumbs::wic;
use oriel_preview::ocr::{self as rules, LanguagePick, OcrError, Recognized, Word};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Condvar, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{Error, HSTRING},
    Foundation::{AsyncOperationCompletedHandler, AsyncStatus},
    Globalization::Language,
    Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
};

/// Largest image area decoded for OCR (the render cap of the PDF path).
const MAX_PIXELS: u64 = oriel_preview::pdf::MAX_PIXELS as u64;

pub enum Input {
    /// Premultiplied BGRA (a PDF page rendered by the host).
    Pixels {
        pixels: Arc<[u8]>,
        size: [u32; 2],
        stride: u32,
    },
    /// An image file: decoded here with WIC, EXIF orientation applied.
    Image(PathBuf),
}

pub struct Job {
    /// Queue key: one queued job per owner.
    pub owner: isize,
    pub input: Input,
    pub cancel: Arc<AtomicBool>,
    /// Called on the worker unless the job was cancelled or replaced.
    pub done: Box<dyn FnOnce(Outcome) + Send>,
}

pub struct Outcome {
    pub result: Result<Recognized, OcrError>,
    /// Queue pick → result.
    pub ms: f64,
    /// `RecognizeAsync` alone.
    pub recognize_ms: f64,
    /// Recogniser language tag (empty on failure).
    pub language: String,
    /// Failure stage and HRESULT for the log (never content).
    pub detail: Option<(&'static str, i32)>,
}

struct Shared {
    queue: Mutex<VecDeque<Job>>,
    wake: Condvar,
}

static SERVICE: OnceLock<Option<Arc<Shared>>> = OnceLock::new();
/// `OcrEngine.MaxImageDimension` once the worker has read it (0 = not yet).
static ENGINE_MAX_SIDE: AtomicU32 = AtomicU32::new(0);
static FORCE_NO_LANGUAGE: AtomicBool = AtomicBool::new(false);

/// Largest OCR bitmap side to request: the engine limit, at most 4096.
pub fn max_side() -> u32 {
    match ENGINE_MAX_SIDE.load(Ordering::Acquire) {
        0 => rules::DEFAULT_MAX_SIDE,
        side => side.min(rules::DEFAULT_MAX_SIDE),
    }
}

/// Queues `job`, replacing (dropping) a queued job of the same owner. Starts the worker
/// on first use; `Err(Failed)` when the thread cannot be created.
pub fn submit(job: Job) -> Result<(), OcrError> {
    let shared = SERVICE
        .get_or_init(start)
        .as_ref()
        .ok_or(OcrError::Failed)?;
    let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
    queue.retain(|queued| queued.owner != job.owner);
    queue.push_back(job);
    shared.wake.notify_one();
    Ok(())
}

/// Dev hook: makes language selection report `NoLanguage` (Dev identity only).
pub fn force_no_language_for_test(on: bool) -> bool {
    use oriel_core::identity;
    if identity::CURRENT.exe_name != identity::DEV.exe_name {
        return false;
    }
    FORCE_NO_LANGUAGE.store(on, Ordering::Release);
    true
}

fn start() -> Option<Arc<Shared>> {
    let shared = Arc::new(Shared {
        queue: Mutex::new(VecDeque::new()),
        wake: Condvar::new(),
    });
    let worker = shared.clone();
    std::thread::Builder::new()
        .name("oriel-ocr".into())
        .spawn(move || run(&worker))
        .ok()
        .map(|_| shared)
}

fn run(shared: &Shared) {
    // SAFETY: first call on this new thread, before any COM / WinRT object exists. The
    // MTA lasts for the thread's life (abandoned at process exit, never uninitialised).
    let apartment = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok();
    if apartment.is_ok() {
        if let Ok(side) = OcrEngine::MaxImageDimension() {
            ENGINE_MAX_SIDE.store(side, Ordering::Release);
        }
    }
    let mut worker = Worker::default();
    loop {
        let job = {
            let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(job) = queue.pop_front() {
                    break job;
                }
                queue = shared.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
            }
        };
        if job.cancel.load(Ordering::Acquire) {
            continue;
        }
        let started = Instant::now();
        let mut outcome = match &apartment {
            Ok(()) => worker.recognize(job.input, &job.cancel),
            Err(error) => Some(failure(OcrError::Failed, "apartment", error)),
        };
        if job.cancel.load(Ordering::Acquire) {
            continue;
        }
        if let Some(outcome) = &mut outcome {
            outcome.ms = started.elapsed().as_secs_f64() * 1000.0;
        }
        if let Some(outcome) = outcome {
            (job.done)(outcome);
        }
    }
}

fn failure(error: OcrError, stage: &'static str, hresult: &Error) -> Outcome {
    Outcome {
        result: Err(error),
        ms: 0.0,
        recognize_ms: 0.0,
        language: String::new(),
        detail: Some((stage, hresult.code().0)),
    }
}

fn plain(error: OcrError, stage: &'static str) -> Outcome {
    Outcome {
        detail: Some((stage, 0)),
        ..failure(error, stage, &Error::empty())
    }
}

#[derive(Default)]
struct Worker {
    engine: Option<(OcrEngine, String)>,
    wic: Option<wic::Native>,
}

impl Worker {
    /// `None` when cancelled.
    fn recognize(&mut self, input: Input, cancel: &AtomicBool) -> Option<Outcome> {
        let (engine, language) = match self.engine() {
            Ok(engine) => engine,
            Err(outcome) => return Some(outcome),
        };
        let bitmap = match self.bitmap(input) {
            Ok(bitmap) => bitmap,
            Err(outcome) => return Some(outcome),
        };
        let size = [bitmap.1, bitmap.2];
        let software = match software_bitmap(&bitmap.0, size) {
            Ok(software) => software,
            Err(error) => return Some(failure(OcrError::Failed, "bitmap", &error)),
        };
        drop(bitmap);
        let started = Instant::now();
        let result = match recognize(&engine, &software, cancel) {
            Ok(Some(result)) => result,
            Ok(None) => return None,
            Err(error) => return Some(failure(OcrError::Failed, "recognize", &error)),
        };
        let recognize_ms = started.elapsed().as_secs_f64() * 1000.0;
        Some(match words(&result, size) {
            Ok(recognized) => Outcome {
                result: Ok(recognized),
                ms: 0.0,
                recognize_ms,
                language,
                detail: None,
            },
            Err(error) => failure(OcrError::Failed, "result", &error),
        })
    }

    fn engine(&mut self) -> Result<(OcrEngine, String), Outcome> {
        if FORCE_NO_LANGUAGE.load(Ordering::Acquire) {
            return Err(plain(OcrError::NoLanguage, "language"));
        }
        if let Some((engine, tag)) = &self.engine {
            return Ok((engine.clone(), tag.clone()));
        }
        let languages: Vec<Language> = OcrEngine::AvailableRecognizerLanguages()
            .map_err(|e| failure(OcrError::Failed, "languages", &e))?
            .into_iter()
            .collect();
        let tags: Vec<String> = languages
            .iter()
            .map(|language| {
                language
                    .LanguageTag()
                    .map(|t| t.to_string())
                    .unwrap_or_default()
            })
            .collect();
        let refs: Vec<&str> = tags.iter().map(String::as_str).collect();
        let mut profile = None;
        let pick = rules::choose_language(&refs, || {
            profile = OcrEngine::TryCreateFromUserProfileLanguages().ok();
            profile.is_some()
        });
        let engine = match pick {
            LanguagePick::Index(index) => OcrEngine::TryCreateFromLanguage(&languages[index]).ok(),
            LanguagePick::UserProfile => profile,
            LanguagePick::None => None,
        }
        .ok_or_else(|| plain(OcrError::NoLanguage, "language"))?;
        let tag = engine
            .RecognizerLanguage()
            .and_then(|language| language.LanguageTag())
            .map(|tag| tag.to_string())
            .unwrap_or_default();
        self.engine = Some((engine.clone(), tag.clone()));
        Ok((engine, tag))
    }

    /// Opaque, tightly packed BGRA (composited over white) and its size.
    fn bitmap(&mut self, input: Input) -> Result<(Vec<u8>, u32, u32), Outcome> {
        let side = max_side();
        match input {
            Input::Pixels {
                pixels,
                size,
                stride,
            } => {
                let [w, h] = size;
                if w == 0 || h == 0 || w > side || h > side {
                    return Err(plain(OcrError::InvalidPage, "size"));
                }
                opaque(&pixels, size, stride)
                    .map(|packed| (packed, w, h))
                    .ok_or_else(|| plain(OcrError::InvalidPage, "pixels"))
            }
            Input::Image(path) => {
                let bytes = std::fs::metadata(&path)
                    .map_err(|_| plain(OcrError::InvalidSource, "metadata"))?
                    .len();
                rules::check_file_size(bytes).map_err(|error| plain(error, "size"))?;
                let wic = match &mut self.wic {
                    Some(wic) => wic,
                    slot @ None => slot.insert(
                        wic::Native::preview().map_err(|e| failure(OcrError::Failed, "wic", &e))?,
                    ),
                };
                let decoded = wic
                    .decode_preview(&path, [side, side], MAX_PIXELS)
                    .map_err(|e| failure(OcrError::InvalidSource, "decode", &e))?;
                let b = decoded.bitmap;
                opaque(&b.pixels, [b.width, b.height], b.stride)
                    .map(|packed| (packed, b.width, b.height))
                    .ok_or_else(|| plain(OcrError::InvalidSource, "pixels"))
            }
        }
    }
}

/// Premultiplied BGRA over white, alpha 255, rows packed. `None` if the buffer is short.
fn opaque(pixels: &[u8], [w, h]: [u32; 2], stride: u32) -> Option<Vec<u8>> {
    let row = w as usize * 4;
    let stride = stride as usize;
    if w == 0 || h == 0 || stride < row || pixels.len() < stride * (h as usize - 1) + row {
        return None;
    }
    let mut out = Vec::with_capacity(row * h as usize);
    for source in pixels.chunks(stride).take(h as usize) {
        let source = &source[..row];
        let (colors, _) = source.as_chunks::<4>();
        // Most PDF rows are already opaque; keep their BGRA bytes as rendered.
        if colors.iter().all(|px| px[3] == 255) {
            out.extend_from_slice(source);
            continue;
        }
        for px in colors {
            let white = 255 - px[3];
            out.extend_from_slice(&[
                px[0].saturating_add(white),
                px[1].saturating_add(white),
                px[2].saturating_add(white),
                255,
            ]);
        }
    }
    Some(out)
}

fn software_bitmap(packed: &[u8], [w, h]: [u32; 2]) -> windows::core::Result<SoftwareBitmap> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(packed)?;
    let buffer = writer.DetachBuffer()?;
    SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
        BitmapAlphaMode::Ignore,
    )
}

/// `Ok(None)` when cancelled.
fn recognize(
    engine: &OcrEngine,
    bitmap: &SoftwareBitmap,
    cancel: &AtomicBool,
) -> windows::core::Result<Option<windows::Media::Ocr::OcrResult>> {
    let operation = engine.RecognizeAsync(bitmap)?;
    let (tx, rx) = mpsc::channel();
    operation.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = tx.send(());
        Ok(())
    }))?;
    let mut cancelled = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(15)) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !cancelled && cancel.load(Ordering::Acquire) {
                    cancelled = true;
                    let _ = operation.Cancel();
                }
            }
        }
    }
    if cancelled && operation.Status()? != AsyncStatus::Completed {
        return Ok(None);
    }
    operation.GetResults().map(Some)
}

fn words(
    result: &windows::Media::Ocr::OcrResult,
    size: [u32; 2],
) -> windows::core::Result<Recognized> {
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let mut words = Vec::new();
        for word in line.Words()? {
            let r = word.BoundingRect()?;
            let text: HSTRING = word.Text()?;
            words.push(Word {
                text: text.to_string_lossy(),
                rect: [r.X, r.Y, r.X + r.Width, r.Y + r.Height],
            });
        }
        lines.push(words);
    }
    Ok(Recognized { lines, size })
}

#[cfg(test)]
mod tests {
    #[test]
    fn opaque_rows_copy_color_and_skip_stride_padding() {
        let pixels = [5, 10, 20, 255, 0, 0, 0, 0, 30, 40, 50, 255];
        assert_eq!(
            opaque(&pixels, [1, 2], 8).unwrap(),
            [5, 10, 20, 255, 30, 40, 50, 255]
        );
    }

    use super::opaque;

    #[test]
    fn premultiplied_pixels_are_composited_over_white_and_packed() {
        // 2 × 1 with stride 12: transparent, half-transparent black, padding.
        let pixels = [0, 0, 0, 0, 0, 0, 0, 128, 9, 9, 9, 9];
        let out = opaque(&pixels, [2, 1], 12).unwrap();
        assert_eq!(out, [255, 255, 255, 255, 127, 127, 127, 255]);
        assert!(opaque(&pixels, [4, 1], 12).is_none());
        assert!(opaque(&pixels[..4], [1, 2], 4).is_none());
    }
}
