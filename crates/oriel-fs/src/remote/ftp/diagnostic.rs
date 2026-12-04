//! Temporary M8.6 opt-in diagnostics. Never retain command arguments or reply bodies.
use oriel_core::connections::FtpsMode;
use std::{
    fmt, io,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Instant,
};

pub(super) struct Diagnostic {
    started: Instant,
    id: u64,
    mode: &'static str,
}
impl Diagnostic {
    pub(super) fn enabled(mode: FtpsMode) -> Option<Arc<Self>> {
        if std::env::var_os("ORIEL_M86_FTPS_DIAG").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return None;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Some(Arc::new(Self {
            started: Instant::now(),
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            mode: if mode == FtpsMode::Implicit {
                "implicit"
            } else {
                "explicit"
            },
        }))
    }
    fn line(&self, fields: fmt::Arguments<'_>) {
        // stderr only; no persistent logger or user-controlled strings.
        let _ = io::Write::write_fmt(
            &mut io::stderr().lock(),
            format_args!(
                "[m86-ftps {} {} +{}ms] {fields}\n",
                self.id,
                self.mode,
                self.started.elapsed().as_millis()
            ),
        );
    }
    pub(super) fn event(&self, stage: &'static str) {
        self.line(format_args!("{stage}"));
    }
    pub(super) fn count(&self, stage: &'static str, bytes: usize) {
        self.line(format_args!("{stage} bytes={bytes}"));
    }
    pub(super) fn reply_code(&self, stage: &'static str, code: u32) {
        self.line(format_args!("{stage} code={code}"));
    }
    pub(super) fn io_error(&self, stage: &'static str, error: &io::Error) {
        self.line(format_args!(
            "{stage} kind={:?} os_code={:?}",
            error.kind(),
            error.raw_os_error()
        ));
    }
    pub(super) fn control(&self, event: ControlEvent) {
        match event {
            ControlEvent::Sent(command) => {
                self.line(format_args!("{} sent; awaiting reply", command.name()))
            }
            ControlEvent::Reply(command, code) => {
                self.line(format_args!("{} reply code={code}", command.name()))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Pbsz,
    Prot,
    Pasv,
    Epsv,
    Stor,
    Retr,
    List,
}
impl Command {
    fn parse(token: &[u8]) -> Option<Self> {
        Some(match token {
            b"PBSZ" => Self::Pbsz,
            b"PROT" => Self::Prot,
            b"PASV" => Self::Pasv,
            b"EPSV" => Self::Epsv,
            b"STOR" => Self::Stor,
            b"RETR" => Self::Retr,
            b"LIST" => Self::List,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Pbsz => "PBSZ",
            Self::Prot => "PROT",
            Self::Pasv => "PASV",
            Self::Epsv => "EPSV",
            Self::Stor => "STOR",
            Self::Retr => "RETR",
            Self::List => "LIST",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ControlEvent {
    Sent(Command),
    Reply(Command, u16),
}

/// Only four verb bytes and four reply-header bytes are retained, even for malformed input.
#[derive(Default)]
pub(super) struct ControlTrace {
    verb: [u8; 4],
    verb_len: usize,
    arguments: bool,
    reply: [u8; 4],
    reply_len: usize,
    multiline: Option<u16>,
    pending: Option<Command>,
}
impl ControlTrace {
    pub(super) fn write(&mut self, bytes: &[u8], mut emit: impl FnMut(ControlEvent)) {
        for &byte in bytes {
            match byte {
                b'\n' => {
                    if let Some(command) = self.pending {
                        emit(ControlEvent::Sent(command));
                    }
                    self.verb = [0; 4];
                    self.verb_len = 0;
                    self.arguments = false;
                }
                b' ' | b'\r' if !self.arguments => {
                    self.pending = Command::parse(&self.verb[..self.verb_len.min(4)])
                        .filter(|_| self.verb_len == 4);
                    self.arguments = true;
                }
                _ if !self.arguments => {
                    if self.verb_len == 0 {
                        self.pending = None;
                    }
                    if self.verb_len < 4 {
                        self.verb[self.verb_len] = byte;
                    }
                    self.verb_len = (self.verb_len + 1).min(5);
                }
                _ => {} // Drop arguments, including USER/PASS contents, immediately.
            }
        }
    }
    pub(super) fn read(&mut self, bytes: &[u8], mut emit: impl FnMut(ControlEvent)) {
        for &byte in bytes {
            if byte == b'\n' {
                if self.reply_len == 4 && self.reply[..3].iter().all(u8::is_ascii_digit) {
                    let code = u16::from(self.reply[0] - b'0') * 100
                        + u16::from(self.reply[1] - b'0') * 10
                        + u16::from(self.reply[2] - b'0');
                    if self.reply[3] == b'-' && self.multiline.is_none() {
                        self.multiline = Some(code);
                    } else if self.reply[3] == b' '
                        && self.multiline.is_none_or(|first| first == code)
                    {
                        self.multiline = None;
                        if let Some(command) = self.pending {
                            emit(ControlEvent::Reply(command, code));
                            if !matches!(code, 125 | 150) {
                                self.pending = None;
                            }
                        }
                    }
                }
                self.reply = [0; 4];
                self.reply_len = 0;
            } else if self.reply_len < 4 {
                self.reply[self.reply_len] = byte;
                self.reply_len += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_credentials_and_paths_never_become_events() {
        let mut trace = ControlTrace::default();
        let mut events = Vec::new();
        for command in [
            b"USER diagnostic-user\r\n".as_slice(),
            b"PASS diagnostic-password\r\n",
            b"STOR /private/diagnostic-name\r\n",
        ] {
            for byte in command {
                trace.write(&[*byte], |event| events.push(event));
            }
            for byte in b"150 diagnostic-password echoed by server\r\n" {
                trace.read(&[*byte], |event| events.push(event));
            }
        }
        assert_eq!(
            events,
            [
                ControlEvent::Sent(Command::Stor),
                ControlEvent::Reply(Command::Stor, 150)
            ]
        );
        assert_eq!(trace.verb, [0; 4]);
        assert_eq!(trace.reply, [0; 4]);
    }
    #[test]
    fn preliminary_completion_and_multiline_replies_are_distinct() {
        let mut trace = ControlTrace::default();
        let mut events = Vec::new();
        trace.write(b"PBSZ 0\r\n", |event| events.push(event));
        trace.read(b"200-start\r\n150 fake line\r\n200 done\r\n", |event| {
            events.push(event)
        });
        trace.write(b"STOR /a\r\n", |event| events.push(event));
        trace.read(b"125 ready\r\n226 done\r\n", |event| events.push(event));
        trace.write(b"RETR /a\r\n", |event| events.push(event));
        trace.read(b"150 ready\r\n426 transfer failed\r\n", |event| {
            events.push(event)
        });
        assert_eq!(
            events,
            [
                ControlEvent::Sent(Command::Pbsz),
                ControlEvent::Reply(Command::Pbsz, 200),
                ControlEvent::Sent(Command::Stor),
                ControlEvent::Reply(Command::Stor, 125),
                ControlEvent::Reply(Command::Stor, 226),
                ControlEvent::Sent(Command::Retr),
                ControlEvent::Reply(Command::Retr, 150),
                ControlEvent::Reply(Command::Retr, 426),
            ]
        );
    }
    #[test]
    fn unknown_long_commands_and_secret_reply_bodies_are_discarded() {
        let mut trace = ControlTrace::default();
        let mut events = Vec::new();
        trace.write(b"STORX diagnostic-password\r\n", |event| events.push(event));
        trace.read(b"200 diagnostic-password\r\n", |event| events.push(event));
        assert!(events.is_empty());
        for (verb, command, code) in [
            ("PROT", Command::Prot, 200),
            ("PASV", Command::Pasv, 227),
            ("EPSV", Command::Epsv, 229),
            ("LIST", Command::List, 150),
        ] {
            trace.write(
                format!("{verb} diagnostic-password\r\n").as_bytes(),
                |event| events.push(event),
            );
            trace.read(
                format!("{code} diagnostic-password\r\n").as_bytes(),
                |event| events.push(event),
            );
            assert_eq!(
                &events[events.len() - 2..],
                [
                    ControlEvent::Sent(command),
                    ControlEvent::Reply(command, code)
                ]
            );
        }
    }
}
