use crate::{filters, name, WildcardMatcher};

/// What a name must not have. Unlike the name that is searched for, it is compared as it was
/// written, apart from upper and lower case: a guess here would hide files without a trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Exclusion {
    /// `-draft`, `-"first draft"`: anywhere in the name.
    Text(String),
    /// `-ext:tmp;bak`, `-*.tmp`: with their dots.
    Extensions(Vec<String>),
    /// `-draft*`: the whole name.
    Pattern(WildcardMatcher),
}

impl Exclusion {
    pub fn extensions(extensions: &[&str]) -> Self {
        Self::Extensions(filters::with_dots(extensions).collect())
    }

    pub fn applies_to(&self, name: &str) -> bool {
        match self {
            Self::Text(text) => name::find_ignore_case(name, text).is_some(),
            Self::Extensions(extensions) => {
                filters::is_one_of(extensions, filters::extension(name))
            }
            Self::Pattern(pattern) => pattern.matches(name),
        }
    }
}
