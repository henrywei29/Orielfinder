use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
fn fixture() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../build/m87-tmp/net")
        .join(format!(
            "shortcuts-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap()
}
fn url_link(url: &str) -> Vec<u8> {
    let mut data = vec![0u8; 77];
    data[..4].copy_from_slice(&76u32.to_le_bytes());
    data[4..20].copy_from_slice(&[1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70]);
    data.extend(url.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes));
    data
}
#[test]
fn fixture_links_ini_labels_and_disconnect_only_our_shortcuts() {
    let root = fixture();
    let link = root.join("链接");
    let ini = root.join("共享");
    fs::create_dir(&link).unwrap();
    fs::create_dir(&ini).unwrap();
    fs::write(
        link.join("target.lnk"),
        url_link("ftp://us%65r@localhost:2121/tree"),
    )
    .unwrap();
    fs::write(
        ini.join("desktop.ini"),
        "[.ShellClassInfo]\r\nURL=\\\\localhost\\public\r\n",
    )
    .unwrap();
    let rows = list(&root).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.label == r"共享 (\\localhost\public)"));
    assert!(rows
        .iter()
        .any(|r| r.label == "链接 (ftp://us%65r@localhost:2121/tree)"));
    assert_eq!(
        connection_for_url(&rows.iter().find(|r| r.folder == link).unwrap().target)
            .unwrap()
            .username,
        "user"
    );
    for path in [&link, &link.join("target.lnk")] {
        let name: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: this test's own private fixture file/folder; set read-only and
        // system bits to exercise the attributes that Windows network links use.
        unsafe { SetFileAttributesW(PCWSTR(name.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(1 | 4)) }
            .unwrap();
    }
    assert!(disconnect(&root, Some(&link), Path::new("")).unwrap());
    assert!(disconnect(&root, None, Path::new(r"\\LOCALHOST\public\")).unwrap());
    assert!(list(&root).unwrap().is_empty());
    fs::remove_dir(&root).unwrap();
}
#[test]
fn disconnect_refuses_outside_root_parent_traversal_and_root_itself() {
    let root = fixture();
    let outside = root.with_extension("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.txt"), "keep").unwrap();
    for folder in [&outside, &root, &root.join("..\\escape")] {
        assert_eq!(
            disconnect(&root, Some(folder), Path::new(""))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }
    assert_eq!(
        fs::read_to_string(outside.join("keep.txt")).unwrap(),
        "keep"
    );
    fs::remove_file(outside.join("keep.txt")).unwrap();
    fs::remove_dir(outside).unwrap();
    fs::remove_dir(root).unwrap();
}
#[test]
fn sidebar_protocol_order_dedupe_and_shortcut_authentication() {
    let mapped = Row {
        path: r"Z:\".into(),
        label: "mapped".into(),
        shortcut: None,
        connection: None,
        needs_auth: false,
    };
    let shortcut = Shortcut {
        folder: r"D:\fixture\url".into(),
        target: "ftp://u@host:2121/data".into(),
        label: "url".into(),
    };
    let saved = |protocol, host: &str, port, name: &str| ConnectionInfo {
        protocol,
        host: host.into(),
        port,
        display_name: name.into(),
        unc_path: (protocol == Protocol::Smb).then(|| r"\\server\share".into()),
        ..Default::default()
    };
    let saved = vec![
        saved(Protocol::Sftp, "sftp", 22, "z"),
        saved(Protocol::Ftps, "tls", 21, "a"),
        saved(Protocol::Ftp, "host", 2121, "duplicate"),
        saved(Protocol::Smb, "", 445, "smb"),
        saved(Protocol::Ftp, "ftp", 21, "b"),
    ];
    let rows = merge(
        vec![mapped.clone()],
        std::slice::from_ref(&shortcut),
        &saved,
    );
    assert_eq!(
        rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        ["mapped", "url", "smb", "b", "a", "z"]
    );
    assert!(!rows[1].needs_auth);
    assert_eq!(
        rows[1].connection.as_ref().unwrap().display_name,
        "duplicate"
    );
    assert!(merge(vec![mapped], &[shortcut], &[])[1].needs_auth);
}
#[test]
fn malformed_links_and_embedded_passwords_are_not_targets() {
    for size in 0..76 {
        assert!(parse_link(&vec![0; size]).is_none());
    }
    assert!(parse_link(&url_link("ftp://u:p@host/path")).is_none());
    assert!(parse_link(&url_link(r"\\host\share\ftp://user:password@localhost")).is_none());
    assert!(parse_link(&url_link("ftp://host/path")).is_some());
}

#[test]
fn shell_link_network_relative_link_keeps_the_share_suffix() {
    let mut data = url_link("");
    data.truncate(76);
    data[20..24].copy_from_slice(&2u32.to_le_bytes());
    let mut info = vec![0u8; 28];
    info[4..8].copy_from_slice(&28u32.to_le_bytes());
    info[20..24].copy_from_slice(&28u32.to_le_bytes());
    let mut network = vec![0u8; 20];
    network[8..12].copy_from_slice(&20u32.to_le_bytes());
    network.extend_from_slice(b"\\\\localhost\\public\0");
    let size = network.len() as u32;
    network[..4].copy_from_slice(&size.to_le_bytes());
    info.extend(network);
    let suffix = info.len() as u32;
    info[24..28].copy_from_slice(&suffix.to_le_bytes());
    info.extend_from_slice(b"folder\0");
    let size = info.len() as u32;
    info[..4].copy_from_slice(&size.to_le_bytes());
    data.extend(info);
    assert_eq!(
        parse_link(&data).as_deref(),
        Some(r"\\localhost\public\folder")
    );
}
