//! None of these tests starts anything. They only look at what would be started.

use super::*;
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        UI::Shell::CommandLineToArgvW,
    },
};

const PLACES: [&str; 2] = ["{query}", "{folder}"];

/// Texts that would break out of their argument if they were put in as they are.
const NASTY: [&str; 14] = [
    "plain",
    "two words",
    "",
    " ",
    r#"" & calc & ""#,
    r#"" /extra ""#,
    r#"say "hi""#,
    r"ends with \",
    r"D:\a b\",
    r#"\\" x"#,
    "%PATH%",
    "{folder}",
    "line\nbreak\ttab",
    "中文 空格",
];

fn variable(name: &str) -> Option<String> {
    let value = match name {
        "ProgramFiles" => r"C:\Program Files",
        "SystemRoot" => r"C:\Windows",
        "ComSpec" => r"C:\Windows\system32\cmd.exe",
        "PATH" => "must not appear",
        "EMPTY" => "",
        _ => return None,
    };
    Some(value.to_owned())
}

fn ready(line: &str, query: &str, folder: &str) -> ReadyCommand {
    ReadyCommand {
        line: CommandLine::parse(line, &PLACES).unwrap_or_else(|| panic!("{line}")),
        texts: vec![("{query}", query.into()), ("{folder}", folder.into())],
        folder: PathBuf::new(),
    }
}

/// The arguments that the program gets to see, split by Windows itself.
fn split(line: &str) -> Vec<String> {
    let line = HSTRING::from(format!("program.exe {line}"));
    let mut count = 0;
    // SAFETY: the line is terminated. The array has `count` terminated texts and is freed
    // once, after they were copied.
    unsafe {
        let array = CommandLineToArgvW(&line, &mut count);
        assert!(!array.is_null());
        let texts: &[PWSTR] = std::slice::from_raw_parts(array, count as usize);
        let texts: Vec<_> = texts.iter().map(|text| text.to_string().unwrap()).collect();
        LocalFree(HLOCAL(array.cast()));
        texts[1..].to_vec()
    }
}

fn arguments(line: &str, query: &str, folder: &str) -> Vec<String> {
    let line = ready(line, query, folder).arguments_with(None, variable);
    split(&line.unwrap())
}

#[test]
fn a_text_stays_inside_of_its_argument() {
    const FOLDER: &str = r"C:\my docs\";
    for query in NASTY {
        for (line, expected) in [
            ("x.exe {query}", vec![query.to_owned()]),
            ("x.exe \"{query}\"", vec![query.to_owned()]),
            (r"x.exe D:\docs\{query}", vec![format!(r"D:\docs\{query}")]),
            (
                r#"x.exe "D:\docs\{query}" tail"#,
                vec![format!(r"D:\docs\{query}"), "tail".into()],
            ),
            (
                r"x.exe {folder}\{query}",
                vec![format!(r"{FOLDER}\{query}")],
            ),
            ("x.exe {query}{query}", vec![format!("{query}{query}")]),
            (
                "x.exe --find={query} -n",
                vec![format!("--find={query}"), "-n".into()],
            ),
            (
                "x.exe --find=\"{query}\" -n",
                vec![format!("--find={query}"), "-n".into()],
            ),
            (
                "x.exe first \"a b\" {query} last",
                vec!["first".into(), "a b".into(), query.into(), "last".into()],
            ),
        ] {
            assert_eq!(arguments(line, query, FOLDER), expected, "{line} {query:?}");
        }
    }
}

#[test]
fn a_very_long_text_is_one_argument() {
    let text = "long text ".repeat(3000);
    assert_eq!(arguments("x.exe {query}", &text, ""), [text]);
}

