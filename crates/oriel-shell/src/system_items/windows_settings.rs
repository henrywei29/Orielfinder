//! What there is in Windows Settings, from the catalog that Settings itself searches.
//!
//! The format of the catalog is not documented. Whatever cannot be read is left out.

use super::settings_pages::link_of;
use crate::{native::indirect_text, ui_language::SystemUiLanguage};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    thread::Builder,
};
use windows::{
    core::{Error, Result},
    Win32::Foundation::ERROR_FILE_NOT_FOUND,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsSetting {
    pub name: String,
    /// Other words for it, some of them in English on every Windows.
    pub keywords: Vec<String>,
    /// Begins with `ms-settings:`.
    pub link: String,
    /// In the icon font of Windows.
    pub glyph: Option<char>,
    /// A whole page, and not only one of the things on it.
    pub is_page: bool,
}

pub(super) fn list() -> Result<Vec<WindowsSetting>> {
    let catalog = catalog().ok_or_else(|| Error::from(ERROR_FILE_NOT_FOUND))?;
    let entries: Vec<_> = entries_in(&catalog).collect();
    Ok(settings_from(read_on_several_threads(&entries)))
}

/// Windows takes more than a millisecond for each of the 2,800 texts, but can get several
/// at the same time.
fn read_on_several_threads(entries: &[&str]) -> Vec<Entry> {
    const THREADS: usize = 4;
    let entries_per_thread = entries.len().div_ceil(THREADS).max(1);
    std::thread::scope(|scope| {
        let threads: Vec<_> = entries
            .chunks(entries_per_thread)
            .filter_map(|part| {
                let read = move || read_entries(part);
                Builder::new().spawn_scoped(scope, read).ok()
            })
            .collect();
        let read = threads.into_iter().filter_map(|thread| thread.join().ok());
        read.flatten().collect()
    })
}

fn read_entries(entries: &[&str]) -> Vec<Entry> {
    let _language = SystemUiLanguage::enter();
    let read = |entry: &&str| read_entry(entry, indirect_text);
    entries.iter().filter_map(read).collect()
}

/// Windows has the same catalog in up to three versions, and one of them says less about
/// the pages. Best is the one with the links.
fn catalog() -> Option<String> {
    let windows = PathBuf::from(std::env::var_os("SystemRoot")?);
    std::fs::read_dir(windows.join(r"ImmersiveControlPanel\Settings"))
        .ok()?
        .flatten()
        .filter(|file| is_catalog(&file.file_name().to_string_lossy()))
        .filter_map(|file| std::fs::read_to_string(file.path()).ok())
        .filter(|catalog| catalog.contains("<PageID>"))
        .max_by_key(|catalog| catalog.contains("<PolicyIds>"))
}

fn is_catalog(file_name: &str) -> bool {
    file_name.starts_with("AllSystemSettings_") && file_name.ends_with(".xml")
}

fn entries_in(catalog: &str) -> impl Iterator<Item = &str> {
    catalog
        .split("<SearchableContent")
        .skip(1)
        .filter_map(|rest| rest.split("</SearchableContent>").next())
}

fn settings_from(entries: Vec<Entry>) -> Vec<WindowsSetting> {
    without_repeats(without_rewordings(entries))
}

struct Entry {
    setting: WindowsSetting,
    /// The page, the group on the page and the setting in the group.
    place: [String; 3],
    /// This text counts only while something inside Windows is switched on or off.
    is_rewording: bool,
}

/// `text_of` gets the text that a reference such as `@{windows?ms-resource://…}` stands for.
fn read_entry(entry: &str, text_of: impl Fn(&str) -> Option<String>) -> Option<Entry> {
    let (attributes, content) = entry.split_once('>')?;
    let place = ["PageID", "GroupID", "SettingID"].map(|tag| element(content, tag));
    let link = link_in(content)?;
    let name = text_of(&element(content, "Description"))?.trim().to_owned();
    let keywords = text_of(&element(content, "HighKeywords")).unwrap_or_default();
    (!name.is_empty()).then(|| Entry {
        setting: WindowsSetting {
            name,
            keywords: words_in(&keywords),
            link: format!("ms-settings:{link}"),
            glyph: glyph_in(content),
            is_page: place[1].is_empty() && place[2].is_empty(),
        },
        place,
        is_rewording: ["IncludeWithFeature=", "ExcludeWithFeature="]
            .iter()
            .any(|condition| attributes.contains(condition)),
    })
}

/// The text of the first element with this name, or nothing.
fn element(content: &str, tag: &str) -> String {
    elements(content, tag).next().unwrap_or_default()
}

fn elements<'a>(content: &'a str, tag: &str) -> impl Iterator<Item = String> + 'a {
    let end = format!("</{tag}>");
    let start = format!("<{tag}>");
    let texts: Vec<_> = content.split(&start).skip(1).collect();
    texts.into_iter().filter_map(move |rest| {
        let text = rest.split_once(&end)?.0;
        // No other character is escaped in the catalog.
        Some(text.trim().replace("&amp;", "&"))
    })
}

