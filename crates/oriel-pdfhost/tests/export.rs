//! M6.8 export opcodes against the real PDFium host (desktop, debug builds).
#![cfg(debug_assertions)]

use oriel_preview::annotate::vector::{encode, Vector};
use oriel_shell::pdf::{
    snapshot::Snapshot, DocHandle, ErrorCode, Event, Output, Owner, PdfError, PdfHost, Rotation,
    Source, Ticket,
};
use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, OnceLock},
    time::{Duration, SystemTime},
};

const OWNER: Owner = Owner {
    window: 23,
    pane: 4,
    generation: 1,
};
const WAIT: Duration = Duration::from_secs(20);

fn binary() -> PathBuf {
    static HOST: OnceLock<PathBuf> = OnceLock::new();
    HOST.get_or_init(|| {
        let exe = PathBuf::from(env!("CARGO_BIN_EXE_OrielFolderDev-PdfHost"));
        let dll = exe.with_file_name("pdfium.dll");
        let vendor =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium-8138/x64/pdfium.dll");
        if !dll.is_file() {
            fs::copy(vendor, dll).unwrap();
        }
        exe
    })
    .clone()
}

/// Page 1: media 400 × 300, crop [50 20 350 280], /Rotate 90, text "Secret", a printable
/// blue square annotation with an appearance stream. Page 2: plain "Public". /Info has
/// a title that a rebuilt (rasterised) export must drop.
fn fixture() -> Vec<u8> {
    let secret = "BT /F1 18 Tf 60 200 Td (Secret) Tj ET\n";
    let public = "BT /F1 18 Tf 40 200 Td (Public) Tj ET\n";
    let square = "0 0 1 rg 0 0 40 40 re f\n";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /CropBox [50 20 350 280] /Rotate 90 /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R /Annots [8 0 R] >>".into(),
        format!("<< /Length {} >>\nstream\n{secret}endstream", secret.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Resources << /Font << /F1 5 0 R >> >> /Contents 7 0 R >>".into(),
        format!("<< /Length {} >>\nstream\n{public}endstream", public.len()),
        "<< /Type /Annot /Subtype /Square /Rect [250 200 290 240] /F 4 /AP << /N 9 0 R >> >>".into(),
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 40 40] /Length {} >>\nstream\n{square}endstream",
            square.len()
        ),
        "<< /Title (Secret Title) >>".into(),
    ];
    let mut pdf = "%PDF-1.7\n".to_string();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", i + 1).unwrap();
    }
    let xref = pdf.len();
    let count = objects.len() + 1;
    pdf.push_str(&format!("xref\n0 {count}\n0000000000 65535 f \n"));
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        pdf,
        "trailer\n<< /Size {count} /Root 1 0 R /Info 10 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    )
    .unwrap();
    pdf.into_bytes()
}

struct Viewer {
    doc: DocHandle,
    rx: mpsc::Receiver<Event>,
    pages: Vec<[f32; 2]>,
}

impl Viewer {
    fn open(host: &PdfHost, source: Source) -> Self {
        let (tx, rx) = mpsc::channel();
        let doc = host
            .open(
                source,
                OWNER,
                Arc::new(move |event| {
                    let _ = tx.send(event);
                }),
            )
            .unwrap();
        let ticket = doc.open_ticket();
        let mut viewer = Self {
            doc,
            rx,
            pages: Vec::new(),
        };
        let Output::Opened { pages } = viewer.result(ticket).unwrap() else {
            panic!("pages");
        };
        viewer.pages = pages;
        viewer
    }

    fn result(&self, ticket: Ticket) -> Result<Output, PdfError> {
        loop {
            let event = self.rx.recv_timeout(WAIT).expect("PDF callback");
            if event.ticket == Some(ticket) {
                return event.result;
            }
        }
    }

    /// Page pixels at 2 px / pt (displayed orientation).
    fn render(&self, host: &PdfHost, page: u32) -> ([u32; 2], Vec<u8>) {
        let [w, h] = self.pages[page as usize];
        let bound = [(w * 2.) as u32, (h * 2.) as u32];
        let ticket = host.render(&self.doc, page, bound, Rotation::R0).unwrap();
        let Output::Rendered { bitmap, .. } = self.result(ticket).unwrap() else {
            panic!("pixels");
        };
        ([bitmap.width, bitmap.height], bitmap.pixels.to_vec())
    }