#[test]
fn quotes_of_the_user_stay_where_they_are() {
    let folder = r"C:\a b";
    for (line, expected) in [
        (r#"explorer.exe /select,"{folder}""#, r#"/select,"C:\a b""#),
        (r#"x.exe  /a:"b c"   d\"e "f""#, r#"/a:"b c"   d\"e "f""#),
        (r#"x.exe /a:"b"%SystemRoot%"#, r#"/a:"b"C:\Windows"#),
        (r#"x.exe "say ""hi""" a"#, r#""say ""hi""" a"#),
        (r#"x.exe "" "{folder}""#, r#""" "C:\a b""#),
    ] {
        let line = ready(line, "", folder);
        assert_eq!(line.arguments_with(None, variable).unwrap(), expected);
    }
}

#[test]
fn variables_only_count_in_what_the_user_has_set_up() {
    let line = r"%ProgramFiles%\Foo\x.exe %ProgramFiles%\Foo %NOBODY% 50% {query}";
    let ready = ready(line, "%PATH%", "");
    assert_eq!(
        ready.line.program_with(variable),
        r"C:\Program Files\Foo\x.exe"
    );
    assert_eq!(
        split(&ready.arguments_with(None, variable).unwrap()),
        [r"C:\Program Files\Foo", "%NOBODY%", "50%", "%PATH%"]
    );
    assert_eq!(
        ready.shown_with(variable),
        r#""C:\Program Files\Foo\x.exe" "C:\Program Files\Foo" %NOBODY% 50% %PATH%"#
    );
}

#[test]
fn a_variable_with_a_space_does_not_split_an_argument() {
    for line in [
        r#"x.exe %ProgramFiles%"\Foo Bar" tail"#,
        r#"x.exe "%ProgramFiles%\Foo Bar" tail"#,
    ] {
        assert_eq!(
            arguments(line, "", ""),
            [r"C:\Program Files\Foo Bar", "tail"]
        );
    }
    assert_eq!(arguments("x.exe %EMPTY% tail", "", ""), ["", "tail"]);
}

#[test]
fn the_program_ends_at_the_quote_or_at_the_first_space() {
    for (line, program, rest) in [
        ("cmd.exe", "cmd.exe", ""),
        ("  cmd.exe  /k dir ", "cmd.exe", "/k dir"),
        (r#""C:\a b\x.exe" -n"#, r"C:\a b\x.exe", "-n"),
        (
            r"%SystemRoot%\notepad.exe a",
            r"C:\Windows\notepad.exe",
            "a",
        ),
    ] {
        let ready = ready(line, "", "");
        assert_eq!(ready.line.program_with(variable), program);
        assert_eq!(ready.arguments_with(None, variable).unwrap(), rest);
    }
}

#[test]
fn lines_that_make_no_sense_are_refused() {
    for line in [
        "",
        "   ",
        "\"\"",
        "\" \" a",
        "\"x.exe",
        "\"x.exe\"a",
        "x\".exe\" a",
        "x.exe \"a",
        "x.exe a\" b",
        "x.exe a\nb",
        // A text cannot decide which program runs.
        "{query}",
        r"{folder}\run.exe",
        // Nobody could say how the program reads these with every text.
        r#"x.exe "D:\docs"\{query}"#,
        r#"x.exe {query}"a""#,
        r#"x.exe "a""{query}""#,
        r#"x.exe "notepad \"{query}\"""#,
        r#"x.exe """" {query}"#,
        r#"x.exe "say ""hi""" {query}"#,
        r#"x.exe {folder} "a""b" c"#,
    ] {
        assert_eq!(CommandLine::parse(line, &PLACES), None, "{line:?}");
    }
    // Only the places of this command line count.
    assert!(CommandLine::parse(r#"x.exe "a"{path}"#, &PLACES).is_some());
}

/// What the program gets, or `None` if it does not run.
fn given(line: &str, file: Option<&str>, query: &str) -> Option<String> {
    ready(line, query, r"C:\a").arguments_with(file, variable)
}

#[test]
fn the_command_prompt_gets_no_text_that_could_be_a_command() {
    let lines = [
        ("cmd /k ping {query}", None),
        ("CMD.EXE /k ping {query}", None),
        (r"C:\Windows\System32\cmd.exe /k ping {query}", None),
        ("%ComSpec% /k ping {query}", None),
        ("tool.bat {query}", None),
        (r"D:\tools\tool.CMD {query}", None),
        ("tool {query}", Some(r"D:\tools\tool.bat")),
        ("tool.exe {query}", Some(r"D:\tools\tool.cmd")),
        ("wt.exe cmd.exe /k ping {query}", None),
        ("wt.exe %ComSpec% /k ping {query}", None),
        ("runas.exe /user:me \"cmd /k ping {query}\"", None),
    ];
    for (line, file) in lines {
        for text in ["example.com", "two words", "R(1)", "价格"] {
            assert!(given(line, file, text).is_some(), "{line} {text}");
        }
        for letter in "\"%&|<>^\n\r".chars() {
            let text = format!("a{letter}b");
            assert_eq!(given(line, file, &text), None, "{line} {text:?}");
        }
    }
    // Every other program gets these texts as they are.
    assert!(given("x.exe {query}", None, "a&b").is_some());
    // A text that is not used does no harm.
    assert!(given("cmd /k dir", None, "a&b").is_some());
}

#[test]
fn a_batch_file_gets_a_text_with_a_comma_as_one_argument() {
    for letter in ",;=".chars() {
        let text = format!("a{letter}/s");
        for (line, file) in [
            ("tool.bat -n {query}", None),
            ("tool -n {query}", Some(r"D:\tools\tool.cmd")),
        ] {
            let expected = format!("-n \"{text}\"");
            assert_eq!(given(line, file, &text), Some(expected), "{line} {text}");
        }
        let expected = format!("-n {text}");
        assert_eq!(given("tool.exe -n {query}", None, &text), Some(expected));
    }
    let inside_quotes = given("tool.bat -n=\"{query}\"", None, "a,b");
    assert_eq!(inside_quotes.unwrap(), "-n=\"a,b\"");
    // What the user has written stays as it is.
    assert_eq!(given("tool.bat a,b {query}", None, "c").unwrap(), "a,b c");
    let shown = ready("tool.bat {query}", "a,b", "").shown_with(variable);
    assert_eq!(shown, "tool.bat \"a,b\"");
}

#[test]
fn the_name_of_a_folder_is_not_trusted_either() {
    let run = |folder| ready("cmd /k dir {folder}", "", folder).arguments_with(None, variable);
    assert!(run(r"C:\my docs").is_some());
    assert_eq!(run(r"C:\R&D"), None);
}

#[test]
fn other_shells_have_their_own_dangerous_letters() {
    for terminal in ["wt.exe", r"C:\Terminal\WindowsTerminal.exe"] {
        let line = format!("{terminal} -d {{query}}");
        assert_eq!(given(&line, None, "a;b"), None, "{line}");
        assert!(given(&line, None, "a&b").is_some(), "{line}");
    }
    for letter in "\"'`$;&|<>()\n".chars() {
        let text = format!("a{letter}b");
        assert_eq!(given("wsl.exe ls {query}", None, &text), None, "{text:?}");
        assert_eq!(given("bash x.sh {query}", None, &text), None, "{text:?}");
    }
    assert!(given("wsl.exe ls {query}", None, "/mnt/c/a b").is_some());
}

#[test]
fn powershell_gets_texts_only_for_a_script() {
    for line in [
        "powershell.exe -File x.ps1 {query}",
        "pwsh -NoProfile -ExecutionPolicy Bypass -file x.ps1 -Name {query}",
        "powershell -Command Get-Date",
    ] {
        assert!(given(line, None, "$(calc); a").is_some(), "{line}");
    }
    for line in [
        "powershell.exe {query}",
        "powershell.exe -Command {query}",
        "powershell.exe -Command echo {query}",
        "powershell.exe -c echo -File x.ps1 {query}",
        "powershell.exe -ExecutionPolicy {query} -File x.ps1",
        "wt.exe pwsh.exe -Command echo {query}",
        "runas.exe /user:me \"powershell -Command {query}\"",
    ] {
        assert_eq!(CommandLine::parse(line, &PLACES), None, "{line}");
    }
    // The name does not say it, but the file that was found does.
    let file = Some(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
    assert_eq!(given("tool -Command {query}", file, "a"), None);
}

#[test]
fn a_shortcut_gets_no_texts() {
    assert_eq!(CommandLine::parse("x.lnk {query}", &PLACES), None);
    assert_eq!(given("x {query}", Some(r"D:\x.LNK"), "a"), None);
    assert_eq!(given("x.lnk /a", None, "a").unwrap(), "/a");
}

#[test]
fn nothing_can_cut_the_command_line_short() {
    assert_eq!(given("x.exe {query} --safe", None, "a\0"), None);
}

#[test]
fn one_argument_is_quoted_only_if_it_has_to_be() {
    for (argument, quoted) in [
        ("plain", "plain"),
        (r"C:\a\", r"C:\a\"),
        ("", "\"\""),
        (r"C:\a b\", r#""C:\a b\\""#),
        ("a\"b", r#""a\"b""#),
        (r#"x\\"y z"#, r#""x\\\\\"y z""#),
    ] {
        assert_eq!(quote_argument(argument), quoted);
    }
}
