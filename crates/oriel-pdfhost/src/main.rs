#![windows_subsystem = "windows"]

mod export;
mod transport;
mod unicode;

use oriel_preview::pdf::{
    pixel_bytes, slot_range, ErrorCode, Frame, Message, Rotation, TextChar, MAX_PAGES,
    MAX_TEXT_CHARS,
};
use pdfium_render::prelude::*;
use std::{
    collections::HashMap,
    fs::File,
    io,
    os::windows::io::OwnedHandle,
    process::ExitCode,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
use transport::{integrity_rid, Mapping, PdfBytes};
use unicode::UnicodeMap;
use windows::Win32::System::{ProcessStatus::K32EmptyWorkingSet, Threading::GetCurrentProcess};

struct Document<'a> {
    pdf: PdfDocument<'a>,
    unicode: Option<UnicodeMap<'a>>,
    bytes: PdfBytes,
    _section: OwnedHandle,
}

#[derive(Default)]
struct Session<'a> {
    documents: HashMap<u64, Document<'a>>,
    pixels: Option<(Mapping, u32)>,
    exports: export::Exports<'a>,
}

impl<'a> Session<'a> {
    fn request(&mut self, message: Message, library: &'a Pdfium) -> Result<Message, ErrorCode> {
        use Message::*;
        match message {
            Open {
                doc_id,
                section,
                section_len,
            } => {
                // SAFETY: the parent transferred an owned section with FILE_MAP_READ.
                let section = unsafe { transport::take_handle(section) };
                if self.documents.contains_key(&doc_id) {
                    return Err(ErrorCode::Internal);
                }
                let bytes = PdfBytes::new(&section, section_len as usize)
                    .map_err(|_| ErrorCode::Internal)?;
                let pdf = library
                    .load_pdf_from_reader(io::Cursor::new(bytes.clone()), None)
                    .map_err(open_error)?;
                let pages = pdf.pages();
                let count = u32::try_from(pages.len()).map_err(|_| ErrorCode::Corrupt)?;
                if count > MAX_PAGES {
                    return Err(ErrorCode::TooLarge);
                }
                let mut sizes = Vec::with_capacity(count as usize);
                for i in 0..pages.len() {
                    let rect = pages.page_size(i).map_err(|_| ErrorCode::Corrupt)?;
                    let size = [rect.width().value, rect.height().value];
                    if !size.into_iter().all(|v| v.is_finite() && v > 0.0) {
                        return Err(ErrorCode::Corrupt);
                    }
                    sizes.push(size);
                }
                self.documents.insert(
                    doc_id,
                    Document {
                        pdf,
                        unicode: None,
                        bytes,
                        _section: section,
                    },
                );
                Ok(Opened { pages: sizes })
            }
            PixelSection {
                section,
                slot_bytes,
            } => {
                // SAFETY: the parent transferred an owned section with writable mapping rights.
                let handle = unsafe { transport::take_handle(section) };
                let pixels = Mapping::new(&handle, 2 * slot_bytes as usize, true)
                    .map_err(|_| ErrorCode::Internal)?;
                self.pixels = Some((pixels, slot_bytes));
                Ok(Ack)
            }
            Render {
                doc_id,
                page,
                size,
                rotation,
                slot,
            } => {
                let page = find_page(&self.documents, doc_id, page)?;
                let (pixels, capacity) = self.pixels.as_mut().ok_or(ErrorCode::Internal)?;
                let range = slot_range(
                    slot,
                    *capacity,
                    pixel_bytes(size).ok_or(ErrorCode::Internal)?,
                )
                .ok_or(ErrorCode::Internal)?;
                let [w, h] = size.map(|side| side as i32);
                let rotation = match rotation {
                    Rotation::R0 => PdfPageRenderRotation::None,
                    Rotation::R90 => PdfPageRenderRotation::Degrees90,
                    Rotation::R180 => PdfPageRenderRotation::Degrees180,
                    Rotation::R270 => PdfPageRenderRotation::Degrees270,
                };
                let output = pixels.output(range).ok_or(ErrorCode::Internal)?;
                let mut bitmap = PdfBitmap::from_bytes(w, h, PdfBitmapFormat::BGRA, output)
                    .map_err(|_| ErrorCode::Internal)?;
                page.render_into_bitmap_with_config(
                    &mut bitmap,
                    &PdfRenderConfig::new()
                        .set_fixed_size(w, h)
                        .rotate(rotation, false)
                        .set_format(PdfBitmapFormat::BGRA)
                        .set_reverse_byte_order(false)
                        .set_clear_color(PdfColor::WHITE)
                        .render_annotations(true)
                        .use_lcd_text_rendering(false),
                )
                .map_err(|_| ErrorCode::Internal)?;
                Ok(Rendered {
                    slot,
                    size,
                    stride: size[0] * 4,
                })
            }
            Text { doc_id, page } => {
                let doc = self.documents.get_mut(&doc_id).ok_or(ErrorCode::Internal)?;
                let index = page.try_into().map_err(|_| ErrorCode::Internal)?;
                let page = doc.pdf.pages().get(index).map_err(|_| ErrorCode::Corrupt)?;
                // v2: boxes in displayed-page points (crop box and /Rotate applied).
                let frame = export::page_frame(&page).ok_or(ErrorCode::Corrupt)?;
                let text = page.text().map_err(|_| ErrorCode::Internal)?;
                let chars = text.chars();
                let count = chars.len();
                if count > MAX_TEXT_CHARS {
                    return Err(ErrorCode::TooLarge);
                }
                if count == 0 {
                    return Ok(TextReply { chars: Vec::new() });
                }
                if doc.unicode.is_none() {
                    doc.unicode = Some(UnicodeMap::open(library, doc.bytes.clone())?);
                }
                let flags = doc
                    .unicode
                    .as_ref()
                    .ok_or(ErrorCode::Internal)?
                    .flags(index, count)?;
                let chars = chars
                    .iter()
                    .zip(flags)
                    .map(|(ch, unicode_error)| {
                        let unicode = ch.unicode_char().filter(|c| *c != '\0');
                        let bounds = ch
                            .loose_bounds()
                            .or_else(|_| ch.tight_bounds())
                            .ok()
                            .map(|b| {
                                [
                                    b.left().value,
                                    b.bottom().value,
                                    b.right().value,
                                    b.top().value,
                                ]
                            })
                            .filter(|[l, b, r, t]| {
                                [l, b, r, t].into_iter().all(|v| v.is_finite()) && l <= r && b <= t
                            })
                            .map(|bounds| frame.char_box(bounds))
                            .filter(|[l, t, r, b]| {
                                [l, t, r, b].into_iter().all(|v| v.is_finite()) && l <= r && t <= b
                            });
                        TextChar {
                            unicode,
                            bounds,
                            generated: ch.is_generated().unwrap_or(false),
                            unicode_error: unicode_error || unicode.is_none(),
                        }
                    })
                    .collect();
                Ok(TextReply { chars })
            }
            Close { doc_id } => {
                self.documents.remove(&doc_id);
                Ok(Ack)
            }
            ExportOpen {
                export_id,
                section,
                section_len,
                rebuild,
            } => self
                .exports
                .open(library, export_id, section, section_len, rebuild)
                .map(|pages| Opened { pages }),
            ExportImage {
                export_id,
                section,
                size,
                page,
            } => self
                .exports
                .image(library, export_id, section, size, page)
                .map(|pages| Opened { pages }),
            ExportAnnotate {
                export_id,
                page,
                section,
                len,
            } => self
                .exports
                .annotate(export_id, page, section, len)
                .map(|()| Ack),
            ExportRender {
                export_id,
                page,
                size,
                section,
            } => self
                .exports
                .render(export_id, page, size, section)
                .map(|()| Ack),
            ExportReplace {
                export_id,
                page,
                size,
                section,
            } => self
                .exports
                .replace(export_id, page, size, section)
                .map(|()| Ack),
            ExportFlatten { export_id, page } => {
                self.exports.flatten(export_id, page).map(|()| Ack)
            }
            ExportSave { export_id } => self.exports.save(export_id).map(|len| ExportSaved { len }),
            ExportRead {
                export_id,
                section,
                len,
            } => self.exports.read(export_id, section, len).map(|()| Ack),
            ExportClose { export_id } => {
                self.exports.close(export_id);
                Ok(Ack)
            }
            UnknownRequest(_) | Crash | Hang => Err(ErrorCode::Unsupported),
            _ => Err(ErrorCode::Internal),
        }
    }
}

