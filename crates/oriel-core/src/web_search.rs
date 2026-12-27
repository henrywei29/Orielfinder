//! Searches on the web with a keyword: "g weather" is a search for "weather" with Google.
//!
//! Nothing here connects to the network. Only ordinary searches on known sites can
//! produce a request for suggestions.

use crate::language::Lang;

/// Stands in an address for the words that the user is looking for.
pub const WORDS: &str = "{query}";

/// The same keywords as in Listary.
const USUAL: [(&str, &str); 13] = [
    ("g", "https://www.google.com/search?q={query}"),
    (
        "wiki",
        "https://{language}.wikipedia.org/w/index.php?search={query}",
    ),
    ("so", "https://stackoverflow.com/search?q={query}"),
    ("bing", "https://www.bing.com/search?q={query}"),
    ("b", "https://www.baidu.com/s?wd={query}"),
    ("gmail", "https://mail.google.com/mail/u/0/#search/{query}"),
    ("twitter", "https://x.com/search?q={query}"),
    (
        "youtube",
        "https://www.youtube.com/results?search_query={query}",
    ),
    ("maps", "https://maps.google.com/maps?q={query}"),
    ("amazon", "https://www.amazon.com/s?k={query}"),
    ("ebay", "https://www.ebay.com/sch/i.html?_nkw={query}"),
    ("imdb", "https://www.imdb.com/find/?q={query}"),
    ("facebook", "https://www.facebook.com/search/top?q={query}"),
];

/// A host inside another one comes first.
const NAMES: [(&str, &str); 13] = [
    ("maps.google.com", "Google Maps"),
    ("mail.google.com", "Gmail"),
    ("google.com", "Google"),
    ("wikipedia.org", "Wikipedia"),
    ("stackoverflow.com", "Stack Overflow"),
    ("bing.com", "Bing"),
    ("baidu.com", "Baidu"),
    ("x.com", "X"),
    ("youtube.com", "YouTube"),
    ("amazon.com", "Amazon"),
    ("ebay.com", "eBay"),
    ("imdb.com", "IMDb"),
    ("facebook.com", "Facebook"),
];

/// One keyword and where it leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebSearch {
    keyword: String,
    address: String,
}

/// What the browser is to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebTarget {
    Search {
        /// The name of the website.
        site: String,
        words: String,
        address: String,
    },
    /// The user has typed the address.
    Address(String),
}

impl WebSearch {
    /// Reads one entry of SearchWindowWebJson.
    pub fn from_line(line: &str) -> Option<Self> {
        let (keyword, address) = line.trim().split_once(char::is_whitespace)?;
        Self::from_fields(keyword, address.trim_start()).ok()
    }

    /// Unlike a stored line, the two fields have unambiguous boundaries. The error says
    /// which of them makes no sense.
    pub fn from_fields(keyword: &str, address: &str) -> Result<Self, [bool; 2]> {
        let is_bad_keyword = keyword.is_empty() || keyword.contains(char::is_whitespace);
        let is_bad_address = host_of(address).is_none_or(|host| host.contains('{'))
            || !address.contains(WORDS)
            || address.contains(char::is_whitespace);
        if is_bad_keyword || is_bad_address {
            return Err([is_bad_keyword, is_bad_address]);
        }
        Ok(Self {
            keyword: keyword.to_owned(),
            address: address.to_owned(),
        })
    }

    pub fn fields(&self) -> [&str; 2] {
        [&self.keyword, &self.address]
    }

    pub fn line(&self) -> String {
        format!("{} {}", self.keyword, self.address)
    }

    pub fn keyword(&self) -> &str {
        &self.keyword
    }

    pub fn has_keyword(&self, keyword: &str) -> bool {
        self.keyword.to_lowercase() == keyword.to_lowercase()
    }

    /// The name of the website, or its host if it is not a well-known one.
    pub fn site(&self, language: Lang) -> &str {
        let host = host_of(&self.address).unwrap_or_default();
        let belongs_to = |known: &str| {
            let subdomain = host.strip_suffix(known);
            subdomain.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        };
        match NAMES.iter().find(|(known, _)| belongs_to(known)) {
            Some((_, "Baidu")) if matches!(language, Lang::ZhHans | Lang::ZhHant) => "百度",
            Some((_, name)) => name,
            None => host.strip_prefix("www.").unwrap_or(host),
        }
    }

