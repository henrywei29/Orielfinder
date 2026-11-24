use std::fmt::Write;

pub const HEX_LIMIT: usize = 512;

pub fn hex_lines(bytes: &[u8]) -> Vec<String> {
    bytes[..bytes.len().min(HEX_LIMIT)]
        .chunks(16)
        .enumerate()
        .map(|(i, row)| {
            let mut line = format!("{:08X}  ", i * 16);
            for col in 0..16 {
                if let Some(byte) = row.get(col) {
                    let _ = write!(line, "{byte:02X} ");
                } else {
                    line.push_str("   ");
                }
                if col == 7 {
                    line.push(' ');
                }
            }
            line.push(' ');
            line.extend(row.iter().map(|&b| {
                if (0x20..=0x7e).contains(&b) {
                    char::from(b)
                } else {
                    '.'
                }
            }));
            line
        })
        .collect()
}
