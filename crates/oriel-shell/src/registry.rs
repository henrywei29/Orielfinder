//! Reading the registry.

use windows::{
    core::{HSTRING, PCWSTR},
    Win32::System::Registry::{RegGetValueW, HKEY, RRF_RT_REG_SZ},
};

const MAX_TEXT_BYTES: u32 = 64 * 1024;

/// `None` as the `value` is the default value of the key. Variables like `%ProgramFiles%`
/// are already replaced.
pub(crate) fn read_text(root: HKEY, key: &str, value: Option<&str>) -> Option<String> {
    let key = HSTRING::from(key);
    let value = value.map(HSTRING::from);
    let value = value
        .as_ref()
        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let mut bytes = 0u32;
    // SAFETY: asks only for the size. The names are terminated.
    let size = unsafe {
        RegGetValueW(
            root,
            &key,
            value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if size.is_err() || !(2..=MAX_TEXT_BYTES).contains(&bytes) {
        return None;
    }
    let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: the buffer has at least `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            root,
            &key,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let end = buffer.iter().position(|&unit| unit == 0);
    let text = String::from_utf16_lossy(&buffer[..end.unwrap_or(buffer.len())]);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
