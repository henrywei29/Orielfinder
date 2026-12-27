use super::*;
use oriel_core::{
    language::Lang,
    web_search::{suggestion_query, usual_searches},
};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn query(text: &str) -> SuggestionQuery {
    suggestion_query(text, &usual_searches(Lang::ZhHans)).unwrap()
}

#[test]
fn only_the_fixed_endpoints_receive_encoded_words() {
    for (keyword, host, path) in [
        (
            "g",
            "suggestqueries.google.com",
            "/complete/search?client=firefox&ie=utf-8&oe=utf-8&q=",
        ),
        (
            "b",
            "suggestion.baidu.com",
            "/su?action=opensearch&ie=utf-8&wd=",
        ),
        (
            "wiki",
            "zh.wikipedia.org",
            "/w/api.php?action=opensearch&format=json&limit=8&search=",
        ),
        ("bing", "api.bing.com", "/qsonhs.aspx?q="),
    ] {
        let request = query(&format!("{keyword} 天 &"));
        let (name, target) = endpoint(&request);
        assert_eq!(name, host);
        assert_eq!(target, format!("{path}%E5%A4%A9%20%26"));
    }
}

fn suggestions(text: &str, reply: &str) -> Option<Vec<String>> {
    parse(&query(text), reply.as_bytes())
}

#[test]
fn open_search_uses_only_the_strings_in_the_second_array() {
    for (text, reply) in [
        ("g 天气", r#"["天气",["天气","天气预报"],[],{}]"#),
        ("b 天气", r#"["天气",["天气预报"]]"#),
        (
            "wiki 天气",
            r#"["天气",["天气预报"],[""],["https://example.org"]]"#,
        ),
    ] {
        assert_eq!(suggestions(text, reply).unwrap(), ["天气预报"]);
    }
    assert!(suggestions("g zz", r#"["zz",[]]"#).unwrap().is_empty());
}

#[test]
fn bing_ignores_visual_results_and_can_have_no_groups() {
    let reply = r#"{"AS":{"Query":"天气","Results":[
        {"Type":"VS","Suggests":[{"Txt":"image"}]},
        {"Type":"AS","Suggests":[{"Txt":"天气"},{"Txt":"天气预报"}]}
    ]}}"#;
    assert_eq!(suggestions("bing 天气", reply).unwrap(), ["天气预报"]);
    assert!(suggestions("bing zz", r#"{"AS":{"Query":"zz"}}"#)
        .unwrap()
        .is_empty());
    assert!(suggestions("bing zz", r#"{"AS":{"Results":false}}"#).is_none());
}

#[test]
fn malformed_or_oversized_answers_are_discarded() {
    for reply in ["", "<html>", "[", "{}", r#"["x",false]"#, r#"["x",[5]]"#] {
        assert!(suggestions("g x", reply).is_none());
    }
    let long = format!(r#"["x",[],"{}"]"#, "a".repeat(LIMIT));
    assert!(suggestions("g x", &long).is_none());
    assert!(parse(&query("g x"), &[0xff]).is_none());
}

#[test]
fn keep_eight_distinct_short_plain_lines_in_order() {
    let long = "天".repeat(200);
    let reply = serde_json::json!([
        "Test",
        [
            "TEST",
            "",
            "  ",
            "= 2",
            "= ",
            "a\nb",
            "\tbad",
            "x\u{0}",
            "x\u{2028}y",
            "Hello",
            " hello ",
            "天".repeat(201),
            long,
            "<a>&",
            "1",
            "2",
            "3",
            "4",
            "5",
            "6"
        ]
    ]);
    let rows = suggestions("g Test", &reply.to_string()).unwrap();
    assert_eq!(rows, ["Hello", &long, "<a>&", "1", "2", "3", "4", "5"]);
}

fn listener() -> (TcpListener, u16) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    (server, port)
}

fn accept(server: &TcpListener) -> (TcpStream, String) {
    let (stream, _) = server.accept().unwrap();
    let mut headers = String::new();
    for line in BufReader::new(&stream).lines() {
        let line = line.unwrap();
        if line.is_empty() {
            break;
        }
        headers.push_str(&line);
        headers.push('\n');
    }
    (stream, headers)
}

fn local_get(session: &http::Session, port: u16, cancel: &CancelToken) -> Option<Vec<u8>> {
    let response = session.get("127.0.0.1", port, "/", false, cancel).ok()?;
    read_answer(response)
}

#[test]
fn a_reused_session_sends_no_cookie_credentials_or_referrer() {
    let (server, port) = listener();
    let handle = thread::spawn(move || {
        for _ in 0..2 {
            let (mut socket, headers) = accept(&server);
            assert!(headers.contains("SearchSuggestions/1.0"));
            let headers = headers.to_ascii_lowercase();
            for forbidden in ["cookie:", "authorization:", "referer:"] {
                assert!(!headers.contains(forbidden));
            }
            write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\nSet-Cookie: sample=1\r\nContent-Length: 2\r\n\r\nok").unwrap();
        }
    });
    let session = open_session(http::Proxy::Direct).unwrap();
    for _ in 0..2 {
        assert_eq!(
            local_get(&session, port, &CancelToken::new()).unwrap(),
            b"ok"
        );
    }
    handle.join().unwrap();
}

fn local_reply(reply: String) -> Option<Vec<u8>> {
    let (server, port) = listener();
    let handle = thread::spawn(move || {
        let (mut socket, _) = accept(&server);
        let _ = socket.write_all(reply.as_bytes());
    });
    let session = open_session(http::Proxy::Direct).unwrap();
    let answer = local_get(&session, port, &CancelToken::new());
    handle.join().unwrap();
    answer
}

#[test]
fn redirects_never_reach_the_second_server() {
    let (other, port) = listener();
    let reply = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/\r\nContent-Length: 0\r\n\r\n"
    );
    assert!(local_reply(reply).is_none());
    other.set_nonblocking(true).unwrap();
    assert_eq!(
        other.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn enforce_the_limit_even_without_a_length_header() {
    let answer = |n| {
        format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{}",
            "x".repeat(n)
        )
    };
    assert_eq!(local_reply(answer(LIMIT)).unwrap().len(), LIMIT);
    assert!(local_reply(answer(LIMIT + 1)).is_none());
    assert!(local_reply("HTTP/1.1 200 OK\r\nContent-Length: 65537\r\n\r\n".into()).is_none());
}

#[test]
fn cancellation_unblocks_a_waiting_request() {
    let (server, port) = listener();
    let (done, received) = mpsc::channel();
    let cancel = CancelToken::new();
    let token = cancel.clone();
    let handle = thread::spawn(move || {
        let session = open_session(http::Proxy::Direct).unwrap();
        done.send(local_get(&session, port, &token)).unwrap();
    });
    let (_socket, _) = accept(&server);
    let start = Instant::now();
    cancel.cancel();
    assert!(received
        .recv_timeout(Duration::from_secs(1))
        .unwrap()
        .is_none());
    assert!(start.elapsed() < Duration::from_secs(1));
    handle.join().unwrap();
}
