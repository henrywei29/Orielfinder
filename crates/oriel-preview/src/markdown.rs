//! Native Quick Look Markdown blocks. Input is decoded text.

mod inline;

use inline::runs;
pub use inline::{Inline, Style};

/// Maximum number of enclosing list or quote blocks.
pub const MAX_NESTING: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Default,
    Left,
    Center,
    Right,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        runs: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    Code {
        language: Option<String>,
        text: String,
    },
    Quote(Vec<Block>),
    List {
        start: Option<usize>,
        items: Vec<Vec<Block>>,
    },
    Table {
        alignments: Vec<Alignment>,
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
}

pub fn parse(text: &str) -> Vec<Block> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<_> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    blocks(&lines, 0)
}

fn blocks(lines: &[&str], depth: usize) -> Vec<Block> {
    let mut output = Vec::new();
    let mut pos = 0;
    let mut paragraph = String::new();
    while let Some(&line) = lines.get(pos) {
        let trimmed = line.trim();
        let block = if trimmed.is_empty() {
            flush(&mut paragraph, &mut output);
            pos += 1;
            continue;
        } else if let Some((marker, count, info)) = fence(trimmed) {
            let start = pos + 1;
            pos = start;
            while lines.get(pos).is_some_and(
                |line| !matches!(fence(line.trim()), Some((m, n, "")) if m == marker && n >= count),
            ) {
                pos += 1;
            }
            let mut text = lines[start..pos].join("\n");
            if pos < lines.len() {
                if pos > start {
                    text.push('\n');
                }
                pos += 1;
            }
            Block::Code {
                language: info.split_whitespace().next().map(str::to_owned),
                text,
            }
        } else if let Some((level, title)) = heading(trimmed) {
            pos += 1;
            Block::Heading {
                level,
                runs: runs(title),
            }
        } else if is_rule(trimmed) {
            pos += 1;
            Block::Rule
        } else if depth < MAX_NESTING && quote_text(line).is_some() {
            let mut quoted = Vec::new();
            while let Some(text) = lines.get(pos).and_then(|line| quote_text(line)) {
                quoted.push(text);
                pos += 1;
            }
            Block::Quote(blocks(&quoted, depth + 1))
        } else if let Some(marker) = (depth < MAX_NESTING).then(|| list_marker(line)).flatten() {
            let (list, consumed) = list(&lines[pos..], marker, depth);
            pos += consumed;
            list
        } else if let Some((header, alignments)) = lines
            .get(pos + 1)
            .and_then(|separator| table_start(trimmed, separator))
        {
            pos += 2;
            let mut rows = Vec::new();
            while let Some(cells) = lines.get(pos).and_then(|line| table_cells(line)) {
                rows.push(
                    cells
                        .into_iter()
                        .take(header.len())
                        .map(table_runs)
                        .collect(),
                );
                pos += 1;
            }
            Block::Table {
                alignments,
                header: header.into_iter().map(table_runs).collect(),
                rows,
            }
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(trimmed);
            pos += 1;
            continue;
        };
        flush(&mut paragraph, &mut output);
        output.push(block);
    }
    flush(&mut paragraph, &mut output);
    output
}

fn flush(paragraph: &mut String, output: &mut Vec<Block>) {
    if !paragraph.is_empty() {
        output.push(Block::Paragraph(runs(paragraph)));
        paragraph.clear();
    }
}

fn fence(line: &str) -> Option<(u8, usize, &str)> {
    let marker = *line.as_bytes().first()?;
    if marker != b'\x60' && marker != b'~' {
        return None;
    }
    let count = line.bytes().take_while(|&byte| byte == marker).count();
    let info = line[count..].trim();
    (count >= 3 && (marker != b'\x60' || !info.contains('\x60'))).then_some((marker, count, info))
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let count = line.bytes().take_while(|&byte| byte == b'#').count();
    let rest = &line[count..];
    if !(1..=6).contains(&count) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    let prefix = rest.trim_end_matches('#');
    let text = if prefix.ends_with([' ', '\t']) {
        prefix
    } else {
        rest
    };
    Some((count as u8, text.trim()))
}

