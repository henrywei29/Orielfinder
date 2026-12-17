//! Read-only property-system queries on the preview worker's COM apartment.
use crate::PreviewShell;
use std::{
    io::{BufReader, Read, Seek, SeekFrom},
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Storage::EnhancedStorage::{
            PKEY_Audio_EncodingBitrate, PKEY_MIMEType, PKEY_Media_Duration, PKEY_Music_AlbumTitle,
            PKEY_Music_Artist, PKEY_Video_EncodingBitrate, PKEY_Video_FrameHeight,
            PKEY_Video_FrameWidth, PKEY_Video_TotalBitrate,
        },
        System::{
            Com::{
                CoTaskMemFree, IBindCtx,
                StructuredStorage::{PropVariantToUInt32, PropVariantToUInt64},
            },
            LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        },
        UI::Shell::PropertiesSystem::{
            IPropertyStore, PSFormatForDisplayAlloc, SHGetPropertyStoreFromParsingName,
            GETPROPERTYSTOREFLAGS, GPS_FASTPROPERTIESONLY, GPS_HANDLERPROPERTIESONLY, PDFF_DEFAULT,
            PROPERTYKEY,
        },
    },
};

fn load_system_module(name: PCWSTR) -> bool {
    // SAFETY: callers pass static, terminated DLL names. Keep the successful
    // loader reference for the lifetime of the delay-loaded calls.
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_ok()
}

pub(crate) fn media_platform_available() -> bool {
    static PLATFORM: OnceLock<bool> = OnceLock::new();
    *PLATFORM.get_or_init(|| load_system_module(w!("mfplat.dll")))
}

/// Playback uses the source reader in addition to the platform needed by HEVC.
pub fn media_playback_available() -> bool {
    static READER: OnceLock<bool> = OnceLock::new();
    media_platform_available() && *READER.get_or_init(|| load_system_module(w!("mfreadwrite.dll")))
}

#[derive(Clone, Default)]
pub struct MediaProperties {
    pub content_type: String,
    pub duration_100ns: u64,
    pub resolution: [u32; 2],
    pub video_bitrate: u32,
    pub audio_bitrate: u32,
    pub artist: String,
    pub album: String,
}

impl MediaProperties {
    pub fn needs_handler(&self, video: bool) -> bool {
        self.duration_100ns == 0
            || if video {
                self.resolution.contains(&0) || self.video_bitrate == 0
            } else {
                self.audio_bitrate == 0 || self.artist.is_empty() || self.album.is_empty()
            }
    }
}

impl PreviewShell {
    pub fn fast_media_properties(
        &self,
        path: &Path,
        is_video: impl FnOnce(&str) -> bool,
        open_time: Option<&mut Duration>,
    ) -> Result<MediaProperties> {
        let store = media_store(path, GPS_FASTPROPERTIESONLY, open_time)?;
        let content_type = property_text(&store, &PKEY_MIMEType);
        let video = is_video(&content_type);
        let mut props = MediaProperties {
            content_type,
            ..Default::default()
        };
        fill(&store, video, &mut props);
        Ok(props)
    }

    /// The caller has checked that this is a hydrated, local file.
    pub fn fill_media_properties(
        &self,
        path: &Path,
        video: bool,
        props: &mut MediaProperties,
        open_time: Option<&mut Duration>,
    ) {
        if let Ok(store) = media_store(path, GPS_HANDLERPROPERTIESONLY, open_time) {
            fill(&store, video, props);
        }
    }
}

fn media_store(
    path: &Path,
    flags: GETPROPERTYSTOREFLAGS,
    open_time: Option<&mut Duration>,
) -> Result<IPropertyStore> {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let started = open_time.is_some().then(Instant::now);
    // SAFETY: PreviewShell initialized COM. This is a synchronous read-only open.
    let result = unsafe {
        SHGetPropertyStoreFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>, flags)
    };
    if let Some((elapsed, started)) = open_time.zip(started) {
        *elapsed = started.elapsed();
    }
    result
}

