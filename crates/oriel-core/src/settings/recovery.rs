//! Preserve bad input before recovering complete top-level critical values.
use super::*;

pub(super) fn recover(path: &Path, bytes: &[u8]) -> io::Result<(Settings, Option<String>)> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let backup = path.with_file_name(format!("settings.json.corrupt-{stamp}"));
    // If preservation fails, the caller disables saving; never overwrite the input.
    fs::rename(path, &backup)?;
    let mut warning = format!("corrupt settings preserved at {}", backup.display());
    if let Err(e) = retain_three(path.parent().unwrap_or_else(|| Path::new(".")), false) {
        warning.push_str(&format!("; corrupt backup retention: {e}"));
    }
    let mut settings = Settings::default();
    let mut rest = bytes;
    let skip = |s: &mut &[u8]| {
        *s = s.trim_ascii_start();
    };
    skip(&mut rest);
    if rest.first() == Some(&b'{') {
        rest = &rest[1..];
        loop {
            skip(&mut rest);
            let mut keys = serde_json::Deserializer::from_slice(rest).into_iter::<Value>();
            let Some(Ok(Value::String(key))) = keys.next() else {
                break;
            };
            rest = &rest[keys.byte_offset()..];
            skip(&mut rest);
            if rest.first() != Some(&b':') {
                break;
            }
            rest = &rest[1..];
            let mut values = serde_json::Deserializer::from_slice(rest).into_iter::<Value>();
            let Some(Ok(value)) = values.next() else {
                break;
            };
            rest = &rest[values.byte_offset()..];
            if matches!(key.as_str(), "Theme" | "Language") && value.is_string()
                || matches!(key.as_str(), "OnboardingCompleted" | "OnboardingDisabled")
                    && value.is_boolean()
            {
                settings.set_json(&key, value);
            }
            skip(&mut rest);
            if rest.first() != Some(&b',') {
                break;
            }
            rest = &rest[1..];
        }
    }
    settings.base = settings.values.clone();
    Ok((settings, Some(warning)))
}

pub(super) fn backup_newer(path: &Path, version: u64) -> io::Result<()> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let backup = path.with_file_name(format!("settings.json.v{version}-{stamp}"));
    let mut input = fs::File::open(path)?;
    let mut output = fs::File::create_new(&backup)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    crate::log::warn(&format!(
        "Newer settings version {version} preserved at {}",
        backup.display()
    ));
    if let Err(e) = retain_three(path.parent().unwrap_or_else(|| Path::new(".")), true) {
        crate::log::warn(&format!("Settings version backup retention failed: {e}"));
    }
    Ok(())
}

fn retain_three(root: &Path, newer: bool) -> io::Result<()> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            if let Some(stamp) = entry
                .file_name()
                .to_str()
                .and_then(|s| {
                    if !newer {
                        return s.strip_prefix("settings.json.corrupt-");
                    }
                    let (version, stamp) = s.strip_prefix("settings.json.v")?.split_once('-')?;
                    (!version.is_empty() && version.bytes().all(|b| b.is_ascii_digit()))
                        .then_some(stamp)
                })
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse::<u128>().ok())
            {
                files.push((stamp, entry.path()));
            }
        }
    }
    files.sort_unstable();
    let remove = files.len().saturating_sub(3);
    for (_, path) in files.into_iter().take(remove) {
        fs::remove_file(path)?;
    }
    Ok(())
}
