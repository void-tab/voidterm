//! Kitty graphics: image storage, pixels, animation, and the PNG decoder.
//!
//! The render state's image list says where to draw each placement; this
//! module reads the pixels those placements name. Nothing here knows where an
//! image goes: that belongs to [`RenderState::begin_images`](crate::RenderState::begin_images).
//!
//! libghostty-vt decodes PNG payloads through an embedder callback. The
//! callback is installed once per process, before the first terminal exists.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::{ffi::c_void, marker::PhantomData, mem::MaybeUninit, ptr, slice, sync::Once};

use vtsys::{
    GhosttyAllocator, GhosttyKittyGraphics,
    GhosttyKittyGraphicsData_GHOSTTY_KITTY_GRAPHICS_DATA_GENERATION as DATA_GENERATION,
    GhosttyKittyGraphicsImage,
    GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_EXPECTED_LEN as IMAGE_EXPECTED_LEN,
    GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_FORMAT as IMAGE_FORMAT,
    GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_GENERATION as IMAGE_GENERATION,
    GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_HEIGHT as IMAGE_HEIGHT,
    GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_ID as IMAGE_ID,
    GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_NUMBER as IMAGE_NUMBER,
    GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_PIXELS as IMAGE_PIXELS,
    GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_WIDTH as IMAGE_WIDTH,
    GhosttyKittyImageFormat_GHOSTTY_KITTY_IMAGE_FORMAT_GRAY as FORMAT_GRAY,
    GhosttyKittyImageFormat_GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA as FORMAT_GRAY_ALPHA,
    GhosttyKittyImageFormat_GHOSTTY_KITTY_IMAGE_FORMAT_RGB as FORMAT_RGB,
    GhosttyKittyImageFormat_GHOSTTY_KITTY_IMAGE_FORMAT_RGBA as FORMAT_RGBA,
    GhosttyResult_GHOSTTY_NO_VALUE as NO_VALUE, GhosttyResult_GHOSTTY_SUCCESS as SUCCESS,
    GhosttyString, GhosttySysImage,
    GhosttySysOption_GHOSTTY_SYS_OPT_DECODE_PNG as SYS_OPT_DECODE_PNG,
};

use crate::{
    error::{Result, VtError, check},
    handle::guard_ffi,
    terminal::{KITTY_STORAGE_BYTES, Terminal},
};

/// Pixel layout of a stored image.
///
/// PNG payloads are decoded before storage, so a stored image is never PNG.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Rgb,
    Rgba,
    GrayAlpha,
    Gray,
}

impl ImageFormat {
    /// Bytes one pixel takes in this format.
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb => 3,
            Self::Rgba => 4,
            Self::GrayAlpha => 2,
            Self::Gray => 1,
        }
    }

    fn from_raw(raw: u32) -> Result<Self> {
        match raw {
            FORMAT_RGB => Ok(Self::Rgb),
            FORMAT_RGBA => Ok(Self::Rgba),
            FORMAT_GRAY_ALPHA => Ok(Self::GrayAlpha),
            FORMAT_GRAY => Ok(Self::Gray),
            other => Err(VtError::Unsupported(other as i32)),
        }
    }
}

/// A borrowed handle to a terminal's Kitty graphics storage.
///
/// The handle is valid until the terminal is next modified. The mutable borrow
/// of the terminal enforces that: no other terminal call, and no second
/// graphics handle, can exist while this one does.
pub struct Graphics<'a> {
    raw: GhosttyKittyGraphics,
    _terminal: PhantomData<&'a mut Terminal>,
}

impl<'a> Graphics<'a> {
    pub(crate) fn new(raw: GhosttyKittyGraphics) -> Self {
        Self {
            raw,
            _terminal: PhantomData,
        }
    }

    /// A value that changes whenever an image is sent, replaced, placed, or
    /// deleted. Zero means the storage has never held an image.
    ///
    /// Use it to tell that the storage changed without reading it. It does not
    /// change when the viewport moves, and an animation frame is tracked by the
    /// image's own [`Image::generation`].
    pub fn generation(&self) -> Result<u64> {
        self.get(DATA_GENERATION, 0)
    }

    /// Advance playing animations to `now_ms` and return the time the next
    /// frame is due, on the same clock.
    ///
    /// `now_ms` must come from one clock for the lifetime of the terminal: the
    /// UI uses milliseconds since process start. `None` means nothing is
    /// playing and no redraw is needed for animation.
    pub fn animation_tick(&mut self, now_ms: u64) -> Result<Option<u64>> {
        let mut next = 0_u64;
        // SAFETY: the handle is live and `next` is a valid out-pointer.
        let code =
            unsafe { vtsys::ghostty_kitty_graphics_animation_tick(self.raw, now_ms, &mut next) };
        match code {
            SUCCESS => Ok(Some(next)),
            NO_VALUE => Ok(None),
            other => {
                check(other)?;
                unreachable!("check returned Ok for a non-success code")
            }
        }
    }

