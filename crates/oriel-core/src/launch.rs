//! Launch-argument rules (01 §参数解析规则, `LaunchArguments.Parse`): tokenizer
//! without escapes, `--new-window`, `--select <p>`, last-token-first path search
//! skipping WindowsApps paths, whole-tail fallback, and the classification of
//! the target (folder / file / bin / This PC / delegated namespace). Pure: the
//! filesystem probe and the `shell:` resolver are injected.

use std::path::{Path, PathBuf};

/// One raw command-line token; `start` is its offset (UTF-16 units) in the raw line.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub text: String,
    pub start: usize,
}

/// Quotes delimit a token (an unclosed quote runs to the end); there are no
/// escapes, so `"C:\"` stays `C:\`. Tokens are trimmed, unquoted and lose a
/// trailing NUL (the Shell sometimes appends one after a CLSID).
pub fn tokenize(raw: &[u16]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut i = 0;
    let space = |u: u16| u == b' ' as u16 || u == b'\t' as u16;
    while i < raw.len() {
        while i < raw.len() && space(raw[i]) {
            i += 1;
        }
        if i >= raw.len() {
            break;
        }
        let start = i;
        // Only Explorer switches can attach a quoted path after a comma.
        // Keep literal quotes in other unquoted tokens (e.g. JSON test hooks).
        while i < raw.len() && !space(raw[i]) {
            if raw[i] == b'"' as u16
                && (i == start || raw[start] == b'/' as u16 && raw[i - 1] == b',' as u16)
            {
                break;
            }
            i += 1;
        }
        let mut text = clean(&raw[start..i]);
        if i < raw.len() && raw[i] == b'"' as u16 {
            i += 1;
            let body = i;
            while i < raw.len() && raw[i] != b'"' as u16 {
                i += 1;
            }
            text.push_str(&clean(&raw[body..i]));
            if i < raw.len() {
                i += 1;
            }
        }
        tokens.push(Token { text, start });
    }
    tokens
}

fn clean(units: &[u16]) -> String {
    let text = String::from_utf16_lossy(units);
    text.trim()
        .trim_matches('"')
        .trim_end_matches('\0')
        .trim()
        .to_string()
}

/// Known executable names of argv0 (01 rule 2); a match on the first token is skipped.
const ARGV0: &[&str] = &[
    "orielfolder.exe",
    "span.exe",
    "span.dll",
    "orielfolder.dll",
    "orielfolder-dev.exe",
    "orielfolderdev.exe",
    "orielfolderdev.dll",
    "spandev.exe",
];

pub fn is_argv0(token: &str) -> bool {
    let name = token.rsplit(['\\', '/']).next().unwrap_or(token);
    ARGV0.iter().any(|n| n.eq_ignore_ascii_case(name))
}

pub const BIN_CLSID: &str = "{645FF040-5081-101B-9F08-00AA002F954E}";
pub const THIS_PC_CLSID: &str = "{20D04FE0-3AEA-1069-A2D8-08002B30309D}";

fn contains_ci(text: &str, needle: &str) -> bool {
    text.to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}
/// One unified Recycle Bin test (fixes 01 #5): `RecycleBinFolder` or its CLSID.
pub fn is_recycle_bin(text: &str) -> bool {
    contains_ci(text, "RecycleBinFolder") || contains_ci(text, BIN_CLSID)
}
pub fn is_this_pc(text: &str) -> bool {
    contains_ci(text, THIS_PC_CLSID)
}
pub fn is_shell_prefix(text: &str) -> bool {
    text.get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("shell:"))
}
pub fn is_virtual_folder(text: &str) -> bool {
    text.starts_with("::{") && !is_this_pc(text)
}
fn is_namespace(text: &str) -> bool {
    text.starts_with("::") || is_shell_prefix(text) || is_recycle_bin(text) || is_this_pc(text)
}
/// System package paths are never a launch target (aliases pass them as argv).
pub fn is_package_path(text: &str) -> bool {
    contains_ci(text, "\\Microsoft\\WindowsApps")
        || (contains_ci(text, "\\WindowsApps\\") && contains_ci(text, "Program Files"))
}

/// What the filesystem says about a path (injected; may block on the network).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Dir,
    File,
    Missing,
}

/// Parse result before classification (01 `LaunchArguments`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    None,
    NewWindow,
    Select(String),
    Path(String),
}

pub(crate) fn select_target(path: Option<&str>) -> Target {
    match path {
        Some(p) if !p.is_empty() && !is_namespace(p) => Target::Select(p.into()),
        _ => Target::None,
    }
}

