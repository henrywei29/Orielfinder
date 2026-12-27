//! Lists of two texts in the settings: `[["left","right"], …]`.

/// Entries that `read` does not understand are left out, and so is what is no pair of texts.
/// `None` if it is no list at all.
pub(crate) fn from_json<T>(json: &str, read: impl Fn([&str; 2]) -> Option<T>) -> Option<Vec<T>> {
    let entries: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;
    let read_entry = |entry| {
        let [left, right]: [String; 2] = serde_json::from_value(entry).ok()?;
        read([&left, &right])
    };
    Some(entries.into_iter().filter_map(read_entry).collect())
}

pub(crate) fn to_json<'a>(pairs: impl Iterator<Item = [&'a str; 2]>) -> String {
    serde_json::json!(pairs.collect::<Vec<_>>()).to_string()
}