fn fill(store: &IPropertyStore, video: bool, props: &mut MediaProperties) {
    let number = |key| {
        // SAFETY: store and PROPVARIANTs stay on the owning COM apartment.
        unsafe { store.GetValue(key).and_then(|v| PropVariantToUInt32(&v)) }.unwrap_or(0)
    };
    if props.duration_100ns == 0 {
        // SAFETY: store and PROPVARIANTs stay on the owning COM apartment.
        props.duration_100ns = unsafe {
            store
                .GetValue(&PKEY_Media_Duration)
                .and_then(|v| PropVariantToUInt64(&v))
        }
        .unwrap_or(0);
    }
    if video {
        for (dimension, key) in props
            .resolution
            .iter_mut()
            .zip([&PKEY_Video_FrameWidth, &PKEY_Video_FrameHeight])
        {
            if *dimension == 0 {
                *dimension = number(key);
            }
        }
        if props.video_bitrate == 0 {
            props.video_bitrate = number(&PKEY_Video_TotalBitrate);
            if props.video_bitrate == 0 {
                props.video_bitrate = number(&PKEY_Video_EncodingBitrate);
            }
        }
    } else {
        if props.audio_bitrate == 0 {
            props.audio_bitrate = number(&PKEY_Audio_EncodingBitrate);
        }
        if props.artist.is_empty() {
            props.artist = property_text(store, &PKEY_Music_Artist);
        }
        if props.album.is_empty() {
            props.album = property_text(store, &PKEY_Music_AlbumTitle);
        }
    }
}

impl PreviewShell {
    /// Read only the bounded ID3 tag and decode its embedded picture as an image.
    /// The caller only uses this for local MP3 files.
    pub fn mp3_cover(&mut self, path: &Path, pixels: u32) -> Result<Option<crate::PreviewImage>> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        };

        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_NO_RECALL.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)?;
        let cover = id3_picture(BufReader::new(file))
            .map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        let Some(cover) = cover else { return Ok(None) };
        let bitmap = self
            .images()?
            .decode_memory(&cover, crate::thumbs::ThumbSize::for_pixels(pixels))?;
        Ok(Some(crate::PreviewImage {
            width: bitmap.width,
            height: bitmap.height,
            stride: bitmap.stride,
            original: [bitmap.width, bitmap.height],
            pixels: bitmap.pixels,
            orientation: 1,
        }))
    }
}

fn id3_picture(mut file: impl Read + Seek) -> std::result::Result<Option<Vec<u8>>, ()> {
    fn syncsafe(bytes: &[u8]) -> Option<usize> {
        bytes.iter().try_fold(0usize, |n, &b| {
            (b < 128).then_some((n << 7) | usize::from(b))
        })
    }
    let mut header = [0; 10];
    if file.read_exact(&mut header).is_err() || &header[..3] != b"ID3" {
        return Ok(None);
    }
    let version = header[3];
    // Let the Shell handle legacy tags, extended headers and tag-wide unsynchronisation.
    if !matches!(version, 3 | 4) || header[5] & 0xc0 != 0 {
        return Err(());
    }
    let size = syncsafe(&header[6..])
        .filter(|n| *n <= 4 * 1024 * 1024)
        .ok_or(())?;
    let start = header.len() as u64;
    if file.seek(SeekFrom::End(0)).map_err(|_| ())? < start + size as u64 {
        return Err(());
    }
    file.seek(SeekFrom::Start(start)).map_err(|_| ())?;
    let mut remaining = size;
    let mut cover = None;
    let mut frame = [0; 10];
    while remaining >= frame.len() {
        file.read_exact(&mut frame).map_err(|_| ())?;
        if frame[0] == 0 {
            break;
        }
        let len = if version == 4 {
            syncsafe(&frame[4..8]).ok_or(())?
        } else {
            u32::from_be_bytes(frame[4..8].try_into().unwrap()) as usize
        };
        remaining = (remaining - frame.len()).checked_sub(len).ok_or(())?;
        if &frame[..4] != b"APIC" {
            file.seek_relative(len as i64).map_err(|_| ())?;
            continue;
        }
        if frame[9] != 0 {
            return Err(());
        }
        let mut data = vec![0; len];
        file.read_exact(&mut data).map_err(|_| ())?;
        let (picture_type, offset) = picture_offset(&data)?;
        if picture_type == 3 || cover.is_none() {
            drop(data.drain(..offset));
        }
        if picture_type == 3 {
            return Ok(Some(data));
        }
        cover.get_or_insert(data);
    }
    Ok(cover)
}

