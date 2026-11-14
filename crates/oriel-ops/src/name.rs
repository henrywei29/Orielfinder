//! Pure Windows filename validation.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Dots,
    IllegalChar(char),
    Reserved,
    TrailingDot,
    TooLong,
}

pub fn validate(input: &str) -> Result<String, NameError> {
    let name = input.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if matches!(name, "." | "..") {
        return Err(NameError::Dots);
    }
    if let Some(c) = name
        .chars()
        .find(|c| *c <= '\u{1f}' || "<>:\"/\\|?*".contains(*c))
    {
        return Err(NameError::IllegalChar(c));
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_uppercase();
    let device_number = |prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || device_number("COM")
        || device_number("LPT")
    {
        return Err(NameError::Reserved);
    }
    if name.ends_with('.') {
        return Err(NameError::TrailingDot);
    }
    if name.encode_utf16().count() > 255 {
        return Err(NameError::TooLong);
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_names_table() {
        for (input, error) in [
            (" \t ", NameError::Empty),
            (".", NameError::Dots),
            ("..", NameError::Dots),
            ("a.", NameError::TrailingDot),
            ("Nul .txt", NameError::Reserved),
            ("con.txt", NameError::Reserved),
            ("PRN", NameError::Reserved),
            ("aux.tar.gz", NameError::Reserved),
        ] {
            assert_eq!(validate(input), Err(error), "{input:?}");
        }
        for c in "<>:\"/\\|?*".chars().chain('\0'..='\u{1f}') {
            assert_eq!(validate(&format!("x{c}y")), Err(NameError::IllegalChar(c)));
        }
        for prefix in ["COM", "LPT", "com", "lpt"] {
            for suffix in "0123456789¹²³".chars() {
                assert_eq!(
                    validate(&format!("{prefix}{suffix}.txt")),
                    Err(NameError::Reserved)
                );
            }
        }
        assert_eq!(validate(&"x".repeat(256)), Err(NameError::TooLong));
        assert_eq!(validate(&"😀".repeat(128)), Err(NameError::TooLong));
    }

    #[test]
    fn accepted_names_and_utf16_boundaries() {
        for input in [".gitignore", "a..b", "中文", "😀", "con_x.txt", "COM10"] {
            assert_eq!(validate(input), Ok(input.into()));
        }
        assert_eq!(validate(" \t 文件.txt \n"), Ok("文件.txt".into()));
        for input in ["x".repeat(255), format!("{}x", "😀".repeat(127))] {
            assert_eq!(validate(&input), Ok(input));
        }
    }
}
