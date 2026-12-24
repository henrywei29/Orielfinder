# Vendored PDFium for Windows x64

The DLL comes from the [bblanchon/pdfium-binaries Chromium 8138 release](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium/8138).
The upstream asset is `pdfium-win-x64.tgz` (4,031,929 bytes, SHA-256
`8d48973e…afa8a5`). PDFium uses the BSD 3-Clause license in `LICENSE`.
Bundled third-party licenses are in `licenses/`.

The DLL lives in `x64/` because the repository ignores directories named `bin/`.
The Dev build reads the unique DLL entry in `SHA256SUMS`, compares it with
PowerShell's SHA-256 `Get-FileHash` result, and fails on a missing or mismatched
entry before copying the DLL beside the PDF host executable.