    /// Look up an image by its Kitty image ID.
    pub fn image(&self, id: u32) -> Option<Image<'_>> {
        // SAFETY: the handle is live; a null result means there is no such image.
        let raw = unsafe { vtsys::ghostty_kitty_graphics_image(self.raw, id) };
        (!raw.is_null()).then_some(Image {
            raw,
            _graphics: PhantomData,
        })
    }

    fn get<T>(&self, data: vtsys::GhosttyKittyGraphicsData, initial: T) -> Result<T> {
        let mut out = MaybeUninit::new(initial);
        // SAFETY: the handle is live, `data` names a value of type `T`, and
        // `out` is a writable `T`; `initial` keeps it valid until overwritten.
        check(unsafe {
            vtsys::ghostty_kitty_graphics_get(self.raw, data, out.as_mut_ptr().cast())
        })?;
        // SAFETY: the call succeeded, so the library wrote a valid `T`.
        Ok(unsafe { out.assume_init() })
    }
}

/// One image in a terminal's Kitty graphics storage.
pub struct Image<'a> {
    raw: GhosttyKittyGraphicsImage,
    _graphics: PhantomData<&'a ()>,
}

impl Image<'_> {
    /// The Kitty image ID.
    pub fn id(&self) -> Result<u32> {
        self.get(IMAGE_ID, 0)
    }

    /// The Kitty image number, when the program used one instead of an ID.
    pub fn number(&self) -> Result<u32> {
        self.get(IMAGE_NUMBER, 0)
    }

    /// Image width in pixels.
    pub fn width(&self) -> Result<u32> {
        self.get(IMAGE_WIDTH, 0)
    }

    /// Image height in pixels.
    pub fn height(&self) -> Result<u32> {
        self.get(IMAGE_HEIGHT, 0)
    }

    /// The pixel layout of [`pixels`](Self::pixels).
    pub fn format(&self) -> Result<ImageFormat> {
        ImageFormat::from_raw(self.get::<u32>(IMAGE_FORMAT, 0)?)
    }

    /// A value that changes whenever this image's pixels may have changed,
    /// including when an animation moves to a new frame.
    pub fn generation(&self) -> Result<u64> {
        self.get(IMAGE_GENERATION, 0)
    }

    /// The exact byte length of the pixel data, available even before the
    /// pixels have arrived.
    pub fn pixel_len(&self) -> Result<usize> {
        self.get(IMAGE_EXPECTED_LEN, 0)
    }

    /// The decoded, uncompressed pixel data, in [`format`](Self::format).
    ///
    /// The slice points into memory the terminal owns and is valid until the
    /// terminal is next modified, which the borrow enforces.
    ///
    /// [`VtError::NoValue`] means the image's pixels have not arrived yet.
    pub fn pixels(&self) -> Result<&[u8]> {
        let mut raw = GhosttyString {
            ptr: ptr::null(),
            len: 0,
        };
        // SAFETY: the image handle is live and `raw` is a valid out-pointer.
        check(unsafe {
            vtsys::ghostty_kitty_graphics_image_get(
                self.raw,
                IMAGE_PIXELS,
                ptr::from_mut(&mut raw).cast(),
            )
        })?;
        if raw.len == 0 {
            return Ok(&[]);
        }
        if raw.ptr.is_null() {
            return Err(VtError::InvalidValue);
        }
        // SAFETY: the library reports `raw.len` valid bytes at `raw.ptr`; the
        // borrow of `self` keeps the terminal that owns them alive.
        Ok(unsafe { slice::from_raw_parts(raw.ptr, raw.len) })
    }

    fn get<T>(&self, data: vtsys::GhosttyKittyGraphicsImageData, initial: T) -> Result<T> {
        let mut out = MaybeUninit::new(initial);
        // SAFETY: the image handle is live, `data` names a value of type `T`,
        // and `out` is a writable `T`.
        check(unsafe {
            vtsys::ghostty_kitty_graphics_image_get(self.raw, data, out.as_mut_ptr().cast())
        })?;
        // SAFETY: the call succeeded, so the library wrote a valid `T`.
        Ok(unsafe { out.assume_init() })
    }
}

/// Install libghostty-vt's process-global system callbacks.
///
/// Called before the first terminal is created. The PNG decoder is what makes
/// the Kitty graphics protocol accept the format every client actually sends;
/// without it PNG payloads are rejected before an image is stored.
pub(crate) fn init() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let decoder: PngDecodeFn = decode_png;
        // SAFETY: `ghostty_sys_set` takes the callback by value as a void
        // pointer, as its C examples do; the function has `'static` lifetime.
        let code = unsafe {
            vtsys::ghostty_sys_set(SYS_OPT_DECODE_PNG, decoder as *const () as *const c_void)
        };
        if let Err(error) = check(code) {
            tracing::warn!(%error, "vt: could not install the PNG decoder");
        }
    });
}