    fn address_for(&self, words: &str) -> String {
        without_dangerous_letters(&self.address.replace(WORDS, &percent_encoded(words)))
    }
}

/// The searches that are there until the user changes them.
pub fn usual_searches(language: Lang) -> Vec<WebSearch> {
    let code = language.code();
    let wikipedia = code.split_once('-').map_or(code, |(language, _)| language);
    let search = |(keyword, address): (&str, &str)| WebSearch {
        keyword: keyword.to_owned(),
        address: address.replace("{language}", wikipedia),
    };
    USUAL.map(search).into()
}

/// Lines that make no sense are left out. `None` if it is no list at all.
pub fn searches_from_json(json: &str) -> Option<Vec<WebSearch>> {
    let lines: Vec<String> = serde_json::from_str(json).ok()?;
    let searches = lines.iter().map(String::as_str);
    Some(searches.filter_map(WebSearch::from_line).collect())
}

pub fn searches_to_json(searches: &[WebSearch]) -> String {
    let lines: Vec<_> = searches.iter().map(WebSearch::line).collect();
    serde_json::json!(lines).to_string()
}

/// `None` if the text has nothing to do with the web.
pub fn web_target(text: &str, searches: &[WebSearch], language: Lang) -> Option<WebTarget> {
    let text = text.trim();
    if let Some(address) = typed_address(text) {
        return Some(WebTarget::Address(address));
    }
    let (search, words) = keyword_search(text, searches)?;
    Some(WebTarget::Search {
        site: search.site(language).to_owned(),
        words: words.to_owned(),
        address: search.address_for(words),
    })
}

fn keyword_search<'a, 'b>(
    text: &'a str,
    searches: &'b [WebSearch],
) -> Option<(&'b WebSearch, &'a str)> {
    let (keyword, words) = text.trim().split_once(char::is_whitespace)?;
    let search = searches.iter().find(|s| s.has_keyword(keyword))?;
    Some((search, words.trim_start()))
}

#[derive(Debug, PartialEq, Eq)]
pub enum SuggestionSite {
    Google,
    Bing,
    Baidu,
    Wikipedia(String),
}

/// Keep construction private. Only the validated language label may become part of
/// a suggestion host. The user's template is for opening a result in the browser.
pub struct SuggestionQuery {
    site: SuggestionSite,
    words: String,
    search: WebSearch,
}

impl SuggestionQuery {
    pub fn site(&self) -> &SuggestionSite {
        &self.site
    }

    pub fn words(&self) -> &str {
        &self.words
    }

    pub fn encoded_words(&self) -> String {
        percent_encoded(&self.words)
    }

    pub fn address_for(&self, suggestion: &str) -> String {
        self.search.address_for(suggestion)
    }
}

pub fn suggestion_query(text: &str, searches: &[WebSearch]) -> Option<SuggestionQuery> {
    let (search, words) = keyword_search(text, searches)?;
    Some(SuggestionQuery {
        site: ordinary_search_site(&search.address)?,
        words: words.to_owned(),
        search: search.clone(),
    })
}

fn ordinary_search_site(address: &str) -> Option<SuggestionSite> {
    let host = host_of(address)?;
    let (_, rest) = address.split_once("://")?;
    let (path, _) = rest.strip_prefix(host)?.split_once('?')?;
    match (host.to_ascii_lowercase().as_str(), path) {
        (name, "/search") if google_host(name) => Some(SuggestionSite::Google),
        ("bing.com" | "www.bing.com" | "cn.bing.com", "/search") => Some(SuggestionSite::Bing),
        ("baidu.com" | "www.baidu.com", "/s") => Some(SuggestionSite::Baidu),
        (_, "/w/index.php") => {
            let language = host.strip_suffix(".wikipedia.org")?;
            let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
            if language.is_empty() || !language.bytes().all(valid) {
                return None;
            }
            Some(SuggestionSite::Wikipedia(language.to_owned()))
        }
        _ => None,
    }
}

fn google_host(host: &str) -> bool {
    let host = host.strip_prefix("www.").unwrap_or(host);
    let Some(suffix) = host.strip_prefix("google.") else {
        return false;
    };
    let country = suffix
        .strip_prefix("co.")
        .or_else(|| suffix.strip_prefix("com."))
        .unwrap_or(suffix);
    suffix == "com" || (country.len() == 2 && country.bytes().all(|b| b.is_ascii_lowercase()))
}

