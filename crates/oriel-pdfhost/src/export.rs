//! Export documents (M6.8): private copies the host edits and saves. The host never
//! opens a file — the PDF arrives in a read-only section, pixels in sections the
//! client sized, and the saved bytes go back through a client-provided section.
use crate::transport::{take_handle, Mapping, PdfBytes};
use oriel_preview::{
    annotate::{
        geometry::PageFrame,
        vector::{self, PathOp, Vector},
    },
    pdf::{image_bytes, pixel_bytes, ErrorCode, MAX_EXPORT_BYTES},
};
use pdfium_render::prelude::*;
use std::{collections::HashMap, io, os::windows::io::OwnedHandle};

pub struct Export<'a> {
    pdf: PdfDocument<'a>,
    /// Rebuilt exports keep the source copy alive while pages are imported / replaced.
    _source: Option<PdfDocument<'a>>,
    _bytes: Option<PdfBytes>,
    rebuilt: bool,
    saved: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct Exports<'a>(HashMap<u64, Export<'a>>);

fn internal<T>(_: T) -> ErrorCode {
    ErrorCode::Internal
}

/// Effective page box and `/Rotate` exactly as PDFium displays the page.
pub fn page_frame(page: &PdfPage<'_>) -> Option<PageFrame> {
    let bounds = page.boundaries().bounding().ok()?.bounds;
    let rotation = match page.rotation().ok()? {
        PdfPageRenderRotation::None => 0,
        PdfPageRenderRotation::Degrees90 => 90,
        PdfPageRenderRotation::Degrees180 => 180,
        PdfPageRenderRotation::Degrees270 => 270,
    };
    PageFrame::new(
        [
            bounds.left().value,
            bounds.bottom().value,
            bounds.right().value,
            bounds.top().value,
        ],
        rotation,
    )
}

fn sizes(pdf: &PdfDocument<'_>) -> Result<Vec<[f32; 2]>, ErrorCode> {
    let pages = pdf.pages();
    (0..pages.len())
        .map(|i| {
            let rect = pages.page_size(i).map_err(|_| ErrorCode::Corrupt)?;
            Ok([rect.width().value, rect.height().value])
        })
        .collect()
}

fn section_bytes(section: u64, len: usize, writable: bool) -> Result<Mapping, ErrorCode> {
    // SAFETY: the parent transferred an owned section handle with the matching access.
    let handle: OwnedHandle = unsafe { take_handle(section) };
    Mapping::new(&handle, len, writable).map_err(internal)
}

fn color(rgba: u32) -> PdfColor {
    let [r, g, b, a] = rgba.to_be_bytes();
    PdfColor::new(r, g, b, a)
}

