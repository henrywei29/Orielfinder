//! Check Shell associations on a thumbnail STA, without loading the handler.
use super::{logic, ThumbRequest};
use std::sync::OnceLock;
use windows::{
    core::{Interface, Result, GUID, HSTRING, PWSTR},
    Win32::{
        Foundation::ERROR_NO_ASSOCIATION,
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::Shell::{
            CLSID_QueryAssociations, IExtractImage, IQueryAssociations, IThumbnailProvider,
            ASSOCF_NONE, ASSOCSTR_SHELLEXTENSION,
        },
    },
};

fn lookup(ext: &str) -> Result<()> {
    let name = HSTRING::from(format!(".{ext}"));
    // SAFETY: the calling STA owns the association object and the terminated name.
    let associations: IQueryAssociations =
        unsafe { CoCreateInstance(&CLSID_QueryAssociations, None, CLSCTX_INPROC_SERVER)? };
    // SAFETY: the name is live, no registry handle or window is supplied.
    unsafe { associations.Init(ASSOCF_NONE, &name, None, None)? };
    check_handlers(|iid| {
        let mut clsid = [0u16; 40];
        let mut length = clsid.len() as u32;
        let key = HSTRING::from(format!("{{{iid:?}}}"));
        // SAFETY: key is terminated. The output holds length UTF-16 units.
        unsafe {
            associations.GetString(
                ASSOCF_NONE,
                ASSOCSTR_SHELLEXTENSION,
                &key,
                PWSTR(clsid.as_mut_ptr()),
                &mut length,
            )
        }
    })
}

fn check_handlers(mut query: impl FnMut(GUID) -> Result<()>) -> Result<()> {
    // Some applications still register only IExtractImage.
    match query(IThumbnailProvider::IID) {
        Err(e) if e.code() == ERROR_NO_ASSOCIATION.to_hresult() => query(IExtractImage::IID),
        result => result,
    }
}

type Cache = [OnceLock<bool>; logic::WORKER_TYPES.len()];
const fn empty_cache() -> Cache {
    [const { OnceLock::new() }; logic::WORKER_TYPES.len()]
}

pub(super) fn missing(request: &ThumbRequest) -> bool {
    // One slot per worker type, shared across windows until the next process start.
    static CACHE: Cache = empty_cache();
    missing_with(request, &CACHE, lookup)
}

fn missing_with(
    request: &ThumbRequest,
    cache: &Cache,
    lookup: impl FnOnce(&str) -> Result<()>,
) -> bool {
    if request.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 || logic::cloud(request.attributes) {
        return false;
    }
    let Some(ext) = request.path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    // PSD has its own embedded preview. Images and shortcuts aren't worker types.
    if ext.eq_ignore_ascii_case("psd") {
        return false;
    }
    let Some(index) = logic::WORKER_TYPES
        .iter()
        .position(|name| name.eq_ignore_ascii_case(ext))
    else {
        return false;
    };
    *cache[index].get_or_init(|| {
        // Access errors and other inconclusive answers must not hide a working handler.
        lookup(logic::WORKER_TYPES[index])
            .is_err_and(|e| e.code() == ERROR_NO_ASSOCIATION.to_hresult())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumbs::{
        ThumbConfig, ThumbOutcome, ThumbPriority, ThumbResult, ThumbSize, ThumbnailService,
    };
    use std::sync::{mpsc, Arc};
    use std::time::Duration;
    use windows::{core::Error, Win32::Foundation::E_ACCESSDENIED};

    fn request(ext: &str, attributes: u32) -> ThumbRequest {
        ThumbRequest {
            key: 7,
            path: format!("fixture.{ext}").into(),
            file_size: 1,
            modified: 0,
            attributes,
            priority: ThumbPriority::Visible,
        }
    }

    fn absent() -> Result<()> {
        Err(Error::from_hresult(ERROR_NO_ASSOCIATION.to_hresult()))
    }

    #[test]
    fn service_skips_per_file_caches_only_for_a_missing_provider() {
        let _sta = crate::native::Apartment::initialize().unwrap();
        let absent_type = ["clip", "eps", "ai", "svg", "pdf"]
            .into_iter()
            .find(|ext| lookup(ext).is_err_and(|e| e.code() == ERROR_NO_ASSOCIATION.to_hresult()));
        // With all handlers installed, the normal (worker unavailable) path caches a miss.
        let ext = absent_type.unwrap_or("clip");
        let (tx, rx) = mpsc::channel();
        let service = ThumbnailService::start(ThumbConfig::new(None), tx, Arc::new(|| {})).unwrap();
        service.request_batch(1, ThumbSize::for_pixels(96), vec![request(ext, 0)]);
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            ThumbResult::Thumb {
                key: 7,
                outcome: ThumbOutcome::None,
                source: None,
                ..
            }
        ));
        assert_eq!(service.shared.disk.get().is_none(), absent_type.is_some());
        assert_eq!(service.memory_bytes() == 0, absent_type.is_some());
        assert!(service.shutdown(Duration::from_secs(5)));
    }

    #[test]
    fn caches_absence_across_threads_and_case_only_until_restart() {
        let cache = empty_cache();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for ext in ["clip", "CLIP", "Clip", "cLiP"] {
                let calls = &calls;
                let cache = &cache;
                scope.spawn(move || {
                    assert!(missing_with(&request(ext, 0), cache, |name| {
                        assert_eq!(name, "clip");
                        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        absent()
                    }));
                });
            }
        });
        assert_eq!(calls.into_inner(), 1);
        let restarted = empty_cache();
        assert!(!missing_with(&request("clip", 0), &restarted, |_| Ok(())));
    }

    #[test]
    fn caches_presence_separately_per_extension() {
        let cache = empty_cache();
        assert!(!missing_with(&request("pdf", 0), &cache, |_| Ok(())));
        assert!(!missing_with(&request("PDF", 0), &cache, |_| panic!()));
        assert!(missing_with(&request("ai", 0), &cache, |_| absent()));
    }

    #[test]
    fn modern_handler_is_sufficient() {
        check_handlers(|iid| {
            assert_eq!(iid, IThumbnailProvider::IID);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn legacy_handler_keeps_the_worker() {
        let mut calls = 0;
        assert!(check_handlers(|iid| {
            calls += 1;
            if iid == IExtractImage::IID {
                Ok(())
            } else {
                absent()
            }
        })
        .is_ok());
        assert_eq!(calls, 2);
    }

    #[test]
    fn access_error_is_not_proof_of_absence() {
        let denied = |_: &str| Err(Error::from_hresult(E_ACCESSDENIED));
        assert!(!missing_with(&request("clip", 0), &empty_cache(), denied));
    }

    #[test]
    fn no_probe_for_local_decoders_shortcuts_or_unlisted_types() {
        let cache = empty_cache();
        for ext in ["jpg", "HEIC", "PSD", "psb", "lnk", "txt", "log", "xyz"] {
            let item = request(ext, 0);
            assert!(!missing_with(&item, &cache, |_| panic!()));
        }
    }

    #[test]
    fn directory_with_a_worker_suffix_is_not_a_file() {
        let item = request("pdf", FILE_ATTRIBUTE_DIRECTORY.0);
        assert!(!missing_with(&item, &empty_cache(), |_| panic!()));
    }

    #[test]
    fn cached_absence_does_not_hide_cloud_cache_lookups() {
        let cache = empty_cache();
        assert!(missing_with(&request("pdf", 0), &cache, |_| absent()));
        for attributes in [0x1000, 0x40000, 0x400000] {
            let item = request("pdf", attributes);
            assert!(!missing_with(&item, &cache, |_| panic!()));
        }
    }
}
