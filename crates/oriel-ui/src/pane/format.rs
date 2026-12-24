//! Formatting policy. Native locale/time-zone conversion lives in window/browse.
use oriel_core::catalogue::{current, Key};
pub fn size(bytes: u64, folder: bool, separator: &str) -> String {
    if folder {
        return String::new();
    }
    let mut out = grouped(bytes.div_ceil(1024), separator);
    out.push(' ');
    out.push_str(current(Key::Unit_KB));
    out
}
/// Integer with the locale thousands separator every three digits.
pub fn grouped(value: u64, separator: &str) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(separator);
        }
        out.push(c);
    }
    out
}
/// Status-bar size (02 §8.1): `n B` below 1 KB, otherwise 1024-based with one
/// decimal (KB/MB/GB/TB) and the locale decimal separator.
pub fn short_size(bytes: u64, decimal: &str) -> String {
    const UNITS: [Key; 5] = [
        Key::Unit_KB,
        Key::Unit_MB,
        Key::Unit_GB,
        Key::Unit_TB,
        Key::Unit_PB,
    ];
    if bytes < 1024 {
        return format!("{bytes} {}", current(Key::Unit_B));
    }
    let mut unit = 0;
    let mut scaled = bytes as f64 / 1024.0;
    while scaled >= 1024.0 && unit + 1 < UNITS.len() {
        scaled /= 1024.0;
        unit += 1;
    }
    let tenths = (scaled * 10.0).round() as u64;
    format!(
        "{}{decimal}{} {}",
        tenths / 10,
        tenths % 10,
        current(UNITS[unit])
    )
}
/// Computed folder size (03 §5.6, spec 13): `0 B`, else 1024-based with at most
/// two decimals (trailing zeros dropped), B / KB / MB / GB / TB.
pub fn folder_size(bytes: u64, decimal: &str) -> String {
    const UNITS: [Key; 5] = [
        Key::Unit_B,
        Key::Unit_KB,
        Key::Unit_MB,
        Key::Unit_GB,
        Key::Unit_TB,
    ];
    let mut unit = 0;
    let mut scaled = bytes as f64;
    while scaled >= 1024.0 && unit + 1 < UNITS.len() {
        scaled /= 1024.0;
        unit += 1;
    }
    let hundredths = (scaled * 100.0).round() as u64;
    let (whole, fraction) = (hundredths / 100, hundredths % 100);
    match fraction {
        0 => format!("{whole} {}", current(UNITS[unit])),
        f if f % 10 == 0 => format!("{whole}{decimal}{} {}", f / 10, current(UNITS[unit])),
        f => format!("{whole}{decimal}{f:02} {}", current(UNITS[unit])),
    }
}
pub fn date_parts(date: &str, time: &str) -> String {
    [date, time]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
