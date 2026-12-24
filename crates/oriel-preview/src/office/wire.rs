//! Bounded, little-endian frames; paths preserve native Windows UTF-16 units.
use super::{App, Failure};
use std::io::{self, Read, Write};

pub const MAX_PATH: usize = 32_767;
pub const MAX_BODY: usize = 51 + 4 * MAX_PATH;
pub const HEADER: usize = 8;
const MAGIC: &[u8; 4] = b"OFH2";

/// SHA-256 of the checked (and, if necessary, rewritten) private snapshot.
pub type SnapshotDigest = [u8; 32];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    pub job: u64,
    pub message: Message,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Message {
    Convert {
        app: App,
        source: Vec<u16>,
        output: Vec<u16>,
        delay_ms: u32,
        verified_digest: Option<SnapshotDigest>,
    },
    Quit,
    State,
    TestIdle(u32),
    Accepted,
    OpeningDocument,
    Exporting,
    Done {
        warm: bool,
    },
    Failed(Failure),
    Status {
        pid: u32,
        owned: Vec<(App, u32)>,
    },
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Office host frame")
}

pub fn frame_size(header: &[u8; HEADER]) -> io::Result<usize> {
    let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    if &header[..4] != MAGIC || !(9..=MAX_BODY).contains(&len) {
        return Err(invalid());
    }
    Ok(HEADER + len)
}

impl Frame {
    pub fn write_to(&self, mut out: impl Write) -> io::Result<()> {
        let mut data = vec![0; HEADER];
        data[..4].copy_from_slice(MAGIC);
        data.extend(self.job.to_le_bytes());
        use Message::*;
        let kind = match &self.message {
            Convert {
                app,
                source,
                output,
                delay_ms,
                verified_digest,
            } => {
                data.extend([1, *app as u8]);
                data.extend(delay_ms.to_le_bytes());
                for path in [source, output] {
                    if path.is_empty() || path.len() > MAX_PATH || path.contains(&0) {
                        return Err(invalid());
                    }
                    data.extend((path.len() as u16).to_le_bytes());
                    data.extend(path.iter().flat_map(|unit| unit.to_le_bytes()));
                }
                data.push(u8::from(verified_digest.is_some()));
                if let Some(digest) = verified_digest {
                    data.extend(digest);
                }
                None
            }
            Quit => Some(2),
            State => Some(3),
            TestIdle(ms) => {
                data.push(4);
                data.extend(ms.to_le_bytes());
                None
            }
            Accepted => Some(5),
            OpeningDocument => Some(6),
            Exporting => Some(7),
            Done { warm } => {
                data.extend([8, u8::from(*warm)]);
                None
            }
            Failed(reason) => {
                data.extend([9, *reason as u8]);
                None
            }
            Status { pid, owned } => {
                if owned.len() > App::ALL.len() {
                    return Err(invalid());
                }
                data.push(10);
                data.extend(pid.to_le_bytes());
                data.push(owned.len() as u8);
                for (app, pid) in owned {
                    data.push(*app as u8);
                    data.extend(pid.to_le_bytes());
                }
                None
            }
        };
        data.extend(kind);
        let len = (data.len() - HEADER) as u32;
        data[4..HEADER].copy_from_slice(&len.to_le_bytes());
        out.write_all(&data)
    }

    pub fn read_from(mut input: impl Read) -> io::Result<Self> {
        let mut header = [0; HEADER];
        input.read_exact(&mut header)?;
        let mut data = vec![0; frame_size(&header)? - HEADER];
        input.read_exact(&mut data)?;
        let mut data = data.as_slice();
        let job = u64::from_le_bytes(array(&mut data)?);
        let message = match byte(&mut data)? {
            1 => Message::Convert {
                app: app(&mut data)?,
                delay_ms: u32::from_le_bytes(array(&mut data)?),
                source: path(&mut data)?,
                output: path(&mut data)?,
                verified_digest: match byte(&mut data)? {
                    0 => None,
                    1 => Some(array(&mut data)?),
                    _ => return Err(invalid()),
                },
            },
            2 => Message::Quit,
            3 => Message::State,
            4 => Message::TestIdle(u32::from_le_bytes(array(&mut data)?)),
            5 => Message::Accepted,
            6 => Message::OpeningDocument,
            7 => Message::Exporting,
            8 => Message::Done {
                warm: match byte(&mut data)? {
                    0 => false,
                    1 => true,
                    _ => return Err(invalid()),
                },
            },
            9 => Message::Failed(match byte(&mut data)? {
                1 => Failure::Convert,
                2 => Failure::UserAppRunning,
                3 => Failure::TooLarge,
                4 => Failure::Unsafe,
                5 => Failure::HostLost,
                6 => Failure::Timeout,
                7 => Failure::Access,
                _ => return Err(invalid()),
            }),
            10 => {
                let pid = u32::from_le_bytes(array(&mut data)?);
                let count = byte(&mut data)?;
                if usize::from(count) > App::ALL.len() {
                    return Err(invalid());
                }
                let owned = (0..count)
                    .map(|_| Ok((app(&mut data)?, u32::from_le_bytes(array(&mut data)?))))
                    .collect::<io::Result<_>>()?;
                Message::Status { pid, owned }
            }
            _ => return Err(invalid()),
        };
        if !data.is_empty() {
            return Err(invalid());
        }
        Ok(Self { job, message })
    }
}