/// A setting can be on several pages. Pages that only other programs show, such as those
/// of Windows Security and of the old control panel, have no link.
fn link_in(content: &str) -> Option<String> {
    let known = elements(content, "PageID").find_map(|page| link_of(&page));
    known.map(str::to_owned).or_else(|| {
        // With several links there is no telling which one opens this page.
        let link = element(content, "PolicyIds");
        (!link.is_empty() && !link.contains(';')).then_some(link)
    })
}

/// Some entries have a glyph of a font that belongs to Settings alone.
fn glyph_in(content: &str) -> Option<char> {
    let has_own_font = content.contains("<FontFilePath>");
    let glyph = element(content, "Glyph").chars().next();
    glyph.filter(|_| !has_own_font)
}

/// Chinese keywords are partly separated by the wide semicolon.
fn words_in(keywords: &str) -> Vec<String> {
    let words = keywords.split([';', '；']).map(str::trim);
    words
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Microsoft is changing the texts of many settings, and the catalog has both the old and
/// the new one. The user sees the shortest, and finds the setting with all of them.
fn without_rewordings(mut entries: Vec<Entry>) -> Vec<WindowsSetting> {
    entries.sort_by_key(|entry| (entry.is_rewording, entry.setting.name.chars().count()));
    let mut first_of_place = HashMap::new();
    let mut kept: Vec<WindowsSetting> = Vec::new();
    for entry in entries {
        let index = *first_of_place.entry(entry.place).or_insert(kept.len());
        match kept.get_mut(index) {
            Some(first) if entry.is_rewording => first.add_words_of(entry.setting),
            _ => kept.push(entry.setting),
        }
    }
    kept
}

/// Two rows with the same name and the same link would be the same to the user.
fn without_repeats(settings: Vec<WindowsSetting>) -> Vec<WindowsSetting> {
    let mut index_of = HashMap::new();
    let mut kept: Vec<WindowsSetting> = Vec::new();
    for setting in settings {
        let key = (setting.name.clone(), setting.link.clone());
        let index = *index_of.entry(key).or_insert(kept.len());
        match kept.get_mut(index) {
            Some(same) => same.add_words_of(setting),
            None => kept.push(setting),
        }
    }
    kept
}

impl WindowsSetting {
    fn add_words_of(&mut self, other: WindowsSetting) {
        self.is_page |= other.is_page;
        self.keywords.push(other.name);
        self.keywords.extend(other.keywords);
        let mut seen = HashSet::from([self.name.to_lowercase()]);
        self.keywords
            .retain(|word| seen.insert(word.to_lowercase()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// One entry of the catalog. The name and the keywords stand for themselves.
    fn entry(attributes: &str, places: &str, name: &str, keywords: &str) -> String {
        format!(
            "<SearchableContent{attributes}>\r\n <Glyph>\u{E702}</Glyph>{places}\
             <Description>{name}</Description><HighKeywords>{keywords}</HighKeywords>\
             </SearchableContent>\r\n"
        )
    }

    fn page(name: &str) -> String {
        format!("<PageID>SettingsPage{name}</PageID>")
    }

    fn read(entries: &[String]) -> Vec<WindowsSetting> {
        let catalog = format!("<PCSettings>{}</PCSettings>", entries.concat());
        let text_of = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        let read = entries_in(&catalog).filter_map(|entry| read_entry(entry, text_of));
        settings_from(read.collect())
    }

    fn names(settings: &[WindowsSetting]) -> Vec<&str> {
        settings.iter().map(|s| s.name.as_str()).collect()
    }

    #[test]
    fn an_entry_is_read() {
        let read = read(&[entry(
            "",
            &page("NetworkWiFi"),
            "Wi-Fi &amp; more",
            "wlan; wireless；无线;;",
        )]);
        assert_eq!(
            read,
            [WindowsSetting {
                name: "Wi-Fi & more".into(),
                keywords: vec!["wlan".into(), "wireless".into(), "无线".into()],
                link: "ms-settings:network-wifi".into(),
                glyph: Some('\u{E702}'),
                is_page: true,
            }]
        );
    }

    #[test]
    fn something_on_a_page_is_no_page() {
        let group = page("NetworkWiFi") + "<GroupID>Known</GroupID>";
        let setting = page("NetworkWiFi") + "<SettingID>Random</SettingID>";
        let read = read(&[
            entry("", &group, "Known", ""),
            entry("", &setting, "Random", ""),
        ]);
        assert_eq!(read.len(), 2);
        assert!(read.iter().all(|setting| !setting.is_page));
    }

    #[test]
    fn of_several_pages_the_first_with_a_link_counts() {
        let places = page("Unknown") + &page("Colors") + &page("About");
        let read = read(&[entry("", &places, "Colors", "")]);
        assert_eq!(read[0].link, "ms-settings:personalization-colors");
    }

    #[test]
    fn an_unknown_page_needs_exactly_one_link() {
        let with = |links: &str| page("Unknown") + &format!("<PolicyIds>{links}</PolicyIds>");
        let read = read(&[
            entry("", &with("newpage"), "One", ""),
            entry("", &with("a;b"), "Two", ""),
            entry("", &with(""), "None", ""),
        ]);
        assert_eq!(names(&read), ["One"]);
        assert_eq!(read[0].link, "ms-settings:newpage");
    }

    #[test]
    fn a_glyph_of_another_font_is_not_used() {
        let places = page("About") + r"<FontFilePath>%WINDIR%\a.ttf</FontFilePath>";
        assert_eq!(read(&[entry("", &places, "About", "")])[0].glyph, None);
    }

    #[test]
    fn of_several_wordings_the_shortest_is_shown_and_all_are_found() {
        let read = read(&[
            entry(
                r#" IncludeWithFeature="New""#,
                &page("PCSystemDisplay"),
                "Change the brightness",
                "dim",
            ),
            entry(
                r#" ExcludeWithFeature="New""#,
                &page("PCSystemDisplay"),
                "Brightness",
                "dim;light",
            ),
        ]);
        assert_eq!(names(&read), ["Brightness"]);
        assert_eq!(read[0].keywords, ["dim", "light", "Change the brightness"]);
    }

    #[test]
    fn a_wording_that_always_counts_is_shown_even_if_it_is_longer() {
        let read = read(&[
            entry(r#" IncludeWithFeature="New""#, &page("Maps"), "Maps", ""),
            entry("", &page("Maps"), "Offline maps", ""),
            entry("", &page("Maps"), "Update the maps", ""),
        ]);
        assert_eq!(names(&read), ["Offline maps", "Update the maps"]);
        assert_eq!(read[0].keywords, ["Maps"]);
    }

    #[test]
    fn the_same_name_with_the_same_link_is_there_once() {
        let group = |id: &str| page("PCSystemDisplay") + &format!("<GroupID>{id}</GroupID>");
        let read = read(&[
            entry("", &group("a"), "Scale", "size"),
            entry("", &group("b"), "Scale", "Size;zoom"),
            entry("", &page("About"), "Scale", ""),
        ]);
        assert_eq!(names(&read), ["Scale", "Scale"]);
        assert_eq!(read[0].keywords, ["size", "zoom"]);
        assert_ne!(read[0].link, read[1].link);
    }

    #[test]
    fn broken_entries_do_not_hide_the_others() {
        let read = read(&[
            "<SearchableContent".into(),
            entry("", &page("About"), "", "no name"),
            entry("", "", "No page", ""),
            "<SearchableContent><PageID>SettingsPageAbout".into(),
            entry("", &page("About"), "About", ""),
            "<SearchableContent><Description>cut off".into(),
        ]);
        assert_eq!(names(&read), ["About"]);
        assert_eq!(entries_in("no catalog at all").count(), 0);
    }

    /// Prints only how many there are and how long it takes.
    #[test]
    #[ignore = "reads the settings of this computer"]
    fn the_settings_of_this_computer() {
        let started = Instant::now();
        let all = std::thread::spawn(crate::system_items::windows_settings)
            .join()
            .unwrap()
            .unwrap();
        let pages = all.iter().filter(|setting| setting.is_page).count();
        let names: HashSet<_> = all.iter().map(|setting| &setting.name).collect();
        println!(
            "{} settings, {pages} pages, {} names, {} ms",
            all.len(),
            names.len(),
            started.elapsed().as_millis()
        );
        assert!(pages > 50);
        let places: HashSet<_> = all.iter().map(|s| (&s.link, &s.name)).collect();
        assert_eq!(places.len(), all.len());
    }
}