fn open_error(error: PdfiumError) -> ErrorCode {
    match error {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            ErrorCode::Password
        }
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::SecurityError) => {
            ErrorCode::Unsupported
        }
        _ => ErrorCode::Corrupt,
    }
}

fn find_page<'a>(
    documents: &'a HashMap<u64, Document<'_>>,
    id: u64,
    page: u32,
) -> Result<PdfPage<'a>, ErrorCode> {
    let doc = documents.get(&id).ok_or(ErrorCode::Internal)?;
    doc.pdf
        .pages()
        .get(page.try_into().map_err(|_| ErrorCode::Internal)?)
        .map_err(|_| ErrorCode::Corrupt)
}

#[derive(Default)]
struct IdleTrim {
    deadline: Mutex<Option<Instant>>,
    changed: Condvar,
}

impl IdleTrim {
    fn start() -> Option<Arc<Self>> {
        let idle = Arc::new(Self::default());
        let worker = idle.clone();
        // Detached for the life of the host. Quit and pipe EOF never wait for it.
        std::thread::Builder::new()
            .name("pdf-idle-trim".into())
            .spawn(move || worker.run())
            .ok()?;
        Some(idle)
    }

    fn set(&self, deadline: Option<Instant>) {
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = deadline;
        self.changed.notify_one();
    }