fn picture_offset(data: &[u8]) -> std::result::Result<(u8, usize), ()> {
    let (&encoding, body) = data.split_first().ok_or(())?;
    let mime_end = body.iter().position(|&b| b == 0).ok_or(())?;
    let (mime, rest) = body.split_at(mime_end);
    if !matches!(mime, b"image/jpeg" | b"image/png" | b"image/jpg") {
        return Err(());
    }
    let (&picture_type, description) = rest[1..].split_first().ok_or(())?;
    let offset = match encoding {
        0 | 3 => description.iter().position(|&b| b == 0).map(|n| n + 1),
        1 | 2 => description
            .as_chunks::<2>()
            .0
            .iter()
            .position(|pair| *pair == [0, 0])
            .map(|n| (n + 1) * 2),
        _ => None,
    }
    .ok_or(())?;
    Ok((picture_type, data.len() - description.len() + offset))
}

fn property_text(store: &IPropertyStore, key: &PROPERTYKEY) -> String {
    // SAFETY: the live store and variant stay on this apartment. Free the string
    // returned by the formatter, which handles the artist string vector.
    unsafe {
        let Ok(value) = store.GetValue(key) else {
            return String::new();
        };
        let Ok(p) = PSFormatForDisplayAlloc(key, &value, PDFF_DEFAULT) else {
            return String::new();
        };
        let text = if p.is_null() {
            String::new()
        } else {
            p.to_string().unwrap_or_default()
        };
        CoTaskMemFree(Some(p.0.cast()));
        text
    }
}

#[cfg(test)]
mod tests {
    use super::id3_picture;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};

    struct Counted {
        file: Cursor<Vec<u8>>,
        read: usize,
    }

    impl Read for Counted {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = self.file.read(out)?;
            self.read += n;
            Ok(n)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.file.seek(pos)
        }
    }

    #[test]
    fn id3_without_cover_skips_non_picture_data() {
        let size = 1024 * 1024_u32;
        let mut tag = b"ID3\x03\0\0\0\x40\0\x0aTXXX".to_vec();
        tag.extend(size.to_be_bytes());
        tag.resize(20 + size as usize, 0);
        let mut file = Counted {
            file: Cursor::new(tag),
            read: 0,
        };
        assert_eq!(id3_picture(&mut file), Ok(None));
        assert_eq!(file.read, 20);
    }

    #[test]
    fn id3_prefers_front_cover_and_rejects_truncated_tags() {
        let mut tag = b"ID3\x03\0\0\0\0\0\0".to_vec();
        for (kind, image) in [(0, b"other"), (3, b"front")] {
            tag.extend(b"APIC");
            tag.extend(19_u32.to_be_bytes());
            tag.extend(b"\0\0\0image/jpeg\0");
            tag.extend([kind, 0]);
            tag.extend(image);
        }
        tag[9] = (tag.len() - 10) as u8;
        assert_eq!(id3_picture(Cursor::new(&tag)), Ok(Some(b"front".to_vec())));
        assert_eq!(id3_picture(Cursor::new(&tag[..tag.len() - 1])), Err(()));
    }
}
