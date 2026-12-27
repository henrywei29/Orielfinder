//! One index per outermost folder on a server. Only the thread of an index asks its server
//! for anything: the server may be gone, and then an answer can take a minute.

use super::{Indexes, INDEXES};
use oriel_fs::index::{IndexConfig, IndexUpdates};
use oriel_shell::update::verify::Sha256;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{mpsc, LazyLock},
    thread,
};

#[derive(PartialEq)]
pub(super) struct Options {
    /// Where the files of the indexes are.
    pub directory: PathBuf,
    pub enabled: bool,
    pub folders: Vec<PathBuf>,
    pub excluded: Vec<PathBuf>,
}

/// What the folders with a drive letter are on their servers, or `None` if Windows could not tell.
/// Those that are not in here are still being asked for.
type RealFolders = HashMap<PathBuf, Option<PathBuf>>;

enum Request {
    Configure(Options),
    FoundRealFolder {
        /// Of the configuration that has asked.
        generation: u64,
        folder: PathBuf,
        real: Option<PathBuf>,
    },
}

pub(super) fn configure(options: Options) {
    static QUEUE: LazyLock<mpsc::Sender<Request>> = LazyLock::new(|| {
        let (send, receive) = mpsc::channel();
        let answers = send.clone();
        let _ = thread::Builder::new()
            .name("oriel-index-shares".into())
            .spawn(move || run(receive, answers));
        send
    });
    let _ = QUEUE.send(Request::Configure(options));
}

fn run(receive: mpsc::Receiver<Request>, answers: mpsc::Sender<Request>) {
    let mut running = Running::default();
    let mut generation = 0;
    let mut real_folders = RealFolders::new();
    let mut current = None;
    for request in receive {
        match request {
            Request::Configure(options) => {
                if current.as_ref() == Some(&options) {
                    continue;
                }
                generation += 1;
                real_folders.retain(|folder, _| options.folders.contains(folder));
                if options.enabled {
                    find_real_folders(&options.folders, generation, &answers);
                }
                current = Some(options);
            }
            Request::FoundRealFolder {
                generation: asked_by,
                folder,
                real,
            } => {
                if asked_by != generation {
                    continue;
                }
                remember_mapping(&mut real_folders, folder, real);
            }
        }
        if let Some(options) = &current {
            // Without names for the files nothing can be started or deleted.
            let _ = running.update(&INDEXES, options, &real_folders);
        }
    }
}

/// Keep a known mapping when the server cannot be reached, but accept a new destination.
fn remember_mapping(known: &mut RealFolders, folder: PathBuf, real: Option<PathBuf>) {
    if real.is_some() || !known.contains_key(&folder) {
        known.insert(folder, real);
    }
}

/// On threads of their own, because Windows may ask the server.
fn find_real_folders(folders: &[PathBuf], generation: u64, answers: &mpsc::Sender<Request>) {
    for folder in folders.iter().filter(|folder| has_letter(folder)).cloned() {
        let answers = answers.clone();
        let _ = thread::Builder::new()
            .name("oriel-index-mapping".into())
            .spawn(move || {
                let real = oriel_fs::network::mapped_folder(&folder);
                let _ = answers.send(Request::FoundRealFolder {
                    generation,
                    folder,
                    real,
                });
            });
    }
}

fn has_letter(folder: &Path) -> bool {
    oriel_fs::is_local_drive_path(folder)
}

/// A parent already indexes everything below it. For the same place prefer the letter,
/// because it is what people see everywhere else.
fn outermost_folders(folders: &[PathBuf], real_folders: &RealFolders) -> Vec<PathBuf> {
    let (mut chosen, shares): (Vec<_>, Vec<_>) =
        folders.iter().partition(|folder| has_letter(folder));
    if folders.len() > 1 {
        // Until its real folder is known, it could be the same as another one.
        chosen.retain(|folder| real_folders.contains_key(*folder));
    }
    chosen.extend(shares);

    let mut roots: Vec<(PathBuf, &PathBuf)> = Vec::new();
    for folder in chosen {
        let real = real_folders.get(folder).and_then(Option::as_ref);
        let location = normalized(real.unwrap_or(folder));
        if roots.iter().any(|(root, _)| location.starts_with(root)) {
            continue;
        }
        // The user may have selected the children first.
        roots.retain(|(root, _)| !root.starts_with(&location));
        roots.push((location, folder));
    }
    roots
        .into_iter()
        .map(|(_, folder)| folder.clone())
        .collect()
}