/// Consume only leading Explorer switches. Once the path starts, all remaining
/// commas belong to its name. Never probe opaque /idlist or /root payloads.
fn explorer_target(tokens: &[Token], raw_tail: Option<&str>) -> Target {
    let mut select = false;
    for (i, token) in tokens.iter().enumerate() {
        let mut part = token.text.as_str();
        if i > 0 {
            part = part.strip_prefix(',').unwrap_or(part).trim_start();
        }
        while part.starts_with('/') && !part.starts_with("//") {
            let (flag, rest) = part.split_once(',').unwrap_or((part, ""));
            if flag.eq_ignore_ascii_case("/select") {
                select = true;
            } else if !flag.eq_ignore_ascii_case("/e") && !flag.eq_ignore_ascii_case("/n") {
                return Target::None;
            }
            part = rest.trim_start();
        }
        if !part.is_empty() {
            let path = part.trim_matches('"');
            return if select {
                // Explorer accepts an unquoted remainder after /select, including spaces.
                // Preserve repeated spaces, but never consume a second switch or quoted argument.
                if i + 1 < tokens.len()
                    && is_absolute_like(path)
                    && tokens[i + 1..]
                        .iter()
                        .all(|t| !t.text.starts_with('/') && !is_absolute_like(&t.text))
                {
                    if let Some(tail) = raw_tail
                        .and_then(|s| s.split_once(path))
                        .map(|(_, tail)| tail)
                        .filter(|s| !s.contains('"'))
                    {
                        return select_target(Some(&format!(
                            "{path}{}",
                            tail.trim_end_matches('\0').trim_end()
                        )));
                    }
                }
                select_target(Some(path))
            } else if path.is_empty() || is_package_path(path) {
                Target::None
            } else {
                Target::Path(path.into())
            };
        }
    }
    Target::None
}

/// Rules 3–6 on the argument tokens (argv0 already removed; flags other than
/// `--new-window` / `--select` removed by the caller). `raw_tail` is the raw
/// text from the first token to the end (rule 5), when it is contiguous.
pub fn target(
    tokens: &[Token],
    raw_tail: Option<&str>,
    probe: &mut dyn FnMut(&str) -> Probe,
) -> Target {
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i].text.as_str();
        if t.eq_ignore_ascii_case("--new-window") {
            return Target::NewWindow;
        }
        if t.eq_ignore_ascii_case("--select") {
            return select_target(tokens.get(i + 1).map(|t| t.text.as_str()));
        }
        if t.starts_with('/') && !t.starts_with("//") {
            return explorer_target(&tokens[i..], raw_tail);
        }
        i += 1;
    }
    for t in tokens.iter().rev() {
        let t = t.text.as_str();
        if t.is_empty() || is_package_path(t) {
            continue;
        }
        if crate::location::VirtualLocation::parse(t).is_some()
            || is_recycle_bin(t)
            || is_virtual_folder(t)
            || is_this_pc(t)
            || is_shell_prefix(t)
            || t.eq_ignore_ascii_case(crate::location::HOME_ADDRESS)
        {
            return Target::Path(t.into());
        }
        if probe(t) != Probe::Missing {
            return Target::Path(t.into());
        }
    }
    if let Some(tail) = raw_tail
        .map(|t| t.trim().trim_matches('"').trim_end_matches('\0').trim())
        .filter(|t| !t.is_empty() && !is_package_path(t))
    {
        if tokens.len() > 1 && probe(tail) != Probe::Missing {
            return Target::Path(tail.into());
        }
    }
    Target::None
}

/// The classified launch target: what a cold start and a running instance do.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Launch {
    /// No target: cold start opens the start folder; forwarded = bring to front.
    #[default]
    None,
    NewWindow,
    Folder(PathBuf),
    /// Forward the real file over IPC, but load its virtual root on cold start.
    Archive {
        file: PathBuf,
        root: PathBuf,
    },
    /// Parent folder + select this item (a file argument).
    File(PathBuf),
    /// `--select`: parent + select, never navigating into a selected folder.
    Select(PathBuf),
    RecycleBin,
    /// The rewrite's own Home address (`::home::`).
    Home,
    /// This PC: nothing at a cold start (Home is the default), bring to front.
    ThisPc,
    /// Other `::{CLSID}` / unresolvable `shell:`: `explorer.exe <arg>`.
    Delegate(String),
    /// A single absolute path that does not exist: a cold start shows the error
    /// page (M2 behaviour); a running instance drops it.
    Missing(PathBuf),
}

