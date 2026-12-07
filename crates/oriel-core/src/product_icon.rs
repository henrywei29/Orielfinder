//! Product icon identity, independent of the executable's resource icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProductIconId {
    #[default]
    Blue,
    Classic,
}
impl ProductIconId {
    pub fn parse(value: &str) -> Self {
        if value == "classic" {
            Self::Classic
        } else {
            Self::Blue
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Classic => "classic",
        }
    }
    pub fn relative_path(self) -> &'static str {
        match self {
            Self::Blue => "product-icons/blue.ico",
            Self::Classic => "product-icons/classic.ico",
        }
    }
}
