//! Command-line options, preserving native Windows paths.

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};
#[cfg(not(feature = "release"))]
#[derive(Clone, Default, PartialEq)]
pub struct TestHook {
    pub select: Option<String>,
    pub refresh_after_ms: Option<u64>,
    pub no_watch: bool,
    /// Opens the nav bar view menu after the first listing (screenshots).
    pub open_menu: bool,
    /// Expands every top-level folder of the first listing in Details (inline
    /// tree benchmarks / screenshots); a scroll bench waits for the children.
    pub expand_all: bool,
    /// Opens the F2 rename editor on the focused item after the first listing
    /// (rename smoke runs drive the EDIT with posted messages, no real input).
    pub rename: bool,
    /// Opens the Action Log page after the first listing (screenshots).
    pub action_log: bool,
    pub home: bool,
    /// Starts in the Recycle Bin view backed by N synthetic items (a fake backend;
    /// the real bin is never touched) — screenshots and the bin scroll bench.
    pub bin_fake: Option<usize>,
    /// `bin_act=<token>:<select|restore|delete>`: enters the (real) Recycle Bin and,
    /// once listed, selects ONLY items whose name contains `<token>` (≥ 8 chars) and
    /// whose original folder is under `D:\project\Orielfolder\oriel-tests\runs\cargo\m37-ui-smoke\`, then runs the UI
    /// action (delete shows the confirmation). Dev smoke of the real bin with the
    /// session's own test files; never touches any other item.
    pub bin_act: Option<String>,
    /// `ops=<step>+<step>…`: M4 file-operation smoke steps (paths under `oriel-tests\`
    /// only; see `pane::ops::test_ops_tick`), one every 1.5 s after startup.
    pub ops: Vec<String>,
}

// A Dev command may carry an archive password. Debugging the enclosing
// Cli must never stringify the raw command or its arguments.
#[cfg(not(feature = "release"))]
impl std::fmt::Debug for TestHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestHook").finish_non_exhaustive()
    }
}

#[cfg(not(feature = "release"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldBench {
    pub steps: usize,
    pub interval_ms: u32,
}

#[derive(Debug, Default, PartialEq)]
pub struct Cli {
    pub download_site: Option<String>,
    pub file_dialog_picker: Option<String>,
    pub nav_bench: Vec<PathBuf>,
    pub thumb_bench_ui: Option<PathBuf>,
    #[cfg(not(feature = "release"))]
    pub test_hook: Option<TestHook>,
    pub folder: Option<PathBuf>,
    pub start_location: Option<crate::location::SpecialLocation>,
    /// The classified launch target (01 §参数; `--new-window`, `--select`, …).
    pub launch: crate::launch::Launch,
    /// Cold start of a file / `--select` target: select this item in `folder`.
    pub select_name: Option<String>,
    pub out: Option<PathBuf>,
    pub exit_after_ms: Option<u64>,
    pub exit_after_first_frame: bool,
    pub mica: bool,
    pub new_instance: bool,
    pub startup: bool,
    #[cfg(not(feature = "release"))]
    pub dev_scope: Option<String>,
    #[cfg(not(feature = "release"))]
    pub dev_localappdata: Option<PathBuf>,
    #[cfg(not(feature = "release"))]
    pub dev_autostart: Option<crate::autostart::Action>,
    pub scroll_bench: bool,
    pub scroll_frames: Option<usize>,
    pub scroll_speed: Option<f64>,
    #[cfg(not(feature = "release"))]
    pub bench_play: Option<OsString>,
    #[cfg(not(feature = "release"))]
    pub hold_bench: Option<HoldBench>,
    /// `--view <details|list|miller|0..10>`: view for this run only (benchmarks); never persisted.
    pub view: Option<crate::view_mode::ViewMode>,
    #[cfg(not(feature = "release"))]
    pub crash_test: Option<String>,
}

pub const OPEN_DOWNLOADS: &str = "settings:open:downloads";

pub fn download_site(value: &str) -> Option<String> {
    crate::download_rules::normalize_host(value)
        .ok()
        .filter(|host| host == value)
}

#[test]
fn browser_settings_accepts_only_one_canonical_host() {
    let parse = |args: &[&str]| Cli::parse(args.iter().map(OsString::from));
    let cli = parse(&[OPEN_DOWNLOADS, "portal.test"]).unwrap();
    assert_eq!(cli.download_site.as_deref(), Some("portal.test"));
    assert!(cli.folder.is_none());
    assert!(parse(&[OPEN_DOWNLOADS, "portal.test/path"]).is_err());
    assert!(parse(&[OPEN_DOWNLOADS, "portal.test", "--new-window"]).is_err());
}

