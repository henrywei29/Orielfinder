//! UI-thread language state; locale queries never change Windows settings.
use super::*;
use oriel_core::language::{resolve, Lang, LangSetting};
use std::{cell::Cell, sync::OnceLock};
use windows::Win32::Globalization::*;

/// One immutable per-window selection; compiled text itself has static lifetime.
pub(super) struct Snapshot {
    pub(super) strings: &'static crate::strings::Strings,
    pub(super) generation: u64,
}
impl Snapshot {
    pub(super) fn new(generation: u64) -> Self {
        Self {
            strings: strings(),
            generation,
        }
    }
}

thread_local! { static CURRENT_LANG: Cell<Lang> = const { Cell::new(Lang::En) }; }
thread_local! { static NATIVE_PENDING: Cell<bool> = const { Cell::new(false) }; }
pub(super) fn sync_native() {
    if NATIVE_PENDING.replace(false) {
        super::remote::sync();
        super::network::sync();
        super::palette::sync();
        super::path_display::sync_path_display();
        super::preview::quicklook::sync_language_title();
    }
}

pub(super) fn system_locale() -> &'static str {
    static LOCALE: OnceLock<String> = OnceLock::new();
    LOCALE.get_or_init(|| {
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let mut count = 0;
        // SAFETY: bounded caller-owned MULTI_SZ, only reading the user preference.
        let preferred = unsafe {
            GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &mut count,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
        };
        if preferred.is_ok() && count > 0 {
            let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
            return String::from_utf16_lossy(&buffer[..end]);
        }
        // SAFETY: bounded caller-owned locale name buffer.
        let count = unsafe { GetUserDefaultLocaleName(&mut buffer) };
        if count > 1 {
            String::from_utf16_lossy(&buffer[..count as usize - 1])
        } else {
            "en-US".into()
        }
    })
}
fn pseudo() -> bool {
    #[cfg(not(feature = "release"))]
    {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        *ENABLED.get_or_init(|| std::env::var("ORIEL_PSEUDO_L10N").as_deref() == Ok("1"))
    }
    #[cfg(feature = "release")]
    {
        false
    }
}
pub(super) fn strings() -> &'static crate::strings::Strings {
    crate::strings::for_language_preview(CURRENT_LANG.get(), pseudo())
}
pub(super) fn initialize(settings: &Settings) -> Lang {
    let lang = resolve(
        LangSetting::parse(
            settings
                .get_string("Language")
                .as_deref()
                .unwrap_or("system"),
            system_locale(),
        ),
        system_locale(),
    );
    CURRENT_LANG.set(lang);
    oriel_core::catalogue::set_language(lang, pseudo());
    lang
}
/// Native resource preferences are needed for later dialogs, not the first frame.
pub(super) fn apply_native() {
    let lang = CURRENT_LANG.get();
    let locales = [
        "en-US", "ko-KR", "ja-JP", "zh-CN", "zh-TW", "de-DE", "es-ES", "fr-FR", "pt-BR", "pl-PL",
    ];
    let name: Vec<u16> = locales[lang.index()].encode_utf16().chain([0, 0]).collect();
    let ids = [
        0x0409, 0x0412, 0x0411, 0x0804, 0x0404, 0x0407, 0x0c0a, 0x040c, 0x0416, 0x0415,
    ];
    // SAFETY: only this process/thread's resource fallback; double-NUL list lives through calls.
    unsafe {
        let _ = SetProcessPreferredUILanguages(MUI_LANGUAGE_NAME, PCWSTR(name.as_ptr()), None);
        let _ = SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, PCWSTR(name.as_ptr()), None);
        SetThreadUILanguage(ids[lang.index()]);
    }
}

impl App {
    pub(super) fn apply_language(&mut self) {
        initialize(&self.settings);
        if self.first_frame {
            apply_native();
        }
        self.language = Arc::new(Snapshot::new(self.language.generation + 1));
        let strings = self.language.strings;
        if let Some(batch) = &mut self.win.services.ops.batch {
            batch.relocalize();
        }
        if let Some(dialog) = &mut self.win.services.ops.dialog {
            dialog.relocalize();
        }
        self.each_pane(|pane, _| {
            pane.s.model.set_strings(strings);
            pane.s.views.miller.set_strings(strings);
            pane.s.views.placeholder.set_strings(strings);
            pane.s.home_page.relocalize();
            pane.s.recycle.relocalize();
            pane.s.log_page.relocalize();
            pane.s.preview.relocalize(strings);
        });
        self.sidebar.relocalize();
        self.shelf.relocalize();
        self.tabs.text.clear();
        self.tabs.tooltip = None;
        self.tool_caption = None;
        self.relocalize_command_bar();
        self.refresh_help();
        self.relocalize_palette();
        self.relocalize_quick_look();
        self.remote.relocalize();
        self.network.relocalize();
        NATIVE_PENDING.set(true);
        record(
            &self.diag,
            "language_window_applied",
            &[
                ("lang", strings.lang().code()),
                ("generation", &self.language.generation.to_string()),
                ("header", self.win.active().model.strings.headers[0]),
                (
                    "home",
                    self.win
                        .active()
                        .model
                        .strings
                        .view_name(oriel_core::view_mode::ViewMode::Home),
                ),
            ],
        );
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_language(&mut self, step: &str) {
        if let Some(code) = step.strip_prefix("set:") {
            let _ = self.store.set("Language", code.into());
        } else if step == "state" {
            let missing: Vec<_> = Lang::ALL
                .into_iter()
                .map(|lang| (lang.code(), oriel_core::catalogue::missing_count(lang)))
                .collect();
            let strings = self.win.active().model.strings;
            record(
                &self.diag,
                "language_state",
                &[
                    ("lang", strings.lang().code()),
                    ("generation", &self.language.generation.to_string()),
                    (
                        "missing",
                        &oriel_core::json::to_string(&missing).unwrap_or_default(),
                    ),
                    (
                        "home",
                        strings.view_name(oriel_core::view_mode::ViewMode::Home),
                    ),
                    ("header", strings.headers[0]),
                ],
            );
        }
    }
}
