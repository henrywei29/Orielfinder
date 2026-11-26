//! Export sessions (M6.8) over the shared PDF host. Every call blocks the calling
//! thread until the IO worker has the reply — call it from an export worker, never
//! from a UI thread. Large data travels in sections: annotation vectors and pixels
//! into the host, rendered pages and the saved PDF out of it.
use super::{section::Section, Command, DocHandle, PdfError, PdfHost, Queue};
use std::sync::{atomic::Ordering, mpsc};

pub(super) enum ExportOp {
    Open {
        doc: u64,
        rebuild: bool,
    },
    Image {
        pixels: Section,
        size: [u32; 2],
        page: [f32; 2],
    },
    Annotate {
        page: u32,
        data: Section,
    },
    Render {
        page: u32,
        size: [u32; 2],
    },
    Replace {
        page: u32,
        size: [u32; 2],
        pixels: Section,
    },
    Flatten {
        page: u32,
    },
    Save,
    Close,
}

pub(super) enum ExportReply {
    Opened(Vec<[f32; 2]>),
    Bytes(Vec<u8>),
    Done,
}

pub(super) struct ExportJob {
    pub id: u64,
    pub op: ExportOp,
    pub reply: Option<mpsc::Sender<Result<ExportReply, PdfError>>>,
}

/// An export whose open is queued; dropping it without waiting still frees the copy.
pub struct PendingExport {
    export: Option<Export>,
    rx: mpsc::Receiver<Result<ExportReply, PdfError>>,
}

impl PendingExport {
    pub fn wait(mut self) -> Result<Export, PdfError> {
        let reply = self.rx.recv().map_err(|_| PdfError::HostUnavailable)?;
        let mut export = self.export.take().ok_or(PdfError::HostUnavailable)?;
        match reply? {
            ExportReply::Opened(pages) if !pages.is_empty() => {
                export.pages = pages;
                Ok(export)
            }
            _ => Err(PdfError::HostLost),
        }
    }
}

/// A private, editable copy inside the host. Dropping it frees the host copy.
pub struct Export {
    id: u64,
    queue: Queue,
    pages: Vec<[f32; 2]>,
}

fn source(error: std::io::Error) -> PdfError {
    PdfError::Source(error)
}

fn call(queue: &Queue, id: u64, op: ExportOp) -> Result<ExportReply, PdfError> {
    let (tx, rx) = mpsc::channel();
    queue.send(Command::Export(Box::new(ExportJob {
        id,
        op,
        reply: Some(tx),
    })))?;
    rx.recv().map_err(|_| PdfError::HostUnavailable)?
}

impl PdfHost {
    fn export_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    fn start_export(&self, op: ExportOp) -> Result<Export, PdfError> {
        let id = self.export_id();
        match call(&self.queue, id, op)? {
            ExportReply::Opened(pages) if !pages.is_empty() => Ok(Export {
                id,
                queue: self.queue.clone(),
                pages,
            }),
            _ => Err(PdfError::HostLost),
        }
    }

    /// Queues a copy of the open document (its retained source bytes) without waiting.
    /// The open runs before any later `Close` of `doc` (one FIFO queue), so the user
    /// may switch files right after; [`PendingExport::wait`] on a worker. With
    /// `rebuild` the copy is a new document with the pages imported — no metadata or
    /// attachments — and pages may be replaced by images.
    pub fn begin_export(&self, doc: &DocHandle, rebuild: bool) -> Result<PendingExport, PdfError> {
        if !std::sync::Arc::ptr_eq(&self.queue.control, &doc.queue.control) {
            return Err(PdfError::HostUnavailable);
        }
        let id = self.export_id();
        let (tx, rx) = mpsc::channel();
        self.queue.send(Command::Export(Box::new(ExportJob {
            id,
            op: ExportOp::Open {
                doc: doc.id(),
                rebuild,
            },
            reply: Some(tx),
        })))?;
        Ok(PendingExport {
            export: Some(Export {
                id,
                queue: self.queue.clone(),
                pages: Vec::new(),
            }),
            rx,
        })
    }

    /// Blocking [`Self::begin_export`] + [`PendingExport::wait`].
    pub fn export_document(&self, doc: &DocHandle, rebuild: bool) -> Result<Export, PdfError> {
        self.begin_export(doc, rebuild)?.wait()
    }

    /// One-page document showing straight-alpha BGRA `pixels` on a page of `page` points.
    pub fn export_image(
        &self,
        pixels: &[u8],
        size: [u32; 2],
        page: [f32; 2],
    ) -> Result<Export, PdfError> {
        let expected = oriel_preview::pdf::image_bytes(size).ok_or(PdfError::InvalidSize)?;
        if pixels.len() != expected as usize {
            return Err(PdfError::InvalidSize);
        }
        let pixels = Section::from_bytes(pixels).map_err(source)?;
        self.start_export(ExportOp::Image { pixels, size, page })
    }
}

impl Export {
    /// Displayed page sizes in points.
    pub fn pages(&self) -> &[[f32; 2]] {
        &self.pages
    }

    fn call(&self, op: ExportOp) -> Result<ExportReply, PdfError> {
        call(&self.queue, self.id, op)
    }

    fn page(&self, page: u32) -> Result<(), PdfError> {
        if (page as usize) < self.pages.len() {
            Ok(())
        } else {
            Err(PdfError::InvalidPage)
        }
    }

    /// Adds encoded `annotate::vector` items to a page.
    pub fn annotate(&self, page: u32, data: &[u8]) -> Result<(), PdfError> {
        self.page(page)?;
        let data = Section::from_bytes(data).map_err(source)?;
        match self.call(ExportOp::Annotate { page, data })? {
            ExportReply::Done => Ok(()),
            _ => Err(PdfError::HostLost),
        }
    }

    /// Opaque BGRA pixels of the page at `size` (white background, annotations drawn).
    pub fn render(&self, page: u32, size: [u32; 2]) -> Result<Vec<u8>, PdfError> {
        self.page(page)?;
        oriel_preview::pdf::pixel_bytes(size).ok_or(PdfError::InvalidSize)?;
        match self.call(ExportOp::Render { page, size })? {
            ExportReply::Bytes(bytes) => Ok(bytes),
            _ => Err(PdfError::HostLost),
        }
    }

    /// Replaces a page with an image-only page (rebuilt exports only).
    pub fn replace(&self, page: u32, size: [u32; 2], pixels: &[u8]) -> Result<(), PdfError> {
        self.page(page)?;
        let expected = oriel_preview::pdf::pixel_bytes(size).ok_or(PdfError::InvalidSize)?;
        if pixels.len() != expected as usize {
            return Err(PdfError::InvalidSize);
        }
        let pixels = Section::from_bytes(pixels).map_err(source)?;
        match self.call(ExportOp::Replace { page, size, pixels })? {
            ExportReply::Done => Ok(()),
            _ => Err(PdfError::HostLost),
        }
    }

    pub fn flatten(&self, page: u32) -> Result<(), PdfError> {
        self.page(page)?;
        match self.call(ExportOp::Flatten { page })? {
            ExportReply::Done => Ok(()),
            _ => Err(PdfError::HostLost),
        }
    }

    /// The complete saved PDF.
    pub fn save(&self) -> Result<Vec<u8>, PdfError> {
        match self.call(ExportOp::Save)? {
            ExportReply::Bytes(bytes) if bytes.starts_with(b"%PDF-") => Ok(bytes),
            _ => Err(PdfError::HostLost),
        }
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        let _ = self.queue.send(Command::Export(Box::new(ExportJob {
            id: self.id,
            op: ExportOp::Close,
            reply: None,
        })));
    }
}
