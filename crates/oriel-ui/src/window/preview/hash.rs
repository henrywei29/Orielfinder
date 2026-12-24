use super::{
    payload::HashState,
    worker::{open_file, CHUNK},
};
use oriel_shell::update::verify::Sha256;
use std::{io::Read, path::Path};

pub(super) const LIMIT: u64 = 100 * 1024 * 1024;

pub(super) fn compute(path: &Path, cancelled: &impl Fn() -> bool) -> HashState {
    stream(path, cancelled).unwrap_or(HashState::Hidden)
}

fn stream(path: &Path, cancelled: &impl Fn() -> bool) -> Option<HashState> {
    let mut file = open_file(path, 1).ok()?;
    if file.metadata().ok()?.len() > LIMIT {
        return Some(HashState::TooLarge);
    }
    digest(&mut file, cancelled)
}

fn digest(reader: &mut impl Read, cancelled: &impl Fn() -> bool) -> Option<HashState> {
    let mut hash = Sha256::new().ok()?;
    let mut bytes = vec![0; CHUNK];
    let mut length = 0;
    loop {
        if cancelled() {
            return None;
        }
        let read = reader.read(&mut bytes).ok()?;
        if read == 0 {
            break;
        }
        length += read as u64;
        if length > LIMIT {
            return Some(HashState::TooLarge);
        }
        hash.update(&bytes[..read]).ok()?;
    }
    if cancelled() {
        return None;
    }
    Some(HashState::Done(hash.finish_hex().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cng_sha256_and_cancel() {
        let Some(HashState::Done(value)) = digest(&mut &b"abc"[..], &|| false) else {
            panic!("CNG did not return a digest");
        };
        assert_eq!(
            value,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(digest(&mut &b"abc"[..], &|| true).is_none());
    }
}