    fn text(&self, host: &PdfHost, page: u32) -> Vec<oriel_shell::pdf::TextChar> {
        let ticket = host.text(&self.doc, page).unwrap();
        let Output::Text { chars, .. } = self.result(ticket).unwrap() else {
            panic!("text");
        };
        chars
    }
}

fn pixel(size: [u32; 2], pixels: &[u8], [u, v]: [f32; 2]) -> [u8; 4] {
    let x = ((u * size[0] as f32) as u32).min(size[0] - 1);
    let y = ((v * size[1] as f32) as u32).min(size[1] - 1);
    let i = ((y * size[0] + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn red(p: [u8; 4]) -> bool {
    p[2] > 200 && p[1] < 80 && p[0] < 80
}

fn dark_in(size: [u32; 2], pixels: &[u8], [l, t, r, b]: [f32; 4]) -> bool {
    let (x0, x1) = ((l * 2.) as u32, (r * 2.).ceil() as u32);
    let (y0, y1) = ((t * 2.) as u32, (b * 2.).ceil() as u32);
    (y0..y1.min(size[1])).any(|y| {
        (x0..x1.min(size[0])).any(|x| {
            let i = ((y * size[0] + x) * 4) as usize;
            pixels[i..i + 3].iter().all(|&v| v < 128)
        })
    })
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("build/m68-tests");
        fs::create_dir_all(&base).unwrap();
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = base.join(format!(
            "{}-{stamp}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        // Private, uniquely created test tree.
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn text_boxes_are_displayed_points_and_line_up_with_the_render() {
    let host = PdfHost::for_test(binary(), false).unwrap();
    let viewer = Viewer::open(&host, Source::Bytes(fixture()));
    // Rotated page: crop 300 × 260 shown as 260 wide × 300 tall.
    assert_eq!(viewer.pages[0], [260., 300.]);
    let chars = viewer.text(&host, 0);
    assert_eq!(
        chars.iter().filter_map(|c| c.unicode).collect::<String>(),
        "Secret"
    );
    let (size, pixels) = viewer.render(&host, 0);
    for ch in chars
        .iter()
        .filter(|c| c.unicode.is_some_and(char::is_alphabetic))
    {
        let [l, t, r, b] = ch.bounds.unwrap();
        assert!(l >= 0. && t >= 0. && r <= 260. && b <= 300., "{ch:?}");
        assert!(dark_in(size, &pixels, [l, t, r, b]), "glyph under {ch:?}");
    }
}

#[test]
fn vector_export_keeps_text_and_metadata_and_maps_rotated_pages() {
    let host = PdfHost::for_test(binary(), false).unwrap();
    let dir = Dir::new();
    let file = dir.0.join("source.pdf");
    let original = fixture();
    fs::write(&file, &original).unwrap();
    let root = dir.0.join("preview-cache-v2");
    let viewer = Viewer::open(
        &host,
        Source::Snapshot(Snapshot::create(&root, &file).unwrap()),
    );
    let export = host.export_document(&viewer.doc, false).unwrap();
    assert_eq!(export.pages(), viewer.pages);
    let frame = Vector::Stroke {
        rgba: 0xFF0000FF,
        width: 0.02,
        closed: true,
        points: vec![[0.1, 0.1], [0.4, 0.1], [0.4, 0.3], [0.1, 0.3]],
    };
    export.annotate(0, &encode(&[frame])).unwrap();
    export.flatten(0).unwrap();
    // Malformed payloads are rejected, the export stays usable.
    assert!(matches!(
        export.annotate(0, b"OINK\x01\x00\xff\xff\xff\xff"),
        Err(PdfError::Document(ErrorCode::Corrupt))
    ));
    assert!(matches!(
        export.annotate(9, &encode(&[])),
        Err(PdfError::InvalidPage)
    ));
    let saved = export.save().unwrap();
    drop(export);
    assert!(contains(&saved, b"Secret Title"), "metadata kept");
    let copy = Viewer::open(&host, Source::Bytes(saved));
    assert_eq!(copy.pages, viewer.pages);
    let (size, pixels) = copy.render(&host, 0);
    // Left edge of the rectangle, at the displayed position.
    assert!(
        red(pixel(size, &pixels, [0.1, 0.2])),
        "{:?}",
        pixel(size, &pixels, [0.1, 0.2])
    );
    assert!(red(pixel(size, &pixels, [0.25, 0.1])));
    assert!(
        !red(pixel(size, &pixels, [0.25, 0.2])),
        "inside stays clear"
    );
    assert!(!red(pixel(size, &pixels, [0.7, 0.7])));
    assert_eq!(
        copy.text(&host, 0)
            .iter()
            .filter_map(|c| c.unicode)
            .collect::<String>(),
        "Secret"
    );
    assert_eq!(fs::read(&file).unwrap(), original, "source untouched");
}

#[test]
fn rasterised_page_has_no_text_and_rebuild_drops_metadata() {
    let host = PdfHost::for_test(binary(), false).unwrap();
    let viewer = Viewer::open(&host, Source::Bytes(fixture()));
    let export = host.export_document(&viewer.doc, true).unwrap();
    let size = oriel_preview::annotate::geometry::raster_size(export.pages()[0]);
    assert_eq!(size, [520, 600]);
    let mut pixels = export.render(0, size).unwrap();
    // The blue appearance square is part of the raster.
    assert!(pixels.chunks(4).any(|p| p[0] > 200 && p[2] < 60));
    // Simulate the app's burn: black out the top half.
    let half = pixels.len() / 2;
    for p in pixels[..half].chunks_mut(4) {
        p.copy_from_slice(&[0x11, 0x11, 0x11, 255]);
    }
    export.replace(0, size, &pixels).unwrap();
    assert!(matches!(
        export.replace(0, size, &pixels[4..]),
        Err(PdfError::InvalidSize)
    ));
    let saved = export.save().unwrap();
    drop(export);
    assert!(!contains(&saved, b"Secret Title"), "metadata dropped");
    assert!(!contains(&saved, b"(Secret)"), "page text gone");
    let copy = Viewer::open(&host, Source::Bytes(saved));
    assert_eq!(copy.pages, viewer.pages, "page sizes kept");
    assert!(
        copy.text(&host, 0).is_empty(),
        "rasterised page has no text"
    );
    assert_eq!(
        copy.text(&host, 1)
            .iter()
            .filter_map(|c| c.unicode)
            .collect::<String>(),
        "Public"
    );
    let (size, pixels) = copy.render(&host, 0);
    let top = pixel(size, &pixels, [0.5, 0.2]);
    assert!(top[..3].iter().all(|&v| v < 40), "{top:?}");

    // A copy (not rebuilt) cannot replace pages.
    let plain = host.export_document(&viewer.doc, false).unwrap();
    assert!(matches!(
        plain.replace(0, [4, 4], &[0; 64]),
        Err(PdfError::Document(ErrorCode::Unsupported))
    ));
}

#[test]
fn image_export_builds_a_one_page_pdf() {
    let host = PdfHost::for_test(binary(), false).unwrap();
    // 4 × 2 straight BGRA: left half red, right half green.
    let mut pixels = Vec::new();
    for _ in 0..2 {
        for x in 0..4 {
            pixels.extend(if x < 2 {
                [0, 0, 255, 255]
            } else {
                [0, 255, 0, 255]
            });
        }
    }
    let export = host.export_image(&pixels, [4, 2], [300., 150.]).unwrap();
    assert_eq!(export.pages(), [[300., 150.]]);
    let dot = Vector::Stroke {
        rgba: 0x0000FFFF,
        width: 0.05,
        closed: false,
        points: vec![[0.5, 0.1], [0.5, 0.9]],
    };
    export.annotate(0, &encode(&[dot])).unwrap();
    assert!(host.export_image(&pixels[4..], [4, 2], [3., 1.]).is_err());
    let saved = export.save().unwrap();
    let copy = Viewer::open(&host, Source::Bytes(saved));
    assert_eq!(copy.pages, [[300., 150.]]);
    let (size, rendered) = copy.render(&host, 0);
    assert!(red(pixel(size, &rendered, [0.2, 0.5])));
    let green = pixel(size, &rendered, [0.85, 0.5]);
    assert!(green[1] > 200 && green[2] < 80, "{green:?}");
    let blue = pixel(size, &rendered, [0.5, 0.5]);
    assert!(blue[0] > 200 && blue[2] < 80, "{blue:?}");
}
