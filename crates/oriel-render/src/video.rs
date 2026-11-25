//! Media device and a GPU-only bridge into the UI's D2D device.
use super::*;
use std::sync::atomic::AtomicU64;

#[derive(Clone)]
pub struct RenderDevice(ID3D11Device);

impl Gfx {
    pub fn video_device(&self) -> Option<RenderDevice> {
        self.resources.d3d.clone().map(RenderDevice)
    }

    pub fn owns_video_device(&self, device: &RenderDevice) -> bool {
        self.resources.d3d.as_ref() == Some(&device.0)
    }

    pub fn owns_video_surface(&self, surface: &VideoSurface) -> bool {
        self.owns_video_device(&surface.device)
    }

    pub fn open_video(&self, surface: Arc<VideoSurface>) -> Result<VideoBitmap> {
        if !self.owns_video_device(&surface.device) {
            return Err(Error::from_hresult(DXGI_ERROR_DEVICE_REMOVED));
        }
        let dc = self
            .resources
            .dc
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let dxgi: IDXGISurface = surface.local.cast()?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        // SAFETY: UI-owned context and a texture created on its D3D device.
        let bitmap = unsafe { dc.CreateBitmapFromDxgiSurface(&dxgi, Some(&props))? };
        Ok(VideoBitmap {
            surface,
            bitmap,
            copied: 0,
        })
    }
}

impl RenderDevice {
    /// Release deferred resources once the engine has stopped using this media device.
    pub fn trim_media_device(device: &ID3D11Device) {
        // SAFETY: the player's private context is no longer used by the Media Engine.
        unsafe {
            if let Ok(context) = device.GetImmediateContext() {
                context.ClearState();
                context.Flush();
            }
            if let Ok(dxgi) = device.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }

    /// Called on the player thread, only for video. Explicit adapter selection
    /// keeps the NT-handle sharing on the same GPU, even on hybrid systems.
    pub fn create_media_device(&self) -> Result<ID3D11Device> {
        let dxgi: IDXGIDevice = self.0.cast()?;
        let mut device = None;
        // SAFETY: owned, free-threaded D3D resources and writable device out pointer.
        unsafe {
            D3D11CreateDevice(
                &dxgi.GetAdapter()?,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device = device.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            let protection: ID3D11Multithread = device.cast()?;
            let _ = protection.SetMultithreadProtected(true);
            Ok(device)
        }
    }
}

/// Free-threaded resource references. Only the render thread copies into `local`.
pub struct VideoSurface {
    device: RenderDevice,
    shared: ID3D11Texture2D,
    local: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
    sequence: AtomicU64,
    pub size: [u32; 2],
    #[cfg(not(feature = "release"))]
    sample: Option<ID3D11Texture2D>,
}

pub struct VideoProducer {
    pub surface: Arc<VideoSurface>,
    output: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
}

impl VideoProducer {
    /// All D3D allocation/sharing work happens on the player thread.
    pub fn new(
        device: RenderDevice,
        media: &ID3D11Device,
        size: [u32; 2],
        sample: bool,
    ) -> Result<Self> {
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: size[0],
            Height: size[1],
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX)
                .0 as u32,
            ..Default::default()
        };
        let output = texture(media, &desc)?;
        let resource: IDXGIResource1 = output.cast()?;
        let render: ID3D11Device1 = device.0.cast()?;
        // SAFETY: unnamed, non-inheritable handle. Close it on both outcomes of Open.
        let shared: ID3D11Texture2D = unsafe {
            let handle = resource.CreateSharedHandle(
                None,
                (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                PCWSTR::null(),
            )?;
            let opened = render.OpenSharedResource1(handle);
            let _ = CloseHandle(handle);
            opened?
        };
        desc.MiscFlags = 0;
        let local = texture(&device.0, &desc)?;
        #[cfg(not(feature = "release"))]
        let sample = sample
            .then(|| {
                desc.Width = 1;
                desc.Height = 1;
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                texture(&device.0, &desc).ok()
            })
            .flatten();
        #[cfg(feature = "release")]
        let _ = sample;
        Ok(Self {
            mutex: output.cast()?,
            output,
            surface: Arc::new(VideoSurface {
                device,
                mutex: shared.cast()?,
                shared,
                local,
                sequence: AtomicU64::new(0),
                size,
                #[cfg(not(feature = "release"))]
                sample,
            }),
        })
    }

    /// The keyed mutex covers the transfer and sequence together. A busy reader
    /// drops this tick so the media thread can still service transport commands.
    pub fn transfer(&self, f: impl FnOnce(&ID3D11Texture2D) -> Result<bool>) -> Result<bool> {
        let Some(key) = SharedKey::try_acquire(&self.mutex)? else {
            return Ok(false);
        };
        let ready = f(&self.output)?;
        if ready {
            self.surface.sequence.fetch_add(1, Ordering::Release);
        }
        key.release()?;
        Ok(ready)
    }
}

fn texture(device: &ID3D11Device, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let mut output = None;
    // SAFETY: descriptor is fully initialized and output is live through the call.
    unsafe { device.CreateTexture2D(desc, None, Some(&mut output))? };
    output.ok_or_else(|| Error::from_hresult(E_FAIL))
}

struct SharedKey<'a>(Option<&'a IDXGIKeyedMutex>);