type PngDecodeFn = unsafe extern "C" fn(
    *mut c_void,
    *const GhosttyAllocator,
    *const u8,
    usize,
    *mut GhosttySysImage,
) -> bool;

/// The PNG callback libghostty-vt calls when a program sends a PNG image.
///
/// The library zeroes `out` and hands over its allocator; on success the
/// library takes ownership of the buffer and frees it with the same allocator.
unsafe extern "C" fn decode_png(
    userdata: *mut c_void,
    allocator: *const GhosttyAllocator,
    data: *const u8,
    data_len: usize,
    out: *mut GhosttySysImage,
) -> bool {
    // A panic must not unwind into C.
    guard_ffi("kitty PNG decode", || {
        // SAFETY: the library passes a valid PNG buffer for the call, and
        // `out` points at a zeroed GhosttySysImage.
        unsafe { decode_png_into(userdata, allocator, data, data_len, out) }
    })
    .unwrap_or(false)
}

/// Decode a PNG into an RGBA buffer allocated by libghostty-vt's allocator.
///
/// # Safety
///
/// `data` must point at `data_len` readable bytes, `out` at a zeroed
/// `GhosttySysImage`, and `allocator` must be one libghostty-vt handed to this
/// callback.
unsafe fn decode_png_into(
    _userdata: *mut c_void,
    allocator: *const GhosttyAllocator,
    data: *const u8,
    data_len: usize,
    out: *mut GhosttySysImage,
) -> bool {
    if allocator.is_null() || data.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: the callback contract above guarantees these ranges.
    let bytes = unsafe { slice::from_raw_parts(data, data_len) };

    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // ALPHA expands gray, RGB, and palette images to an alpha channel;
    // normalize_to_color8 expands sub-byte samples and strips 16-bit ones.
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = match decoder.read_info() {
        Ok(reader) => reader,
        Err(_) => return false,
    };
    let (width, height) = reader.info().size();
    let Some(pixels) = (width as usize).checked_mul(height as usize) else {
        return false;
    };
    if pixels == 0 {
        return false;
    }
    let Some(rgba_len) = pixels.checked_mul(4) else {
        return false;
    };
    if rgba_len > isize::MAX as usize {
        return false;
    }
    // The terminal rejects an image that would not fit its storage anyway.
    // Refusing it here keeps a tiny PNG that declares a huge size from making
    // the decoder allocate it first.
    if rgba_len as u64 > KITTY_STORAGE_BYTES {
        return false;
    }

    // SAFETY: the allocator is the one the library passed us.
    let buffer = unsafe { vtsys::ghostty_alloc(allocator, rgba_len) };
    if buffer.is_null() {
        return false;
    }
    // SAFETY: `ghostty_alloc` returned `rgba_len` writable bytes.
    let target = unsafe { slice::from_raw_parts_mut(buffer, rgba_len) };

    let decoded = (|| -> Option<()> {
        let info = reader.next_frame(target).ok()?;
        match info.color_type {
            png::ColorType::Rgba => {}
            png::ColorType::GrayscaleAlpha => {
                // The decoder wrote two bytes per pixel at the front of the
                // buffer. Expand backwards so no pixel is overwritten before
                // it is read.
                for index in (0..pixels).rev() {
                    let gray = target[index * 2];
                    let alpha = target[index * 2 + 1];
                    target[index * 4] = gray;
                    target[index * 4 + 1] = gray;
                    target[index * 4 + 2] = gray;
                    target[index * 4 + 3] = alpha;
                }
            }
            _ => return None,
        }
        Some(())
    })();

    if decoded.is_none() {
        // SAFETY: the buffer came from this allocator with this length, and
        // the library did not take ownership.
        unsafe { vtsys::ghostty_free(allocator, buffer, rgba_len) };
        return false;
    }

    // SAFETY: `out` is the zeroed struct the library passed to the callback.
    unsafe {
        (*out).width = width;
        (*out).height = height;
        (*out).data = buffer;
        (*out).data_len = rgba_len;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_name_their_pixel_width() {
        assert_eq!(ImageFormat::Rgb.bytes_per_pixel(), 3);
        assert_eq!(ImageFormat::Rgba.bytes_per_pixel(), 4);
        assert_eq!(ImageFormat::GrayAlpha.bytes_per_pixel(), 2);
        assert_eq!(ImageFormat::Gray.bytes_per_pixel(), 1);
    }
}
