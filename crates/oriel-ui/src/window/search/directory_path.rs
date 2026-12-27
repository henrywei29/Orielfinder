//! Where a folder of the results is, and how the page writes that.

use super::scope::SearchScope;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Folder,
    Archive,
    Computer,
}

pub(super) struct DirectoryPath {
    /// Empty only above the drives.
    absolute: PathBuf,
    /// Starts below the searched folder. Unused in the whole computer: an index has hundreds of
    /// thousands of folders, and the page shows `absolute` there.
    relative: String,
    kind: Kind,
}

impl DirectoryPath {
    /// The top of the scope.
    pub(super) fn top_of(scope: &SearchScope) -> Self {
        let kind = match scope {
            SearchScope::Computer => Kind::Computer,
            SearchScope::Folder(root) if oriel_core::location::archive_location(root).is_some() => {
                Kind::Archive
            }
            SearchScope::Folder(_) => Kind::Folder,
        };
        Self {
            absolute: scope.folder().map(PathBuf::from).unwrap_or_default(),
            relative: String::new(),
            kind,
        }
    }

    pub(super) fn child(&self, name: &str) -> Self {
        let relative = match self.kind {
            Kind::Computer => String::new(),
            _ if self.relative.is_empty() => name.to_owned(),
            Kind::Archive => format!("{}/{name}", self.relative),
            Kind::Folder => format!("{}\\{name}", self.relative),
        };
        Self {
            absolute: self.absolute_child(name),
            relative,
            kind: self.kind,
        }
    }

    pub(super) fn absolute_child(&self, name: &str) -> PathBuf {
        match self.kind {
            Kind::Archive => {
                let mut path = self.absolute.as_os_str().to_owned();
                path.push("/");
                path.push(name);
                path.into()
            }
            // Below the bare "C:", "Users" would become "C:Users", which is somewhere else.
            Kind::Computer if self.absolute.as_os_str().is_empty() => format!("{name}\\").into(),
            Kind::Computer | Kind::Folder => self.absolute.join(name),
        }
    }

    pub(super) fn absolute(&self) -> &PathBuf {
        &self.absolute
    }

    /// The text in the location column of an item in this folder.
    pub(super) fn location(&self) -> String {
        match self.kind {
            Kind::Computer => self.absolute.to_string_lossy().into_owned(),
            Kind::Archive | Kind::Folder => self.relative.clone(),
        }
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.relative.capacity() + self.absolute.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn top_of_folder(root: &str) -> DirectoryPath {
        DirectoryPath::top_of(&SearchScope::Folder(root.into()))
    }

    #[test]
    fn folders_show_a_relative_location_and_archives_keep_their_slashes() {
        let sub = top_of_folder(r"D:\work").child("a").child("b");
        assert_eq!(sub.location(), r"a\b");
        assert_eq!(sub.absolute_child("item"), Path::new(r"D:\work\a\b\item"));

        let sub = top_of_folder(r"archive://D:\outer.zip\real.zip")
            .child("docs")
            .child("sub");
        assert_eq!(sub.location(), "docs/sub");
        assert_eq!(
            sub.absolute_child("item").to_str(),
            Some(r"archive://D:\outer.zip\real.zip/docs/sub/item")
        );
    }

    #[test]
    fn the_whole_computer_shows_full_paths_from_the_drive_on() {
        let drive = DirectoryPath::top_of(&SearchScope::Computer).child("C:");
        assert_eq!(drive.location(), r"C:\");
        assert_eq!(drive.absolute_child("Users").to_str(), Some(r"C:\Users"));
        let users = drive.child("Users");
        assert_eq!(users.location(), r"C:\Users");
        assert_eq!(
            users.absolute_child("a.txt").to_str(),
            Some(r"C:\Users\a.txt")
        );
    }
}
