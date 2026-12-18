//! Reviewer only: cargo run -p oriel-shell --example fileops-smoke -- --run-own-files
//! Never empties the bin. All ids originate from this process's files.
//! `--cleanup` permanently deletes leftovers of aborted runs: only bin items whose
//! original folder is `D:\project\Orielfolder\oriel-tests\runs\cargo\m4-tests\fileops-smoke-<pid>-<nonce>-<counter>` and whose
//! name is exactly `own-<nonce>.txt` (the bin listing is read, nothing else touched).
use oriel_shell::{
    fileops::{self, DeleteResult},
    recycle::{BinBackend, NativeBin},
};
use std::{fs, io, path::Path};
fn guard(root: &Path, path: &Path) -> io::Result<()> {
    if path.parent() != Some(root) || path.file_name().is_none() {
        return Err(io::Error::other("outside smoke root"));
    }
    Ok(())
}
/// `--cleanup-root <dir>`: permanently deletes Recycle Bin items whose original
/// folder is the specified smoke folder beneath m4-tests or a child of it.
/// (items that M4 UI smoke runs recycled, e.g. by undoing a copy).
fn cleanup_root(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let text = root.to_string_lossy().to_lowercase();
    let parent = oriel_core::test_root::runs("m4-tests");
    if !text.starts_with(&(parent.to_string_lossy().to_ascii_lowercase() + "\\"))
        || !oriel_core::test_root::is_run_path(root)
        || text.contains("..")
        || root.components().count() <= parent.components().count()
    {
        return Err("cleanup root must be below runs/cargo/m4-tests".into());
    }
    // SAFETY: example main thread becomes an STA for the bin backend.
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .ok()?
    };
    let mut bin = NativeBin::new().map_err(|e| format!("{e:?}"))?;
    let ours: Vec<_> = bin
        .enumerate(&|| false)
        .map_err(|e| format!("{e:?}"))?
        .into_iter()
        .filter(|i| {
            let folder = i.original_folder.to_string_lossy().to_lowercase();
            let folder = folder.trim_end_matches('\\');
            let root = text.trim_end_matches('\\');
            folder == root || folder.starts_with(&format!("{root}\\"))
        })
        .collect();
    println!(
        "cleanup-root: {:?}",
        ours.iter().map(|i| i.original_path()).collect::<Vec<_>>()
    );
    if !ours.is_empty() {
        let ids: Vec<_> = ours.iter().map(|i| i.id.clone()).collect();
        println!(
            "{:?}",
            bin.delete(&ids)
                .iter()
                .map(|r| &r.result)
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}
fn cleanup() -> Result<(), Box<dyn std::error::Error>> {
    // SAFETY: example main thread becomes an STA for the bin backend.
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .ok()?
    };
    let mut bin = NativeBin::new().map_err(|e| format!("{e:?}"))?;
    let root = oriel_core::test_root::runs("m4-tests");
    let ours: Vec<_> = bin
        .enumerate(&|| false)
        .map_err(|e| format!("{e:?}"))?
        .into_iter()
        .filter(|i| {
            i.original_folder.parent() == Some(root.as_path())
                && i.original_folder
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_prefix("fileops-smoke-"))
                    .is_some_and(|rest| {
                        let mut parts = rest.split('-');
                        let (Some(pid), Some(nonce), Some(count), None) =
                            (parts.next(), parts.next(), parts.next(), parts.next())
                        else {
                            return false;
                        };
                        [pid, nonce, count]
                            .iter()
                            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                            && i.name == format!("own-{nonce}.txt")
                    })
        })
        .collect();
    println!(
        "cleanup: {:?}",
        ours.iter().map(|i| i.original_path()).collect::<Vec<_>>()
    );
    if !ours.is_empty() {
        let ids: Vec<_> = ours.iter().map(|i| i.id.clone()).collect();
        println!(
            "{:?}",
            bin.delete(&ids)
                .iter()
                .map(|r| &r.result)
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--cleanup") {
        return cleanup();
    }
    if std::env::args().nth(1).as_deref() == Some("--cleanup-root") {
        let root = std::env::args().nth(2).ok_or("--cleanup-root <dir>")?;
        return cleanup_root(Path::new(&root));
    }
    if std::env::args().collect::<Vec<_>>()
        != [
            std::env::args().next().unwrap_or_default(),
            "--run-own-files".into(),
        ]
    {
        return Err("requires --run-own-files; no other paths accepted".into());
    }
    let root_guard = oriel_core::test_root::TestDir::new("m4-tests", "fileops-smoke");
    let root = root_guard.path().to_owned();
    let nonce = root
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.rsplit('-').nth(1))
        .ok_or("missing nonce")?;
    let source = root.join(format!("own-{nonce}.txt"));
    guard(&root, &source)?;
    let mut ids = vec![];
    for content in [b"first".as_slice(), b"second".as_slice()] {
        fs::write(&source, content)?;
        let result = fileops::delete(std::slice::from_ref(&source), true, &mut |_| {}, &|| false);
        let Some(DeleteResult::Deleted { bin_id: Some(id) }) = result.first() else {
            return Err(format!(
                "recycle failed: {result:?}; inspect only {}",
                root.display()
            )
            .into());
        };
        if source.exists() {
            return Err("delete not verified".into());
        }
        ids.push(id.clone());
    }
    if ids[0] == ids[1] {
        return Err("identities unexpectedly equal".into());
    }
    for (id, expected) in ids
        .iter()
        .rev()
        .zip([b"second".as_slice(), b"first".as_slice()])
    {
        let results = fileops::restore(std::slice::from_ref(id));
        if !results.first().is_some_and(|r| r.result.is_ok())
            || fs::read(&source).ok().as_deref() != Some(expected)
        {
            eprintln!("restore results: {results:?}");
            return Err("exact-id restore did not match own content".into());
        }
        guard(&root, &source)?;
        let results = fileops::delete(std::slice::from_ref(&source), false, &mut |_| {}, &|| false);
        if !matches!(results.first(), Some(DeleteResult::Deleted { .. })) || source.exists() {
            return Err("own leftover permanent delete failed".into());
        }
    }
    println!("Own-file exact-id recycle / restore / permanent cleanup passed.");
    Ok(())
}
