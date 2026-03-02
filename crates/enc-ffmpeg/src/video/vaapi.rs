/// VAAPI hardware encoding support — device context, frame context, and frame upload.
///
/// VAAPI encoders require frames in `AV_PIX_FMT_VAAPI` (hardware surfaces),
/// not regular pixel formats like NV12. The flow is:
///   1. Create a VAAPI device context (opens /dev/dri/renderD128)
///   2. Create a hardware frames context (pool of VAAPI surfaces)
///   3. Attach the frames context to the encoder before opening
///   4. For each frame: upload NV12 → VAAPI surface, then send to encoder
use std::ptr;

use ffmpeg::{format, frame, Error as FfmpegError};
use tracing::{debug, info, warn};

/// Wraps an `AVBufferRef*` for the VAAPI device context.
/// Responsible for cleanup on drop.
pub struct VaapiDeviceCtx {
    ptr: *mut ffmpeg::ffi::AVBufferRef,
}

impl VaapiDeviceCtx {
    /// Open the default VAAPI render device (typically /dev/dri/renderD128).
    pub fn new() -> Result<Self, FfmpegError> {
        let mut device_ref: *mut ffmpeg::ffi::AVBufferRef = ptr::null_mut();

        let ret = unsafe {
            ffmpeg::ffi::av_hwdevice_ctx_create(
                &mut device_ref,
                ffmpeg::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
                ptr::null(),      // default device
                ptr::null_mut(),  // no options
                0,                // no flags
            )
        };

        if ret < 0 {
            warn!(ret, "Failed to create VAAPI device context");
            return Err(FfmpegError::from(ret));
        }

        info!("VAAPI device context created successfully");
        Ok(Self { ptr: device_ref })
    }

    /// Raw pointer to the device buffer ref (for creating frames context).
    pub fn as_ptr(&self) -> *mut ffmpeg::ffi::AVBufferRef {
        self.ptr
    }
}

impl Drop for VaapiDeviceCtx {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { ffmpeg::ffi::av_buffer_unref(&mut self.ptr) };
        }
    }
}

/// Wraps an `AVBufferRef*` for the VAAPI frames context.
/// Holds the pool of hardware surfaces used by the encoder.
pub struct VaapiFramesCtx {
    ptr: *mut ffmpeg::ffi::AVBufferRef,
}

impl VaapiFramesCtx {
    /// Allocate a VAAPI frames context for the given dimensions.
    /// `sw_format` is the software pixel format the surfaces will hold (usually NV12).
    pub fn new(
        device: &VaapiDeviceCtx,
        width: u32,
        height: u32,
        sw_format: format::Pixel,
        initial_pool_size: i32,
    ) -> Result<Self, FfmpegError> {
        let frames_ref = unsafe { ffmpeg::ffi::av_hwframe_ctx_alloc(device.as_ptr()) };
        if frames_ref.is_null() {
            warn!("Failed to allocate VAAPI frames context");
            return Err(FfmpegError::Bug);
        }

        // Configure the frames context
        unsafe {
            let frames_ctx =
                (*frames_ref).data as *mut ffmpeg::ffi::AVHWFramesContext;
            (*frames_ctx).format = ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_VAAPI;
            (*frames_ctx).sw_format = sw_format.into();
            (*frames_ctx).width = width as i32;
            (*frames_ctx).height = height as i32;
            (*frames_ctx).initial_pool_size = initial_pool_size;
        }

        let ret = unsafe { ffmpeg::ffi::av_hwframe_ctx_init(frames_ref) };
        if ret < 0 {
            unsafe { ffmpeg::ffi::av_buffer_unref(&mut (frames_ref as *mut _)) };
            warn!(ret, "Failed to initialize VAAPI frames context");
            return Err(FfmpegError::from(ret));
        }

        debug!(
            width,
            height,
            pool_size = initial_pool_size,
            "VAAPI frames context initialized"
        );
        Ok(Self { ptr: frames_ref })
    }

    /// Create a new ref to attach to the encoder's hw_frames_ctx.
    /// The encoder takes ownership of the ref, so we create a new one each time.
    pub fn new_ref(&self) -> Result<*mut ffmpeg::ffi::AVBufferRef, FfmpegError> {
        let r = unsafe { ffmpeg::ffi::av_buffer_ref(self.ptr) };
        if r.is_null() {
            return Err(FfmpegError::Bug);
        }
        Ok(r)
    }

    /// Allocate a hardware frame from this context's surface pool.
    pub fn get_hw_frame(&self) -> Result<frame::Video, FfmpegError> {
        let mut hw_frame = frame::Video::empty();
        let ret = unsafe {
            ffmpeg::ffi::av_hwframe_get_buffer(self.ptr, hw_frame.as_mut_ptr(), 0)
        };
        if ret < 0 {
            return Err(FfmpegError::from(ret));
        }
        Ok(hw_frame)
    }
}

impl Drop for VaapiFramesCtx {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { ffmpeg::ffi::av_buffer_unref(&mut self.ptr) };
        }
    }
}

/// Upload a software frame (NV12) to a VAAPI hardware surface.
pub fn upload_to_vaapi(
    frames_ctx: &VaapiFramesCtx,
    sw_frame: &frame::Video,
) -> Result<frame::Video, FfmpegError> {
    let mut hw_frame = frames_ctx.get_hw_frame()?;

    let ret = unsafe {
        ffmpeg::ffi::av_hwframe_transfer_data(hw_frame.as_mut_ptr(), sw_frame.as_ptr(), 0)
    };
    if ret < 0 {
        return Err(FfmpegError::from(ret));
    }

    // Copy metadata (pts, etc.)
    hw_frame.set_pts(sw_frame.pts());

    Ok(hw_frame)
}
