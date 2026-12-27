//! The emoji the picker offers, eight in a row. Any other one can be typed.

#[rustfmt::skip]
pub const EMOJI: [&str; 128] = [
    // Folders and work
    "📁", "📂", "🗂️", "🗃️", "🗄️", "💼", "📊", "📈",
    "📝", "📄", "📑", "📅", "📌", "📎", "✂️", "📦",
    "✉️", "📞", "💰", "💳", "🧾", "🛒", "🏢", "🏠",
    // Study
    "📚", "📖", "🎓", "✏️", "🖊️", "📐", "🔬", "🧪",
    "🧮", "💡", "🧠", "🌐", "🔭", "🧬", "🗺️", "🔍",
    // Computing and tools
    "💻", "🖥️", "⌨️", "🖱️", "💾", "💿", "🖨️", "📱",
    "🤖", "🐛", "⚙️", "🔧", "🛠️", "🔒", "🔑", "🛡️",
    // Media and leisure
    "🎵", "🎧", "🎤", "🎬", "📷", "🎥", "🖼️", "🎨",
    "🎮", "🕹️", "🎲", "🧩", "⚽", "🏀", "🏆", "🎯",
    "🎁", "🎂", "🎉", "🎄", "✈️", "🚗", "🚲", "🏖️",
    // Food
    "🍎", "🍓", "🍕", "🍔", "🍜", "🍰", "☕", "🍵",
    // Animals and nature
    "🐱", "🐶", "🐼", "🦊", "🐰", "🐻", "🐧", "🦄",
    "🌱", "🌸", "🌻", "🌲", "🌞", "🌙", "🌈", "🔥",
    // Faces and people
    "😀", "😎", "🥰", "🤔", "👨‍👩‍👧", "👶", "👍", "👋",
    // Signs
    "❤️", "💙", "💚", "⭐", "✨", "⚡", "✅", "❌",
    "⚠️", "❓", "🚀", "🔔", "🏷️", "🔖", "♻️", "🗑️",
];

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::folder_icons::emoji::Emoji;
    use oriel_render::emoji_bitmap;
    use std::collections::HashSet;

    #[test]
    fn every_offered_emoji_is_different_and_can_be_shown() {
        let different: HashSet<_> = EMOJI.iter().collect();
        assert_eq!(different.len(), EMOJI.len());
        for text in EMOJI {
            assert!(Emoji::parse(text).is_some(), "{text}");
            assert!(emoji_bitmap(text, 24).is_ok(), "{text}");
        }
    }
}