impl Cli {
    /// Parse arguments after the executable name (one token per argument; the
    /// real filesystem is probed, `shell:` names are delegated).
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        Self::parse_tokens(
            args.into_iter().collect(),
            None,
            &mut startup_probe,
            &|_| None,
        )
    }
    /// Parse the raw process command line (`GetCommandLineW`): the 01 tokenizer
    /// (quotes without escapes, so `"C:\"` survives), argv0 always skipped.
    pub fn parse_command_line(
        raw: &[u16],
        shell: &dyn Fn(&str) -> Option<PathBuf>,
    ) -> Result<Self, String> {
        let tokens = crate::launch::tokenize(raw)
            .into_iter()
            .skip(1)
            .map(|t| OsString::from(t.text))
            .collect();
        Self::parse_tokens(tokens, Some(raw), &mut startup_probe, shell)
    }
    /// Shared parser; `raw` enables the whole-tail fallback (01 rule 5).
    pub fn parse_tokens(
        tokens: Vec<OsString>,
        raw: Option<&[u16]>,
        probe: &mut dyn FnMut(&str) -> crate::launch::Probe,
        shell: &dyn Fn(&str) -> Option<PathBuf>,
    ) -> Result<Self, String> {
        use crate::launch::{self, Launch, Target, Token};
        let mut cli = Self::default();
        if tokens.first().is_some_and(|arg| arg == OPEN_DOWNLOADS) {
            let [_, host] = tokens.as_slice() else {
                return Err("expected one download site".into());
            };
            cli.download_site = Some(
                host.to_str()
                    .and_then(download_site)
                    .ok_or("invalid download site")?,
            );
            return Ok(cli);
        }
        let mut positional: Vec<Token> = Vec::new();
        // The same tokens unconverted: non-Unicode Windows paths stay exact.
        let mut positional_os: Vec<OsString> = Vec::new();
        let mut positional_tail = true;
        let mut new_window = false;
        let mut select: Option<Option<String>> = None;
        #[cfg(not(feature = "release"))]
        let (mut hold_folder, mut hold_steps, mut hold_interval) = (None, None, None);
        let mut args = tokens.into_iter().peekable();
        while let Some(arg) = args.next() {
            if arg.to_string_lossy().starts_with('-') && !positional.is_empty() {
                positional_tail = false;
            }
            match arg.to_str() {
                Some(a) if a.eq_ignore_ascii_case("--new-window") => new_window = true,
                Some(a) if a.eq_ignore_ascii_case("--select") => {
                    let value = args
                        .next_if(|v| !v.to_string_lossy().starts_with("--"))
                        .map(|v| v.to_string_lossy().into_owned());
                    if select.is_none() {
                        select = Some(value);
                    }
                }
                Some("--file-dialog-picker") => {
                    if cli.file_dialog_picker.is_some() {
                        return Err("--file-dialog-picker specified twice".into());
                    }
                    let name = args
                        .next()
                        .and_then(|s| s.into_string().ok())
                        .filter(|s| !s.trim().is_empty() && !s.starts_with('-'))
                        .ok_or("--file-dialog-picker requires a pipe name")?;
                    cli.file_dialog_picker = Some(name);
                }
                Some("--nav-bench") => {
                    if !cli.nav_bench.is_empty() {
                        return Err("--nav-bench specified twice".into());
                    }
                    let value = args
                        .next()
                        .filter(|s| !s.to_string_lossy().starts_with('-'))
                        .ok_or("--nav-bench requires folders")?;
                    let units: Vec<_> = value.encode_wide().collect();
                    for path in units.split(|u| *u == 59) {
                        if path.is_empty() {
                            return Err("--nav-bench contains an empty folder".into());
                        }
                        cli.nav_bench.push(OsString::from_wide(path).into());
                    }
                }
                #[cfg(not(feature = "release"))]
                Some("--test-hook") => {
                    if cli.test_hook.is_some() {
                        return Err("--test-hook specified twice".into());
                    }
                    let value = args
                        .next()
                        .and_then(|v| v.into_string().ok())
                        .ok_or("--test-hook requires UTF-8 actions")?;
                    let mut hook = TestHook::default();
                    for action in test_hook_actions(&value) {
                        if let Some(name) = action.strip_prefix("select=") {
                            hook.select = Some(name.into());
                        } else if let Some(ms) = action.strip_prefix("refresh_after_ms=") {
                            hook.refresh_after_ms =
                                Some(ms.parse().map_err(|_| "invalid test refresh delay")?);
                        } else if action == "no_watch" {
                            hook.no_watch = true;
                        } else if action == "open_menu" {
                            hook.open_menu = true;
                        } else if action == "expand_all" {
                            hook.expand_all = true;
                        } else if action == "rename" {
                            hook.rename = true;
                        } else if action == "action_log" {
                            hook.action_log = true;
                        } else if action == "home" {
                            hook.home = true;
                        } else if let Some(steps) = action.strip_prefix("ops=") {
                            hook.ops.clear();
                            let mut start = 0;
                            let mut pieces = hook_separators(steps, '+')
                                .chain(std::iter::once(steps.len()))
                                .map(|end| {
                                    let piece = &steps[start..end];
                                    start = end + 1;
                                    piece
                                })
                                .peekable();
                            while let Some(step) = pieces.next() {
                                let mut step = step.to_owned();
                                // '+' also belongs to the Ctrl+Home / Ctrl+End preview chords.
                                if step.eq_ignore_ascii_case("preview:key:ctrl")
                                    && pieces.peek().is_some_and(|key| {
                                        key.eq_ignore_ascii_case("home")
                                            || key.eq_ignore_ascii_case("end")
                                    })
                                {
                                    step.push('+');
                                    step.push_str(pieces.next().unwrap_or_default());
                                }
                                hook.ops.push(step);
                            }
                        } else if let Some(spec) = action.strip_prefix("bin_act=") {
                            hook.bin_act = Some(spec.into());
                        } else if let Some(n) = action.strip_prefix("bin_fake=") {
                            hook.bin_fake =
                                Some(n.parse().map_err(|_| "invalid bin_fake item count")?);
                        } else {
                            return Err("unknown test hook action".into());
                        }
                    }
                    cli.test_hook = Some(hook);
                }
                #[cfg(not(feature = "release"))]
                Some(flag @ ("--hold-bench" | "--hold-steps" | "--hold-interval-ms")) => {
                    let value = args
                        .next()
                        .filter(|v| !v.is_empty() && !v.to_string_lossy().starts_with('-'))
                        .ok_or_else(|| format!("{flag} requires a value"))?;
                    match flag {
                        "--hold-bench" => {
                            if hold_folder.replace(PathBuf::from(value)).is_some() {
                                return Err("--hold-bench specified twice".into());
                            }
                        }
                        "--hold-steps" => {
                            hold_steps = Some(
                                value
                                    .to_str()
                                    .and_then(|s| s.parse::<usize>().ok())
                                    .filter(|&n| n > 0)
                                    .ok_or("--hold-steps requires a positive integer")?,
                            );
                        }
                        _ => {
                            hold_interval = Some(
                                value
                                    .to_str()
                                    .and_then(|s| s.parse::<i32>().ok())
                                    .filter(|&n| n > 0)
                                    .ok_or(
                                        "--hold-interval-ms requires an integer in 1..=2147483647",
                                    )? as u32,
                            );
                        }
                    }
                }
                Some(
                    "--out" | "--exit-after-ms" | "--scroll-bench" | "--scroll-frames"
                    | "--scroll-speed" | "--view" | "--thumb-bench-ui",
                ) => {
                    let flag = arg.to_str().unwrap();
                    let value = args
                        .next()
                        .filter(|v| !v.is_empty() && !v.to_string_lossy().starts_with('-'))
                        .ok_or_else(|| format!("{flag} requires a value"))?;
                    if flag == "--thumb-bench-ui" {
                        if cli.thumb_bench_ui.is_some() {
                            return Err("--thumb-bench-ui specified twice".into());
                        }
                        cli.thumb_bench_ui = Some(value.into());
                    } else if flag == "--out" {
                        cli.out = Some(value.into());
                    } else if flag == "--scroll-bench" {
                        if cli.folder.is_some() || cli.start_location.is_some() {
                            return Err("only one folder is accepted".into());
                        }
                        cli.folder = Some(value.into());
                        cli.scroll_bench = true;
                    } else if flag == "--scroll-frames" {
                        cli.scroll_frames = Some(
                            value
                                .to_str()
                                .and_then(|s| s.parse::<usize>().ok())
                                .filter(|n| *n >= 2)
                                .ok_or("--scroll-frames requires an integer >= 2")?,
                        );
                    } else if flag == "--view" {
                        if cli.view.is_some() {
                            return Err("--view specified twice".into());
                        }
                        cli.view = Some(
                            value
                                .to_str()
                                .and_then(parse_view)
                                .ok_or("--view requires details, list, miller, icon or 0..10")?,
                        );
                    } else if flag == "--scroll-speed" {
                        cli.scroll_speed = Some(
                            value
                                .to_str()
                                .and_then(|s| s.parse::<f64>().ok())
                                .filter(|v| v.is_finite() && *v > 0.0)
                                .ok_or("--scroll-speed requires positive finite DIP/s")?,
                        );
                    } else {
                        cli.exit_after_ms = Some(
                            value
                                .to_str()
                                .and_then(|s| s.parse::<u64>().ok())
                                .ok_or_else(|| {
                                    "--exit-after-ms requires an unsigned integer in milliseconds"
                                        .to_string()
                                })?,
                        );
                    }
                }
                #[cfg(not(feature = "release"))]
                Some("--bench-play") => {
                    let name = args.next().filter(|name| {
                        let mut parts = Path::new(name).components();
                        matches!(parts.next(), Some(std::path::Component::Normal(part)) if part == name)
                            && parts.next().is_none()
                    }).ok_or("--bench-play requires one file name")?;
                    if cli.bench_play.replace(name).is_some() {
                        return Err("--bench-play specified twice".into());
                    }
                }
                Some("--exit-after-first-frame") => cli.exit_after_first_frame = true,
                Some("--mica") => cli.mica = true,
                Some("--new-instance") => cli.new_instance = true,
                Some("--startup") => cli.startup = true,
                #[cfg(not(feature = "release"))]
                Some("--dev-scope") => {
                    let scope = args
                        .next()
                        .and_then(|v| v.into_string().ok())
                        .filter(|s| crate::identity::valid_scope(s))
                        .ok_or("--dev-scope requires a valid instance scope")?;
                    cli.dev_scope = Some(scope);
                }
                #[cfg(not(feature = "release"))]
                Some("--dev-localappdata") => {
                    let dir = args
                        .next()
                        .map(PathBuf::from)
                        .filter(|p| crate::identity::valid_dev_data_dir(p).is_some())
                        .ok_or("--dev-localappdata requires an absolute path without quotes")?;
                    cli.dev_localappdata = Some(dir);
                }
                #[cfg(not(feature = "release"))]
                Some("--dev-autostart") => {
                    let action = args
                        .next()
                        .and_then(|v| crate::autostart::Action::parse(v.to_str()?))
                        .ok_or("--dev-autostart requires on, task, off or state")?;
                    cli.dev_autostart = Some(action);
                }
                #[cfg(not(feature = "release"))]
                Some("--crash-test") => {
                    let kind = args.next().ok_or("--crash-test requires panic or av")?;
                    match kind.to_str() {
                        Some("panic" | "av") => cli.crash_test = kind.into_string().ok(),
                        _ => return Err("--crash-test requires panic or av".into()),
                    }
                }
                _ if arg.to_string_lossy().starts_with('-') => {
                    return Err(format!("unknown flag: {}", arg.to_string_lossy()));
                }
                _ => {
                    positional.push(Token {
                        text: arg.to_string_lossy().into_owned(),
                        start: 0,
                    });
                    positional_os.push(arg);
                }
            }
        }
        if cli.scroll_bench && !positional.is_empty() {
            return Err("only one folder is accepted".into());
        }
        #[cfg(not(feature = "release"))]
        if let Some(folder) = hold_folder {
            if cli.out.is_none()
                || !positional.is_empty()
                || new_window
                || select.is_some()
                || cli.scroll_bench
                || !cli.nav_bench.is_empty()
                || cli.thumb_bench_ui.is_some()
                || cli.exit_after_first_frame
                || cli.exit_after_ms.is_some()
                || cli.startup
                || cli.dev_autostart.is_some()
                || cli.crash_test.is_some()
            {
                return Err("--hold-bench requires --out and its own folder; cannot combine with other benches, launch targets or exit flags".into());
            }
            cli.folder = Some(folder);
            cli.new_instance = true;
            cli.hold_bench = Some(HoldBench {
                steps: hold_steps.unwrap_or(300),
                interval_ms: hold_interval.unwrap_or(33),
            });
        } else if hold_steps.is_some() || hold_interval.is_some() {
            return Err("--hold-steps and --hold-interval-ms require --hold-bench".into());
        }
        // Whole-tail fallback (rule 5): the raw text from the first positional
        // token to the end, valid only while no flag follows that token.
        let tail = raw
            .zip(positional.first())
            .filter(|_| positional_tail)
            .and_then(|(raw, first)| {
                let text = String::from_utf16_lossy(raw);
                let at = text.rfind(first.text.as_str())?;
                Some(text[at..].to_string())
            });
        let target = if new_window {
            Target::NewWindow
        } else if let Some(select) = select {
            launch::select_target(select.as_deref())
        } else {
            launch::target(&positional, tail.as_deref(), probe)
        };
        let mut launch = launch::classify(target, probe, shell);
        if launch == Launch::None && positional.len() == 1 && !new_window {
            let only = positional[0].text.as_str();
            if launch::is_absolute_like(only) && !launch::is_package_path(only) {
                launch = Launch::Missing(only.into());
            }
        }
        if let Launch::Folder(p) | Launch::Missing(p) = &mut launch {
            if let Some(i) = positional
                .iter()
                .position(|t| Path::new(&t.text) == p.as_path())
            {
                *p = PathBuf::from(&positional_os[i]);
            }
        }
        match &launch {
            Launch::Folder(p) | Launch::Missing(p) => cli.folder = Some(p.clone()),
            Launch::File(p) | Launch::Select(p) => {
                if let Some((parent, name)) = launch::select_parent(p) {
                    cli.folder = Some(parent);
                    cli.select_name = Some(name);
                }
            }
            Launch::RecycleBin => {
                cli.start_location = Some(crate::location::SpecialLocation::RecycleBin)
            }
            Launch::Home => cli.start_location = Some(crate::location::SpecialLocation::Home),
            Launch::None
            | Launch::NewWindow
            | Launch::ThisPc
            | Launch::Delegate(_)
            | Launch::Archive { .. } => {}
        }
        if let Launch::Archive { root, .. } = &launch {
            cli.folder = Some(root.clone());
        } else if let Some(l) = cli
            .folder
            .as_deref()
            .and_then(crate::location::VirtualLocation::from_path)
        {
            cli.folder = l.restore_folder().map(Path::to_owned);
            if cli.folder.is_none() {
                cli.start_location = Some(crate::location::SpecialLocation::Home);
            }
        }
        if !cli.scroll_bench {
            cli.launch = launch;
        }
        if !cli.nav_bench.is_empty()
            && (cli.out.is_none()
                || cli.scroll_bench
                || cli.folder.is_some()
                || cli.start_location.is_some()
                || cli.exit_after_ms.is_some()
                || cli.exit_after_first_frame)
        {
            return Err(
                "--nav-bench requires --out and cannot combine with folder, exit or scroll flags"
                    .into(),
            );
        }
        if cli.scroll_bench
            && (cli.out.is_none() || cli.exit_after_first_frame || cli.exit_after_ms.is_some())
        {
            return Err(
                "--scroll-bench requires --out and cannot be combined with exit flags".into(),
            );
        }
        #[cfg(not(feature = "release"))]
        if cli.bench_play.is_some()
            && (!cli.scroll_bench || cli.folder.is_none() || cli.test_hook.is_some())
        {
            return Err("--bench-play requires a folder scroll bench without a test hook".into());
        }
        if cli.scroll_frames.is_some() && !cli.scroll_bench {
            return Err("--scroll-frames requires --scroll-bench".into());
        }
        if cli.scroll_speed.is_some() && !cli.scroll_bench {
            return Err("--scroll-speed requires --scroll-bench".into());
        }
        if cli.view.is_some_and(|v| !v.is_folder_view()) {
            return Err("--view requires a folder view".into());
        }
        if cli.thumb_bench_ui.is_some() {
            if !cli.new_instance
                || cli.out.is_none()
                || cli.folder.is_some()
                || cli.start_location.is_some()
                || cli.scroll_bench
                || !cli.nav_bench.is_empty()
                || cli.exit_after_ms.is_some()
                || cli.exit_after_first_frame
            {
                return Err("--thumb-bench-ui requires --new-instance and --out; cannot combine with folder, exit or other benches".into());
            }
            if cli.view.is_some_and(|v| !v.is_icon()) {
                return Err("--thumb-bench-ui requires an icon view".into());
            }
            #[cfg(not(feature = "release"))]
            if cli.crash_test.is_some() || cli.test_hook.is_some() {
                return Err("--thumb-bench-ui cannot combine with test/crash hooks".into());
            }
            cli.view = Some(cli.view.unwrap_or(crate::view_mode::ViewMode::IconMedium));
        }
        Ok(cli)
    }
}
/// The real filesystem probe (a network path may take a while; 01 accepts that).
/// The first pane resolves UNC file/directory metadata after presentation.
fn startup_probe(path: &str) -> crate::launch::Probe {
    if path.starts_with(r"\\") {
        crate::launch::Probe::Dir
    } else {
        probe_fs(path)
    }
}
pub fn probe_fs(path: &str) -> crate::launch::Probe {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => crate::launch::Probe::Dir,
        Ok(_) => crate::launch::Probe::File,
        Err(_) => crate::launch::Probe::Missing,
    }
}

