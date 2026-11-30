//! Desktop-only (`--ignored`): recognises a generated "scanned" page — text drawn into
//! a bitmap with GDI — through the real `oriel-ocr` worker at the PDF OCR size.
use oriel_preview::ocr::{page_bound, text_chars, Recognized};
use oriel_shell::ocr::{self, Input, Job, Outcome};
use std::{
    sync::{atomic::AtomicBool, mpsc, Arc},
    time::Duration,
};
use windows::{core::PCWSTR, Win32::Graphics::Gdi::*};

/// White A4 page with `lines` of black text (BGRA). Font, margins and line spacing
/// are specified at 2 px / pt and scaled to the requested render size.
fn page(lines: &[&str], size: [i32; 2], height: i32) -> Vec<u8> {
    let [w, h] = size;
    let scale = h as f32 / 1684.0;
    let px = |value| (value as f32 * scale).round() as i32;
    // SAFETY: every GDI object is created, selected and deleted in this function; the
    // DIB bits are copied out before the section is deleted.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, dib);
        let len = (w * h * 4) as usize;
        std::slice::from_raw_parts_mut(bits as *mut u8, len).fill(255);
        let face: Vec<u16> = "Microsoft YaHei".encode_utf16().chain([0]).collect();
        let font = CreateFontW(
            px(height),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            PCWSTR(face.as_ptr()),
        );
        let old_font = SelectObject(dc, font);
        SetTextColor(dc, windows::Win32::Foundation::COLORREF(0));
        SetBkMode(dc, TRANSPARENT);
        for (i, line) in lines.iter().enumerate() {
            let text: Vec<u16> = line.encode_utf16().collect();
            let _ = TextOutW(dc, px(80), px(80 + i as i32 * height * 2), &text);
        }
        let _ = GdiFlush();
        let mut pixels = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
        for px in pixels.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        SelectObject(dc, old_font);
        SelectObject(dc, old);
        let _ = DeleteObject(font);
        let _ = DeleteObject(dib);
        let _ = DeleteDC(dc);
        pixels
    }
}

fn recognise(pixels: Vec<u8>, size: [u32; 2]) -> Outcome {
    let (tx, rx) = mpsc::channel();
    ocr::submit(Job {
        owner: 1,
        input: Input::Pixels {
            pixels: pixels.into(),
            size,
            stride: size[0] * 4,
        },
        cancel: Arc::new(AtomicBool::new(false)),
        done: Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    })
    .unwrap();
    rx.recv_timeout(Duration::from_secs(30))
        .expect("OCR result")
}

fn joined(recognized: &Recognized) -> String {
    text_chars(recognized, recognized.size.map(|v| v as f32))
        .iter()
        .filter_map(|c| c.unicode)
        .collect()
}

#[test]
#[ignore = "desktop: needs an installed OCR language"]
fn recognises_generated_scanned_page() {
    let size = page_bound([595., 842.], ocr::max_side()).unwrap();
    let lines = [
        "OrielFolder scanned page 2026",
        "Quick Look OCR text layer",
        "扫描文件文字识别",
    ];
    let first = recognise(page(&lines, size.map(|v| v as i32), 44), size);
    let recognized = first.result.as_ref().expect("recognised");
    let text = joined(recognized);
    println!(
        "language={} words={} ms={:.1} recognize_ms={:.1} text={text:?}",
        first.language,
        recognized.word_count(),
        first.ms,
        first.recognize_ms
    );
    assert!(text.contains("scanned"), "{text}");
    assert!(text.contains("2026"), "{text}");
    assert!(text.contains("扫描"), "{text}");
    // Boxes are inside the bitmap and the first word sits near the drawn origin.
    let word = &recognized.lines[0][0];
    let scale = size[1] as f32 / 1684.0;
    assert!(
        (60. * scale..=120. * scale).contains(&word.rect[0]),
        "{:?}",
        word.rect
    );
}

#[test]
#[ignore = "desktop: needs an installed OCR language"]
fn dense_a4_preserves_text_and_reports_recognition_latency() {
    let size = page_bound([595., 842.], ocr::max_side()).unwrap();
    let dense: Vec<String> = (0..40)
        .map(|i| format!("Line {i:02} the quick brown fox jumps over the lazy dog 扫描"))
        .collect();
    let refs: Vec<&str> = dense.iter().map(String::as_str).collect();
    let pixels = page(&refs, size.map(|v| v as i32), 18);
    let _ = recognise(pixels.clone(), size);
    let mut engine = Vec::new();
    let mut jobs = Vec::new();
    let mut min_matched = 40;
    for _ in 0..5 {
        let outcome = recognise(pixels.clone(), size);
        let recognized = outcome.result.as_ref().expect("dense text recognised");
        let text = joined(recognized).to_lowercase();
        let matched = text
            .lines()
            .filter(|line| {
                let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
                compact.contains("thequickbrownfoxjumpsoverthelazydog")
            })
            .count();
        assert!(matched >= 36, "{size:?}: {matched} matching lines\n{text}");
        min_matched = min_matched.min(matched);
        engine.push(outcome.recognize_ms);
        jobs.push(outcome.ms);
    }
    engine.sort_by(f64::total_cmp);
    jobs.sort_by(f64::total_cmp);
    println!(
        "dense {}x{} lines={min_matched}/40 RecognizeAsync ms {engine:?} median {:.1}; job ms {jobs:?} median {:.1}",
        size[0], size[1], engine[2], jobs[2]
    );
}

#[test]
#[ignore = "desktop: needs an installed OCR language"]
fn cancelled_job_never_calls_back_and_newest_wins() {
    let size = [1190, 1684];
    let pixels = page(&["cancel me"], size.map(|v| v as i32), 44);
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(true));
    let tx_cancelled = tx.clone();
    ocr::submit(Job {
        owner: 7,
        input: Input::Pixels {
            pixels: pixels.clone().into(),
            size,
            stride: size[0] * 4,
        },
        cancel,
        done: Box::new(move |_| {
            let _ = tx_cancelled.send("cancelled");
        }),
    })
    .unwrap();
    ocr::submit(Job {
        owner: 7,
        input: Input::Pixels {
            pixels: pixels.into(),
            size,
            stride: size[0] * 4,
        },
        cancel: Arc::new(AtomicBool::new(false)),
        done: Box::new(move |_| {
            let _ = tx.send("newest");
        }),
    })
    .unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(30)), Ok("newest"));
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
}