/// Classify a target. `shell` resolves `shell:<name>` to a folder (fixes 01 #4).
pub fn classify(
    target: Target,
    probe: &mut dyn FnMut(&str) -> Probe,
    shell: &dyn Fn(&str) -> Option<PathBuf>,
) -> Launch {
    match target {
        Target::None => Launch::None,
        Target::NewWindow => Launch::NewWindow,
        Target::Select(p) | Target::Path(p)
            if crate::location::VirtualLocation::parse(&p).is_some() =>
        {
            crate::location::VirtualLocation::parse(&p)
                .and_then(|v| v.restore_folder().map(Path::to_owned))
                .map_or(Launch::Home, Launch::Folder)
        }
        Target::Select(p) => match probe(&p) {
            Probe::Missing => {
                let parent = Path::new(&p).parent().map(Path::to_path_buf);
                // Target and parent both missing → ignored.
                match parent.as_deref().map(|q| probe(&q.to_string_lossy())) {
                    Some(Probe::Dir) => Launch::Select(p.into()),
                    _ => Launch::None,
                }
            }
            kind => {
                let path = PathBuf::from(&p);
                let parent_ok = select_parent(&path).is_some();
                if parent_ok {
                    Launch::Select(path)
                } else if kind == Probe::Dir {
                    Launch::Folder(path)
                } else {
                    Launch::None
                }
            }
        },
        Target::Path(p) => {
            if p.eq_ignore_ascii_case(crate::location::HOME_ADDRESS) {
                return Launch::Home;
            }
            if is_recycle_bin(&p) {
                return Launch::RecycleBin;
            }
            if is_this_pc(&p) {
                return Launch::ThisPc;
            }
            if is_virtual_folder(&p) {
                return Launch::Delegate(p);
            }
            if is_shell_prefix(&p) {
                return match shell(&p) {
                    Some(folder) => Launch::Folder(folder),
                    None => Launch::Delegate(p),
                };
            }
            open_path(&p, probe(&p))
        }
    }
}

pub fn open_path(path: &str, kind: Probe) -> Launch {
    match kind {
        Probe::Dir => Launch::Folder(path.into()),
        Probe::File => match crate::location::local_zip_root(Path::new(path), false) {
            Some(root) => Launch::Archive {
                file: path.into(),
                root,
            },
            None => Launch::File(path.into()),
        },
        Probe::Missing => Launch::None,
    }
}

/// `(parent, name)` for a select / file target: a trailing separator is
/// dropped first; a root (or a path without a parent) has none.
pub fn select_parent(path: &Path) -> Option<(PathBuf, String)> {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    let trimmed = if trimmed.ends_with(':') {
        return None;
    } else {
        Path::new(trimmed)
    };
    let name = trimmed.file_name()?.to_string_lossy().into_owned();
    let parent = trimmed.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    Some((parent.to_path_buf(), name))
}

