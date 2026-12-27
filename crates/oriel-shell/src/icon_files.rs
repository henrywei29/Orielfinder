//! The icons inside `.ico`, `.exe` and `.dll` files.
//!
//! An icon is passed on as the contents of an `.ico` file, whatever it came
//! from. That keeps every size exactly as its author drew it: small sizes are
//! often simpler pictures, not small copies of the big one.
//!
//! Files are only read, never run or loaded as a program. Call this on worker
//! threads: the file may be on a slow or disconnected drive.
mod ico;
mod resources;

use crate::{
    native::{self, Apartment},
    IconBitmap,
};
use resources::IconResources;
use std::{
    fs::File,
    io,
    os::windows::fs::FileExt,
    path::{Path, PathBuf},
};
use windows::{
    core::Interface,
    Win32::Graphics::Imaging::{
        IWICBitmapSource, IWICImagingFactory, WICDecodeMetadataCacheOnDemand,
    },
};

/// Real icons are far below this; it stops a mislabelled file from filling the memory.
const MAX_ICO_BYTES: u64 = 32 * 1024 * 1024;
const MAX_FRAME_SIDE: u32 = 1024;

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn read_at(file: &File, position: u64, length: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; length];
    let mut done = 0;
    while done < length {
        match file.seek_read(&mut bytes[done..], position + done as u64)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            read => done += read,
        }
    }
    Ok(bytes)
}

pub struct IconFile(Contents);

enum Contents {
    Ico(Vec<u8>),
    Program(IconResources),
}

impl IconFile {
    /// Goes by the contents, not by the extension.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let start = read_at(&file, 0, 4)?;
        Ok(Self(if start == ico::START {
            Contents::Ico(read_whole(&file)?)
        } else if start.starts_with(b"MZ") {
            Contents::Program(program_icons(path, file)?)
        } else {
            return Err(invalid("neither an icon nor a program"));
        }))
    }

    pub fn icon_count(&self) -> usize {
        match &self.0 {
            Contents::Ico(_) => 1,
            Contents::Program(resources) => resources.icon_count(),
        }
    }

    /// The contents of an `.ico` file with all sizes of one icon.
    pub fn ico(&self, index: usize) -> io::Result<Vec<u8>> {
        let ico = match &self.0 {
            Contents::Ico(bytes) if index == 0 => bytes.clone(),
            Contents::Ico(_) => return Err(invalid("no such icon")),
            Contents::Program(resources) => resources.ico(index)?,
        };
        if ico.len() as u64 > MAX_ICO_BYTES {
            return Err(invalid("icon too large"));
        }
        Ok(ico)
    }
}

fn read_whole(file: &File) -> io::Result<Vec<u8>> {
    let length = file.metadata()?.len();
    if length > MAX_ICO_BYTES {
        return Err(invalid("icon too large"));
    }
    read_at(file, 0, length as usize)
}

fn program_icons(path: &Path, file: File) -> io::Result<IconResources> {
    let icons = IconResources::read(file)?;
    match system_resource_file(path) {
        Some(moved) if icons.icon_count() == 0 => IconResources::read(File::open(moved)?),
        _ => Ok(icons),
    }
}

/// Windows keeps the icons of its own libraries in a separate file:
/// `System32\shell32.dll` has none, `SystemResources\shell32.dll.mun` has them.
fn system_resource_file(path: &Path) -> Option<PathBuf> {
    let windows = PathBuf::from(std::env::var_os("SystemRoot")?);
    let lower = |path: &Path| path.to_string_lossy().to_lowercase();
    if !Path::new(&lower(path)).starts_with(lower(&windows)) {
        return None;
    }
    let mut name = path.file_name()?.to_owned();
    name.push(".mun");
    let moved = windows.join("SystemResources").join(name);
    moved.is_file().then_some(moved)
}

/// Turns icons into bitmaps. Keep one while drawing many; it stays on its thread.
pub struct IconRenderer {
    wic: IWICImagingFactory,
    // Last, so that the factory is released while COM is still running.
    _apartment: Apartment,
}

impl IconRenderer {
    pub fn new() -> io::Result<Self> {
        let _apartment = Apartment::initialize()?;
        Ok(Self {
            wic: native::wic_factory()?,
            _apartment,
        })
    }

    /// The picture made for this size, or the next larger one scaled down. An
    /// icon that has only smaller pictures gives its largest, not enlarged.
    pub fn render(&self, ico: &[u8], pixels: u32) -> io::Result<IconBitmap> {
        let picture = ico::best_picture(ico, pixels).ok_or_else(|| invalid("not an icon"))?;
        let mut image = native::premultiplied(&self.wic, &self.decode(&picture)?)?;
        let [width, height] = native::image_size(&image)?;
        let side = width.max(height);
        if !(1..=MAX_FRAME_SIDE).contains(&side) {
            return Err(invalid("icon too large"));
        }
        if side > pixels {
            let shrink = |length: u32| (length * pixels / side).max(1);
            image = native::scaled_down(&self.wic, &image, [shrink(width), shrink(height)])?;
        }
        Ok(native::copy_bitmap(&image)?)
    }

    /// The first picture of an `.ico` file. It reads from `ico` when its pixels are copied.
    fn decode(&self, ico: &[u8]) -> io::Result<IWICBitmapSource> {
        // SAFETY: all objects stay on this thread, and `render`, the only
        // caller, keeps `ico` until it has released them.
        unsafe {
            let stream = self.wic.CreateStream()?;
            stream.InitializeFromMemory(ico)?;
            let decoder = self.wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            Ok(decoder.GetFrame(0)?.cast()?)
        }
    }
}

#[cfg(test)]
mod tests;
