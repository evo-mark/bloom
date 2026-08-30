//! GPU devices: VA-API for hardware decoding, Vulkan for libplacebo.

use ffmpeg::ffi;
use ffmpeg_next as ffmpeg;

/// A reference to an FFmpeg hardware device context.
pub(crate) struct HwDevice(*mut ffi::AVBufferRef);

// SAFETY: hardware device contexts are reference counted and thread safe;
// FFmpeg shares them between decoder and filter threads itself.
unsafe impl Send for HwDevice {}
unsafe impl Sync for HwDevice {}

impl std::fmt::Debug for HwDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HwDevice")
    }
}

impl HwDevice {
    fn new(kind: ffi::AVHWDeviceType) -> Result<Self, ffmpeg::Error> {
        let mut device = std::ptr::null_mut();
        // SAFETY: out-pointer to a fresh reference; default device, no options.
        let err = unsafe {
            ffi::av_hwdevice_ctx_create(
                &mut device,
                kind,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            )
        };
        if err < 0 || device.is_null() {
            return Err(ffmpeg::Error::from(err));
        }
        Ok(Self(device))
    }

    /// The GPU's video decoder (VA-API).
    pub(crate) fn vaapi() -> Option<Self> {
        Self::new(ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI)
            .inspect_err(|e| tracing::info!(error = %e, "no VA-API device: decoding on the CPU"))
            .ok()
    }

    /// A Vulkan device, for libplacebo.
    pub(crate) fn vulkan() -> Option<Self> {
        Self::new(ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN)
            .inspect_err(|e| tracing::info!(error = %e, "no Vulkan device for HDR tone mapping"))
            .ok()
    }

    /// A Vulkan device on the same GPU as this VA-API one: libplacebo can
    /// then read the decoder's frames where they are, without copying.
    pub(crate) fn derive_vulkan(&self) -> Option<Self> {
        let mut device = std::ptr::null_mut();
        // SAFETY: `self.0` is live; out-pointer to a fresh reference.
        let err = unsafe {
            ffi::av_hwdevice_ctx_create_derived(
                &mut device,
                ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN,
                self.0,
                0,
            )
        };
        if err < 0 || device.is_null() {
            tracing::info!(error = %ffmpeg::Error::from(err), "no Vulkan device sharing the video decoder's");
            return None;
        }
        Some(Self(device))
    }

    /// A new reference, for a codec or filter context to own.
    pub(crate) fn new_ref(&self) -> *mut ffi::AVBufferRef {
        // SAFETY: `self.0` is a live reference.
        unsafe { ffi::av_buffer_ref(self.0) }
    }
}

impl Drop for HwDevice {
    fn drop(&mut self) {
        // SAFETY: we own this reference.
        unsafe { ffi::av_buffer_unref(&mut self.0) };
    }
}

/// Let `ctx` (not yet opened) decode on `device`. Streams the GPU can't
/// decode (codec or profile) fall back to the CPU by themselves.
/// `extra_frames` more frames than decoding needs can be held elsewhere
/// (GPU frames come from a fixed pool).
///
/// # Safety
///
/// `ctx` must be a valid, unopened codec context.
pub(crate) unsafe fn use_vaapi(
    ctx: *mut ffi::AVCodecContext,
    device: &HwDevice,
    extra_frames: usize,
) {
    // SAFETY: per the caller; the context owns the new device reference.
    unsafe {
        (*ctx).hw_device_ctx = device.new_ref();
        (*ctx).get_format = Some(pick_vaapi);
        (*ctx).extra_hw_frames = extra_frames as i32;
    }
}

/// FFmpeg's format negotiation: VA-API surfaces if offered, else the
/// first software format. If VA-API then fails to set up (e.g. a profile
/// the GPU lacks), FFmpeg asks again without it.
unsafe extern "C" fn pick_vaapi(
    ctx: *mut ffi::AVCodecContext,
    formats: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    let mut p = formats;
    // SAFETY: FFmpeg passes a list ended by AV_PIX_FMT_NONE.
    unsafe {
        while *p != ffi::AVPixelFormat::AV_PIX_FMT_NONE {
            if *p == ffi::AVPixelFormat::AV_PIX_FMT_VAAPI {
                return *p;
            }
            p = p.add(1);
        }
        ffi::avcodec_default_get_format(ctx, formats)
    }
}

/// Whether `frame` is in GPU memory.
pub(crate) fn is_hw_frame(frame: &ffmpeg::frame::Video) -> bool {
    // SAFETY: valid frame.
    unsafe { !(*frame.as_ptr()).hw_frames_ctx.is_null() }
}

/// Copy a GPU frame into `out` in system memory (NV12 or P010), with its
/// timestamps, colour description and side data.
pub(crate) fn download(
    frame: &ffmpeg::frame::Video,
    out: &mut ffmpeg::frame::Video,
) -> Result<(), ffmpeg::Error> {
    // SAFETY: valid frames; `out` is reset first, so the transfer allocates
    // fresh buffers in the GPU's preferred download format.
    unsafe {
        ffi::av_frame_unref(out.as_mut_ptr());
        let err = ffi::av_hwframe_transfer_data(out.as_mut_ptr(), frame.as_ptr(), 0);
        if err < 0 {
            return Err(ffmpeg::Error::from(err));
        }
        let err = ffi::av_frame_copy_props(out.as_mut_ptr(), frame.as_ptr());
        if err < 0 {
            return Err(ffmpeg::Error::from(err));
        }
    }
    Ok(())
}
