//! Minimal light palette; caption retains its frozen M1.2 painting path.
use std::sync::atomic::{AtomicU32, Ordering};

pub const SURFACE: u32 = 0xFFFFFF;
pub const TOOLBAR: u32 = 0xF5F6F8;
pub const SIDEBAR: u32 = 0xF3F5F9;
pub const TEXT: u32 = 0x1F2937;
pub const TEXT_TERTIARY: u32 = 0x8A8A92;
pub const BUTTON: u32 = 0xE8ECF2;
pub const HOVER: u32 = 0xDCE5F2;
pub const PRESSED: u32 = 0xC8D8EE;
pub const SELECTION: u32 = 0xDCE6F4;
pub const BORDER: u32 = 0xCAD1DC;
pub const TAB_FOLDER: u32 = 0xFFD54F;
pub const FOCUS: u32 = 0x005FB8;
/// Odd-row stripe (03 §14, `OrielFolderBgLayer2Brush` of the light palette).
pub const ZEBRA: u32 = 0xF4F6F9;
// An RGB color never uses the upper byte, so black remains a valid highlight.
const HIGH_CONTRAST_OFF: u32 = u32::MAX;
static HIGH_CONTRAST: AtomicU32 = AtomicU32::new(HIGH_CONTRAST_OFF);

pub(crate) fn set_high_contrast(highlight: Option<u32>) {
    HIGH_CONTRAST.store(highlight.unwrap_or(HIGH_CONTRAST_OFF), Ordering::Relaxed);
}

pub(crate) fn marquee_highlight() -> Option<u32> {
    let color = HIGH_CONTRAST.load(Ordering::Relaxed);
    (color != HIGH_CONTRAST_OFF).then_some(color)
}
/// Zebra stripes are off in high-contrast mode (03 §14).
pub fn zebra_enabled() -> bool {
    marquee_highlight().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_contrast_marquee_uses_the_current_highlight_color() {
        assert_eq!(marquee_highlight(), None);
        assert!(zebra_enabled());

        set_high_contrast(Some(0xA0D200));
        assert_eq!(marquee_highlight(), Some(0xA0D200));
        assert!(!zebra_enabled());

        set_high_contrast(Some(0));
        assert_eq!(marquee_highlight(), Some(0));
        assert!(!zebra_enabled());

        set_high_contrast(None);
        assert_eq!(marquee_highlight(), None);
        assert!(zebra_enabled());
    }
}
