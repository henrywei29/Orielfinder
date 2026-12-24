//! A single forward scan. Span ranges are UTF-8 byte offsets.
pub const HIGHLIGHT_LIMIT: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    CSharp,
    Cpp,
    Css,
    Html,
    JavaScript,
    TypeScript,
    Xml,
    Sql,
    Php,
    PowerShell,
    Java,
    Vb,
    FSharp,
    Markdown,
}

impl Language {
    pub fn from_extension(ext: &str) -> Option<Self> {
        use Language::*;
        Some(match ext.to_ascii_lowercase().as_str() {
            "cs" => CSharp,
            "c" | "cpp" | "h" | "hpp" => Cpp,
            "css" => Css,
            "html" | "htm" => Html,
            "js" | "jsx" | "json" => JavaScript,
            "ts" | "tsx" => TypeScript,
            "xml" | "xaml" | "csproj" | "svg" => Xml,
            "sql" => Sql,
            "php" => Php,
            "ps1" | "psm1" => PowerShell,
            "java" => Java,
            "vb" => Vb,
            "fs" | "fsx" => FSharp,
            "md" | "markdown" => Markdown,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::CSharp => "C#",
            Self::Cpp => "C++",
            Self::Css => "CSS",
            Self::Html => "HTML",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Xml => "XML",
            Self::Sql => "SQL",
            Self::Php => "PHP",
            Self::PowerShell => "PowerShell",
            Self::Java => "Java",
            Self::Vb => "VB.NET",
            Self::FSharp => "F#",
            Self::Markdown => "Markdown",
        }
    }

    fn keyword(self, word: &str) -> bool {
        use Language::*;
        let words = match self {
            CSharp => "abstract as async await bool break byte case catch char class const continue decimal default delegate do double else enum false finally float for foreach if in int interface internal is lock long namespace new null object override private protected public readonly record ref return sealed short static string struct switch this throw true try typeof uint ulong using var virtual void while yield",
            Cpp => "alignas auto bool break case catch char class const constexpr continue default delete do double else enum explicit extern false float for if include inline int long mutable namespace new nullptr operator private protected public return short signed sizeof static struct switch template this throw true try typedef typename union unsigned using virtual void volatile while",
            Css => "@charset @container @font-face @import @keyframes @layer @media @namespace @page @supports important inherit initial unset",
            JavaScript | TypeScript => "abstract any as async await boolean break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface let new null number of package private protected public readonly return set static string super switch this throw true try type typeof undefined unknown var void while with yield",
            Sql => "add all alter and as asc begin between by case create cross database delete desc distinct drop else end exists from full group having in index inner insert into is join left like limit not null offset on or order outer right select set table then union update values view when where with",
            Php => "abstract array as break case catch class const continue default do echo else elseif empty enum extends false final finally fn for foreach function global if implements include interface isset match namespace new null php print private protected public require return static switch throw trait true try use var while yield",
            PowerShell => "begin break catch class continue data define do dynamicparam else elseif end enum exit filter finally for foreach from function if in param process return switch throw trap try until using var while workflow",
            Java => "abstract assert boolean break byte case catch char class const continue default do double else enum extends false final finally float for if implements import instanceof int interface long native new null package private protected public record return short static super switch synchronized this throw throws transient true try var void volatile while",
            Vb => "addhandler and as boolean byref byval case catch class const dim do each else elseif end enum event false finally for function handles if implements imports in inherits integer interface let loop module namespace new next not nothing or overloads overrides private property protected public return select shared static string sub then throw true try using while with",
            FSharp => "abstract and as assert base begin class default delegate do done downcast downto elif else end exception false finally for fun function if in inherit inline interface internal lazy let match member module mutable namespace new null of open or override private public rec return struct then to true try type use val void when while with yield",
            Html | Xml | Markdown => "",
        };
        let insensitive = matches!(self, Sql | PowerShell | Vb | Css);
        words.split_ascii_whitespace().any(|kw| {
            if insensitive {
                kw.eq_ignore_ascii_case(word)
            } else {
                kw == word
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    String,
    Comment,
    Number,
    Tag,
    Attr,
    Punctuation,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub len: usize,
    pub kind: Kind,
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || byte >= 128
}
fn css_word(byte: u8) -> bool {
    word(byte) || byte == b'-'
}
fn markup_word(byte: u8) -> bool {
    word(byte) || matches!(byte, b'-' | b':' | b'.')
}

fn until(bytes: &[u8], from: usize, end: &[u8]) -> usize {
    bytes[from..]
        .windows(end.len())
        .position(|window| window == end)
        .map_or(bytes.len(), |i| from + i + end.len())
}

fn line(bytes: &[u8], from: usize) -> usize {
    bytes[from..]
        .iter()
        .position(|&b| matches!(b, b'\n' | b'\r'))
        .map_or(bytes.len(), |i| from + i)
}

fn nested(bytes: &[u8], mut i: usize, open: &[u8], close: &[u8]) -> usize {
    let mut depth = 1;
    while i < bytes.len() {
        if bytes[i..].starts_with(close) {
            i += close.len();
            depth -= 1;
            if depth == 0 {
                break;
            }
        } else if bytes[i..].starts_with(open) {
            i += open.len();
            depth += 1;
        } else {
            i += 1;
        }
    }
    i
}

fn quoted(bytes: &[u8], mut i: usize, quote: u8, escape: Option<u8>, doubled: bool) -> usize {
    while let Some(&b) = bytes.get(i) {
        i += 1;
        if Some(b) == escape {
            i = (i + 1).min(bytes.len());
        } else if b == quote {
            if doubled && bytes.get(i) == Some(&quote) {
                i += 1;
            } else {
                break;
            }
        }
    }
    i
}

pub fn tokenize(language: Language, text: &str, limit: usize) -> Vec<Span> {
    use Kind::*;
    use Language::*;
    let end = text
        .char_indices()
        .nth(limit)
        .map_or(text.len(), |(i, _)| i);
    let text = &text[..end];
    let bytes = text.as_bytes();
    let markup = matches!(language, Html | Xml);
    let markdown = language == Markdown;
    let slash_comments = !matches!(language, Css | Sql | PowerShell | Vb) && !markup && !markdown;
    let c_comments = !matches!(language, PowerShell | Vb | FSharp) && !markup && !markdown;
    let mut tag = false;
    let mut tag_name = false;
    let mut i = 0;
    let mut spans: Vec<Span> = Vec::new();
    while i < end {
        let start = i;
        let b = bytes[i];
        let rest = &bytes[i..];
        i += 1;
        let kind = if (markup || markdown) && rest.starts_with(b"<!--") {
            i = until(bytes, start + 4, b"-->");
            Comment
        } else if markup && rest.starts_with(b"<![CDATA[") {
            i = until(bytes, start + 9, b"]]>");
            String
        } else if c_comments && rest.starts_with(b"/*") {
            i = if language == Sql {
                nested(bytes, start + 2, b"/*", b"*/")
            } else {
                until(bytes, start + 2, b"*/")
            };
            Comment
        } else if language == FSharp && rest.starts_with(b"(*") {
            i = nested(bytes, start + 2, b"(*", b"*)");
            Comment
        } else if language == PowerShell && rest.starts_with(b"<#") {
            i = until(bytes, start + 2, b"#>");
            Comment
        } else if (slash_comments && rest.starts_with(b"//"))
            || (language == Sql && rest.starts_with(b"--"))
            || (matches!(language, Php | PowerShell) && b == b'#')
            || (language == Vb && b == b'\'')
        {
            i = line(bytes, i);
            Comment
        } else if markup && b == b'<' {
            tag = true;
            tag_name = true;
            Punctuation
        } else if markup && b == b'>' {
            tag = false;
            Punctuation
        } else if markdown && (rest.starts_with(b"\x60\x60\x60") || rest.starts_with(b"~~~")) {
            i = until(bytes, start + 3, &rest[..3]);
            String
        } else if markdown && b == b'#' && (start == 0 || bytes[start - 1] == b'\n') {
            i = line(bytes, i);
            Keyword
        } else if (markdown && b == 0x60)
            || ((!markup || tag)
                && !markdown
                && (matches!(b, b'\'' | b'"')
                    || (b == 0x60 && matches!(language, JavaScript | TypeScript))))
        {
            let (escape, doubled) = match language {
                Sql | Vb => (None, true),
                PowerShell => ((b == b'"').then_some(0x60), true),
                Html | Xml | Markdown => (None, false),
                _ => (Some(b'\\'), false),
            };
            i = quoted(bytes, i, b, escape, doubled);
            String
        } else if !markup && !markdown && b.is_ascii_digit() {
            while bytes
                .get(i)
                .is_some_and(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
            {
                i += 1;
            }
            Number
        } else if (markup && markup_word(b))
            || word(b)
            || (language == Css && matches!(b, b'@' | b'-'))
        {
            let is_word = if markup {
                markup_word
            } else if language == Css {
                css_word
            } else {
                word
            };
            while bytes.get(i).copied().is_some_and(is_word) {
                i += 1;
            }
            if markup && tag {
                if std::mem::take(&mut tag_name) {
                    Tag
                } else {
                    Attr
                }
            } else if language.keyword(&text[start..i]) {
                Keyword
            } else if language == Css && bytes.get(i) == Some(&b':') {
                Attr
            } else {
                Plain
            }
        } else if b.is_ascii_punctuation() {
            Punctuation
        } else {
            Plain
        };
        if let Some(last) = spans
            .last_mut()
            .filter(|last| last.kind == kind && matches!(kind, Plain | Punctuation))
        {
            last.len += i - start;
        } else {
            spans.push(Span {
                start,
                len: i - start,
                kind,
            });
        }
    }
    spans
}