fn is_rule(line: &str) -> bool {
    let Some(marker @ (b'-' | b'*' | b'_')) = line.bytes().next() else {
        return false;
    };
    let mut count = 0;
    for byte in line.bytes() {
        match byte {
            b' ' | b'\t' => (),
            _ if byte == marker => count += 1,
            _ => return false,
        }
    }
    count >= 3
}

fn quote_text(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('>')?;
    Some(rest.strip_prefix([' ', '\t']).unwrap_or(rest))
}

struct ListMarker {
    indent: usize,
    content: usize,
    start: Option<usize>,
    marker: u8,
}

fn list_marker(line: &str) -> Option<ListMarker> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - trimmed.len();
    let first = *trimmed.as_bytes().first()?;
    let (width, marker, start) = if matches!(first, b'-' | b'+' | b'*') {
        (1, first, None)
    } else {
        let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
        let marker = *trimmed.as_bytes().get(digits)?;
        if !(1..=9).contains(&digits) || !matches!(marker, b'.' | b')') {
            return None;
        }
        (digits + 1, marker, Some(trimmed[..digits].parse().ok()?))
    };
    let rest = &trimmed[width..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let content = indent + width + usize::from(!rest.is_empty());
    Some(ListMarker {
        indent,
        content,
        start,
        marker,
    })
}

fn list(lines: &[&str], first: ListMarker, depth: usize) -> (Block, usize) {
    let mut items = Vec::new();
    let mut pos = 0;
    while let Some(marker) = lines.get(pos).and_then(|line| list_marker(line)) {
        if marker.indent != first.indent
            || marker.marker != first.marker
            || is_rule(lines[pos].trim())
        {
            break;
        }
        let mut item = vec![&lines[pos][marker.content..]];
        pos += 1;
        while let Some(&line) = lines.get(pos) {
            if line.trim().is_empty() {
                item.push("");
            } else if line.len() - line.trim_start_matches([' ', '\t']).len() >= marker.content {
                item.push(&line[marker.content..]);
            } else {
                break;
            }
            pos += 1;
        }
        items.push(blocks(&item, depth + 1));
    }
    (
        Block::List {
            start: first.start,
            items,
        },
        pos,
    )
}

fn table_start<'a>(header: &'a str, separator: &str) -> Option<(Vec<&'a str>, Vec<Alignment>)> {
    let header = table_cells(header)?;
    let separator = table_cells(separator)?;
    if header.len() != separator.len() {
        return None;
    }
    let alignments = separator
        .into_iter()
        .map(table_alignment)
        .collect::<Option<Vec<_>>>()?;
    Some((header, alignments))
}

fn table_alignment(cell: &str) -> Option<Alignment> {
    let left = cell.starts_with(':');
    let right = cell.ends_with(':');
    let dashes = cell.strip_prefix(':').unwrap_or(cell);
    let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
    if dashes.is_empty() || !dashes.bytes().all(|byte| byte == b'-') {
        return None;
    }
    Some(match (left, right) {
        (false, false) => Alignment::Default,
        (true, false) => Alignment::Left,
        (false, true) => Alignment::Right,
        (true, true) => Alignment::Center,
    })
}

fn table_runs(cell: &str) -> Vec<Inline> {
    // GFM consumes a table's pipe escape before parsing inline code or styles.
    if cell.contains("\\|") {
        runs(&cell.replace("\\|", "|"))
    } else {
        runs(cell)
    }
}

fn table_cells(line: &str) -> Option<Vec<&str>> {
    let line = line.trim();
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    let mut has_pipe = false;
    for (index, byte) in line.bytes().enumerate() {
        match byte {
            b'\\' => escaped = !escaped,
            b'|' if !escaped => {
                if index != 0 {
                    cells.push(line[start..index].trim());
                }
                start = index + 1;
                has_pipe = true;
            }
            _ => escaped = false,
        }
    }
    if !has_pipe {
        return None;
    }
    if start < line.len() {
        cells.push(line[start..].trim());
    }
    (!cells.is_empty()).then_some(cells)
}