/// Only what can be nothing else: "readme.md" also looks like the name of a website.
fn typed_address(text: &str) -> Option<String> {
    if text.contains(char::is_whitespace) {
        return None;
    }
    if host_of(text).is_some() {
        return Some(without_dangerous_letters(text));
    }
    let with_scheme = format!("https://{text}");
    let host = host_of(&with_scheme)?;
    let parts: Vec<_> = host.split('.').collect();
    let is_website =
        parts.len() >= 3 && parts[0].eq_ignore_ascii_case("www") && !parts.contains(&"");
    is_website.then(|| without_dangerous_letters(&with_scheme))
}

/// `None` if a browser would not open the address.
fn host_of(address: &str) -> Option<&str> {
    let after = |scheme: &str| {
        let start = address.get(..scheme.len())?;
        let rest = &address[scheme.len()..];
        start.eq_ignore_ascii_case(scheme).then_some(rest)
    };
    let rest = after("https://").or_else(|| after("http://"))?;
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let host = &rest[..end];
    (!host.is_empty()).then_some(host)
}

/// Everything except letters, digits and `-._~`, so no letter has a meaning in the address.
fn percent_encoded(words: &str) -> String {
    let mut encoded = String::with_capacity(words.len());
    for byte in words.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Windows puts the address into the command line of the browser. A quotation mark could end
/// it there, and what comes behind would be an option for the browser. None of these letters
/// is allowed in an address anyway.
fn without_dangerous_letters(address: &str) -> String {
    let mut safe = String::with_capacity(address.len());
    for letter in address.chars() {
        if letter.is_ascii_control() || " \"<>\\^`{|}".contains(letter) {
            safe.push_str(&percent_encoded(letter.encode_utf8(&mut [0; 4])));
        } else {
            safe.push(letter);
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_need_a_web_keyword_and_nonblank_words() {
        let searches = usual_searches(Lang::ZhHans);
        for text in [
            "",
            "readme",
            "g",
            "g   ",
            "g天",
            "unknown x",
            "maps x",
            "gmail x",
            "so x",
            "https://google.com/search?q=x",
        ] {
            assert!(suggestion_query(text, &searches).is_none());
        }
        for (text, site) in [
            (" G   天 气 ", SuggestionSite::Google),
            ("b 天 气", SuggestionSite::Baidu),
            ("bing 天 气", SuggestionSite::Bing),
            ("wiki 天 气", SuggestionSite::Wikipedia("zh".into())),
        ] {
            let query = suggestion_query(text, &searches).unwrap();
            assert_eq!(query.site(), &site);
            assert_eq!(query.words(), "天 气");
        }
    }

    fn custom_query(host: &str, path: &str) -> Option<SuggestionQuery> {
        let line = format!("k https://{host}{path}?q={{query}}&hl=en");
        suggestion_query("k a&b", &[WebSearch::from_line(&line).unwrap()])
    }

    #[test]
    fn suggestions_match_the_whole_host_and_ordinary_search_path() {
        for host in [
            "google.com",
            "www.google.DE",
            "google.co.uk",
            "google.com.au",
            "www.google.com.hk",
            "www.google.co.jp",
        ] {
            let query = custom_query(host, "/search").unwrap();
            assert_eq!(query.site(), &SuggestionSite::Google);
            assert_eq!(query.encoded_words(), "a%26b");
            assert_eq!(
                query.address_for("?#\""),
                format!("https://{host}/search?q=%3F%23%22&hl=en")
            );
        }
        for host in ["bing.com", "www.bing.com", "cn.bing.com"] {
            assert_eq!(
                custom_query(host, "/search").unwrap().site(),
                &SuggestionSite::Bing
            );
        }
        for host in ["baidu.com", "www.baidu.com"] {
            assert_eq!(
                custom_query(host, "/s").unwrap().site(),
                &SuggestionSite::Baidu
            );
        }
        for host in [
            "google.com.evil.example",
            "notgoogle.com",
            "www.google.com.hk.example",
            "google.com@evil.example",
            "google.c1",
            "google.co.uk:443",
            "mail.google.com",
            "maps.google.com",
            "evil.bing.com",
            "example.org",
            "google.xyz",
        ] {
            assert!(custom_query(host, "/search").is_none());
        }
        for path in ["/maps", "/maps/search", "/search/else", "/Search"] {
            assert!(custom_query("google.com", path).is_none());
        }
        assert!(custom_query("baidu.com", "/search").is_none());
        assert!(custom_query("en.wikipedia.org", "/wiki").is_none());
    }

    #[test]
    fn wikipedia_only_accepts_one_lowercase_language_label() {
        let query = |host| custom_query(host, "/w/index.php");
        assert_eq!(
            query("zh-min-1.wikipedia.org").unwrap().site(),
            &SuggestionSite::Wikipedia("zh-min-1".into())
        );
        for host in [
            ".wikipedia.org",
            "en.m.wikipedia.org",
            "EN.wikipedia.org",
            "a_b.wikipedia.org",
            "en.wikipedia.org.example",
            "a@en.wikipedia.org",
        ] {
            assert!(query(host).is_none());
        }
    }

    fn target(text: &str) -> Option<WebTarget> {
        web_target(text, &usual_searches(Lang::En), Lang::En)
    }

    fn address(text: &str) -> Option<String> {
        target(text).map(|target| match target {
            WebTarget::Search { address, .. } | WebTarget::Address(address) => address,
        })
    }

    fn search(site: &str, words: &str, address: &str) -> Option<WebTarget> {
        Some(WebTarget::Search {
            site: site.into(),
            words: words.into(),
            address: address.into(),
        })
    }

    #[test]
    fn a_keyword_and_words_are_a_search() {
        let weather = search(
            "Google",
            "weather",
            "https://www.google.com/search?q=weather",
        );
        for text in [
            "g weather",
            "G weather",
            "  g   weather  ",
            "g\u{3000}weather",
        ] {
            assert_eq!(target(text), weather, "{text:?}");
        }
    }

    #[test]
    fn a_keyword_alone_and_other_words_are_no_search() {
        for text in [
            "",
            " ",
            "g",
            "g ",
            " g ",
            "gweather",
            "report g",
            "xyz weather",
        ] {
            assert_eq!(target(text), None, "{text:?}");
        }
    }

    #[test]
    fn no_letter_of_the_words_has_a_meaning_in_the_address() {
        let query = |words: &str| {
            let address = address(&format!("g {words}")).unwrap();
            let query = address.strip_prefix("https://www.google.com/search?q=");
            query.unwrap().to_owned()
        };
        assert_eq!(query("天气"), "%E5%A4%A9%E6%B0%94");
        assert_eq!(query("a b"), "a%20b");
        assert_eq!(query("a&q=b#c%20/?+"), "a%26q%3Db%23c%2520%2F%3F%2B");
        assert_eq!(query("\" --flag"), "%22%20--flag");
        assert_eq!(query("aZ09-._~"), "aZ09-._~");
        assert_eq!(query("{query}"), "%7Bquery%7D");
    }

    #[test]
    fn a_typed_address_is_opened() {
        for text in [
            "https://example.com",
            "http://localhost:8080/a?b=c#d",
            "HTTPS://Example.com/A",
        ] {
            assert_eq!(address(text).as_deref(), Some(text));
        }
        let with_scheme = "https://www.example.com/a";
        assert_eq!(address("www.example.com/a").as_deref(), Some(with_scheme));
    }

    #[test]
    fn names_of_files_and_other_schemes_are_no_addresses() {
        for text in [
            "readme.md",
            "example.com",
            "https",
            "https://",
            "https:///path",
            "www.",
            "www.report",
            "www..com",
            "www.example.",
            "https://example.com and more",
            "file:///C:/Windows/notepad.exe",
            "javascript:alert(1)",
            "ms-settings:display",
            r"C:\www.example.com",
        ] {
            assert_eq!(target(text), None, "{text}");
        }
    }

    #[test]
    fn an_address_cannot_end_early_on_a_command_line() {
        assert_eq!(
            address("https://example.com/\"--flag<>`^|\\").as_deref(),
            Some("https://example.com/%22--flag%3C%3E%60%5E%7C%5C")
        );
        let own = WebSearch::from_line("d https://example.com/\"{query}\"{other}").unwrap();
        assert_eq!(
            own.address_for("a"),
            "https://example.com/%22a%22%7Bother%7D"
        );
    }

    #[test]
    fn fields_round_trip_through_the_existing_line_format() {
        let address = "http://example.org/?q={query}";
        let search = WebSearch::from_fields("G", address).unwrap();
        assert_eq!(search.keyword(), "G");
        assert_eq!(search.fields(), ["G", address]);
        assert_eq!(search.line(), "G http://example.org/?q={query}");
        assert_eq!(WebSearch::from_line(&search.line()), Some(search));
    }

    #[test]
    fn spaces_in_either_field_are_not_separators() {
        let url = "https://example.org/{query}";
        for keyword in ["two words", "g ", " g", "a\u{3000}b"] {
            assert!(WebSearch::from_fields(keyword, url).is_err());
        }
        for address in [format!("{url} "), format!(" {url}")] {
            assert!(WebSearch::from_fields("g", &address).is_err());
        }
    }

    #[test]
    fn keyword_spaces_mark_only_the_keyword() {
        let error = WebSearch::from_fields("two words", "https://example.org/{query}");
        assert_eq!(error, Err([true, false]));
    }

    fn bad_address(address: &str) {
        assert_eq!(WebSearch::from_fields("g", address), Err([false, true]));
    }

    #[test]
    fn requires_a_web_scheme() {
        bad_address("ftp://example.org/{query}");
    }

    #[test]
    fn requires_the_query_placeholder() {
        bad_address("https://example.org/");
    }

    #[test]
    fn rejects_spaces_in_the_address() {
        bad_address("https://example.org/a b{query}");
    }

    #[test]
    fn only_a_complete_line_is_accepted() {
        let line = "d https://duckduckgo.com/?q={query}";
        let own = WebSearch::from_line(&format!("  {} ", line.replace(' ', "   "))).unwrap();
        assert_eq!(own.keyword(), "d");
        assert_eq!(own.line(), line);
        for line in [
            "",
            "d",
            "https://duckduckgo.com/?q={query}",
            "d duckduckgo.com/?q={query}",
            "d https://duckduckgo.com/",
            "d https://?q={query}",
            "d https://{query}.com/",
            "d ftp://example.com/{query}",
            "d javascript:alert({query})",
            r"d C:\Windows\notepad.exe {query}",
            "d https://example.com/ {query}",
        ] {
            assert_eq!(WebSearch::from_line(line), None, "{line}");
        }
    }

    #[test]
    fn the_usual_searches_are_complete() {
        for language in Lang::ALL {
            for search in usual_searches(language) {
                assert_eq!(WebSearch::from_line(&search.line()), Some(search.clone()));
                assert!(!search.site(language).contains('.'), "{}", search.line());
            }
        }
        let wikipedia = |language| usual_searches(language)[1].line();
        assert!(wikipedia(Lang::ZhHant).starts_with("wiki https://zh.wikipedia.org/"));
        assert!(wikipedia(Lang::PtBr).starts_with("wiki https://pt.wikipedia.org/"));
    }

    #[test]
    fn a_website_has_a_name_or_its_host() {
        let site = |address: &str, language| {
            let search = WebSearch::from_line(&format!("x {address}/{{query}}")).unwrap();
            search.site(language).to_owned()
        };
        assert_eq!(site("https://google.com", Lang::En), "Google");
        assert_eq!(site("https://maps.google.com", Lang::En), "Google Maps");
        assert_eq!(site("https://www.baidu.com", Lang::En), "Baidu");
        assert_eq!(site("https://www.baidu.com", Lang::ZhHans), "百度");
        assert_eq!(site("https://notgoogle.com", Lang::En), "notgoogle.com");
        assert_eq!(site("https://www.example.org", Lang::En), "example.org");
    }

    #[test]
    fn the_list_is_saved_as_lines_and_bad_ones_are_left_out() {
        let usual = usual_searches(Lang::En);
        assert_eq!(searches_from_json(&searches_to_json(&usual)), Some(usual));
        let mixed = r#"["a https://a.com/{query}", "nonsense"]"#;
        assert_eq!(searches_from_json(mixed).unwrap().len(), 1);
        assert_eq!(searches_from_json("[]"), Some(Vec::new()));
        for no_list in ["", "{}", "[7]", "[\"broken"] {
            assert_eq!(searches_from_json(no_list), None, "{no_list}");
        }
    }
}
