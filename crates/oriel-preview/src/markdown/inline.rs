use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub emphasis: bool,
    pub strong: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
}

impl Style {
    fn combine(self, other: Self) -> Self {
        Self {
            emphasis: self.emphasis || other.emphasis,
            strong: self.strong || other.strong,
            strike: self.strike || other.strike,
            code: self.code || other.code,
            link: self.link || other.link,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Inline {
    /// Escaped text, or verbatim text for code runs.
    pub text: String,
    pub style: Style,
}

impl Inline {
    /// Text to draw as glyphs in the native renderer.
    pub fn display_text(&self) -> Cow<'_, str> {
        if self.style.code || !self.text.contains('&') {
            return Cow::Borrowed(&self.text);
        }
        let mut output = String::with_capacity(self.text.len());
        let mut rest = self.text.as_str();
        while let Some((plain, entity)) = rest.split_once('&') {
            output.push_str(plain);
            if let Some((matched, glyph)) =
                ESCAPES.iter().find(|(name, _)| entity.starts_with(name))
            {
                output.push(*glyph);
                rest = &entity[matched.len()..];
            } else {
                output.push('&');
                rest = entity;
            }
        }
        output.push_str(rest);
        Cow::Owned(output)
    }
}

const ESCAPES: [(&str, char); 5] = [
    ("amp;", '&'),
    ("lt;", '<'),
    ("gt;", '>'),
    ("quot;", '"'),
    ("#39;", '\''),
];

fn escape(output: &mut String, text: &str, tag: bool) {
    for ch in text.chars() {
        if let Some((name, _)) = ESCAPES
            .iter()
            .find(|(_, glyph)| ch == *glyph && (tag || matches!(ch, '&' | '<' | '>')))
        {
            output.push('&');
            output.push_str(name);
        } else {
            output.push(ch);
        }
    }
}

// Index delimiters once so malformed or unmatched input never makes the
// tokenizer search the rest of the same text repeatedly.
struct Pairs {
    code: Vec<usize>,
    tag: Vec<usize>,
    bracket: Vec<usize>,
    paren: Vec<usize>,
}

impl Pairs {
    fn new(text: &str) -> Self {
        let bytes = text.as_bytes();
        let mut code = vec![0; bytes.len()];
        let mut code_runs = Vec::new();
        let mut pos = 0;
        let mut escaped = false;
        while let Some(&byte) = bytes.get(pos) {
            if byte == b'\x60' {
                let width = bytes[pos..].iter().take_while(|&&ch| ch == byte).count();
                // An escaped first backtick cannot open a span. It is still
                // part of a closing run when it occurs inside a code span.
                code_runs.push((pos, width, escaped));
                pos += width;
            } else {
                pos += 1;
            }
            escaped = byte == b'\\' && !escaped;
        }
        let mut next = vec![0; bytes.len() + 1];
        for (start, width, escaped) in code_runs.into_iter().rev() {
            if !escaped {
                code[start] = next[width];
            }
            next[width] = start + width;
        }
        let tag = tags(bytes);
        let mut bracket = vec![0; bytes.len()];
        let mut paren = vec![0; bytes.len()];
        let mut brackets = Vec::new();
        let mut parens = Vec::new();
        let mut pos = 0;
        while let Some(&byte) = bytes.get(pos) {
            if code[pos] != 0 {
                pos = code[pos];
                continue;
            }
            if tag[pos] != 0 {
                pos = tag[pos];
                continue;
            }
            match byte {
                b'\\' if bytes.get(pos + 1).is_some_and(u8::is_ascii_punctuation) => pos += 1,
                b'[' => brackets.push(pos),
                b']' => {
                    if let Some(open) = brackets.pop() {
                        bracket[open] = pos;
                    }
                }
                b'(' => parens.push(pos),
                b')' => {
                    if let Some(open) = parens.pop() {
                        paren[open] = pos;
                    }
                }
                _ => (),
            }
            pos += 1;
        }
        Self {
            code,
            tag,
            bracket,
            paren,
        }
    }

    fn link(&self, bytes: &[u8], open: usize) -> Option<(usize, usize)> {
        let close = *self.bracket.get(open)?;
        if close == 0 || bytes.get(close + 1) != Some(&b'(') {
            return None;
        }
        let end = self.paren[close + 1];
        (end != 0).then_some((close, end))
    }
}

fn tags(bytes: &[u8]) -> Vec<usize> {
    let mut tags = vec![0; bytes.len()];
    let mut start = None;
    let mut quote = None;
    let mut comment = false;
    for (pos, &byte) in bytes.iter().enumerate() {
        if comment {
            if bytes[..=pos].ends_with(b"-->") {
                if let Some(open) = start.take() {
                    tags[open] = pos + 1;
                }
                comment = false;
            }
            continue;
        }
        if let Some(quoted) = quote {
            if byte == quoted {
                quote = None;
            }
            continue;
        }
        match byte {
            b'<' => {
                comment = bytes[pos..].starts_with(b"<!--");
                start = bytes
                    .get(pos + 1)
                    .filter(|next| next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?'))
                    .map(|_| pos);
            }
            b'"' | b'\'' if start.is_some() => quote = Some(byte),
            b'>' => {
                if let Some(open) = start.take() {
                    tags[open] = pos + 1;
                }
            }
            _ => (),
        }
    }
    tags
}

enum Part<'a> {
    Text(Inline),
    Marker(&'a str),
    Open(Style),
    Close,
}

fn push_text<'a>(parts: &mut Vec<Part<'a>>, text: &str, style: Style, tag: bool) {
    if !matches!(parts.last(), Some(Part::Text(run)) if run.style == style) {
        parts.push(Part::Text(Inline {
            text: String::new(),
            style,
        }));
    }
    if let Some(Part::Text(run)) = parts.last_mut() {
        if style.code {
            run.text.push_str(text);
        } else {
            escape(&mut run.text, text, tag);
        }
    }
}

fn delimiter_style(marker: &str) -> Style {
    Style {
        emphasis: matches!(marker, "*" | "_" | "***" | "___"),
        strong: matches!(marker, "**" | "__" | "***" | "___"),
        strike: marker == "~~",
        ..Style::default()
    }
}

fn flanking(text: &str, start: usize, end: usize, marker: u8) -> (bool, bool) {
    let prev = text[..start].chars().next_back();
    let next = text[end..].chars().next();
    let prev_space = prev.is_none_or(char::is_whitespace);
    let next_space = next.is_none_or(char::is_whitespace);
    let prev_punct = prev.is_some_and(|ch| ch.is_ascii_punctuation());
    let next_punct = next.is_some_and(|ch| ch.is_ascii_punctuation());
    let left = !next_space && (!next_punct || prev_space || prev_punct);
    let right = !prev_space && (!prev_punct || next_space || next_punct);
    if marker == b'_' {
        (
            left && (!right || prev_punct),
            right && (!left || next_punct),
        )
    } else {
        (left, right)
    }
}

fn delimiters<'a>(
    text: &'a str,
    mut start: usize,
    end: usize,
    parts: &mut Vec<Part<'a>>,
    open: &mut Vec<(&'a str, usize)>,
) {
    let marker = text.as_bytes()[start];
    let (can_open, can_close) = flanking(text, start, end, marker);
    if can_close {
        while let Some(index) = open
            .iter()
            .rposition(|(token, _)| token.as_bytes()[0] == marker && token.len() <= end - start)
        {
            let (token, part) = open[index];
            parts[part] = Part::Open(delimiter_style(token));
            parts.push(Part::Close);
            open.truncate(index);
            start += token.len();
        }
    }
    if start < end {
        let token = &text[start..end];
        let valid = if marker == b'~' {
            token.len() == 2
        } else {
            token.len() <= 3
        };
        // The set has only seven supported delimiter shapes. Keeping one
        // pending opener per shape bounds delimiter lookup and truncation.
        if can_open && valid && !open.iter().any(|(pending, _)| *pending == token) {
            open.push((token, parts.len()));
        }
        parts.push(Part::Marker(token));
    }
}

pub(super) fn runs(text: &str) -> Vec<Inline> {
    tokenize(text, true)
}

fn tokenize(text: &str, links: bool) -> Vec<Inline> {
    let pairs = Pairs::new(text);
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut open = Vec::new();
    let mut pos = 0;
    while let Some(&byte) = bytes.get(pos) {
        let style = Style::default();
        match byte {
            b'\\' if bytes.get(pos + 1).is_some_and(u8::is_ascii_punctuation) => {
                push_text(&mut parts, &text[pos + 1..pos + 2], style, false);
                pos += 2;
            }
            b'\x60' => {
                let width = bytes[pos..].iter().take_while(|&&ch| ch == byte).count();
                let end = pairs.code[pos];
                if end == 0 {
                    push_text(&mut parts, &text[pos..pos + width], style, false);
                    pos += width;
                    continue;
                }
                let code = &text[pos + width..end - width];
                let code =
                    if code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty() {
                        &code[1..code.len() - 1]
                    } else {
                        code
                    };
                push_text(
                    &mut parts,
                    code,
                    Style {
                        code: true,
                        ..style
                    },
                    false,
                );
                pos = end;
            }
            b'<' if pairs.tag[pos] != 0 => {
                let end = pairs.tag[pos];
                push_text(&mut parts, &text[pos..end], style, true);
                pos = end;
            }
            b'*' | b'_' | b'~' => {
                let end = pos + bytes[pos..].iter().take_while(|&&ch| ch == byte).count();
                delimiters(text, pos, end, &mut parts, &mut open);
                pos = end;
            }
            _ => {
                let image = byte == b'!' && bytes.get(pos + 1) == Some(&b'[');
                if links && (image || byte == b'[') {
                    let label_open = pos + usize::from(image);
                    if let Some((label_close, destination_end)) = pairs.link(bytes, label_open) {
                        let label = &text[label_open + 1..label_close];
                        if image {
                            push_text(&mut parts, "[", style, false);
                            push_text(&mut parts, label, style, false);
                            push_text(&mut parts, "]", style, false);
                        } else {
                            for mut run in tokenize(label, false) {
                                run.style.link = true;
                                parts.push(Part::Text(run));
                            }
                        }
                        pos = destination_end + 1;
                        continue;
                    }
                }
                let width = text[pos..].chars().next().map_or(1, char::len_utf8);
                push_text(&mut parts, &text[pos..pos + width], style, false);
                pos += width;
            }
        }
    }
    merge_parts(parts)
}

fn merge_parts(parts: Vec<Part<'_>>) -> Vec<Inline> {
    let mut output: Vec<Inline> = Vec::new();
    let mut active = Style::default();
    let mut saved = Vec::new();
    for part in parts {
        let mut run = match part {
            Part::Open(style) => {
                saved.push(active);
                active = active.combine(style);
                continue;
            }
            Part::Close => {
                active = saved.pop().unwrap_or_default();
                continue;
            }
            Part::Text(run) => run,
            Part::Marker(marker) => Inline {
                text: marker.into(),
                style: Style::default(),
            },
        };
        run.style = run.style.combine(active);
        if let Some(prev) = output.last_mut().filter(|prev| prev.style == run.style) {
            prev.text.push_str(&run.text);
        } else if !run.text.is_empty() {
            output.push(run);
        }
    }
    output
}
