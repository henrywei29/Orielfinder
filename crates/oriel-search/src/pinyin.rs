include!(concat!(env!("OUT_DIR"), "/pinyin.rs"));

#[derive(Clone, Copy, Debug)]
pub(crate) struct Readings(u16);

impl Readings {
    pub fn get(ch: char) -> Option<Self> {
        let index = (ch as usize).checked_sub(0x3400)?;
        CHARS.get(index).copied().filter(|&id| id != 0).map(Self)
    }

    pub fn iter(self) -> impl Iterator<Item = &'static str> {
        let id = usize::from(self.0);
        SPELLINGS[OFFSETS[id] as usize..OFFSETS[id + 1] as usize].split(' ')
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinyin::ToPinyinMulti;

    #[test]
    fn every_searchable_character_preserves_all_readings_in_order() {
        for ch in '\u{3400}'..='\u{9fff}' {
            let expected = ch
                .to_pinyin_multi()
                .filter(|_| !('\u{4dc0}'..'\u{4e00}').contains(&ch));
            let actual = Readings::get(ch);
            assert_eq!(actual.is_some(), expected.is_some(), "{ch}");
            if let (Some(actual), Some(expected)) = (actual, expected) {
                assert!(
                    actual.iter().eq(expected.into_iter().map(|r| r.plain())),
                    "{ch}"
                );
            }
        }
    }
}