fn parse_view(value: &str) -> Option<crate::view_mode::ViewMode> {
    use crate::view_mode::ViewMode;
    match value.to_ascii_lowercase().as_str() {
        "details" => Some(ViewMode::Details),
        "list" => Some(ViewMode::List),
        "miller" => Some(ViewMode::MillerColumns),
        "icon" => Some(ViewMode::IconMedium),
        "small" => Some(ViewMode::IconSmall),
        "medium" => Some(ViewMode::IconMedium),
        "large" => Some(ViewMode::IconLarge),
        "xlarge" => Some(ViewMode::IconExtraLarge),
        v => v.parse::<i64>().ok().and_then(ViewMode::from_i64),
    }
}

#[cfg(not(feature = "release"))]
fn hook_separators(value: &str, delimiter: char) -> impl Iterator<Item = usize> + '_ {
    let (mut depth, mut quoted, mut escaped) = (0u32, false, false);
    value.char_indices().filter_map(move |(index, c)| {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            return None;
        }
        if depth != 0 {
            match c {
                '"' => quoted = true,
                '[' | '{' => depth += 1,
                ']' | '}' => depth -= 1,
                _ => {}
            }
            return None;
        }
        if (c == '[' && value[..index].ends_with("cloud:roots:"))
            || (c == '{' && value[..index].ends_with("remote:connect:"))
        {
            depth = 1;
            return None;
        }
        (c == delimiter).then_some(index)
    })
}