impl<'a> SharedKey<'a> {
    fn try_acquire(mutex: &'a IDXGIKeyedMutex) -> Result<Option<Self>> {
        // SAFETY: both devices use key zero and the call cannot wait. The vtable
        // preserves WAIT_TIMEOUT, which windows-rs would discard as success.
        let hr = unsafe { (mutex.vtable().AcquireSync)(mutex.as_raw(), 0, 0) };
        if hr == S_OK {
            Ok(Some(Self(Some(mutex))))
        } else if hr.0 == WAIT_TIMEOUT.0 as i32 {
            Ok(None)
        } else if hr.is_err() {
            Err(Error::from_hresult(hr))
        } else {
            Err(Error::from_hresult(E_FAIL))
        }
    }

    fn release(mut self) -> Result<()> {
        // SAFETY: this guard owns the key and releases it exactly once.
        unsafe { self.0.take().unwrap().ReleaseSync(0) }
    }
}

impl Drop for SharedKey<'_> {
    fn drop(&mut self) {
        if let Some(mutex) = self.0.take() {
            // SAFETY: release the acquired key when transfer/copy returned early.
            let _ = unsafe { mutex.ReleaseSync(0) };
        }
    }
}

pub struct VideoBitmap {
    surface: Arc<VideoSurface>,
    bitmap: ID2D1Bitmap1,
    copied: u64,
}

impl VideoBitmap {
    pub fn size(&self) -> [u32; 2] {
        self.surface.size
    }

    pub fn sequence(&self) -> u64 {
        self.copied
    }

    pub fn matches(&self, surface: &Arc<VideoSurface>) -> bool {
        Arc::ptr_eq(&self.surface, surface)
    }

    /// Copy while holding the shared key, then let D2D use the private texture
    /// after the key is released. Never wait for the producer or GPU on the UI thread.
    pub fn update(&mut self) -> Result<()> {
        let s = &self.surface;
        if s.sequence.load(Ordering::Acquire) == self.copied {
            return Ok(());
        }
        let Some(key) = SharedKey::try_acquire(&s.mutex)? else {
            return Ok(());
        };
        let sequence = s.sequence.load(Ordering::Acquire);
        // SAFETY: UI owns its immediate context. The key protects the source,
        // and both textures have the same format, sample count and dimensions.
        unsafe {
            s.device
                .0
                .GetImmediateContext()?
                .CopyResource(&s.local, &s.shared)
        };
        key.release()?;
        self.copied = sequence;
        Ok(())
    }

    #[cfg(not(feature = "release"))]
    pub fn request_pixel(&self) -> Result<bool> {
        let s = &self.surface;
        let Some(sample) = &s.sample else {
            return Ok(false);
        };
        let [x, y] = s.size.map(|side| side / 2);
        let pixel = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + 1,
            bottom: y + 1,
            back: 1,
        };
        // SAFETY: live UI-owned context and a one-texel staging destination.
        unsafe {
            s.device.0.GetImmediateContext()?.CopySubresourceRegion(
                sample,
                0,
                0,
                0,
                0,
                &s.local,
                0,
                Some(&pixel),
            )
        };
        Ok(true)
    }

    #[cfg(not(feature = "release"))]
    pub fn try_pixel(&self) -> Result<Option<[u8; 4]>> {
        let s = &self.surface;
        let Some(sample) = &s.sample else {
            return Ok(None);
        };
        // SAFETY: nonblocking staging map, read exactly one texel and unmap.
        unsafe {
            let context = s.device.0.GetImmediateContext()?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            match context.Map(
                sample,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut mapped),
            ) {
                Ok(()) => {
                    let bgra = mapped.pData.cast::<[u8; 4]>().read();
                    context.Unmap(sample, 0);
                    Ok(Some(bgra))
                }
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => Ok(None),
                Err(e) => Err(e),
            }
        }
    }
}

impl Frame<'_> {
    pub fn video(&self, video: &VideoBitmap, dest: [f32; 4]) -> bool {
        if video.sequence() == 0 {
            return false;
        }
        // SAFETY: both the bitmap and context belong to this render device.
        unsafe {
            self.dc.DrawBitmap(
                &video.bitmap,
                Some(&rect(dest)),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            )
        };
        true
    }
}