fn normalized(folder: &Path) -> PathBuf {
    let text = folder.to_string_lossy().replace('/', "\\").to_lowercase();
    // The components leave out a separator at the end.
    Path::new(&text).components().collect()
}

/// Whoever sees the file does not learn which server the user has.
fn file_name(folder: &Path) -> io::Result<String> {
    let digest = Sha256::hash_bytes_hex(normalized(folder).to_string_lossy().as_bytes())?;
    Ok(format!("net-{}.bin", &digest[..16]))
}

pub(super) fn is_network_file(path: &Path) -> bool {
    let stem = path.file_stem().and_then(|stem| stem.to_str());
    let extension = path.extension().and_then(|extension| extension.to_str());
    let is_ours = stem
        .and_then(|stem| stem.strip_prefix("net-"))
        .is_some_and(|code| code.len() == 16 && code.bytes().all(|b| b.is_ascii_hexdigit()));
    is_ours && matches!(extension, Some("bin" | "tmp"))
}

/// The indexes that are switched on.
#[derive(Default)]
struct Running {
    /// By the names of their files.
    folders: HashMap<String, PathBuf>,
    excluded: Vec<PathBuf>,
}

impl Running {
    fn update(
        &mut self,
        indexes: &Indexes,
        options: &Options,
        real_folders: &RealFolders,
    ) -> io::Result<()> {
        let mut wanted = HashMap::new();
        for folder in outermost_folders(&options.folders, real_folders) {
            wanted.insert(file_name(&folder)?, folder);
        }
        // A selected folder may need its saved names again if its parent is removed
        // or a drive letter can no longer be resolved.
        let kept_files = options
            .folders
            .iter()
            .map(|folder| file_name(folder))
            .collect::<io::Result<_>>()?;

        self.stop_others(indexes, options, &wanted);
        delete_files_except(&options.directory, &kept_files);
        if options.enabled {
            self.start_missing(indexes, options, wanted);
        }
        Ok(())
    }

    fn stop_others(
        &mut self,
        indexes: &Indexes,
        options: &Options,
        wanted: &HashMap<String, PathBuf>,
    ) {
        let can_stay = options.enabled && self.excluded == options.excluded;
        self.folders.retain(|name, folder| {
            let stays = can_stay && wanted.get(name) == Some(folder);
            if !stays {
                indexes.remove(name);
                // It waits for the disk of this computer at most, not for the server. After that
                // nobody writes the file any more.
                indexes.slot_named(name).finish_stop();
            }
            stays
        });
        self.excluded.clone_from(&options.excluded);
    }

    fn start_missing(
        &mut self,
        indexes: &Indexes,
        options: &Options,
        wanted: HashMap<String, PathBuf>,
    ) {
        for (name, folder) in wanted {
            if self.folders.contains_key(&name) {
                continue;
            }
            let config = IndexConfig {
                file: options.directory.join(&name),
                roots: Some(vec![folder.clone()]),
                excluded: options.excluded.clone(),
                updates: IndexUpdates::Network,
                ..Default::default()
            };
            indexes.add(&name, config);
            self.folders.insert(name, folder);
        }
    }
}

/// Only files of this kind. The directory also has those of the external drives.
fn delete_files_except(directory: &Path, kept: &HashSet<String>) {
    let Ok(files) = fs::read_dir(directory) else {
        return;
    };
    for file in files.flatten() {
        let path = file.path();
        // A file that was not completely written goes with the one it was for.
        let index_file = path.with_extension("bin");
        let name = index_file.file_name().and_then(|name| name.to_str());
        let is_kept = name.is_none_or(|name| kept.contains(name));
        let is_file = file.file_type().is_ok_and(|kind| kind.is_file());
        if is_file && is_network_file(&path) && !is_kept {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests;
