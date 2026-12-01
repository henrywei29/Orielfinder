//! Deterministic, tiny search fixtures. No overwrite of an existing populated tree.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{FILETIME, HANDLE, SYSTEMTIME},
        Storage::FileSystem::{
            SetFileAttributesW, SetFileTime, FILE_ATTRIBUTE_HIDDEN, FILE_WRITE_ATTRIBUTES,
        },
        System::Time::SystemTimeToFileTime,
    },
};

fn output_path(input: &Path) -> io::Result<PathBuf> {
    if input
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(io::Error::other("parent components are not allowed"));
    }
    let absolute = if input.is_absolute() {
        input.to_path_buf()
    } else {
        std::env::current_dir()?.join(input)
    };
    let mut ancestor = absolute.as_path();
    let mut suffix = Vec::new();
    while !ancestor.exists() {
        suffix.push(
            ancestor
                .file_name()
                .ok_or_else(|| io::Error::other("invalid output"))?
                .to_owned(),
        );
        ancestor = ancestor
            .parent()
            .ok_or_else(|| io::Error::other("invalid output"))?;
    }
    let mut resolved = ancestor.canonicalize()?;
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("repo path"))?
        .canonicalize()?;
    let key = resolved
        .to_string_lossy()
        .trim_start_matches("\\\\?\\")
        .replace('/', "\\")
        .to_uppercase();
    let build = repo
        .join("build")
        .to_string_lossy()
        .trim_start_matches("\\\\?\\")
        .replace('/', "\\")
        .to_uppercase();
    if !key.starts_with("D:\\CODEX\\M7-") && !key.starts_with(&(build + "\\")) {
        return Err(io::Error::other(
            "out_dir must be under D:\\codex\\m7-* or the repository build folder",
        ));
    }
    if resolved.exists() && fs::read_dir(&resolved)?.next().is_some() {
        return Err(io::Error::other(
            "out_dir must be empty; existing files are never overwritten",
        ));
    }
    Ok(resolved)
}
fn stamp(path: &Path, seed: usize) -> io::Result<()> {
    let date = SYSTEMTIME {
        wYear: 2023 + (seed % 4) as u16,
        wMonth: 1 + (seed / 4 % 12) as u16,
        wDay: 1 + (seed / 48 % 28) as u16,
        wHour: (seed % 24) as u16,
        ..Default::default()
    };
    let mut time = FILETIME::default();
    let file = OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .custom_flags(0x02000000)
        .open(path)?;
    // SAFETY: validated civil date, owned file/directory handle; no retained pointers.
    unsafe {
        SystemTimeToFileTime(&date, &mut time)?;
        SetFileTime(HANDLE(file.as_raw_handle()), None, None, Some(&time))?;
    }
    Ok(())
}
fn write(path: &Path, seed: usize) -> io::Result<()> {
    let mut file = OpenOptions::new().create_new(true).write(true).open(path)?;
    file.write_all(&[b'x'; 31][..1 + seed % 31])?;
    drop(file);
    stamp(path, seed)
}
fn hidden(path: &Path) -> io::Result<()> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: terminated fixture path, changes only its hidden attribute.
    unsafe {
        SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_HIDDEN)?;
    }
    Ok(())
}
fn generate(root: &Path, target: usize) -> io::Result<usize> {
    let names = [
        "report_2024",
        "预算",
        "Visual Studio Code",
        "会议纪要",
        "budget-draft",
        "ServerLog",
        "报告",
        "main_ui",
    ];
    let extensions = ["doc", "pdf", "xlsx", "log", "rs", "png", "txt", "docx"];
    let mut count = 0;
    let mut index = 0;
    while count < target {
        let shard = index / 128;
        let depth = 2 + shard % 7;
        let mut path = root.to_path_buf();
        for level in 0..depth {
            path.push(format!(
                "{}_{:04}_{level}",
                names[(shard + level) % names.len()],
                shard
            ));
            if !path.exists() {
                fs::create_dir(&path)?;
                count += 1;
                if count == target {
                    break;
                }
            }
        }
        if count == target {
            break;
        }
        let name = format!(
            "{}_{:07}.{}",
            names[index % names.len()],
            index,
            extensions[index % extensions.len()]
        );
        write(&path.join(name), index)?;
        count += 1;
        index += 1;
    }
    Ok(count)
}
fn sample(root: &Path) -> io::Result<()> {
    for (index, name) in [
        "报告.pdf",
        "预算.xlsx",
        "会议纪要.doc",
        "重庆报告.docx",
        "Visual Studio Code.txt",
        "VisualStudioCode.rs",
        "report_2024.pdf",
        "reprot_2024.pdf",
        "report_2025.doc",
        "budget.xlsx",
        "budegt.xlsx",
        "budget_final.xlsx",
    ]
    .iter()
    .enumerate()
    {
        write(&root.join(name), index)?;
    }
    fs::create_dir_all(root.join("src/ui"))?;
    write(&root.join("src/ui/main.rs"), 4)?;
    fs::create_dir(root.join("streaming"))?;
    for index in 0..20_000 {
        write(
            &root
                .join("streaming")
                .join(format!("report_{index:05}.log")),
            index,
        )?;
    }
    write(&root.join("hidden_report.txt"), 0)?;
    hidden(&root.join("hidden_report.txt"))?;
    fs::create_dir(root.join("hidden_folder"))?;
    write(&root.join("hidden_folder/预算.pdf"), 1)?;
    hidden(&root.join("hidden_folder"))?;
    let output = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(root.join("junction"))
        .arg(root.join("streaming"))
        .output()?;
    if output.status.success() {
        println!("junction created (must be listed, never followed)");
    } else {
        println!("junction creation failed; skipped");
    }
    Ok(())
}
fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !(2..=3).contains(&args.len()) || args.get(2).is_some_and(|s| s != "--sample") {
        return Err(io::Error::other(
            "usage: gen_search_tree <out_dir> <entries> [--sample]",
        ));
    }
    let target = args[1]
        .to_string_lossy()
        .parse::<usize>()
        .map_err(|_| io::Error::other("entries must be a nonnegative integer"))?;
    let root = output_path(Path::new(&args[0]))?;
    fs::create_dir_all(&root)?;
    if args.len() == 3 {
        sample(&root)?;
        println!(
            "sample created: {} (includes 20000 streaming files)",
            root.display()
        );
    } else {
        let count = generate(&root, target)?;
        println!("generated {count} entries: {}", root.display());
    }
    Ok(())
}
