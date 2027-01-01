use super::{Connection, RemoteError};
use crate::{CancellationToken, Entry};

/// Worker only. Returns logical bytes and the number of unread child directories.
/// An unreadable root has no known total, unlike a successfully listed empty folder.
pub fn folder_size(
    connection: &Connection,
    root: &str,
    cancel: &CancellationToken,
) -> Result<(u128, usize), RemoteError> {
    super::check_path(root, cancel)?;
    let mut session = connection.transfer_session(cancel)?;
    let mut disconnected = false;
    scan(root, cancel, |path| {
        // A timed-out SFTP listing closes its session. Give the next sibling a fresh one.
        if disconnected {
            session = connection.transfer_session(cancel)?;
        }
        let result = session.list(path, cancel);
        disconnected = matches!(
            result,
            Err(RemoteError::Timeout | RemoteError::Disconnected)
        );
        result
    })
}

fn scan(
    root: &str,
    cancel: &CancellationToken,
    mut list: impl FnMut(&str) -> Result<Vec<Entry>, RemoteError>,
) -> Result<(u128, usize), RemoteError> {
    let mut pending = vec![root.to_owned()];
    let mut bytes = 0;
    let mut unread = 0;
    while let Some(path) = pending.pop() {
        if cancel.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        let result = list(&path);
        if cancel.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        let entries = match result {
            Ok(entries) => entries,
            Err(error) if path == root || error == RemoteError::Cancelled => return Err(error),
            Err(_) => {
                unread += 1;
                continue;
            }
        };
        for entry in entries {
            if cancel.is_cancelled() {
                return Err(RemoteError::Cancelled);
            }
            if entry.is_reparse_point() {
                continue;
            }
            if !entry.is_dir() {
                bytes += u128::from(entry.size);
                continue;
            }
            // Only descend into a single child component, never a parent or an alias.
            let name = entry.name_string();
            if !matches!(name.as_str(), "" | "." | "..") && !name.contains(['/', '\\']) {
                pending.push(format!("{}/{name}", path.trim_end_matches('/')));
            }
        }
    }
    Ok((bytes, unread))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, flags: u32, size: u64) -> Entry {
        Entry::unkeyed(&name.encode_utf16().collect::<Vec<_>>(), flags, size, 0)
    }

    #[test]
    fn folder_size_skips_links_and_keeps_readable_siblings_after_denial() {
        let mut visited = Vec::new();
        let result = scan("/", &CancellationToken::default(), |path| {
            visited.push(path.to_owned());
            match path {
                "/" => Ok(vec![
                    entry("ok", 0x10, 9),
                    entry("denied", 0x10, 0),
                    entry("loop", 0x410, 0),
                    entry("alias", 0x400, 17),
                    entry("..", 0x10, 0),
                    entry("file", 0, u64::MAX),
                ]),
                "/denied" => Err(RemoteError::AccessDenied),
                "/ok" => Ok(vec![entry("leaf", 0, 1)]),
                _ => panic!("unexpected directory"),
            }
        });
        assert_eq!(result, Ok((u128::from(u64::MAX) + 1, 1)));
        assert_eq!(visited, ["/", "/denied", "/ok"]);
    }

    #[test]
    fn folder_size_distinguishes_empty_unreadable_and_cancelled() {
        let cancel = CancellationToken::default();
        assert_eq!(scan("/", &cancel, |_| Ok(vec![])), Ok((0, 0)));
        assert_eq!(
            scan("/", &cancel, |_| Err(RemoteError::Timeout)),
            Err(RemoteError::Timeout)
        );
        let result = scan("/", &cancel, |_| {
            cancel.cancel();
            Ok(vec![])
        });
        assert_eq!(result, Err(RemoteError::Cancelled));
        assert_eq!(
            scan("/", &cancel, |_| panic!("already cancelled")),
            Err(RemoteError::Cancelled)
        );
    }

    #[test]
    fn folder_size_uses_a_separate_session_while_browsing() {
        use crate::{remote::Table, route::Provider, LoadOptions};
        use oriel_core::{connections::Protocol, location::VirtualLocation};
        use std::io::{BufRead, BufReader, Write};
        use std::net::{TcpListener, TcpStream};
        use std::{sync::mpsc, thread, time::Duration};

        const WAIT: Duration = Duration::from_secs(5);
        fn expect(socket: &mut TcpStream, command: &str) {
            let mut line = String::new();
            BufReader::new(socket).read_line(&mut line).unwrap();
            assert!(line.starts_with(command));
        }
        fn accept(listener: &TcpListener) -> TcpStream {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            socket.write_all(b"220 ready\r\n").unwrap();
            expect(&mut socket, "USER");
            socket.write_all(b"230 ready\r\n").unwrap();
            expect(&mut socket, "TYPE");
            socket.write_all(b"200 ok\r\n").unwrap();
            socket
        }
        fn start_list(socket: &mut TcpStream, command: &str) -> TcpStream {
            expect(socket, "PASV");
            let data = TcpListener::bind("127.0.0.1:0").unwrap();
            let [hi, lo] = data.local_addr().unwrap().port().to_be_bytes();
            write!(socket, "227 passive (127,0,0,1,{hi},{lo})\r\n").unwrap();
            expect(socket, command);
            socket.write_all(b"150 ready\r\n").unwrap();
            data.accept().unwrap().0
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let info = oriel_core::connections::ConnectionInfo {
            protocol: Protocol::Ftp,
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            ..Default::default()
        };
        let prefix = info.prefix().unwrap();
        let (started, waiting) = mpsc::channel();
        let server = thread::spawn(move || {
            let mut browse = accept(&listener);
            let mut scan = accept(&listener);
            let mut listing = start_list(&mut scan, "LIST /scan");
            started.send(()).unwrap();
            // Withhold the scan response until normal browsing has succeeded.
            expect(&mut browse, "NOOP");
            browse.write_all(b"200 ok\r\n").unwrap();
            drop(start_list(&mut browse, "LIST /other"));
            browse.write_all(b"226 done\r\n").unwrap();
            listing
                .write_all(b"-rw-r--r-- 1 a b 42 Jan 01 2025 item\r\n")
                .unwrap();
            drop(listing);
            scan.write_all(b"226 done\r\n").unwrap();
        });
        let table = std::sync::Arc::new(Table::default());
        let (ready, connected) = mpsc::channel();
        let connection = table
            .connect(
                info,
                Default::default(),
                Default::default(),
                Default::default(),
                move |result| ready.send(result).unwrap(),
                std::sync::Arc::new(|_, _| panic!("unexpected browse failure")),
            )
            .unwrap();
        connected.recv_timeout(WAIT).unwrap().unwrap();
        table.register(&prefix, connection.clone());
        let scan =
            thread::spawn(move || folder_size(&connection, "/scan", &CancellationToken::default()));
        waiting.recv_timeout(WAIT).unwrap();
        let location = VirtualLocation::parse(&format!("{prefix}/other")).unwrap();
        let listing = table.list(
            &location,
            LoadOptions::default(),
            &CancellationToken::default(),
            0,
        );
        assert!(listing.unwrap().unwrap().entries.is_empty());
        assert_eq!(scan.join().unwrap(), Ok((42, 0)));
        server.join().unwrap();
    }

    #[test]
    fn folder_size_walks_deep_directories_without_recursion() {
        let mut remaining = 2048;
        let result = scan("/root", &CancellationToken::default(), |_| {
            if remaining == 0 {
                Ok(vec![entry("leaf", 0, 42)])
            } else {
                remaining -= 1;
                Ok(vec![entry("d", 0x10, 0)])
            }
        });
        assert_eq!(result, Ok((42, 0)));
    }
}
