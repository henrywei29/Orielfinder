//! The link Windows writes when a program opens a file with its default handler.
//! It carries the full path long before Explorer can report a large archive.
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub struct RecentOpens(PathBuf);

impl RecentOpens {
    /// None while the user has recent items turned off.
    pub fn open() -> Option<Self> {
        crate::home::recent_directory().map(Self)
    }

    /// The newest target written since `since` that `pick` accepts. Windows leaves the
    /// latest link alone when the same file is opened again, so that one also counts
    /// once the window `title` names it. Reads the stored path only and never
    /// resolves, repairs or follows a link. Call on a background thread.
    pub fn newest<T>(
        &self,
        since: SystemTime,
        title: &str,
        pick: impl Fn(&Path) -> Option<T>,
    ) -> Option<T> {
        let mut links: Vec<_> = std::fs::read_dir(&self.0)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let meta = entry.metadata().ok()?;
                let time = meta.modified().ok()?;
                (meta.is_file()
                    && !meta.is_symlink()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")))
                .then_some((time, path))
            })
            .collect();
        links.sort_unstable_by(|a, b| b.cmp(a));
        // Windows may still be writing the newest one. The caller polls again.
        links
            .into_iter()
            .take(4)
            .enumerate()
            .filter(|(i, (time, link))| *time >= since || (*i == 0 && titled(title, link)))
            .find_map(|(_, (_, link))| pick(&crate::fileops::shortcut_target(&link).ok()?))
    }
}

// "name.zip - File Explorer". Never accept the bare name: that is just as likely
// the folder the archive was extracted to.
fn titled(title: &str, link: &Path) -> bool {
    link.file_stem()
        .and_then(OsStr::to_str)
        .and_then(|name| title.strip_prefix(name))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(" - "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn bug068_only_a_fresh_accepted_link_reveals_the_opened_file() {
        let guard = oriel_core::test_root::TestDir::new("shell", "recent-opens");
        let dir = guard.path();
        let recent = RecentOpens(dir.to_path_buf());
        let now = SystemTime::now();
        let since = now - Duration::from_secs(1);
        let add = |name: &str, age: u64| {
            let target = dir.join(name);
            fs::write(&target, []).unwrap();
            let link = dir.join(format!("{name}.lnk"));
            crate::fileops::create_shortcut(&target, &link, dir).unwrap();
            let file = fs::File::options().write(true).open(link).unwrap();
            file.set_modified(now - Duration::from_millis(age)).unwrap();
            target
        };
        let zip = |path: &Path| {
            path.extension()
                .is_some_and(|ext| ext == "zip")
                .then(|| path.to_path_buf())
        };
        let newest = |title: &str| recent.newest(since, title, zip);
        assert_eq!(newest(""), None);
        let old = add("旧 的.zip", 5000);
        assert_eq!(newest(""), None, "opened earlier");
        assert_eq!(newest("主文件夹 - 文件资源管理器"), None);
        assert_eq!(newest("旧 的.zip2 - 文件资源管理器"), None);
        assert_eq!(newest("旧 的 - File Explorer"), None, "extracted folder");
        for title in ["旧 的.zip - 文件资源管理器", "旧 的.zip"] {
            assert_eq!(newest(title).as_ref(), Some(&old), "{title}");
        }
        let opened = add("下载, 新 (1).zip", 300);
        add("note.txt", 100);
        fs::write(dir.join("half.lnk"), b"L").unwrap();
        fs::write(dir.join("plain.zip"), []).unwrap();
        assert_eq!(newest("").as_ref(), Some(&opened));
        assert_eq!(newest("旧 的.zip"), Some(opened), "not the latest any more");
        let newer = add("b.zip", 200);
        assert_eq!(newest(""), Some(newer));
    }
}
