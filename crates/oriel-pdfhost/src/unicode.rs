//! pdfium-render 0.9.5 exposes generated-character flags and boxes through
//! PdfPageText. Its text-page handle is private, so a lazy second PDFium view
//! of the same section supplies the native Unicode-mapping flags.
use super::transport::PdfBytes;
use oriel_preview::pdf::ErrorCode;
use pdfium_render::prelude::{Pdfium, PdfiumLibraryBindings, PdfiumLibraryBindingsAccessor};
use std::{ffi::c_void, ptr::NonNull};

pub struct UnicodeMap<'a> {
    bindings: &'a dyn PdfiumLibraryBindings,
    document: NonNull<c_void>,
    _bytes: PdfBytes,
}

impl<'a> UnicodeMap<'a> {
    pub fn open(library: &'a Pdfium, bytes: PdfBytes) -> Result<Self, ErrorCode> {
        let bindings = library.bindings();
        // SAFETY: the returned handle never outlives the pinned read-only mapping
        // owned by this struct. All calls occur on the host main thread.
        let document = unsafe { bindings.FPDF_LoadMemDocument64(bytes.as_ref(), None) };
        let document = NonNull::new(document.cast()).ok_or(ErrorCode::Internal)?;
        Ok(Self {
            bindings,
            document,
            _bytes: bytes,
        })
    }

    pub fn flags(&self, index: i32, expected: usize) -> Result<Vec<bool>, ErrorCode> {
        // SAFETY: the PDFium document is live, page index and count have already
        // been checked by the main reader, and both temporary handles are closed
        // here in reverse creation order on every successful acquisition.
        unsafe {
            let page = self
                .bindings
                .FPDF_LoadPage(self.document.as_ptr().cast(), index);
            if page.is_null() {
                return Err(ErrorCode::Internal);
            }
            let text = self.bindings.FPDFText_LoadPage(page);
            let result = if text.is_null() {
                Err(ErrorCode::Internal)
            } else {
                let count = self.bindings.FPDFText_CountChars(text);
                let result = if usize::try_from(count).ok() == Some(expected) {
                    Ok((0..count)
                        .map(|i| self.bindings.FPDFText_HasUnicodeMapError(text, i) != 0)
                        .collect())
                } else {
                    Err(ErrorCode::Internal)
                };
                self.bindings.FPDFText_ClosePage(text);
                result
            };
            self.bindings.FPDF_ClosePage(page);
            result
        }
    }
}

impl Drop for UnicodeMap<'_> {
    fn drop(&mut self) {
        // SAFETY: owns this PDFium handle and the backing mapping is still live.
        unsafe {
            self.bindings
                .FPDF_CloseDocument(self.document.as_ptr().cast())
        }
    }
}
