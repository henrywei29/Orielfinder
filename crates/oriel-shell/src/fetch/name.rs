pub(super) fn suggested_name(disposition: Option<&str>, target: &str) -> String {
    let mut plain = None;
    let mut extended = None;
    let mut quoted = false;
    for item in disposition
        .unwrap_or_default()
        .split(|c| {
            if c == '"' {
                quoted = !quoted;
            }
            c == ';' && !quoted
        })
        .skip(1)
    {
        let Some((key, value)) = item.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if key.trim().eq_ignore_ascii_case("filename*") {
            let mut fields = value.splitn(3, '\'');
            let charset = fields.next().unwrap_or_default();
            if charset.eq_ignore_ascii_case("utf-8") {
                extended = fields.nth(1).and_then(decode).and_then(|s| safe_leaf(&s));
            }
        } else if key.trim().eq_ignore_ascii_case("filename") {
            plain = safe_leaf(value);
        }
    }
    extended
        .or(plain)
        .or_else(|| leaf_from_target(target))
        .unwrap_or_else(|| "download".to_owned())
}

pub(super) fn leaf_from_target(target: &str) -> Option<String> {
    let leaf = target.split('?').next()?.rsplit('/').next()?;
    safe_leaf(&decode(leaf)?)
}

fn decode(s: &str) -> Option<String> {
    let mut bytes = s.bytes();
    let mut result = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = (bytes.next()? as char).to_digit(16)?;
            let low = (bytes.next()? as char).to_digit(16)?;
            result.push((high * 16 + low) as u8);
        } else {
            result.push(byte);
        }
    }
    String::from_utf8(result).ok()
}

pub fn safe_leaf(name: &str) -> Option<String> {
    let leaf: String = name
        .rsplit(['\\', '/'])
        .next()?
        .chars()
        .filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c))
        .collect();
    let leaf = leaf.trim_end_matches([' ', '.']);
    let stem = leaf.split('.').next()?.trim_end().to_ascii_uppercase();
    if leaf.is_empty()
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
        })
    {
        return None;
    }
    // Count UTF-16 units without splitting surrogate pairs.
    let (base, ext) = leaf
        .rfind('.')
        .filter(|i| leaf[*i..].encode_utf16().count() < 255)
        .map_or((leaf, ""), |i| leaf.split_at(i));
    let mut remaining = 255 - ext.encode_utf16().count();
    let mut name = String::new();
    for c in base.chars() {
        if remaining < c.len_utf16() {
            break;
        }
        name.push(c);
        remaining -= c.len_utf16();
    }
    name.push_str(ext);
    Some(name.trim_end_matches([' ', '.']).to_string())
}
