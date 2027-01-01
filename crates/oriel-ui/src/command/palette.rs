//! Pure command palette catalog, Hangul + oriel-search matching, scoring,
//! context availability, and MRU ordering. Zero Win32 or file I/O.
use super::{entry, Bindings, Category, Command, REGISTRY};
use crate::strings::{Strings, EN, ZH};
use oriel_core::catalogue::Key;
use oriel_core::{
    settings::{Settings, KEY_SHELF_ENABLED, KEY_SHELF_SAVE_ENABLED},
    view_mode::KEY_DENSITY,
};
use oriel_search::{tokenize, MatchClass, NameScorer, PreparedName};

pub const MAX_EMPTY_RESULTS: usize = 60;
pub const MAX_QUERY_RESULTS: usize = 80;
pub const MAX_RECENT_COMMANDS: usize = 8;

const HANGUL_BASE: u32 = 0xAC00;
const HANGUL_END: u32 = 0xD7A3;
const CHOSUNG_STRIDE: u32 = 21 * 28;
const CHOSUNGS: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ',
    'ㅌ', 'ㅍ', 'ㅎ',
];

/// Converts a modern Hangul syllable (`가`..`힣`) to its initial consonant (`ㄱ`..`ㅎ`).
/// Non-syllable characters are returned unchanged.
pub fn to_chosung(ch: char) -> char {
    let code = u32::from(ch);
    if (HANGUL_BASE..=HANGUL_END).contains(&code) {
        let idx = ((code - HANGUL_BASE) / CHOSUNG_STRIDE) as usize;
        CHOSUNGS[idx]
    } else {
        ch
    }
}

/// Converts every modern Hangul syllable in `text` into its initial consonant.
pub fn to_chosung_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        out.push(to_chosung(ch));
    }
    out
}

/// Returns true when `query` is non-empty and consists solely of Hangul compatibility consonants (`ㄱ`..`ㅎ`).
pub fn is_chosung_query(query: &str) -> bool {
    !query.is_empty() && query.chars().all(|ch| ('ㄱ'..='ㅎ').contains(&ch))
}

fn is_hangul_or_han(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{11FF}'
            | '\u{3131}'..='\u{318E}'
            | '\u{AC00}'..='\u{D7A3}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
    )
}

fn has_han(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'))
}

fn subsequence_match(text_lower: &str, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    let mut q = query_lower.chars().peekable();
    for ch in text_lower.chars() {
        if q.peek() == Some(&ch) {
            q.next();
            if q.peek().is_none() {
                return true;
            }
        }
    }
    q.peek().is_none()
}

#[derive(Clone, Debug)]
struct PreparedField {
    raw: String,
    lower: String,
    has_han: bool,
    chosung: Option<String>,
    prepared: Option<PreparedName>,
}

impl PreparedField {
    fn new(text: &str) -> Self {
        Self {
            raw: text.to_owned(),
            lower: text.to_lowercase(),
            has_han: has_han(text),
            chosung: None,
            prepared: None,
        }
    }

    fn score(&mut self, query: &QuerySpec<'_>) -> u32 {
        if query.raw.is_empty() {
            return 0;
        }
        let chosung_match = if query.is_chosung {
            let c = self
                .chosung
                .get_or_insert_with(|| to_chosung_string(&self.raw));
            if c.starts_with(query.raw) {
                2
            } else if c.contains(query.raw) {
                1
            } else {
                0
            }
        } else {
            0
        };
        if self.lower.starts_with(&query.lower) {
            return 100;
        }
        let prepared = self
            .prepared
            .get_or_insert_with(|| PreparedName::new(&self.raw));
        let class = query.scorer.score(prepared);
        if class == Some(MatchClass::Exact) {
            return 100;
        }
        if chosung_match == 2
            || (self.has_han && query.ascii_alpha_terms && class == Some(MatchClass::Prefix))
        {
            return 90;
        }
        if self.lower.contains(&query.lower) {
            return 60;
        }
        if chosung_match == 1
            || (self.has_han
                && query.ascii_alpha_terms
                && matches!(class, Some(MatchClass::WordStart | MatchClass::Substring)))
        {
            return 50;
        }
        match class {
            Some(MatchClass::Prefix) => 40,
            Some(MatchClass::WordStart) => 35,
            Some(MatchClass::Substring) => 30,
            Some(MatchClass::Tolerant) => 20,
            None => {
                if !query.has_hangul_or_han && subsequence_match(&self.lower, &query.lower) {
                    10
                } else {
                    0
                }
            }
            Some(MatchClass::Exact) => 100,
        }
    }
}

struct QuerySpec<'a> {
    raw: &'a str,
    lower: String,
    is_chosung: bool,
    ascii_alpha_terms: bool,
    has_hangul_or_han: bool,
    scorer: NameScorer,
}

impl<'a> QuerySpec<'a> {
    fn new(raw: &'a str) -> Self {
        let tokens = tokenize(raw);
        let ascii_alpha_terms = !tokens.is_empty()
            && tokens
                .iter()
                .all(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphabetic()));
        Self {
            raw,
            lower: raw.to_lowercase(),
            is_chosung: is_chosung_query(raw),
            ascii_alpha_terms,
            has_hangul_or_han: raw.chars().any(is_hangul_or_han),
            scorer: NameScorer::new(raw),
        }
    }
}

