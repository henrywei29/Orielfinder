/// Comparison shared by size and local-date filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareOp {
    /// Strictly greater than the threshold.
    GreaterThan,
    /// Strictly less than the threshold.
    LessThan,
    /// Equal bytes, or the same calendar day for dates.
    Equals,
    /// At least the threshold (the default when no operator is supplied).
    GreaterOrEqual,
    /// At most the threshold.
    LessOrEqual,
}

impl CompareOp {
    pub(crate) fn compare<T: Ord>(self, value: T, target: T) -> bool {
        match self {
            Self::GreaterThan => value > target,
            Self::LessThan => value < target,
            Self::Equals => value == target,
            Self::GreaterOrEqual => value >= target,
            Self::LessOrEqual => value <= target,
        }
    }
}

/// The eight independent file categories; extension sets deliberately overlap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// Raster and vector images.
    Image,
    /// Video files, including `.ts`.
    Video,
    /// Audio files.
    Audio,
    /// Documents, text, spreadsheets and ebooks.
    Document,
    /// Archives and compressed files.
    Archive,
    /// Source code, scripts and configuration files.
    Code,
    /// Executables, packages and executable scripts.
    Executable,
    /// Font files.
    Font,
}

impl FileKind {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        Some(match value.to_ascii_lowercase().as_str() {
            "image" | "images" | "photo" | "photos" | "picture" | "pictures" | "pic" | "img" => {
                Self::Image
            }
            "video" | "videos" | "movie" | "movies" | "film" => Self::Video,
            "audio" | "music" | "sound" | "sounds" | "song" | "songs" => Self::Audio,
            "document" | "documents" | "doc" | "docs" | "text" => Self::Document,
            "archive" | "archives" | "zip" | "compressed" => Self::Archive,
            "code" | "source" | "script" | "scripts" | "program" => Self::Code,
            "executable" | "executables" | "exe" | "app" | "application" => Self::Executable,
            "font" | "fonts" => Self::Font,
            _ => return None,
        })
    }

    /// Exact dotted extension set. Compare using [`Self::matches_extension`] for case folding.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Image => &[
                ".jpg", ".jpeg", ".png", ".gif", ".bmp", ".webp", ".ico", ".tiff", ".tif", ".svg",
                ".raw", ".cr2", ".nef", ".heic", ".heif", ".avif", ".jxl",
            ],
            Self::Video => &[
                ".mp4", ".avi", ".mkv", ".mov", ".wmv", ".flv", ".webm", ".m4v", ".mpg", ".mpeg",
                ".3gp", ".ogv", ".ts",
            ],
            Self::Audio => &[
                ".mp3", ".wav", ".flac", ".aac", ".ogg", ".wma", ".m4a", ".opus", ".aiff", ".ape",
                ".alac",
            ],
            Self::Document => &[
                ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".txt", ".rtf", ".odt",
                ".ods", ".odp", ".csv", ".md", ".epub",
            ],
            Self::Archive => &[
                ".zip", ".rar", ".7z", ".tar", ".gz", ".bz2", ".xz", ".zst", ".cab", ".dmg", ".tgz",
            ],
            Self::Code => &[
                ".cs", ".js", ".ts", ".py", ".java", ".cpp", ".c", ".h", ".hpp", ".go", ".rs",
                ".rb", ".php", ".swift", ".kt", ".scala", ".lua", ".html", ".htm", ".css", ".scss",
                ".less", ".json", ".xml", ".yaml", ".yml", ".toml", ".ini", ".cfg", ".sh", ".bat",
                ".ps1", ".sql",
            ],
            Self::Executable => &[
                ".exe", ".msi", ".dll", ".sys", ".com", ".bat", ".cmd", ".ps1", ".sh", ".app",
                ".apk", ".deb", ".rpm",
            ],
            Self::Font => &[".ttf", ".otf", ".woff", ".woff2", ".eot", ".fon"],
        }
    }

    /// Whether a dotted final extension belongs to this kind (ignoring ASCII case).
    pub fn matches_extension(self, extension: &str) -> bool {
        self.extensions()
            .iter()
            .any(|e| e.eq_ignore_ascii_case(extension))
    }
}

pub(crate) fn extension(name: &str) -> &str {
    let basename = name.rsplit(['/', '\\']).next().unwrap_or(name);
    basename
        .rfind('.')
        .filter(|&i| i + 1 < basename.len())
        .map_or("", |i| &basename[i..])
}

pub(crate) fn operator(text: &str) -> (CompareOp, &str) {
    for (prefix, op) in [
        (">=", CompareOp::GreaterOrEqual),
        ("<=", CompareOp::LessOrEqual),
        (">", CompareOp::GreaterThan),
        ("<", CompareOp::LessThan),
        ("=", CompareOp::Equals),
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return (op, rest);
        }
    }
    (CompareOp::GreaterOrEqual, text)
}

pub(crate) fn parse_size(value: &str) -> Option<(CompareOp, u64)> {
    let value = value.to_ascii_lowercase();
    let preset = match value.as_str() {
        "empty" => Some((CompareOp::Equals, 0)),
        "tiny" => Some((CompareOp::LessThan, 16 * 1024)),
        "small" => Some((CompareOp::LessThan, 1024 * 1024)),
        "medium" => Some((CompareOp::GreaterOrEqual, 1024 * 1024)),
        "large" => Some((CompareOp::GreaterThan, 128 * 1024 * 1024)),
        "huge" | "gigantic" => Some((CompareOp::GreaterThan, 1024 * 1024 * 1024)),
        _ => None,
    };
    if preset.is_some() {
        return preset;
    }
    let (op, rest) = operator(&value);
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    let number = &rest[..end];
    let multiplier: u64 = match rest[end..].trim_start() {
        "" | "b" => 1,
        "kb" => 1024,
        "mb" => 1024_u64.pow(2),
        "gb" => 1024_u64.pow(3),
        "tb" => 1024_u64.pow(4),
        _ => return None,
    };
    let (integer, fraction) = number
        .split_once('.')
        .map_or((number, None), |(a, b)| (a, Some(b)));
    if integer.is_empty() || !integer.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut bytes = integer.parse::<u64>().ok()?.checked_mul(multiplier)?;
    if let Some(fraction) = fraction {
        if fraction.is_empty() || !fraction.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        // Reverse long multiplication computes floor(fraction * multiplier) exactly,
        // without floating-point rounding or an input-length-dependent integer limit.
        let fractional_bytes = fraction.bytes().rev().fold(0_u64, |carry, digit| {
            (u64::from(digit - b'0') * multiplier + carry) / 10
        });
        bytes = bytes.checked_add(fractional_bytes)?;
    }
    Some((op, bytes))
}
