//! Only the validated Wikipedia language label can vary in a destination host.
//! Responses supply text, never addresses or commands.

use crate::http;
pub use crate::http::CancelToken;
use oriel_core::web_search::{SuggestionQuery, SuggestionSite};
use serde_json::Value;
use std::time::Duration;

const LIMIT: usize = 64 * 1024;
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// Owned by the suggestion thread for one opening of the search window.
#[derive(Default)]
pub struct Session {
    connection: Option<http::Session>,
}

impl Session {
    pub fn fetch(&mut self, query: &SuggestionQuery, cancel: &CancelToken) -> Option<Vec<String>> {
        if self.connection.is_none() {
            self.connection = open_session(http::Proxy::System);
        }
        let session = self.connection.as_ref()?;
        let (host, path) = endpoint(query);
        let response = session.get(&host, 443, &path, true, cancel).ok()?;
        parse(query, &read_answer(response)?)
    }
}

fn open_session(proxy: http::Proxy) -> Option<http::Session> {
    let timeout_ms = TIMEOUT.as_millis() as i32;
    http::Session::open("SearchSuggestions/1.0", proxy, [timeout_ms; 4]).ok()
}

fn endpoint(query: &SuggestionQuery) -> (String, String) {
    let words = query.encoded_words();
    match query.site() {
        SuggestionSite::Google => (
            "suggestqueries.google.com".into(),
            format!("/complete/search?client=firefox&ie=utf-8&oe=utf-8&q={words}"),
        ),
        SuggestionSite::Baidu => (
            "suggestion.baidu.com".into(),
            format!("/su?action=opensearch&ie=utf-8&wd={words}"),
        ),
        SuggestionSite::Wikipedia(language) => (
            format!("{language}.wikipedia.org"),
            format!("/w/api.php?action=opensearch&format=json&limit=8&search={words}"),
        ),
        SuggestionSite::Bing => ("api.bing.com".into(), format!("/qsonhs.aspx?q={words}")),
    }
}

fn read_answer(response: http::Response<'_>) -> Option<Vec<u8>> {
    if response.status != 200 {
        return None;
    }
    let body = response.read_limited(LIMIT).ok()?;
    if response
        .content_length
        .is_some_and(|len| len != body.len() as u64)
    {
        return None;
    }
    Some(body)
}

fn parse(query: &SuggestionQuery, body: &[u8]) -> Option<Vec<String>> {
    if body.len() > LIMIT {
        return None;
    }
    let json: Value = serde_json::from_slice(body).ok()?;
    let words = match query.site() {
        SuggestionSite::Bing => bing(&json)?,
        _ => open_search(&json)?,
    };
    Some(distinct_lines(query.words(), words))
}

fn open_search(json: &Value) -> Option<Vec<&str>> {
    json.get(0)?.as_str()?;
    json.get(1)?.as_array()?.iter().map(Value::as_str).collect()
}

fn bing(json: &Value) -> Option<Vec<&str>> {
    let answer = json.get("AS")?.as_object()?;
    let Some(groups) = answer.get("Results") else {
        return Some(Vec::new());
    };
    let Some(group) = groups
        .as_array()?
        .iter()
        .find(|group| group["Type"] == "AS")
    else {
        return Some(Vec::new());
    };
    let items = group.get("Suggests")?.as_array()?;
    items.iter().map(|item| item.get("Txt")?.as_str()).collect()
}

fn distinct_lines(typed: &str, words: Vec<&str>) -> Vec<String> {
    let mut seen = vec![typed.to_lowercase()];
    let mut lines = Vec::new();
    for word in words {
        if word.contains(char::is_control)
            || word.contains(['\u{2028}', '\u{2029}'])
            || word.chars().count() > 200
        {
            continue;
        }
        let line = word.trim_start();
        if line.is_empty() || line.starts_with("= ") {
            continue;
        }
        let line = line.trim_end();
        let lower = line.to_lowercase();
        if seen.contains(&lower) {
            continue;
        }
        seen.push(lower);
        lines.push(line.to_owned());
        if lines.len() == 8 {
            break;
        }
    }
    lines
}

#[cfg(test)]
mod tests;