fn array<const N: usize>(data: &mut &[u8]) -> io::Result<[u8; N]> {
    let (value, rest) = data.split_at_checked(N).ok_or_else(invalid)?;
    *data = rest;
    Ok(value.try_into().unwrap())
}

fn byte(data: &mut &[u8]) -> io::Result<u8> {
    Ok(array::<1>(data)?[0])
}

fn app(data: &mut &[u8]) -> io::Result<App> {
    match byte(data)? {
        1 => Ok(App::Word),
        2 => Ok(App::Excel),
        3 => Ok(App::PowerPoint),
        _ => Err(invalid()),
    }
}

fn path(data: &mut &[u8]) -> io::Result<Vec<u16>> {
    let size = usize::from(u16::from_le_bytes(array(data)?));
    if !(1..=MAX_PATH).contains(&size) || data.len() < size * 2 {
        return Err(invalid());
    }
    let path = (0..size)
        .map(|_| u16::from_le_bytes(array(data).unwrap()))
        .collect::<Vec<_>>();
    if path.contains(&0) {
        return Err(invalid());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_reject_truncation() {
        for message in [
            Message::Convert {
                app: App::Word,
                source: vec![65; MAX_PATH],
                output: vec![0xD800; MAX_PATH],
                delay_ms: 42,
                verified_digest: Some([0xAB; 32]),
            },
            Message::Convert {
                app: App::Excel,
                source: vec![65],
                output: vec![66],
                delay_ms: 0,
                verified_digest: None,
            },
            Message::Quit,
            Message::State,
            Message::TestIdle(500),
            Message::Accepted,
            Message::OpeningDocument,
            Message::Exporting,
            Message::Done { warm: true },
            Message::Failed(Failure::UserAppRunning),
            Message::Status {
                pid: 123,
                owned: vec![(App::PowerPoint, 456)],
            },
        ] {
            let frame = Frame { job: 90, message };
            let mut bytes = Vec::new();
            frame.write_to(&mut bytes).unwrap();
            assert_eq!(Frame::read_from(bytes.as_slice()).unwrap(), frame);
            assert!(Frame::read_from(&bytes[..bytes.len() - 1]).is_err());
        }
    }

    #[test]
    fn rejects_excess_length_and_invalid_paths() {
        let mut header = *b"OFH2\0\0\0\0";
        header[4..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(frame_size(&header).is_err());
        for source in [vec![], vec![0], vec![1; MAX_PATH + 1]] {
            let frame = Frame {
                job: 0,
                message: Message::Convert {
                    app: App::Excel,
                    source,
                    output: vec![65],
                    delay_ms: 0,
                    verified_digest: None,
                },
            };
            assert!(frame.write_to(Vec::new()).is_err());
        }
    }

    #[test]
    fn rejects_old_protocol_and_invalid_digest_tag() {
        let frame = Frame {
            job: 1,
            message: Message::Convert {
                app: App::Word,
                source: vec![65],
                output: vec![66],
                delay_ms: 0,
                verified_digest: None,
            },
        };
        let mut bytes = Vec::new();
        frame.write_to(&mut bytes).unwrap();
        bytes[3] = b'1';
        assert!(Frame::read_from(bytes.as_slice()).is_err());
        bytes[3] = b'2';
        *bytes.last_mut().unwrap() = 2;
        assert!(Frame::read_from(bytes.as_slice()).is_err());
        *bytes.last_mut().unwrap() = 1;
        assert!(Frame::read_from(bytes.as_slice()).is_err());
    }
}