#[cfg(not(feature = "release"))]
fn test_hook_actions(value: &str) -> impl Iterator<Item = &str> {
    let mut input = Some(value);
    std::iter::from_fn(move || {
        let remaining = input.take()?;
        let separator = hook_separators(remaining, ';').find(|&index| {
            let prefix = &remaining[..index];
            let chord = prefix
                .strip_prefix("ops=")
                .and_then(|ops| ops.rsplit_once("key:").map(|(_, chord)| chord));
            !chord.is_some_and(|chord| {
                chord.is_empty()
                    || chord.strip_suffix('+').is_some_and(|modifiers| {
                        modifiers.split('+').all(|modifier| {
                            ["ctrl", "control", "shift", "alt"]
                                .iter()
                                .any(|name| modifier.eq_ignore_ascii_case(name))
                        })
                    })
            })
        });
        if let Some(index) = separator {
            let action = &remaining[..index];
            input = Some(&remaining[index + 1..]);
            Some(action)
        } else {
            Some(remaining)
        }
    })
}

#[cfg(test)]
mod location_tests {
    use super::*;
    use crate::launch::{Launch, Probe};
    use crate::location::SpecialLocation;

    #[test]
    fn bug068_open_archive_and_preserve_selection_and_restore_rules() {
        let parse = |args: &str, kind| {
            let raw = format!("OrielFolderDev.exe {args}")
                .encode_utf16()
                .collect::<Vec<_>>();
            let tokens = crate::launch::tokenize(&raw)
                .into_iter()
                .skip(1)
                .map(|t| t.text.into())
                .collect();
            Cli::parse_tokens(tokens, Some(&raw), &mut |_| kind, &|_| None).unwrap()
        };
        for name in ["a.zip", "中文 空格, & 50%.7Z", "b.RAR", "c.ZIP"] {
            let path = format!(r"D:\dir\{name}");
            for switch in ["--select ", "/select,"] {
                let cli = parse(&format!(r#"{switch}"{path}""#), Probe::File);
                assert_eq!(cli.folder.as_deref(), Some(Path::new(r"D:\dir")));
                assert_eq!(cli.select_name.as_deref(), Some(name));
            }
            let cli = parse(&format!(r#""{path}""#), Probe::File);
            assert_eq!(cli.folder, Some(format!("archive://{path}").into()));
            assert_eq!(cli.select_name, None);
        }
        let dir = parse(r"D:\dir\photos.zip\", Probe::Dir);
        assert_eq!(dir.folder.as_deref(), Some(Path::new(r"D:\dir\photos.zip")));
        for name in ["a.tar.gz", "b.txt", "c.cab", "d.tar"] {
            let cli = parse(&format!(r"D:\dir\{name}"), Probe::File);
            assert_eq!(cli.folder.as_deref(), Some(Path::new(r"D:\dir")));
            assert_eq!(cli.select_name.as_deref(), Some(name));
        }
        let restored = parse(r"archive://D:\dir\a.zip", Probe::Missing);
        assert_eq!(restored.folder.as_deref(), Some(Path::new(r"D:\dir")));
        let unc = r"\\server\share\a.zip";
        assert_eq!(startup_probe(unc), Probe::Dir);
        assert_eq!(
            Cli::parse([unc.into()]).unwrap().folder.as_deref(),
            Some(Path::new(unc))
        );
        assert_eq!(
            parse(r"D:\dir\missing.zip", Probe::Missing).launch,
            Launch::Missing(r"D:\dir\missing.zip".into())
        );
    }

    #[test]
    fn file_dialog_picker_requires_one_pipe() {
        let flag = "--file-dialog-picker";
        let name = r"\\.\pipe\OrielFolderDev.FileDialog.v1.42.1";
        let cli = Cli::parse([flag.into(), name.into()]).unwrap();
        assert_eq!(cli.file_dialog_picker.as_deref(), Some(name));
        assert_eq!(cli.launch, Launch::None);
        for args in [
            vec![flag],
            vec![flag, ""],
            vec![flag, "--select"],
            vec![flag, name, flag, name],
        ] {
            assert!(Cli::parse(args.into_iter().map(OsString::from)).is_err());
        }
    }
    #[test]
    fn canonical_locations_and_plain_folder_words() {
        for input in [
            "shell:RecycleBinFolder",
            "::{645FF040-5081-101B-9F08-00AA002F954E}",
            "shell:::{645FF040-5081-101B-9F08-00AA002F954E}",
            "::home::",
        ] {
            let cli = Cli::parse([input.into()]).unwrap();
            assert_eq!(
                cli.start_location,
                Some(if input == "::home::" {
                    SpecialLocation::Home
                } else {
                    SpecialLocation::RecycleBin
                })
            );
            assert!(cli.folder.is_none());
            // Last valid token first (01 rule 4): a later folder wins.
            let cli = Cli::parse([input.into(), "C:\\".into()]).unwrap();
            assert_eq!(cli.folder, Some("C:\\".into()));
            assert!(cli.start_location.is_none());
        }
        // Address-bar words are not launch locations; missing relative words → none.
        for input in ["home", "回收站-does-not-exist"] {
            let cli = Cli::parse([input.into()]).unwrap();
            assert_eq!(cli.start_location, None);
            assert_eq!(cli.folder, None);
            assert_eq!(cli.launch, Launch::None);
        }
    }
    fn raw(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }
    #[test]
    fn explorer_switches_preserve_launch_and_cold_selection() {
        let parse = |args: &str| {
            let raw = raw(&format!("x.exe {args}"));
            let tokens = crate::launch::tokenize(&raw)
                .into_iter()
                .skip(1)
                .map(|t| OsString::from(t.text))
                .collect();
            let mut probe = |p: &str| match p {
                r"D:\" | r"D:\Downloads" | r"D:\Downloads\Subfolder" => Probe::Dir,
                r"D:\Downloads\a.txt"
                | r"D:\My Downloads\中文,文件.txt"
                | r"D:\My Downloads\a,b 中文.txt"
                | r"D:\ab中文\file.txt"
                | r"\\srv\share\a b.txt" => Probe::File,
                r"D:\Downloads\later.txt" => Probe::Missing,
                _ => panic!("unexpected probe: {p}"),
            };
            Cli::parse_tokens(tokens, Some(&raw), &mut probe, &|_| None).unwrap()
        };
        for args in [
            r#"/select,"D:\Downloads\a.txt""#,
            r"/select,D:\Downloads\a.txt",
            r#"/select "D:\Downloads\a.txt""#,
            r#"/e,/select,"D:\Downloads\a.txt""#,
            r#"/N, /SeLect, "D:\Downloads\a.txt""#,
            r#"--select "D:\Downloads\a.txt""#,
        ] {
            let cli = parse(args);
            assert_eq!(
                cli.launch,
                Launch::Select(r"D:\Downloads\a.txt".into()),
                "{args}"
            );
            assert_eq!(cli.folder, Some(r"D:\Downloads".into()));
            assert_eq!(cli.select_name.as_deref(), Some("a.txt"));
        }
        for (args, path) in [
            (
                r#"/select, "D:\My Downloads\中文,文件.txt""#,
                r"D:\My Downloads\中文,文件.txt",
            ),
            (
                r#"/e,/select,"D:\My Downloads\a,b 中文.txt""#,
                r"D:\My Downloads\a,b 中文.txt",
            ),
            (
                r#"/n,/select,"D:\Downloads\Subfolder""#,
                r"D:\Downloads\Subfolder",
            ),
            (r"/select,D:\Downloads\later.txt", r"D:\Downloads\later.txt"),
            (r#"/select,"\\srv\share\a b.txt""#, r"\\srv\share\a b.txt"),
        ] {
            let cli = parse(args);
            assert_eq!(cli.launch, Launch::Select(path.into()));
            assert_eq!(cli.folder.as_deref(), Path::new(path).parent());
            assert_eq!(
                cli.select_name.as_deref(),
                Path::new(path).file_name().unwrap().to_str()
            );
        }
        for args in [r#"/e,"D:\Downloads""#, r#"/N, "D:\Downloads""#] {
            assert_eq!(parse(args).launch, Launch::Folder(r"D:\Downloads".into()));
        }
        assert_eq!(
            parse(r#"/select,"D:\""#).launch,
            Launch::Folder(r"D:\".into())
        );
        assert_eq!(
            parse(r#"/e,"D:\ab中文\file.txt""#).launch,
            Launch::File(r"D:\ab中文\file.txt".into())
        );
        assert_eq!(
            parse(r#"--new-window /select,D:\Downloads\a.txt"#).launch,
            Launch::NewWindow
        );
        for args in [
            r#""""#,
            "/idlist,:123:456",
            r#"/root, "D:\Downloads""#,
            "/e,/select,/idlist,:123",
        ] {
            assert_eq!(parse(args).launch, Launch::None);
        }
    }

    #[test]
    fn command_line_keeps_flags_and_launch_targets() {
        let probe = |p: &str| match p {
            r"D:\a" | r"D:\My Folder" | r"C:\" => Probe::Dir,
            r"D:\a\x.txt" => Probe::File,
            _ => Probe::Missing,
        };
        let parse = |line: &str| {
            let mut probe = probe;
            let tokens = crate::launch::tokenize(&raw(line))
                .into_iter()
                .skip(1)
                .map(|t| OsString::from(t.text))
                .collect();
            Cli::parse_tokens(tokens, Some(&raw(line)), &mut probe, &|_| None)
        };
        let cli = parse(r#"x.exe --new-instance --out "D:\o.jsonl" "C:\""#).unwrap();
        assert!(cli.new_instance);
        assert_eq!(cli.out, Some(r"D:\o.jsonl".into()));
        assert_eq!(cli.folder, Some("C:\\".into()));
        let cli = parse(r"x.exe D:\My Folder").unwrap();
        assert_eq!(cli.launch, Launch::Folder(r"D:\My Folder".into()));
        let cli = parse(r"x.exe D:\a\x.txt").unwrap();
        assert_eq!(
            (cli.folder, cli.select_name),
            (Some(r"D:\a".into()), Some("x.txt".into()))
        );
        let cli = parse(r#"x.exe --select "D:\a""#).unwrap();
        assert_eq!(cli.launch, Launch::Select(r"D:\a".into()));
        let cli = parse("x.exe --new-window").unwrap();
        assert_eq!(cli.launch, Launch::NewWindow);
        assert!(cli.folder.is_none());
        // A single missing absolute path keeps the M2 error page at a cold start.
        let cli = parse(r"x.exe D:\gone --exit-after-first-frame").unwrap();
        assert_eq!(cli.launch, Launch::Missing(r"D:\gone".into()));
        assert!(parse("x.exe --bogus").is_err());
        assert!(parse(r"x.exe --scroll-bench D:\a D:\a").is_err());
    }
}
