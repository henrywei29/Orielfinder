//! What screen readers call the icons OrielFolder offers.
use super::{Key, Strings};
use oriel_core::folder_icons::presets::Preset;

impl Strings {
    pub fn icon_name(&self, preset: &Preset) -> &'static str {
        name_key(preset.id).map_or(preset.id, |key| self.t(key))
    }
}

fn name_key(id: &str) -> Option<Key> {
    Some(match id {
        "folder" => Key::IconName_Folder,
        "folder-open" => Key::IconName_FolderOpen,
        "archive" => Key::IconName_Archive,
        "inbox" => Key::IconName_Inbox,
        "home" => Key::IconName_Home,
        "building" => Key::IconName_Building,
        "store" => Key::IconName_Store,
        "bank" => Key::IconName_Bank,
        "briefcase" => Key::IconName_Briefcase,
        "document" => Key::IconName_Document,
        "chart" => Key::IconName_Chart,
        "calendar" => Key::IconName_Calendar,
        "mail" => Key::IconName_Mail,
        "money" => Key::IconName_Money,
        "shopping-cart" => Key::IconName_ShoppingCart,
        "printer" => Key::IconName_Printer,
        "book" => Key::IconName_Book,
        "graduation-cap" => Key::IconName_GraduationCap,
        "pencil" => Key::IconName_Pencil,
        "flask" => Key::IconName_Flask,
        "microscope" => Key::IconName_Microscope,
        "lightbulb" => Key::IconName_Lightbulb,
        "calculator" => Key::IconName_Calculator,
        "draft" => Key::IconName_Draft,
        "code" => Key::IconName_Code,
        "terminal" => Key::IconName_Terminal,
        "bug" => Key::IconName_Bug,
        "database" => Key::IconName_Database,
        "server" => Key::IconName_Server,
        "git-branch" => Key::IconName_GitBranch,
        "robot" => Key::IconName_Robot,
        "cpu" => Key::IconName_Cpu,
        "music" => Key::IconName_Music,
        "image" => Key::IconName_Image,
        "camera" => Key::IconName_Camera,
        "film" => Key::IconName_Film,
        "movie" => Key::IconName_Movie,
        "microphone" => Key::IconName_Microphone,
        "headphones" => Key::IconName_Headphones,
        "palette" => Key::IconName_Palette,
        "gamepad" => Key::IconName_Gamepad,
        "football" => Key::IconName_Football,
        "trophy" => Key::IconName_Trophy,
        "gift" => Key::IconName_Gift,
        "cake" => Key::IconName_Cake,
        "cup" => Key::IconName_Cup,
        "plane" => Key::IconName_Plane,
        "map" => Key::IconName_Map,
        "heart" => Key::IconName_Heart,
        "star" => Key::IconName_Star,
        "user" => Key::IconName_User,
        "group" => Key::IconName_Group,
        "car" => Key::IconName_Car,
        "restaurant" => Key::IconName_Restaurant,
        "t-shirt" => Key::IconName_TShirt,
        "plant" => Key::IconName_Plant,
        "download" => Key::IconName_Download,
        "upload" => Key::IconName_Upload,
        "cloud" => Key::IconName_Cloud,
        "lock" => Key::IconName_Lock,
        "key" => Key::IconName_Key,
        "shield" => Key::IconName_Shield,
        "settings" => Key::IconName_Settings,
        "tools" => Key::IconName_Tools,
        "flag" => Key::IconName_Flag,
        "bookmark" => Key::IconName_Bookmark,
        "pushpin" => Key::IconName_Pushpin,
        "time" => Key::IconName_Time,
        "sun" => Key::IconName_Sun,
        "moon" => Key::IconName_Moon,
        "fire" => Key::IconName_Fire,
        "earth" => Key::IconName_Earth,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::folder_icons::presets::PRESETS;
    use std::collections::HashSet;

    #[test]
    fn every_offered_icon_has_a_name_of_its_own() {
        let strings = super::super::for_language(oriel_core::language::Lang::En);
        let names: HashSet<_> = PRESETS
            .iter()
            .map(|preset| strings.t(name_key(preset.id).unwrap()))
            .collect();
        assert_eq!(names.len(), PRESETS.len());
    }
}
