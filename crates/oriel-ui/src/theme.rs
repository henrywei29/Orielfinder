//! Minimal light palette; caption retains its frozen M1.2 painting path.
pub const SURFACE: u32 = 0xFFFFFF;
pub const TOOLBAR: u32 = 0xF5F6F8;
pub const TEXT: u32 = 0x1F2937;
pub const BUTTON: u32 = 0xE8ECF2;
pub const HOVER: u32 = 0xDCE5F2;
pub const PRESSED: u32 = 0xC8D8EE;
pub const BORDER: u32 = 0xCAD1DC;
pub const FOCUS: u32 = 0x005FB8;
/// Odd-row stripe (03 §14, `OrielFolderBgLayer2Brush` of the light palette).
pub const ZEBRA: u32 = 0xF4F6F9;
static HIGH_CONTRAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set by the window from SPI_GETHIGHCONTRAST (startup and WM_SETTINGCHANGE).
pub fn set_high_contrast(on: bool) {
    HIGH_CONTRAST.store(on, std::sync::atomic::Ordering::Relaxed);
}
/// Zebra stripes are off in high-contrast mode (03 §14).
pub fn zebra_enabled() -> bool {
    !HIGH_CONTRAST.load(std::sync::atomic::Ordering::Relaxed)
}
