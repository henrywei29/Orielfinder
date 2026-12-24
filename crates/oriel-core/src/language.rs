//! Pure language selection. Windows locale queries belong to the window layer.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Lang {
    En,
    Ko,
    Ja,
    ZhHans,
    ZhHant,
    De,
    Es,
    Fr,
    PtBr,
    Pl,
}

impl Lang {
    pub const ALL: [Self; 10] = [
        Self::En,
        Self::Ko,
        Self::Ja,
        Self::ZhHans,
        Self::ZhHant,
        Self::De,
        Self::Es,
        Self::Fr,
        Self::PtBr,
        Self::Pl,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ko => "ko",
            Self::Ja => "ja",
            Self::ZhHans => "zh-Hans",
            Self::ZhHant => "zh-Hant",
            Self::De => "de",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::PtBr => "pt-BR",
            Self::Pl => "pl",
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }

    fn system(locale: &str) -> Self {
        let base = locale.split(['-', '_']).next().unwrap_or("");
        if base.eq_ignore_ascii_case("zh") {
            return Self::chinese(locale);
        }
        if base.eq_ignore_ascii_case("pt") {
            return Self::PtBr;
        }
        Self::ALL
            .into_iter()
            .find(|lang| lang.code().eq_ignore_ascii_case(base))
            .unwrap_or(Self::En)
    }

    fn chinese(locale: &str) -> Self {
        if locale.split(['-', '_']).any(|part| {
            ["TW", "HK", "MO"]
                .iter()
                .any(|region| part.eq_ignore_ascii_case(region))
        }) {
            Self::ZhHant
        } else {
            Self::ZhHans
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LangSetting {
    #[default]
    System,
    Fixed(Lang),
}

impl LangSetting {
    /// Resolve the legacy `zh` shorthand using the current system culture.
    /// Unknown explicit values fall back to English, rather than to System.
    pub fn parse(value: &str, system_ui_locale: &str) -> Self {
        match value {
            "system" => Self::System,
            "zh" => Self::Fixed(Lang::chinese(system_ui_locale)),
            "pt" => Self::Fixed(Lang::PtBr),
            _ => Self::Fixed(
                Lang::ALL
                    .into_iter()
                    .find(|lang| lang.code() == value)
                    .unwrap_or(Lang::En),
            ),
        }
    }
}

pub fn resolve(setting: LangSetting, system_ui_locale: &str) -> Lang {
    match setting {
        LangSetting::System => Lang::system(system_ui_locale),
        LangSetting::Fixed(lang) => lang,
    }
}
