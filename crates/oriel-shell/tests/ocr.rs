//! Desktop-only (`--ignored`): recognises a generated "scanned" page — text drawn into
//! a bitmap with GDI — through the real `oriel-ocr` worker, and times a 1700 px page.
use oriel_preview::ocr::{text_chars, Recognized};
use oriel_shell::ocr::{self, Input, Job, Outcome};
use std::{
    sync::{atomic::AtomicBool, mpsc, Arc},
    time::Duration,
};
use windows::{core::PCWSTR, Win32::Graphics::Gdi::*};

/// White A4-ish page at 2 px / pt (1190 × 1684) with `lines` of black text (BGRA).
fn page(lines: &[&str], size: [i32; 2], height: i32) -> Vec<u8> {
    let [w, h] = size;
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
            height,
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
            let _ = TextOutW(dc, 80, 80 + i as i32 * height * 2, &text);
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
    let size = [1190, 1684];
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
    assert!(
        word.rect[0] >= 60. && word.rect[0] <= 120.,
        "{:?}",
        word.rect
    );

    // Budget page: 40 dense lines; median of 5 warm runs of RecognizeAsync.
    let dense: Vec<String> = (0..40)
        .map(|i| format!("Line {i:02} the quick brown fox jumps over the lazy dog 扫描"))
        .collect();
    let refs: Vec<&str> = dense.iter().map(String::as_str).collect();
    let pixels = page(&refs, size.map(|v| v as i32), 18);
    let mut times: Vec<f64> = (0..5)
        .map(|_| {
            let outcome = recognise(pixels.clone(), size);
            assert!(outcome.result.is_ok());
            outcome.ms
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("dense 1190x1684 job ms: {times:?} median {:.1}", times[2]);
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