    fn run(&self) {
        let mut deadline = self.deadline.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            deadline = self
                .changed
                .wait_while(deadline, |deadline| deadline.is_none())
                .unwrap_or_else(|e| e.into_inner());
            let remaining = deadline.unwrap_or_else(Instant::now) - Instant::now();
            if remaining.is_zero() {
                // Hold the lock so a request cannot start during the trim.
                // SAFETY: GetCurrentProcess returns a borrowed pseudo-handle to this host.
                let _ = unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
                *deadline = None;
            } else {
                deadline = self
                    .changed
                    .wait_timeout(deadline, remaining)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        }
    }
}

fn serve(mut pipe: File, library: &Pdfium, allow_test: bool) -> io::Result<()> {
    let mut session = Session::default();
    let idle = IdleTrim::start();
    loop {
        let frame = Frame::read_from(&mut pipe)?;
        let message = match frame.message {
            Message::Quit => {
                return Frame {
                    req_id: frame.req_id,
                    message: Message::Ack,
                }
                .write_to(&mut pipe)
            }
            Message::Crash if allow_test => std::process::abort(),
            message => {
                if let Some(idle) = &idle {
                    idle.set(None);
                }
                if allow_test && message == Message::Hang {
                    loop {
                        std::thread::park();
                    }
                }
                session
                    .request(message, library)
                    .unwrap_or_else(Message::Error)
            }
        };
        Frame {
            req_id: frame.req_id,
            message,
        }
        .write_to(&mut pipe)?;
        if let Some(idle) = &idle {
            idle.set(Some(Instant::now() + Duration::from_secs(5)));
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (mut pipe, allow_test) = transport::start()?;
    let integrity_rid = integrity_rid()?;
    let dll = std::env::current_exe()?.with_file_name("pdfium.dll");
    let bindings = match Pdfium::bind_to_library(&dll) {
        Ok(bindings) => bindings,
        Err(error) => {
            let mut os_error = 0;
            if let PdfiumError::LoadLibraryError(error) = &error {
                // libloading's Windows error formats the underlying Win32 number in Debug.
                if let Some(source) = std::error::Error::source(error) {
                    os_error = format!("{source:?}").parse().unwrap_or_default();
                }
            }
            Frame {
                req_id: 0,
                message: Message::InitFailed {
                    integrity_rid,
                    os_error,
                },
            }
            .write_to(&mut pipe)?;
            return Err(error.into());
        }
    };
    let library = Pdfium::new(bindings);
    Frame {
        req_id: 0,
        message: Message::Ready { integrity_rid },
    }
    .write_to(&mut pipe)?;
    match serve(pipe, &library, allow_test) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof
            ) =>
        {
            Ok(())
        }
        result => Ok(result?),
    }
}

fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
