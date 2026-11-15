//! Reviewer only: cargo run -p oriel-shell --example fileops-smoke -- --run-own-files
//! Never empties the bin. All ids originate from this process's files.
//! `--cleanup` permanently deletes leftovers of aborted runs: only bin items whose
//! original folder is `D:\codex\m4-tests\fileops-smoke-<pid>-<nonce>` and whose
//! name is exactly `own-<nonce>.txt` (the bin listing is read, nothing else touched).
use oriel_shell::{
    fileops::{self, DeleteResult},
    recycle::{BinBackend, NativeBin},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
fn guard(root: &Path, path: &Path) -> io::Result<()> {
    if path.parent() != Some(root) || path.file_name().is_none() {
        return Err(io::Error::other("outside smoke root"));
    }
    Ok(())
}
/// `--cleanup-root <dir>`: permanently deletes Recycle Bin items whose original
/// folder is `<dir>` or below it; `<dir>` must be a `D:\codex\m4-…` smoke folder
/// (items that M4 UI smoke runs recycled, e.g. by undoing a copy).
fn cleanup_root(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let text = root.to_string_lossy().to_lowercase();
    if !text.starts_with(r"d:\codex\m4-") || text.contains("..") || root.components().count() < 3 {
        return Err("cleanup root must be a D:\\codex\\m4-* folder".into());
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
    let root = Path::new(r"D:\codex\m4-tests");
    let ours: Vec<_> = bin
        .enumerate(&|| false)
        .map_err(|e| format!("{e:?}"))?
        .into_iter()
        .filter(|i| {
            i.original_folder.parent() == Some(root)
                && i.original_folder
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_prefix("fileops-smoke-"))
                    .and_then(|rest| rest.split_once('-'))
                    .is_some_and(|(pid, nonce)| {
                        pid.bytes().all(|b| b.is_ascii_digit())
                            && !nonce.is_empty()
                            && nonce.bytes().all(|b| b.is_ascii_digit())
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
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = PathBuf::from(r"D:\codex\m4-tests")
        .join(format!("fileops-smoke-{}-{nonce}", std::process::id()));
    fs::create_dir_all(root.parent().ok_or("missing root")?)?;
    fs::create_dir(&root)?;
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
    fs::remove_dir(&root)?;
    println!("Own-file exact-id recycle / restore / permanent cleanup passed.");
    Ok(())
}