/// Pure helper that scores a single field against `query` using the Fix #21 hierarchy.
pub fn score_text(text: &str, query: &str) -> u32 {
    let query = query.trim();
    if query.is_empty() || text.is_empty() {
        return 0;
    }
    let mut field = PreparedField::new(text);
    let spec = QuerySpec::new(query);
    field.score(&spec)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Command,
    SettingToggle,
    SettingSelect,
    SettingsSection,
    Tab,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTab {
    pub index: usize,
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct PaletteItem {
    pub title: String,
    pub category: String,
    pub group_name: String,
    pub icon_glyph: u16,
    pub shortcut: String,
    pub command_id: String,
    pub tab_index: Option<usize>,
    pub kind: ItemKind,
    pub aliases: Vec<String>,
    pub is_enabled: bool,
    title_field: PreparedField,
    alias_fields: Vec<PreparedField>,
}

impl PaletteItem {
    #[allow(clippy::too_many_arguments)]
    fn new(
        title: String,
        category: String,
        group_name: String,
        icon_glyph: u16,
        shortcut: String,
        command_id: String,
        tab_index: Option<usize>,
        kind: ItemKind,
        aliases: Vec<String>,
        is_enabled: bool,
    ) -> Self {
        let title_field = PreparedField::new(&title);
        let alias_fields = aliases.iter().map(|a| PreparedField::new(a)).collect();
        Self {
            title,
            category,
            group_name,
            icon_glyph,
            shortcut,
            command_id,
            tab_index,
            kind,
            aliases,
            is_enabled,
            title_field,
            alias_fields,
        }
    }

    fn match_score(
        &mut self,
        query: &QuerySpec<'_>,
        category_score: u32,
        group_score: u32,
    ) -> Option<u32> {
        let mut best = self.title_field.score(query).max(category_score);
        for alias in &mut self.alias_fields {
            best = best.max(alias.score(query));
        }
        if best > 0 || group_score > 0 {
            Some(best)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaletteContext {
    pub compress: bool,
    pub extract: bool,
    pub folder_view: bool,
    pub writable_folder: bool,
    pub is_category: bool,
    pub is_recycle_bin: bool,
    pub selected_count: usize,
    pub quick_look_enabled: bool,
    pub split_active: bool,
    pub shelf_enabled: bool,
    pub shelf_writable: bool,
    pub shelf_has_items: bool,
}

/// Evaluates whether `item` is enabled in the live `ctx` per 09 §7.3 & M7.8 brief §5.
pub fn is_available(item: &PaletteItem, ctx: &PaletteContext) -> bool {
    if item.kind == ItemKind::Tab {
        return true;
    }
    let Some(entry) = entry(&item.command_id) else {
        return false;
    };
    if matches!(entry.command, Command::Unavailable) {
        return false;
    }
    match item.command_id.as_str() {
        "span.edit.copy"
        | "span.edit.copyAsPath"
        | "span.edit.cut"
        | "span.edit.delete"
        | "span.edit.permanentDelete"
        | "span.edit.rename"
        | "span.window.properties"
        | "span.tab.openSelectedInNew" => ctx.folder_view && ctx.selected_count > 0,
        "span.edit.compressToZip" => ctx.compress,
        "span.edit.extractHere" | "span.edit.extractToFolder" => ctx.extract,
        "span.edit.duplicate" | "span.edit.pasteAsShortcut" => {
            ctx.folder_view && !ctx.is_category && ctx.selected_count > 0
        }
        "span.edit.newFolder" | "span.edit.paste" => ctx.writable_folder,
        "span.selection.selectAll" => ctx.folder_view || ctx.is_recycle_bin,
        "span.selection.selectNone" | "span.selection.invert" => ctx.folder_view,
        "span.view.refresh" => ctx.folder_view || ctx.is_recycle_bin,
        "span.navigate.back" | "span.navigate.forward" | "span.navigate.up" => !ctx.is_recycle_bin,
        "span.quickLook.toggle" => {
            ctx.folder_view && ctx.selected_count > 0 && ctx.quick_look_enabled
        }
        "span.view.switchPane" | "span.view.switchPaneReverse" => ctx.split_active,
        "span.shelf.add" | "span.shelf.toggle" => ctx.shelf_enabled,
        "span.shelf.moveHere" | "span.shelf.copyHere" => ctx.shelf_enabled && ctx.shelf_writable,
        "span.shelf.clear" => ctx.shelf_has_items,
        _ => true,
    }
}

pub fn category_glyph(category: Category) -> u16 {
    match category {
        Category::Navigation => 0xE72A,
        Category::Edit => 0xE70F,
        Category::Selection => 0xE762,
        Category::View => 0xE8A9,
        Category::Tab | Category::Workspace => 0xE737,
        Category::Window => 0xE8A7,
        Category::Shelf => 0xE8F1,
        Category::CommandPalette => 0xE773,
        Category::QuickLook => 0xE8FF,
        _ => 0xE756,
    }
}

fn push_bilingual_alias(aliases: &mut Vec<String>, id: &str, strings: &Strings) {
    if let Some(cmd) = entry(id) {
        for source in [&EN, &ZH, strings] {
            let name = cmd.display_name(source);
            if !aliases.iter().any(|a| a == name) {
                aliases.push(name.to_owned());
            }
        }
    }
}

fn add_setting_toggle(
    catalog: &mut Vec<PaletteItem>,
    strings: &Strings,
    settings: &Settings,
    spec: (&str, &str, bool, &[&str]),
    category: Category,
) {
    let (command_id, setting_key, default, aliases) = spec;
    let Some(cmd) = entry(command_id) else {
        return;
    };
    let current = settings.bool_value(setting_key).unwrap_or(default);
    let label = cmd.display_name(strings);
    let state = strings.palette_state(current);
    let title = format!("{label} ({state})");
    let group = strings.palette_category(category).to_owned();
    let mut alias_list: Vec<String> = aliases.iter().map(|s| (*s).to_owned()).collect();
    push_bilingual_alias(&mut alias_list, command_id, strings);
    catalog.push(PaletteItem::new(
        title,
        group.clone(),
        group,
        if current { 0xE73E } else { 0xE711 },
        String::new(),
        command_id.to_owned(),
        None,
        ItemKind::SettingToggle,
        alias_list,
        !matches!(cmd.command, Command::Unavailable),
    ));
}

fn add_setting_select(
    catalog: &mut Vec<PaletteItem>,
    strings: &Strings,
    command_id: &str,
    category: Category,
    is_current: bool,
    aliases: &[&str],
) {
    let Some(cmd) = entry(command_id) else {
        return;
    };
    let group = strings.palette_category(category).to_owned();
    let base = cmd.display_name(strings);
    let title = if is_current {
        format!("{base}  ●")
    } else {
        base.to_owned()
    };
    let mut alias_list: Vec<String> = aliases.iter().map(|s| (*s).to_owned()).collect();
    push_bilingual_alias(&mut alias_list, command_id, strings);
    catalog.push(PaletteItem::new(
        title,
        group.clone(),
        group,
        if is_current { 0xE915 } else { 0xE9CE },
        String::new(),
        command_id.to_owned(),
        None,
        ItemKind::SettingSelect,
        alias_list,
        !matches!(cmd.command, Command::Unavailable),
    ));
}

fn add_settings_section(catalog: &mut Vec<PaletteItem>, strings: &Strings, command_id: &str) {
    let Some(cmd) = entry(command_id) else {
        return;
    };
    let group = strings
        .palette_category(Category::SettingsSection)
        .to_owned();
    let mut alias_list = vec![
        "settings".to_owned(),
        "설정".to_owned(),
        ZH.t(Key::Help_Settings).to_owned(),
    ];
    push_bilingual_alias(&mut alias_list, command_id, strings);
    if command_id == "span.settings.open.downloads" {
        alias_list.extend([
            "Edge".into(),
            "Chrome".into(),
            ZH.t(Key::Browser_Title).into(),
        ]);
        for key in [
            Key::Browser_Title,
            Key::Downloads_Organize,
            Key::Downloads_Sites,
            Key::Downloads_Add,
            Key::Downloads_Older,
            Key::Downloads_Select,
            Key::Downloads_Retention,
            Key::Settings_AddFolder,
        ] {
            alias_list.push(strings.t(key).to_owned());
        }
    }
    catalog.push(PaletteItem::new(
        cmd.display_name(strings).to_owned(),
        group.clone(),
        group,
        0xE713,
        String::new(),
        command_id.to_owned(),
        None,
        ItemKind::SettingsSection,
        alias_list,
        !matches!(cmd.command, Command::Unavailable),
    ));
}

/// Dynamically builds the command palette catalog reflecting current bindings,
/// live setting values, and open tabs in the active window.
pub fn build_catalog(
    strings: &'static Strings,
    bindings: &Bindings,
    settings: &Settings,
    open_tabs: &[OpenTab],
) -> Vec<PaletteItem> {
    let mut catalog = Vec::with_capacity(128 + open_tabs.len());

    // 1. All registered non-settings commands.
    for cmd in REGISTRY {
        if cmd.id.starts_with("span.settings.") {
            continue;
        }
        let cat = strings.palette_category(cmd.category).to_owned();
        let shortcut = bindings.first_text(cmd.id).unwrap_or_default();
        let mut aliases = Vec::new();
        push_bilingual_alias(&mut aliases, cmd.id, strings);
        catalog.push(PaletteItem::new(
            cmd.display_name(strings).to_owned(),
            cat.clone(),
            cat,
            category_glyph(cmd.category),
            shortcut,
            cmd.id.to_owned(),
            None,
            ItemKind::Command,
            aliases,
            !matches!(cmd.command, Command::Unavailable),
        ));
    }

    // 2. 18 setting toggles (skipping shellExt / shellExtras per 09 §7.2).
    for spec in [
        (
            "span.settings.toggle.hidden",
            "showHiddenFiles",
            false,
            &["hidden", "숨김"][..],
        ),
        (
            "span.settings.toggle.extensions",
            "showFileExtensions",
            true,
            &["extension", "확장자"],
        ),
        (
            "span.settings.toggle.checkboxes",
            "ShowCheckboxes",
            false,
            &["checkbox", "체크박스"],
        ),
        (
            "span.settings.toggle.thumbnails",
            "showThumbnails",
            true,
            &["thumb", "썸네일"],
        ),
        (
            "span.settings.toggle.quickLook",
            "EnableQuickLook",
            true,
            &["quicklook", "preview", "미리보기"],
        ),
        (
            "span.settings.toggle.confirmDelete",
            "ConfirmDelete",
            true,
            &["delete", "삭제확인"],
        ),
        (
            "span.settings.toggle.previewFolderInfo",
            "PreviewShowFolderInfo",
            false,
            &["folder info", "폴더정보"],
        ),
        (
            "span.settings.toggle.defaultPreview",
            "DefaultPreviewEnabled",
            true,
            &["default preview", "기본미리보기"],
        ),
        (
            "span.settings.toggle.favoritesTree",
            "ShowFavoritesTree",
            false,
            &["favorites tree", "즐겨찾기 트리"],
        ),
        (
            "span.settings.toggle.shelf",
            KEY_SHELF_ENABLED,
            true,
            &["shelf", "선반"],
        ),
        (
            "span.settings.toggle.shelfSave",
            KEY_SHELF_SAVE_ENABLED,
            true,
            &["shelf save", "선반 저장"],
        ),
        (
            "span.settings.toggle.contextMenu",
            "ShowContextMenu",
            true,
            &["context menu", "컨텍스트"],
        ),
        (
            "span.settings.toggle.tray",
            "MinimizeToTray",
            true,
            &["tray", "트레이"],
        ),
        (
            "span.settings.toggle.windowPosition",
            "RememberWindowPosition",
            true,
            &["window position", "창위치"],
        ),
        (
            "span.settings.toggle.git",
            "ShowGitIntegration",
            true,
            &["git", "깃"],
        ),
        (
            "span.settings.toggle.hexPreview",
            "ShowHexPreview",
            false,
            &["hex", "헥스"],
        ),
        (
            "span.settings.toggle.fileHash",
            "ShowFileHash",
            false,
            &["hash", "해시"],
        ),
        (
            "span.settings.toggle.copilot",
            "ShowCopilotMenu",
            false,
            &["copilot", "코파일럿"],
        ),
    ] {
        add_setting_toggle(&mut catalog, strings, settings, spec, Category::Settings);
    }

    // 3. 6 sidebar toggles (localized "侧边栏" / "Sidebar", fixes #21).
    for spec in [
        (
            "span.settings.sidebar.home",
            "SidebarShowHome",
            true,
            &["sidebar home", "사이드바 홈"][..],
        ),
        (
            "span.settings.sidebar.favorites",
            "SidebarShowFavorites",
            true,
            &["sidebar favorites", "사이드바 즐겨찾기"],
        ),
        (
            "span.settings.sidebar.drives",
            "SidebarShowLocalDrives",
            true,
            &["sidebar drives", "사이드바 드라이브"],
        ),
        (
            "span.settings.sidebar.cloud",
            "SidebarShowCloud",
            true,
            &["sidebar cloud", "사이드바 클라우드"],
        ),
        (
            "span.settings.sidebar.network",
            "SidebarShowNetwork",
            true,
            &["sidebar network", "사이드바 네트워크"],
        ),
        (
            "span.settings.sidebar.recycleBin",
            "SidebarShowRecycleBin",
            true,
            &["sidebar recycle", "사이드바 휴지통"],
        ),
    ] {
        add_setting_toggle(&mut catalog, strings, settings, spec, Category::Sidebar);
    }

    // Theme selects execute the same typed registry action as shortcuts (M9.3).
    // 4. SettingSelect items: Theme, Density, Language, IconPack.
    let theme = settings.string_value("Theme").unwrap_or("system");
    for (id, value, aliases) in [
        (
            "span.settings.theme.system",
            "system",
            &["theme system", "테마 시스템"][..],
        ),
        (
            "span.settings.theme.light",
            "light",
            &["theme light", "라이트", "밝은"],
        ),
        (
            "span.settings.theme.dark",
            "dark",
            &["theme dark", "다크", "어두운"],
        ),
    ] {
        add_setting_select(
            &mut catalog,
            strings,
            id,
            Category::Theme,
            theme == value,
            aliases,
        );
    }

    let density = oriel_core::view_mode::density_spacing(settings.string_value(KEY_DENSITY));
    for (id, value, aliases) in [
        (
            "span.settings.density.compact",
            "compact",
            &["density compact", "조밀"][..],
        ),
        (
            "span.settings.density.comfortable",
            "comfortable",
            &["density comfortable", "기본"],
        ),
        (
            "span.settings.density.spacious",
            "spacious",
            &["density spacious", "넓은"],
        ),
    ] {
        add_setting_select(
            &mut catalog,
            strings,
            id,
            Category::Density,
            density == oriel_core::view_mode::density_spacing(Some(value)),
            aliases,
        );
    }

    let language = settings.string_value("Language").unwrap_or("system");
    for (id, value, aliases) in [
        (
            "span.settings.language.system",
            "system",
            &["language system", "언어 시스템", "跟随系统 语言"][..],
        ),
        (
            "span.settings.language.en",
            "en",
            &["english", "영어", "英语"],
        ),
        (
            "span.settings.language.ko",
            "ko",
            &["korean", "한국어", "韩语"],
        ),
        (
            "span.settings.language.ja",
            "ja",
            &["japanese", "일본어", "日语"],
        ),
        (
            "span.settings.language.zh-Hans",
            "zh-Hans",
            &["chinese simplified", "중국어 간체", "简体中文 中文"],
        ),
        (
            "span.settings.language.zh-Hant",
            "zh-Hant",
            &["chinese traditional", "중국어 번체", "繁体中文"],
        ),
        (
            "span.settings.language.de",
            "de",
            &["german", "독일어", "德语"],
        ),
        (
            "span.settings.language.es",
            "es",
            &["spanish", "스페인어", "西班牙语"],
        ),
        (
            "span.settings.language.fr",
            "fr",
            &["french", "프랑스어", "法语"],
        ),
        (
            "span.settings.language.pl",
            "pl",
            &["polish", "폴란드어", "波兰语"],
        ),
        (
            "span.settings.language.pt-BR",
            "pt-BR",
            &["portuguese", "포르투갈어", "葡萄牙语 巴西"],
        ),
    ] {
        add_setting_select(
            &mut catalog,
            strings,
            id,
            Category::Language,
            language == value,
            aliases,
        );
    }

    let icon_pack = settings.string_value("IconPack").unwrap_or("system");
    for (id, value, aliases) in [
        (
            "span.settings.iconPack.system",
            "system",
            &["icon system shell"][..],
        ),
        ("span.settings.iconPack.remix", "remix", &["icon remix"][..]),
        (
            "span.settings.iconPack.phosphor",
            "phosphor",
            &["icon phosphor"],
        ),
        ("span.settings.iconPack.tabler", "tabler", &["icon tabler"]),
    ] {
        add_setting_select(
            &mut catalog,
            strings,
            id,
            Category::IconPack,
            icon_pack == value,
            aliases,
        );
    }

    // 5. Settings page jumps in registry order.
    for cmd in REGISTRY {
        if matches!(cmd.command, Command::OpenSettings(Some(_))) {
            add_settings_section(&mut catalog, strings, cmd.id);
        }
    }

    // 6. Open tabs in current window.
    let tabs_group = strings.palette_tabs_group().to_owned();
    let tab_fallback = strings.palette_tab_fallback();
    for tab in open_tabs {
        let title = if tab.title.trim().is_empty() {
            tab_fallback.to_owned()
        } else {
            tab.title.clone()
        };
        catalog.push(PaletteItem::new(
            title,
            tabs_group.clone(),
            tabs_group.clone(),
            0xE737,
            String::new(),
            String::new(),
            Some(tab.index),
            ItemKind::Tab,
            vec![
                "tab".to_owned(),
                "탭".to_owned(),
                ZH.t(Key::CommandPalette_Tabs).to_owned(),
            ],
            true,
        ));
    }

    catalog
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScoredItem {
    pub index: usize,
    pub score: u32,
}

/// Evaluates `is_available` on every item and returns the ordered, capped list of
/// indices into `catalog`.
pub fn filter_catalog(
    catalog: &mut [PaletteItem],
    ctx: &PaletteContext,
    recent_ids: &[String],
    query: &str,
) -> Vec<ScoredItem> {
    for item in catalog.iter_mut() {
        item.is_enabled = is_available(item, ctx);
    }

    let trimmed = query.trim();
    if trimmed.is_empty() {
        let mut out = Vec::with_capacity(MAX_EMPTY_RESULTS);
        let mut used = vec![false; catalog.len()];
        for recent_id in recent_ids.iter().take(MAX_RECENT_COMMANDS) {
            if let Some((idx, _)) = catalog.iter().enumerate().find(|(i, item)| {
                !used[*i] && !item.command_id.is_empty() && item.command_id == *recent_id
            }) {
                used[idx] = true;
                out.push(ScoredItem {
                    index: idx,
                    score: 0,
                });
                if out.len() >= MAX_EMPTY_RESULTS {
                    return out;
                }
            }
        }
        let mut rest: Vec<usize> = (0..catalog.len()).filter(|&i| !used[i]).collect();
        rest.sort_by(|&a, &b| {
            let ia = &catalog[a];
            let ib = &catalog[b];
            ib.is_enabled
                .cmp(&ia.is_enabled)
                .then_with(|| ia.category.cmp(&ib.category))
                .then_with(|| ia.title.cmp(&ib.title))
        });
        for idx in rest.into_iter().take(MAX_EMPTY_RESULTS - out.len()) {
            out.push(ScoredItem {
                index: idx,
                score: 0,
            });
        }
        return out;
    }

    let spec = QuerySpec::new(trimmed);
    let mut cached_scores: Vec<(String, u32)> = Vec::with_capacity(24);
    let mut score_cached = |text: &str| -> u32 {
        if let Some((_, score)) = cached_scores.iter().find(|(k, _)| k == text) {
            return *score;
        }
        let mut field = PreparedField::new(text);
        let score = field.score(&spec);
        cached_scores.push((text.to_owned(), score));
        score
    };
    let mut hits: Vec<ScoredItem> = catalog
        .iter_mut()
        .enumerate()
        .filter_map(|(index, item)| {
            let cat_score = score_cached(&item.category);
            let grp_score = if item.group_name == item.category {
                cat_score
            } else {
                score_cached(&item.group_name)
            };
            item.match_score(&spec, cat_score, grp_score)
                .map(|score| ScoredItem { index, score })
        })
        .collect();
    hits.sort_by(|a, b| {
        let ia = &catalog[a.index];
        let ib = &catalog[b.index];
        ib.is_enabled
            .cmp(&ia.is_enabled)
            .then_with(|| b.score.cmp(&a.score))
    });
    hits.truncate(MAX_QUERY_RESULTS);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn hangul_chosung_extraction_and_detection() {
        assert_eq!(to_chosung('가'), 'ㄱ');
        assert_eq!(to_chosung('까'), 'ㄲ');
        assert_eq!(to_chosung('따'), 'ㄸ');
        assert_eq!(to_chosung('빠'), 'ㅃ');
        assert_eq!(to_chosung('싸'), 'ㅆ');
        assert_eq!(to_chosung('짜'), 'ㅉ');
        assert_eq!(to_chosung('힣'), 'ㅎ');
        assert_eq!(to_chosung('A'), 'A');
        assert_eq!(to_chosung_string("복사하기"), "ㅂㅅㅎㄱ");
        assert_eq!(to_chosung_string("Open 파일"), "Open ㅍㅇ");
        assert!(is_chosung_query("ㅂㅅ"));
        assert!(!is_chosung_query(""));
        assert!(!is_chosung_query("복사"));
        assert!(!is_chosung_query("ㅏ"));
        assert!(!is_chosung_query("abc"));
    }

    #[test]
    fn fix_21_scoring_hierarchy_beats_contains_with_initial_prefix() {
        assert_eq!(score_text("OpenFile", "open"), 100);
        assert_eq!(score_text("MyOpenFile", "open"), 60);
        assert_eq!(score_text("복사하기", "ㅂㅅ"), 90);
        assert_eq!(score_text("복사하기 (ㅂㅅ)", "ㅂㅅ"), 90);
        assert_eq!(score_text("새 복사", "ㅂㅅ"), 50);
        assert!(score_text("복사하기", "ㅂㅅ") > score_text("새 복사", "복사"));

        assert_eq!(score_text("隐藏文件", "yc"), 90);
        assert_eq!(score_text("隐藏文件", "yincang"), 90);
        assert_eq!(score_text("显示隐藏文件", "yc"), 50);
        assert_eq!(score_text("显示隐藏文件", "yincang"), 50);
        assert_eq!(score_text("显示隐藏文件", "xsyc"), 90);
        assert_eq!(score_text("Show hidden files", "shf"), 40);
        assert_eq!(score_text("Show hidden files", "shfi"), 10);
        assert_eq!(score_text("Show hidden files", "hiden"), 20);
        assert_eq!(score_text("CommandPalette", "cdp"), 10);
        assert_eq!(score_text("OpenFile", "filo"), 0);
        assert_eq!(score_text("OpenFile", "복사"), 0);
    }

    #[test]
    fn group_name_matches_without_inflating_score() {
        let mut item_via_group = PaletteItem::new(
            "Alpha".into(),
            "Cat".into(),
            "Sidebar".into(),
            0xE713,
            String::new(),
            "cmd.a".into(),
            None,
            ItemKind::Command,
            vec![],
            true,
        );
        let mut item_via_title = PaletteItem::new(
            "Sidebar item".into(),
            "Cat".into(),
            "Other".into(),
            0xE713,
            String::new(),
            "cmd.b".into(),
            None,
            ItemKind::Command,
            vec![],
            true,
        );
        let spec = QuerySpec::new("Sidebar");
        let score_item = |item: &mut PaletteItem| {
            let cat = PreparedField::new(&item.category).score(&spec);
            let grp = PreparedField::new(&item.group_name).score(&spec);
            item.match_score(&spec, cat, grp)
        };
        assert_eq!(score_item(&mut item_via_group), Some(0));
        assert_eq!(score_item(&mut item_via_title), Some(100));

        let mut list = vec![item_via_group.clone(), item_via_title.clone()];
        let hits = filter_catalog(&mut list, &PaletteContext::default(), &[], "Sidebar");
        assert_eq!(hits.len(), 2);
        // Both match, but title match (100) beats group-only match (0) regardless of availability:
        // verify match_score directly as well since Command::Unavailable makes is_available false.
        let mut set = [
            PaletteItem {
                is_enabled: true,
                ..item_via_group
            },
            PaletteItem {
                is_enabled: true,
                ..item_via_title
            },
        ];
        let s0 = score_item(&mut set[0]).unwrap();
        let s1 = score_item(&mut set[1]).unwrap();
        assert_eq!((s0, s1), (0, 100));
        set[0].is_enabled = true;
        set[1].is_enabled = true;
        assert!(s1 > s0);
    }

    #[test]
    fn empty_and_query_ordering_and_caps() {
        let bindings = Bindings::default();
        let settings = Settings::default();
        let tabs = vec![
            OpenTab {
                index: 0,
                title: "Work".into(),
            },
            OpenTab {
                index: 1,
                title: "Downloads".into(),
            },
        ];
        let mut catalog = build_catalog(&ZH, &bindings, &settings, &tabs);
        let ctx = PaletteContext {
            folder_view: true,
            writable_folder: true,
            selected_count: 1,
            quick_look_enabled: true,
            shelf_enabled: true,
            shelf_writable: true,
            ..Default::default()
        };
        let recents = vec!["span.view.details".to_owned(), "span.edit.copy".to_owned()];
        let empty = filter_catalog(&mut catalog, &ctx, &recents, "");
        assert_eq!(empty.len(), MAX_EMPTY_RESULTS);
        assert_eq!(catalog[empty[0].index].command_id, "span.view.details");
        assert_eq!(catalog[empty[1].index].command_id, "span.edit.copy");
        // Enabled items precede disabled items in the remainder.
        let first_disabled = empty[2..].iter().position(|h| !catalog[h.index].is_enabled);
        if let Some(pos) = first_disabled {
            assert!(empty[2 + pos..]
                .iter()
                .all(|h| !catalog[h.index].is_enabled));
        }

        // Non-empty broad query caps at 80 and orders enabled desc -> score desc.
        let broad = filter_catalog(&mut catalog, &ctx, &recents, "e");
        assert!(broad.len() <= MAX_QUERY_RESULTS);
        for w in broad.windows(2) {
            let ea = catalog[w[0].index].is_enabled;
            let eb = catalog[w[1].index].is_enabled;
            assert!(ea >= eb);
            if ea == eb {
                assert!(w[0].score >= w[1].score);
            }
        }

        // English acronym and pinyin queries against real catalog.
        let mut en_catalog = build_catalog(&EN, &bindings, &settings, &tabs);
        let shf = filter_catalog(&mut en_catalog, &ctx, &[], "shf");
        assert!(shf
            .iter()
            .any(|h| en_catalog[h.index].command_id == "span.settings.toggle.hidden"));

        let yc = filter_catalog(&mut catalog, &ctx, &[], "yincang");
        assert!(yc
            .iter()
            .any(|h| catalog[h.index].command_id == "span.settings.toggle.hidden"));
        let yc_init = filter_catalog(&mut catalog, &ctx, &[], "yc");
        assert!(yc_init
            .iter()
            .any(|h| catalog[h.index].command_id == "span.settings.toggle.hidden"));
    }

    #[test]
    fn browser_queries_find_download_settings() {
        let mut catalog = build_catalog(&ZH, &Bindings::default(), &Settings::default(), &[]);
        for query in [ZH.t(Key::Browser_Title), "Edge", "Chrome"] {
            let hits = filter_catalog(&mut catalog, &PaletteContext::default(), &[], query);
            assert!(hits
                .iter()
                .any(|hit| catalog[hit.index].command_id == "span.settings.open.downloads"));
        }
    }

    #[test]
    fn chinese_language_queries_find_endonyms() {
        let mut catalog = build_catalog(&ZH, &Bindings::default(), &Settings::default(), &[]);
        for (query, command_id) in [
            ("德语", "span.settings.language.de"),
            ("波兰语", "span.settings.language.pl"),
        ] {
            let hits = filter_catalog(&mut catalog, &PaletteContext::default(), &[], query);
            assert!(
                hits.iter()
                    .any(|hit| catalog[hit.index].command_id == command_id),
                "{query} should find {command_id}"
            );
        }
    }

    #[test]
    fn normalized_density_keeps_the_palette_selection_marker() {
        for (value, command) in [("0", "compact"), ("2", "comfortable"), ("4", "spacious")] {
            let mut settings = Settings::default();
            settings.set_string(KEY_DENSITY, value);
            let catalog = build_catalog(&EN, &Bindings::default(), &settings, &[]);
            let id = format!("span.settings.density.{command}");
            assert!(catalog
                .iter()
                .find(|item| item.command_id == id)
                .unwrap()
                .title
                .ends_with("  ●"));
        }
    }

    #[test]
    fn every_catalog_item_is_enabled_and_available_with_prerequisites() {
        let tabs = [OpenTab {
            index: 0,
            title: "Docs".into(),
        }];
        let catalog = build_catalog(&EN, &Bindings::default(), &Settings::default(), &tabs);
        let ctx = PaletteContext {
            compress: true,
            extract: true,
            folder_view: true,
            writable_folder: true,
            is_category: false,
            is_recycle_bin: false,
            selected_count: 1,
            quick_look_enabled: true,
            split_active: true,
            shelf_enabled: true,
            shelf_writable: true,
            shelf_has_items: true,
        };
        assert!(catalog.iter().any(|item| item.tab_index == Some(0)));
        for item in &catalog {
            assert!(item.is_enabled, "disabled at build: {item:?}");
            assert!(is_available(item, &ctx), "unavailable: {item:?}");
        }
    }

    #[test]
    fn catalog_completeness_and_localised_groups() {
        let bindings = Bindings::default();
        let mut settings = Settings::default();
        settings.set_bool("showHiddenFiles", true);
        settings.set_string(KEY_DENSITY, "compact");
        let tabs = vec![OpenTab {
            index: 0,
            title: "Docs".into(),
        }];
        let catalog = build_catalog(&ZH, &bindings, &settings, &tabs);

        let non_settings_count = REGISTRY
            .iter()
            .filter(|e| !e.id.starts_with("span.settings."))
            .count();
        let command_items: Vec<_> = catalog
            .iter()
            .filter(|i| i.kind == ItemKind::Command)
            .collect();
        assert_eq!(command_items.len(), non_settings_count);

        let toggles: Vec<_> = catalog
            .iter()
            .filter(|i| i.kind == ItemKind::SettingToggle)
            .collect();
        // 18 setting toggles + 6 sidebar toggles = 24; shellExt / shellExtras absent.
        assert_eq!(toggles.len(), 24);
        assert!(!catalog
            .iter()
            .any(|i| i.command_id.ends_with("shellExt") || i.command_id.ends_with("shellExtras")));

        let hidden = toggles
            .iter()
            .find(|i| i.command_id == "span.settings.toggle.hidden")
            .unwrap();
        assert!(hidden.title.ends_with("(开)"));
        let sidebar_home = toggles
            .iter()
            .find(|i| i.command_id == "span.settings.sidebar.home")
            .unwrap();
        assert_eq!(sidebar_home.group_name, "侧边栏");

        let selects: Vec<_> = catalog
            .iter()
            .filter(|i| i.kind == ItemKind::SettingSelect)
            .collect();
        // 3 Theme + 3 Density + 11 Language (system + ten) + 4 IconPack.
        assert_eq!(selects.len(), 21);
        let compact = selects
            .iter()
            .find(|i| i.command_id == "span.settings.density.compact")
            .unwrap();
        assert!(compact.title.ends_with("  ●"));

        let sections: Vec<_> = catalog
            .iter()
            .filter(|i| i.kind == ItemKind::SettingsSection)
            .collect();
        assert_eq!(sections.len(), crate::controls::Page::About as usize);

        let tab_items: Vec<_> = catalog.iter().filter(|i| i.kind == ItemKind::Tab).collect();
        assert_eq!(tab_items.len(), 1);
        assert_eq!(tab_items[0].group_name, ZH.t(Key::CommandPalette_Tabs));

        let palette_cmd = command_items
            .iter()
            .find(|i| i.command_id == "span.commandPalette.open")
            .unwrap();
        assert_eq!(palette_cmd.shortcut, "Ctrl+K");

        let unique_cmds: HashSet<_> = catalog
            .iter()
            .filter(|i| !i.command_id.is_empty())
            .map(|i| i.command_id.as_str())
            .collect();
        assert_eq!(unique_cmds.len(), REGISTRY.len() - 2);
    }

    #[test]
    fn context_availability_matrix_matches_spec() {
        let bindings = Bindings::default();
        let settings = Settings::default();
        let tabs = vec![OpenTab {
            index: 0,
            title: "T".into(),
        }];
        let mut catalog = build_catalog(&EN, &bindings, &settings, &tabs);
        let by_id = |cat: &[PaletteItem], id: &str| {
            cat.iter().find(|i| i.command_id == id).unwrap().is_enabled
        };

        // Home: file ops, NewFolder, Paste disabled; Back/Forward/Up enabled; Tab enabled.
        let home = PaletteContext {
            shelf_enabled: true,
            ..Default::default()
        };
        filter_catalog(&mut catalog, &home, &[], "");
        assert!(!by_id(&catalog, "span.edit.copy"));
        assert!(!by_id(&catalog, "span.edit.newFolder"));
        assert!(!by_id(&catalog, "span.edit.paste"));
        assert!(by_id(&catalog, "span.navigate.back"));
        assert!(!by_id(&catalog, "span.view.switchPane"));
        assert!(!by_id(&catalog, "span.shelf.moveHere"));
        assert!(by_id(&catalog, "span.settings.toggle.git"));
        assert!(
            catalog
                .iter()
                .find(|i| i.kind == ItemKind::Tab)
                .unwrap()
                .is_enabled
        );

        // RecycleBin: Back/Forward/Up disabled, SelectAll/Refresh enabled, Copy disabled.
        let bin = PaletteContext {
            is_recycle_bin: true,
            ..Default::default()
        };
        filter_catalog(&mut catalog, &bin, &[], "");
        assert!(!by_id(&catalog, "span.navigate.back"));
        assert!(!by_id(&catalog, "span.navigate.up"));
        assert!(by_id(&catalog, "span.selection.selectAll"));
        assert!(by_id(&catalog, "span.view.refresh"));
        assert!(!by_id(&catalog, "span.edit.copy"));

        // labels:// with selection: Copy/Properties/Delete/Rename enabled; Paste/NewFolder/PasteAsShortcut disabled.
        let labels = PaletteContext {
            folder_view: true,
            is_category: true,
            selected_count: 1,
            ..Default::default()
        };
        filter_catalog(&mut catalog, &labels, &[], "");
        assert!(by_id(&catalog, "span.edit.copy"));
        assert!(by_id(&catalog, "span.window.properties"));
        assert!(by_id(&catalog, "span.edit.delete"));
        assert!(by_id(&catalog, "span.edit.rename"));
        assert!(!by_id(&catalog, "span.edit.pasteAsShortcut"));
        assert!(!by_id(&catalog, "span.edit.duplicate"));
        assert!(!by_id(&catalog, "span.edit.paste"));
        assert!(!by_id(&catalog, "span.edit.newFolder"));

        // Split + Shelf + QuickLook + selection in writable folder.
        let active = PaletteContext {
            folder_view: true,
            writable_folder: true,
            selected_count: 2,
            quick_look_enabled: true,
            split_active: true,
            shelf_enabled: true,
            shelf_writable: true,
            shelf_has_items: true,
            ..Default::default()
        };
        filter_catalog(&mut catalog, &active, &[], "");
        assert!(by_id(&catalog, "span.quickLook.toggle"));
        assert!(by_id(&catalog, "span.view.switchPane"));
        assert!(by_id(&catalog, "span.shelf.moveHere"));
        assert!(by_id(&catalog, "span.shelf.clear"));
    }
}
