//! Windows Quick Access. All native objects and shell verbs stay on the worker STA.
use crate::home::filter_pinned;
use oriel_core::favorites::{path_key, QuickFolder};
use std::{
    ffi::CStr,
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

#[path = "quick_access_native.rs"]
pub(crate) mod native;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownFolder {
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
}
impl KnownFolder {
    pub fn color(self) -> u32 {
        match self {
            Self::Desktop | Self::Documents => 0x6FA8DC,
            Self::Downloads => 0xFFA066,
            Self::Pictures => 0x93C47D,
            Self::Music => 0xB07CD8,
            Self::Videos => 0xE06666,
        }
    }
}

pub(crate) fn default_folders() -> Vec<QuickFolder> {
    select_defaults(native::known_paths())
}

pub fn favorite_color(kind: Option<KnownFolder>) -> u32 {
    kind.map_or(0xffc857, KnownFolder::color)
}

fn select_defaults(paths: Vec<(KnownFolder, PathBuf)>) -> Vec<QuickFolder> {
    paths
        .into_iter()
        .filter(|(kind, p)| !matches!(kind, KnownFolder::Music | KnownFolder::Videos) && p.is_dir())
        .map(|(_, path)| QuickFolder {
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into(),
            path,
        })
        .collect()
}

pub trait QuickAccessBackend {
    fn custom_icon(&mut self, _path: &Path) -> Option<crate::IconBitmap> {
        None
    }
    fn pinned(&mut self) -> Result<Vec<QuickFolder>, String>;
    fn defaults(&self) -> Vec<QuickFolder>;
    fn known(&self) -> Vec<(KnownFolder, PathBuf)>;
    fn verb(&mut self, path: &Path, pin: bool, verb: &CStr) -> Result<(), String>;
}
struct Shell {
    init: Result<(), String>,
    native: Option<crate::native::Native>,
}
impl QuickAccessBackend for Shell {
    fn custom_icon(&mut self, path: &Path) -> Option<crate::IconBitmap> {
        native::custom_icon(self.native.as_mut()?, path)
    }
    fn pinned(&mut self) -> Result<Vec<QuickFolder>, String> {
        self.init.clone()?;
        native::folders()
            .map(filter_pinned)
            .map_err(|e| e.to_string())
    }
    fn defaults(&self) -> Vec<QuickFolder> {
        default_folders()
    }
    fn known(&self) -> Vec<(KnownFolder, PathBuf)> {
        native::known_paths()
    }
    fn verb(&mut self, path: &Path, pin: bool, verb: &CStr) -> Result<(), String> {
        self.init.clone()?;
        native::invoke(path, pin, verb).map_err(|e| e.to_string())
    }
}

pub fn change(
    backend: &mut dyn QuickAccessBackend,
    path: &Path,
    pin: bool,
) -> Result<Vec<QuickFolder>, String> {
    let key = path_key(path);
    if pin {
        let items = backend.pinned()?;
        if items.iter().any(|f| path_key(&f.path) == key) {
            return Ok(items);
        }
    }
    let verbs: &[&CStr] = if pin {
        &[c"pintohome", c"pintoquickaccess"]
    } else {
        &[c"unpinfromhome", c"removefromhome", c"unpinfromquickaccess"]
    };
    let mut error = None;
    for verb in verbs {
        match backend.verb(path, pin, verb) {
            Ok(()) => {
                let mut items = backend.pinned()?;
                if items.is_empty() {
                    items = backend.defaults();
                }
                if !pin {
                    items.retain(|f| path_key(&f.path) != key);
                }
                return Ok(items);
            }
            Err(e) => error = Some(e),
        }
    }
    Err(error.unwrap_or_default())
}

type Task = Box<dyn FnOnce(&mut dyn QuickAccessBackend) + Send>;
pub struct Worker {
    tx: mpsc::Sender<Task>,
    stopped: Arc<AtomicBool>,
}
impl Worker {
    /// Start only after the first main-window frame. Dropping signals shutdown and never joins.
    pub fn start() -> io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Task>();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        std::thread::Builder::new()
            .name("oriel-quick-access".into())
            .spawn(move || {
                let apartment = crate::native::Apartment::initialize();
                let mut shell = Shell {
                    init: apartment.as_ref().map(|_| ()).map_err(ToString::to_string),
                    native: apartment
                        .as_ref()
                        .ok()
                        .and_then(|_| crate::native::Native::new().ok()),
                };
                while !stop.load(Ordering::Acquire) {
                    crate::background::pump();
                    match rx.recv_timeout(Duration::from_millis(15)) {
                        Ok(task) if !stop.load(Ordering::Acquire) => task(&mut shell),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        _ => break,
                    }
                }
            })?;
        Ok(Self { tx, stopped })
    }
    pub fn submit(
        &self,
        task: impl FnOnce(&mut dyn QuickAccessBackend) + Send + 'static,
    ) -> Result<(), String> {
        self.tx
            .send(Box::new(task))
            .map_err(|_| "Quick Access worker stopped".into())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake {
        calls: Vec<String>,
        rows: Vec<QuickFolder>,
        supported: &'static CStr,
    }
    impl QuickAccessBackend for Fake {
        fn pinned(&mut self) -> Result<Vec<QuickFolder>, String> {
            Ok(self.rows.clone())
        }
        fn defaults(&self) -> Vec<QuickFolder> {
            vec![]
        }
        fn known(&self) -> Vec<(KnownFolder, PathBuf)> {
            vec![]
        }
        fn verb(&mut self, _: &Path, _: bool, v: &CStr) -> Result<(), String> {
            self.calls.push(v.to_string_lossy().into());
            if v == self.supported {
                Ok(())
            } else {
                Err("unsupported".into())
            }
        }
    }
    #[test]
    fn skip_present_pin_and_remove_lagging_entry_after_last_unpin_verb() {
        let mut backend = Fake {
            calls: vec![],
            supported: c"unpinfromquickaccess",
            rows: vec![QuickFolder {
                path: r"D:\Example".into(),
                name: "Example".into(),
            }],
        };
        let path = Path::new(r"d:\example\");
        assert_eq!(change(&mut backend, path, true).unwrap(), backend.rows);
        assert!(backend.calls.is_empty());
        assert!(change(&mut backend, path, false).unwrap().is_empty());
        assert_eq!(
            backend.calls,
            ["unpinfromhome", "removefromhome", "unpinfromquickaccess"]
        );
        backend.calls.clear();
        backend.supported = c"removefromhome";
        assert!(change(&mut backend, path, false).unwrap().is_empty());
        assert_eq!(backend.calls, ["unpinfromhome", "removefromhome"]);
    }

    #[test]
    fn pin_retries_alternate_verb() {
        let mut backend = Fake {
            calls: vec![],
            rows: vec![],
            supported: c"pintoquickaccess",
        };
        change(&mut backend, Path::new(r"D:\New"), true).unwrap();
        assert_eq!(backend.calls, ["pintohome", "pintoquickaccess"]);
    }

    #[test]
    fn filter_pinned_supports_absent_and_explicit_properties() {
        let rows = |flags: Vec<Option<bool>>| {
            flags
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    let name = i.to_string();
                    (
                        QuickFolder {
                            path: PathBuf::from(&name),
                            name,
                        },
                        p,
                    )
                })
                .collect()
        };
        let absent = filter_pinned(rows(vec![None; 30]));
        assert_eq!(absent.len(), 24);
        assert_eq!(absent[23].name, "23");
        let explicit = filter_pinned(rows(vec![None, Some(false), Some(true)]));
        assert_eq!(explicit.len(), 1);
        assert_eq!(explicit[0].name, "2");
        assert!(filter_pinned(rows(vec![None, Some(false)])).is_empty());
    }

    #[test]
    fn defaults_select_existing_first_four_known_folder_kinds() {
        use KnownFolder::*;
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let paths = [
            (Desktop, root.clone()),
            (Downloads, root.join("src")),
            (Documents, root.join("tests")),
            (Pictures, root.join("src/home")),
            (Desktop, root.join("Cargo.toml")),
            (Music, root.clone()),
            (Videos, root.clone()),
        ];
        let selected = select_defaults(paths.to_vec());
        assert_eq!(
            selected.iter().map(|f| &f.path).collect::<Vec<_>>(),
            paths[..4].iter().map(|(_, path)| path).collect::<Vec<_>>()
        );
        assert_eq!(selected[1].name, "src");
    }

    #[test]
    fn known_and_generic_folder_colors() {
        use KnownFolder::*;
        for (kind, color) in [
            (Some(Desktop), 0x6fa8dc),
            (Some(Documents), 0x6fa8dc),
            (Some(Downloads), 0xffa066),
            (Some(Pictures), 0x93c47d),
            (Some(Music), 0xb07cd8),
            (Some(Videos), 0xe06666),
            (None, 0xffc857),
        ] {
            assert_eq!(favorite_color(kind), color);
        }
    }
}