/// Absolute-looking (drive or UNC) — for the cold-start error-page exception.
pub fn is_absolute_like(text: &str) -> bool {
    let b = text.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'))
        || text.starts_with("\\\\")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }
    fn texts(raw: &str) -> Vec<String> {
        tokenize(&w(raw)).into_iter().map(|t| t.text).collect()
    }
    struct Fs(HashMap<String, Probe>);
    impl Fs {
        fn new(entries: &[(&str, Probe)]) -> Self {
            Self(
                entries
                    .iter()
                    .map(|(p, k)| (p.to_ascii_lowercase(), *k))
                    .collect(),
            )
        }
        fn probe(&self) -> impl FnMut(&str) -> Probe + '_ {
            |p: &str| {
                *self
                    .0
                    .get(&p.trim_end_matches('\\').to_ascii_lowercase())
                    .or_else(|| self.0.get(&p.to_ascii_lowercase()))
                    .unwrap_or(&Probe::Missing)
            }
        }
    }
    /// The full pipeline on a raw line (argv0 detection by name, rule 2).
    fn parse(raw: &str, fs: &Fs) -> Launch {
        let units = w(raw);
        let mut tokens = tokenize(&units);
        if tokens.first().is_some_and(|t| is_argv0(&t.text)) {
            tokens.remove(0);
        }
        let tail = tokens
            .first()
            .map(|t| String::from_utf16_lossy(&units[t.start..]));
        let mut probe = fs.probe();
        let target = target(&tokens, tail.as_deref(), &mut probe);
        let shell = |s: &str| {
            s.eq_ignore_ascii_case("shell:Downloads")
                .then(|| PathBuf::from("C:\\Users\\u\\Downloads"))
        };
        classify(target, &mut probe, &shell)
    }

    #[test]
    fn explorer_unicode_and_attached_quotes() {
        assert!(!is_shell_prefix(r"D:\ab中文\file.txt"));
        assert!(is_shell_prefix("ShElL:Downloads"));
        assert_eq!(
            texts(r#"/e,/select,"D:\My Downloads\a,b 中文.txt" --new-window"#),
            [r"/e,/select,D:\My Downloads\a,b 中文.txt", "--new-window"]
        );
    }

    #[test]
    fn tokenizer_has_no_escapes_and_strips_quotes_and_trailing_nul() {
        assert_eq!(texts(r#""C:\" x"#), vec!["C:\\", "x"]);
        assert_eq!(texts(r#"  a   "b c"  d"#), vec!["a", "b c", "d"]);
        assert_eq!(texts(r#""unclosed path"#), vec!["unclosed path"]);
        assert_eq!(texts("::{ABC}\0"), vec!["::{ABC}"]);
        assert_eq!(texts("a\tb"), vec!["a", "b"]);
        assert!(texts("   ").is_empty());
        let t = tokenize(&w(r#"exe "D:\a b" c"#));
        assert_eq!((t[1].start, t[2].start), (4, 13));
    }

    #[test]
    fn argv0_names_are_recognised_by_position_and_name() {
        assert!(is_argv0("C:\\x\\OrielFolderDev.exe"));
        assert!(is_argv0("orielfolder-dev.exe"));
        assert!(is_argv0("D:\\bin\\AppX\\Span.dll"));
        assert!(!is_argv0("D:\\folder"));
        let fs = Fs::new(&[("D:\\a", Probe::Dir)]);
        assert_eq!(
            parse("OrielFolderDev.exe D:\\a", &fs),
            Launch::Folder("D:\\a".into())
        );
        assert_eq!(parse("D:\\a", &fs), Launch::Folder("D:\\a".into()));
    }

    #[test]
    fn every_row_of_the_01_argument_table() {
        let fs = Fs::new(&[
            ("D:\\a b", Probe::Dir),
            ("D:\\a", Probe::Dir),
            ("D:\\a\\x.txt", Probe::File),
            ("D:\\a\\sub", Probe::Dir),
            ("C:\\", Probe::Dir),
        ]);
        // No arguments.
        assert_eq!(parse("orielfolder-dev.exe", &fs), Launch::None);
        // Folder (quoted, with a space).
        assert_eq!(
            parse(r#"x.exe "D:\a b""#, &fs),
            Launch::Folder("D:\\a b".into())
        );
        // File → parent + select.
        assert_eq!(
            parse(r"OrielFolder.exe D:\a\x.txt", &fs),
            Launch::File("D:\\a\\x.txt".into())
        );
        // --select a folder: selected in its parent, never entered.
        assert_eq!(
            parse(r#"OrielFolder.exe --select "D:\a\sub""#, &fs),
            Launch::Select("D:\\a\\sub".into())
        );
        // --new-window.
        assert_eq!(
            parse("OrielFolder.exe --new-window", &fs),
            Launch::NewWindow
        );
        assert_eq!(
            parse("OrielFolder.exe --NEW-WINDOW D:\\a", &fs),
            Launch::NewWindow
        );
        // Recycle Bin: name and both CLSID forms (one unified test, 01 #5).
        for bin in [
            "shell:RecycleBinFolder",
            "::{645FF040-5081-101B-9F08-00AA002F954E}",
            "shell:::{645ff040-5081-101b-9f08-00aa002f954e}",
        ] {
            assert_eq!(
                parse(&format!("OrielFolder.exe {bin}"), &fs),
                Launch::RecycleBin
            );
        }
        // This PC.
        assert_eq!(
            parse(
                "OrielFolder.exe ::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
                &fs
            ),
            Launch::ThisPc
        );
        // Other CLSID (control panel) → explorer, also with a trailing NUL.
        assert_eq!(
            parse(
                "OrielFolder.exe ::{26EE0668-A00A-44D7-9371-BEB064C98683}\0",
                &fs
            ),
            Launch::Delegate("::{26EE0668-A00A-44D7-9371-BEB064C98683}".into())
        );
        // shell: resolvable → folder (fixes 01 #4); unresolvable → explorer.
        assert_eq!(
            parse("OrielFolder.exe shell:Downloads", &fs),
            Launch::Folder("C:\\Users\\u\\Downloads".into())
        );
        assert_eq!(
            parse("OrielFolder.exe shell:ControlPanelFolder", &fs),
            Launch::Delegate("shell:ControlPanelFolder".into())
        );
        // System package path → skipped (no WindowsApps folder opened).
        assert_eq!(
            parse(
                r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\orielfolder-dev.exe",
                &fs
            ),
            Launch::None
        );
        assert_eq!(
            parse(
                r#""C:\Program Files\WindowsApps\Pkg_1.0\OrielFolder.exe" "C:\Program Files\WindowsApps\Pkg_1.0""#,
                &fs
            ),
            Launch::None
        );
    }

    #[test]
    fn edge_cases_quoted_root_unquoted_spaces_last_token_first() {
        let fs = Fs::new(&[
            ("C:\\", Probe::Dir),
            ("D:\\My Folder", Probe::Dir),
            ("D:\\a", Probe::Dir),
            ("D:\\b", Probe::Dir),
        ]);
        // "C:\" is not broken into C:" (no CommandLineToArgvW).
        assert_eq!(
            parse(r#"OrielFolder.exe "C:\""#, &fs),
            Launch::Folder("C:\\".into())
        );
        // Unquoted path with spaces → whole-tail fallback (jump list).
        assert_eq!(
            parse(r"OrielFolder.exe D:\My Folder", &fs),
            Launch::Folder("D:\\My Folder".into())
        );
        // Several valid tokens: the last one wins.
        assert_eq!(
            parse(r"OrielFolder.exe D:\a D:\b", &fs),
            Launch::Folder("D:\\b".into())
        );
        // Missing path → None (never the raw string).
        assert_eq!(parse(r"OrielFolder.exe D:\nope", &fs), Launch::None);
        // --select with a namespace target, or no target → None.
        assert_eq!(
            parse("OrielFolder.exe --select shell:RecycleBinFolder", &fs),
            Launch::None
        );
        assert_eq!(parse("OrielFolder.exe --select", &fs), Launch::None);
        // --select on a root folder: no parent → open it as a folder.
        assert_eq!(
            parse(r#"OrielFolder.exe --select "C:\""#, &fs),
            Launch::Folder("C:\\".into())
        );
        // --select a missing item whose parent exists → still select (waits ≤ 2 s).
        assert_eq!(
            parse(r"OrielFolder.exe --select D:\a\later.txt", &fs),
            Launch::Select("D:\\a\\later.txt".into())
        );
        // Both target and parent missing → ignored.
        assert_eq!(parse(r"OrielFolder.exe --select Q:\x\y", &fs), Launch::None);
        // Internal Home address.
        assert_eq!(parse("OrielFolder.exe ::home::", &fs), Launch::Home);
    }

    #[test]
    fn select_parent_splits_and_rejects_roots() {
        assert_eq!(
            select_parent(Path::new("D:\\a\\sub\\")),
            Some((PathBuf::from("D:\\a"), "sub".into()))
        );
        assert_eq!(select_parent(Path::new("C:\\")), None);
        assert_eq!(select_parent(Path::new("C:")), None);
        assert_eq!(
            select_parent(Path::new("\\\\srv\\share\\x.txt")),
            Some((PathBuf::from("\\\\srv\\share"), "x.txt".into()))
        );
        assert!(is_absolute_like("D:\\x"));
        assert!(is_absolute_like("\\\\srv\\s"));
        assert!(!is_absolute_like("rel"));
    }
}

#[test]
fn s2_explorer_selection_preserves_unquoted_spaces_and_commas() {
    for args in [
        r"/select,D:\WeChat Files\收件箱\a,b.txt",
        r"/e,/select, D:\WeChat Files\收件箱\a,b.txt",
        r"/select , D:\WeChat Files\收件箱\a,b.txt",
    ] {
        let raw = format!("OrielFolderDev.exe {args}")
            .encode_utf16()
            .collect::<Vec<_>>();
        let tokens = tokenize(&raw)
            .into_iter()
            .skip(1)
            .map(|t| t.text.into())
            .collect();
        let expected = r"D:\WeChat Files\收件箱\a,b.txt";
        let cli = crate::cli::Cli::parse_tokens(
            tokens,
            Some(&raw),
            &mut |p| {
                if p == expected {
                    Probe::File
                } else {
                    Probe::Missing
                }
            },
            &|_| None,
        )
        .unwrap();
        assert_eq!(cli.launch, Launch::Select(expected.into()));
        assert_eq!(cli.folder.as_deref(), Path::new(expected).parent());
        assert_eq!(cli.select_name.as_deref(), Some("a,b.txt"));
    }
}
