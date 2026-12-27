//! Finds the file that Windows starts for the name of a program.

use crate::registry::read_text;
use std::{
    env, fs,
    path::{Path, PathBuf},
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

const APP_PATHS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";

/// If the user has deleted the variable.
const USUAL_EXTENSIONS: &str = ".COM;.EXE;.BAT;.CMD";

/// `name` is a name like "notepad" or "code.cmd", or the full path of a file or a folder.
///
/// Reads the disk and the registry. If the path is on a server that is gone, this takes
/// many seconds, so it needs a thread of its own.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let extensions = extensions();
    if name.contains(['\\', '/']) {
        // Nobody knows from which folder the user would count a relative path.
        let path = Path::new(name);
        let is_there = |path: &PathBuf| fs::symlink_metadata(path).is_ok();
        return path
            .is_absolute()
            .then(|| with_extensions(path, &extensions).find(is_there))?;
    }
    find_by_name(name, &folders(), &extensions).or_else(|| registered(name))
}

/// The folders where Windows looks, in the same order.
fn folders() -> Vec<PathBuf> {
    let windows = env::var_os("SystemRoot").map(PathBuf::from);
    let system = windows.as_ref().map(|folder| folder.join("System32"));
    let path = env::var_os("PATH").unwrap_or_default();
    let all = system
        .into_iter()
        .chain(windows)
        .chain(env::split_paths(&path));
    all.filter(|folder| folder.is_absolute()).collect()
}

/// What Windows adds to a name without an extension.
fn extensions() -> Vec<String> {
    let all = env::var("PATHEXT").unwrap_or_else(|_| USUAL_EXTENSIONS.to_owned());
    let all = all.split(';').map(str::trim);
    all.filter(|extension| extension.starts_with('.'))
        .map(str::to_lowercase)
        .collect()
}

fn find_by_name(name: &str, folders: &[PathBuf], extensions: &[String]) -> Option<PathBuf> {
    // "D:tool.exe" is a file in the current folder of a drive, wherever that is.
    if name.contains(':') {
        return None;
    }
    let has_extension = Path::new(name).extension().is_some();
    let without_own_name = usize::from(!has_extension);
    folders.iter().find_map(|folder| {
        let path = folder.join(name);
        let mut files = with_extensions(&path, extensions).skip(without_own_name);
        files.find(|path| is_file(path))
    })
}

/// The path itself and then the path with each extension.
fn with_extensions<'a>(
    path: &'a Path,
    extensions: &'a [String],
) -> impl Iterator<Item = PathBuf> + 'a {
    let longer = extensions.iter().map(move |extension| {
        let mut path = path.as_os_str().to_owned();
        path.push(extension);
        PathBuf::from(path)
    });
    std::iter::once(path.to_owned()).chain(longer)
}

/// Programs from the Store are links that cannot be followed, so the link has to do.
fn is_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_dir())
}

/// Many programs are in no folder where Windows looks but have told it where they are.
fn registered(name: &str) -> Option<PathBuf> {
    let extension = if Path::new(name).extension().is_none() {
        ".exe"
    } else {
        ""
    };
    let key = format!(r"{APP_PATHS}\{name}{extension}");
    let mut paths = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|root| read_text(root, &key, None))
        .map(|path| PathBuf::from(path.trim_matches('"')));
    paths.find(|path| path.is_absolute() && is_file(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::TestDir;

    #[test]
    fn a_name_is_looked_for_in_one_folder_after_the_other() {
        let dir = TestDir::new("imp019-find-program", "names");
        let [first, second] = ["first", "second"].map(|name| dir.path().join(name));
        for file in [
            "first/both.cmd",
            "second/both.exe",
            "second/tool.exe",
            "second/tool.bat",
        ] {
            let file = dir.path().join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
        }
        fs::write(first.join("plain"), "").unwrap();
        fs::create_dir(first.join("folder.exe")).unwrap();

        let folders = [first.clone(), second.clone()];
        let extensions = [".exe", ".bat", ".cmd"].map(String::from);
        let find = |name| find_by_name(name, &folders, &extensions);
        assert_eq!(find("both"), Some(first.join("both.cmd")));
        assert_eq!(find("both.exe"), Some(second.join("both.exe")));
        assert_eq!(find("tool"), Some(second.join("tool.exe")));
        assert_eq!(find("tool.bat"), Some(second.join("tool.bat")));
        // None of these is a program.
        for name in [
            "plain",
            "folder",
            "folder.exe",
            "nothing",
            "",
            "..",
            "D:tool.exe",
        ] {
            assert_eq!(find(name), None, "{name:?}");
        }
    }

    #[test]
    fn the_current_folder_does_not_count() {
        let current = env::current_dir().unwrap();
        let drive = &current.to_str().unwrap()[..2];
        let name = format!("{drive}Cargo.toml");
        assert!(Path::new(&name).is_file());
        let folders = [PathBuf::from(r"C:\Windows")];
        assert_eq!(find_by_name(&name, &folders, &[]), None);
        assert_eq!(find_program("Cargo.toml"), None);
    }

    #[test]
    fn a_path_can_lead_to_a_file_or_to_a_folder() {
        let dir = TestDir::new("imp019-find-program", "paths");
        let tool = dir.path().join("my tool.exe");
        fs::write(&tool, "").unwrap();
        let find = |path: &Path| find_program(path.to_str().unwrap());
        assert_eq!(find(&tool), Some(tool.clone()));
        assert_eq!(find(&dir.path().join("my tool")), Some(tool));
        assert_eq!(find(dir.path()), Some(dir.path().to_owned()));
        assert_eq!(find(&dir.path().join("nothing.exe")), None);
        for relative in [r"System32\cmd.exe", r".\cmd.exe"] {
            assert_eq!(find_program(relative), None, "{relative}");
        }
    }

    #[test]
    fn a_path_without_a_drive_does_not_count() {
        // On the drive of the current folder this would lead to a file.
        let path = env::current_dir().unwrap().join("Cargo.toml");
        let without_drive = &path.to_str().unwrap()[2..];
        assert!(Path::new(without_drive).is_file());
        assert_eq!(find_program(without_drive), None);
    }

    #[test]
    fn the_programs_of_windows_are_found() {
        for (name, file) in [
            ("cmd", r"System32\cmd.exe"),
            ("CMD.EXE", r"System32\cmd.exe"),
            (
                "powershell",
                r"System32\WindowsPowerShell\v1.0\powershell.exe",
            ),
            ("shutdown.exe", r"System32\shutdown.exe"),
        ] {
            let found = find_program(name).unwrap();
            let found = found.to_string_lossy().to_lowercase();
            assert!(found.ends_with(&file.to_lowercase()), "{found}");
        }
        assert_eq!(find_program("no-such-program-anywhere"), None);
    }
}
