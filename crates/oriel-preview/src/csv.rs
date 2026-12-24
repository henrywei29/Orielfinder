//! Quick Look CSV/TSV table model. The caller supplies the decoded text.

pub const MAX_DATA_ROWS: usize = 200;

#[derive(Debug, PartialEq, Eq)]
pub struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footer {
    pub displayed: usize,
    pub total: usize,
    pub has_more: bool,
}

impl Table {
    pub fn footer(&self) -> Footer {
        Footer {
            displayed: self.rows.len(),
            total: self.total,
            has_more: self.total > self.rows.len(),
        }
    }
}

/// Counts every data record in the supplied text, allocating cells only for
/// the header and the first 200 records. Width follows those retained records.
/// Bare CR and LF are accepted as record separators, alongside CRLF.
pub fn parse(text: &str, extension: &str) -> Table {
    let extension = extension.strip_prefix('.').unwrap_or(extension);
    let separator = if extension.eq_ignore_ascii_case("tsv") {
        '\t'
    } else {
        ','
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut input = text.chars().peekable();
    let mut records = Vec::new();
    let mut record_count = 0;
    let mut columns = 0;
    while input.peek().is_some() {
        let retain = record_count <= MAX_DATA_ROWS;
        let mut record = Vec::new();
        loop {
            let mut field = String::new();
            let mut quoted = input.next_if_eq(&'"').is_some();
            while let Some(&ch) = input.peek() {
                if !quoted && (matches!(ch, '\r' | '\n') || ch == separator) {
                    break;
                }
                input.next();
                if quoted && ch == '"' && input.next_if_eq(&'"').is_none() {
                    quoted = false;
                } else if retain {
                    field.push(ch);
                }
            }
            if retain {
                record.push(field);
            }
            if input.next_if_eq(&separator).is_none() {
                break;
            }
        }
        input.next_if_eq(&'\r');
        input.next_if_eq(&'\n');
        if retain {
            columns = columns.max(record.len());
            records.push(record);
        }
        record_count += 1;
    }
    for record in &mut records {
        record.resize_with(columns, String::new);
    }
    let mut records = records.into_iter();
    Table {
        headers: records.next().unwrap_or_default(),
        rows: records.collect(),
        total: record_count.saturating_sub(1),
    }
}