impl<'a> Exports<'a> {
    fn get(&mut self, id: u64) -> Result<&mut Export<'a>, ErrorCode> {
        self.0.get_mut(&id).ok_or(ErrorCode::Internal)
    }

    pub fn open(
        &mut self,
        library: &'a Pdfium,
        id: u64,
        section: u64,
        len: u32,
        rebuild: bool,
    ) -> Result<Vec<[f32; 2]>, ErrorCode> {
        // SAFETY: the parent transferred an owned read-only section.
        let handle = unsafe { take_handle(section) };
        if self.0.contains_key(&id) {
            return Err(ErrorCode::Internal);
        }
        let bytes = PdfBytes::new(&handle, len as usize).map_err(internal)?;
        let source = library
            .load_pdf_from_reader(io::Cursor::new(bytes.clone()), None)
            .map_err(|_| ErrorCode::Corrupt)?;
        let (pdf, source) = if rebuild {
            let mut pdf = library.create_new_pdf().map_err(internal)?;
            let count = source.pages().len();
            if count > 0 {
                pdf.pages_mut()
                    .copy_page_range_from_document(&source, 0..=count - 1, 0)
                    .map_err(internal)?;
            }
            (pdf, Some(source))
        } else {
            (source, None)
        };
        let sizes = sizes(&pdf)?;
        self.0.insert(
            id,
            Export {
                pdf,
                _source: source,
                _bytes: Some(bytes),
                rebuilt: rebuild,
                saved: None,
            },
        );
        Ok(sizes)
    }

    pub fn image(
        &mut self,
        library: &'a Pdfium,
        id: u64,
        section: u64,
        size: [u32; 2],
        page: [f32; 2],
    ) -> Result<Vec<[f32; 2]>, ErrorCode> {
        let len = image_bytes(size).ok_or(ErrorCode::Internal)? as usize;
        let mut mapping = section_bytes(section, len, true)?;
        if self.0.contains_key(&id) {
            return Err(ErrorCode::Internal);
        }
        let mut pdf = library.create_new_pdf().map_err(internal)?;
        let pixels = mapping.output(0..len).ok_or(ErrorCode::Internal)?;
        image_page(&mut pdf, 0, size, page, pixels, PdfBitmapFormat::BGRA)?;
        let sizes = sizes(&pdf)?;
        self.0.insert(
            id,
            Export {
                pdf,
                _source: None,
                _bytes: None,
                rebuilt: true,
                saved: None,
            },
        );
        Ok(sizes)
    }

    pub fn annotate(
        &mut self,
        id: u64,
        page: u32,
        section: u64,
        len: u32,
    ) -> Result<(), ErrorCode> {
        let mapping = section_bytes(section, len as usize, false)?;
        let export = self.get(id)?;
        let items = vector::decode(mapping.input()).map_err(|_| ErrorCode::Corrupt)?;
        let index = page.try_into().map_err(internal)?;
        let mut page = export
            .pdf
            .pages()
            .get(index)
            .map_err(|_| ErrorCode::Corrupt)?;
        let frame = page_frame(&page).ok_or(ErrorCode::Corrupt)?;
        let display_width = frame.display_size()[0];
        let point = |p: [f32; 2]| {
            let [x, y] = frame.to_page(p);
            (PdfPoints::new(x), PdfPoints::new(y))
        };
        page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        for item in items {
            let path = match &item {
                Vector::Stroke {
                    rgba,
                    width,
                    closed,
                    points,
                } => {
                    let (x, y) = point(points[0]);
                    let mut path = PdfPagePathObject::new(
                        &export.pdf,
                        x,
                        y,
                        Some(color(*rgba)),
                        Some(PdfPoints::new(width * display_width)),
                        None,
                    )
                    .map_err(internal)?;
                    path.set_line_cap(PdfPageObjectLineCap::Round)
                        .map_err(internal)?;
                    path.set_line_join(PdfPageObjectLineJoin::Round)
                        .map_err(internal)?;
                    for &p in &points[1..] {
                        let (x, y) = point(p);
                        path.line_to(x, y).map_err(internal)?;
                    }
                    if *closed {
                        path.close_path().map_err(internal)?;
                    }
                    path
                }
                Vector::Fill { rgba, ops } => {
                    let PathOp::Move(first) = ops[0] else {
                        return Err(ErrorCode::Corrupt);
                    };
                    let (x, y) = point(first);
                    let mut path =
                        PdfPagePathObject::new(&export.pdf, x, y, None, None, Some(color(*rgba)))
                            .map_err(internal)?;
                    path.set_fill_and_stroke_mode(PdfPathFillMode::Winding, false)
                        .map_err(internal)?;
                    for op in &ops[1..] {
                        match *op {
                            PathOp::Move(p) => {
                                let (x, y) = point(p);
                                path.move_to(x, y)
                            }
                            PathOp::Line(p) => {
                                let (x, y) = point(p);
                                path.line_to(x, y)
                            }
                            PathOp::Cubic(a, b, c) => {
                                let ((ax, ay), (bx, by), (cx, cy)) = (point(a), point(b), point(c));
                                path.bezier_to(cx, cy, ax, ay, bx, by)
                            }
                            PathOp::Close => path.close_path(),
                        }
                        .map_err(internal)?;
                    }
                    path
                }
            };
            page.objects_mut().add_path_object(path).map_err(internal)?;
        }
        page.regenerate_content().map_err(internal)
    }

    pub fn render(
        &mut self,
        id: u64,
        page: u32,
        size: [u32; 2],
        section: u64,
    ) -> Result<(), ErrorCode> {
        let len = pixel_bytes(size).ok_or(ErrorCode::Internal)? as usize;
        let mut mapping = section_bytes(section, len, true)?;
        let export = self.get(id)?;
        let index = page.try_into().map_err(internal)?;
        let page = export
            .pdf
            .pages()
            .get(index)
            .map_err(|_| ErrorCode::Corrupt)?;
        let [w, h] = size.map(|v| v as i32);
        let output = mapping.output(0..len).ok_or(ErrorCode::Internal)?;
        let mut bitmap =
            PdfBitmap::from_bytes(w, h, PdfBitmapFormat::BGRA, output).map_err(internal)?;
        page.render_into_bitmap_with_config(
            &mut bitmap,
            &PdfRenderConfig::new()
                .set_fixed_size(w, h)
                .set_format(PdfBitmapFormat::BGRA)
                .set_reverse_byte_order(false)
                .set_clear_color(PdfColor::WHITE)
                .render_annotations(true)
                .use_lcd_text_rendering(false),
        )
        .map_err(internal)
    }

    /// Replaces the page with a new page of the same displayed size that holds only
    /// the image: no text, vectors, annotations or links of the old page survive.
    pub fn replace(
        &mut self,
        id: u64,
        page: u32,
        size: [u32; 2],
        section: u64,
    ) -> Result<(), ErrorCode> {
        let len = pixel_bytes(size).ok_or(ErrorCode::Internal)? as usize;
        let mut mapping = section_bytes(section, len, true)?;
        let export = self.get(id)?;
        if !export.rebuilt {
            return Err(ErrorCode::Unsupported);
        }
        let index: PdfPageIndex = page.try_into().map_err(internal)?;
        let old = export
            .pdf
            .pages()
            .get(index)
            .map_err(|_| ErrorCode::Corrupt)?;
        let display = page_frame(&old).ok_or(ErrorCode::Corrupt)?.display_size();
        drop(old);
        let pixels = mapping.output(0..len).ok_or(ErrorCode::Internal)?;
        image_page(
            &mut export.pdf,
            index,
            size,
            display,
            pixels,
            PdfBitmapFormat::BGRx,
        )?;
        let old = export
            .pdf
            .pages()
            .get(index + 1)
            .map_err(|_| ErrorCode::Corrupt)?;
        old.delete().map_err(internal)
    }

    pub fn flatten(&mut self, id: u64, page: u32) -> Result<(), ErrorCode> {
        let export = self.get(id)?;
        let index = page.try_into().map_err(internal)?;
        let mut page = export
            .pdf
            .pages()
            .get(index)
            .map_err(|_| ErrorCode::Corrupt)?;
        page.flatten().map_err(internal)
    }

    pub fn save(&mut self, id: u64) -> Result<u32, ErrorCode> {
        let export = self.get(id)?;
        let bytes = export.pdf.save_to_bytes().map_err(internal)?;
        let len = u32::try_from(bytes.len())
            .ok()
            .filter(|len| (1..=MAX_EXPORT_BYTES).contains(len))
            .ok_or(ErrorCode::TooLarge)?;
        export.saved = Some(bytes);
        Ok(len)
    }

    pub fn read(&mut self, id: u64, section: u64, len: u32) -> Result<(), ErrorCode> {
        let mut mapping = section_bytes(section, len as usize, true)?;
        let export = self.get(id)?;
        let saved = export.saved.take().ok_or(ErrorCode::Internal)?;
        if saved.len() != len as usize {
            return Err(ErrorCode::Internal);
        }
        mapping
            .output(0..saved.len())
            .ok_or(ErrorCode::Internal)?
            .copy_from_slice(&saved);
        Ok(())
    }

    pub fn close(&mut self, id: u64) {
        self.0.remove(&id);
    }
}

/// Inserts a page of `page` points at `index` showing `pixels` stretched over it.
fn image_page(
    pdf: &mut PdfDocument<'_>,
    index: PdfPageIndex,
    size: [u32; 2],
    page: [f32; 2],
    pixels: &mut [u8],
    format: PdfBitmapFormat,
) -> Result<(), ErrorCode> {
    let [w, h] = size.map(|v| v as i32);
    let bitmap = PdfBitmap::from_bytes(w, h, format, pixels).map_err(internal)?;
    let mut image = PdfPageImageObject::new(pdf).map_err(internal)?;
    image.set_bitmap(&bitmap).map_err(internal)?;
    image
        .transform(page[0], 0.0, 0.0, page[1], 0.0, 0.0)
        .map_err(internal)?;
    let mut target = pdf
        .pages_mut()
        .create_page_at_index(
            PdfPagePaperSize::Custom(PdfPoints::new(page[0]), PdfPoints::new(page[1])),
            index,
        )
        .map_err(internal)?;
    target
        .objects_mut()
        .add_image_object(image)
        .map_err(internal)?;
    Ok(())
}
