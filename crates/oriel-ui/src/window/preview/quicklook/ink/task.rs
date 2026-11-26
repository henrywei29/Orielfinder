//! The copy / export worker (08 §6.5–6.6). Runs off the UI thread; the PDF host does
//! the PDF editing, this thread burns rasterised pages and writes `marked-files`.
use super::{mark, Annotation, WM_INK_READY};
use crate::window::platform;
use oriel_preview::{
    annotate::{
        geometry,
        vector::{self, PathOp, Vector},
        Tool,
    },
    pdf::MAX_IMAGE_PIXELS,
};
use oriel_render::{InkMark, OutlineOp};
use oriel_shell::{
    marked,
    pdf::{Export, PdfHost, PendingExport},
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicIsize, Ordering},
        mpsc, Arc,
    },
    time::Instant,
};
use windows::Win32::Foundation::HWND;

pub(in crate::window::preview::quicklook) enum Job {
    Pdf {
        pending: PendingExport,
        items: Vec<Annotation>,
        stem: String,
    },
    Image {
        path: PathBuf,
        turns: u8,
        items: Vec<Annotation>,
        stem: String,
        copy: bool,
    },
}

pub(in crate::window::preview::quicklook) enum Outcome {
    Exported {
        path: PathBuf,
        ms: f64,
        pages: usize,
        rasterized: usize,
    },
    Copied {
        ms: f64,
        size: [u32; 2],
    },
    Failed(String),
}

pub(super) fn spawn(job: Job, slot: Arc<AtomicIsize>) -> std::io::Result<mpsc::Receiver<Outcome>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("oriel-ink-export".into())
        .spawn(move || {
            let started = Instant::now();
            let outcome = match job {
                Job::Pdf {
                    pending,
                    items,
                    stem,
                } => pdf(pending, &items, &stem, started),
                Job::Image {
                    path,
                    turns,
                    items,
                    stem,
                    copy,
                } => image(&path, turns, &items, &stem, copy, started),
            }
            .unwrap_or_else(Outcome::Failed);
            let _ = tx.send(outcome);
            let hwnd = slot.load(Ordering::Acquire);
            if hwnd != 0 {
                let _ = platform::post(HWND(hwnd as *mut _), WM_INK_READY);
            }
        })?;
    Ok(rx)
}

fn text(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

/// Vector items of one page: pens, highlighters, rectangles and text as glyph paths.
fn vectors<'a>(items: impl Iterator<Item = &'a Annotation>, aspect: f32) -> Vec<Vector> {
    items
        .filter_map(|item| {
            if item.tool != Tool::Text {
                return vector::from_annotation(item, 1.0 / aspect);
            }
            let rgba = vector::rgba(item.color, item.alpha());
            if rgba & 0xFF == 0 {
                return None;
            }
            let [u, v] = item.points.first().copied()?;
            let size = geometry::text_size(item.width, 1.0);
            let outline = oriel_render::text_outline(&item.text, [u, v * aspect], size).ok()?;
            let back = |[x, y]: [f32; 2]| [x, y / aspect];
            let ops: Vec<_> = outline
                .into_iter()
                .map(|op| match op {
                    OutlineOp::Move(p) => PathOp::Move(back(p)),
                    OutlineOp::Line(p) => PathOp::Line(back(p)),
                    OutlineOp::Cubic(a, b, c) => PathOp::Cubic(back(a), back(b), back(c)),
                    OutlineOp::Close => PathOp::Close,
                })
                .collect();
            (!ops.is_empty()).then_some(Vector::Fill { rgba, ops })
        })
        .collect()
}

fn annotate(export: &Export, page: u32, items: &[&Annotation], aspect: f32) -> Result<(), String> {
    let vectors = vectors(items.iter().copied(), aspect);
    if !vectors.is_empty() {
        export
            .annotate(page, &vector::encode(&vectors))
            .map_err(text)?;
    }
    Ok(())
}

fn pdf(
    pending: PendingExport,
    items: &[Annotation],
    stem: &str,
    started: Instant,
) -> Result<Outcome, String> {
    let export = pending.wait().map_err(text)?;
    let sizes = export.pages().to_vec();
    let mut pages: BTreeMap<u32, Vec<&Annotation>> = BTreeMap::new();
    for item in items {
        pages.entry(item.page).or_default().push(item);
    }
    let mut rasterized = 0;
    for (page, items) in pages {
        let Some(&[w, h]) = sizes.get(page as usize) else {
            continue;
        };
        let aspect = h / w;
        if items.iter().any(|item| item.tool.mask()) {
            // Masked page: render, burn every mark in order, replace by an image page
            // so nothing under the masks survives.
            let size = geometry::raster_size([w, h]);
            let mut pixels = export.render(page, size).map_err(text)?;
            let marks: Vec<InkMark> = items.iter().map(|item| mark(item, aspect)).collect();
            oriel_render::burn(&mut pixels, size, &marks).map_err(text)?;
            export.replace(page, size, &pixels).map_err(text)?;
            rasterized += 1;
        } else {
            annotate(&export, page, &items, aspect)?;
            export.flatten(page).map_err(text)?;
        }
    }
    let bytes = export.save().map_err(text)?;
    drop(export);
    let root = marked::marked_files_root().map_err(text)?;
    let path = marked::write_export(&root, stem, &bytes).map_err(text)?;
    Ok(Outcome::Exported {
        path,
        ms: started.elapsed().as_secs_f64() * 1000.0,
        pages: sizes.len(),
        rasterized,
    })
}

fn image(
    path: &std::path::Path,
    turns: u8,
    items: &[Annotation],
    stem: &str,
    copy: bool,
    started: Instant,
) -> Result<Outcome, String> {
    let decoded = marked::decode_full(path, u64::from(MAX_IMAGE_PIXELS)).map_err(text)?;
    let size = [decoded.width, decoded.height];
    let row = (size[0] * 4) as usize;
    let mut pixels = Vec::with_capacity(row * size[1] as usize);
    for y in 0..size[1] as usize {
        let from = y * decoded.stride as usize;
        pixels.extend_from_slice(decoded.pixels.get(from..from + row).ok_or("short image")?);
    }
    drop(decoded);
    let aspect = size[1] as f32 / size[0].max(1) as f32;
    let masked = items.iter().any(|item| item.tool.mask());
    if copy || masked || !turns.is_multiple_of(4) {
        let marks: Vec<InkMark> = items.iter().map(|item| mark(item, aspect)).collect();
        oriel_render::burn(&mut pixels, size, &marks).map_err(text)?;
        let (mut pixels, size) = oriel_render::rotate_quarter(&pixels, size, turns);
        oriel_render::unpremultiply(&mut pixels);
        if copy {
            marked::set_clipboard_image(&pixels, size).map_err(text)?;
            return Ok(Outcome::Copied {
                ms: started.elapsed().as_secs_f64() * 1000.0,
                size,
            });
        }
        let host = PdfHost::global().map_err(text)?;
        let export = host
            .export_image(&pixels, size, geometry::image_page_size(size))
            .map_err(text)?;
        return finish(export, stem, started, 1);
    }
    oriel_render::unpremultiply(&mut pixels);
    let host = PdfHost::global().map_err(text)?;
    let export = host
        .export_image(&pixels, size, geometry::image_page_size(size))
        .map_err(text)?;
    let refs: Vec<_> = items.iter().collect();
    annotate(&export, 0, &refs, aspect)?;
    finish(export, stem, started, 0)
}

fn finish(
    export: Export,
    stem: &str,
    started: Instant,
    rasterized: usize,
) -> Result<Outcome, String> {
    let bytes = export.save().map_err(text)?;
    drop(export);
    let root = marked::marked_files_root().map_err(text)?;
    let path = marked::write_export(&root, stem, &bytes).map_err(text)?;
    Ok(Outcome::Exported {
        path,
        ms: started.elapsed().as_secs_f64() * 1000.0,
        pages: 1,
        rasterized,
    })
}
