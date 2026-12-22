//! File previews and pictures on macOS (glue.h; media.m): QuickLook draws a file's preview, ImageIO decodes and
//! re-encodes photos. What is done with the pixels and the JPEG (QOI, PNG, limits, files) is the Rust core's.

use std::ffi::{c_char, c_int, CStr, CString};
use std::path::Path;
use std::time::Duration;

mod ffi {
    use std::ffi::{c_char, c_int};

    extern "C" {
        pub fn szf_mac_thumbnail(
            path: *const c_char,
            type_identifier: *const c_char,
            max_side: u32,
            timeout_ms: u32,
            out: *mut u8,
            cap: usize,
            width: *mut u32,
            height: *mut u32,
        ) -> c_int;
        pub fn szf_mac_type_identifier(file_name: *const c_char, out: *mut c_char, cap: usize) -> c_int;
        pub fn szf_mac_picture_own(
            bytes: *const u8,
            length: usize,
            has_crop: c_int,
            x: f64,
            y: f64,
            side: f64,
            out: *mut u8,
            cap: usize,
            out_length: *mut usize,
        ) -> c_int;
        pub fn szf_mac_picture_received(
            bytes: *const u8,
            length: usize,
            out: *mut u8,
            cap: usize,
            out_length: *mut usize,
        ) -> c_int;
    }
}

/// A file's preview as QuickLook draws it: straight-alpha RGBA, width, height. `uniform_type` (a UTI) names the file's
/// type when its own name does not (a staged copy has no extension). None when QuickLook gives nothing within
/// `timeout` (the render is then cancelled).
pub fn thumbnail(
    path: &Path,
    uniform_type: Option<&str>,
    max_side: u32,
    timeout: Duration,
) -> Option<(Vec<u8>, u32, u32)> {
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let type_identifier = uniform_type.and_then(|t| CString::new(t).ok());
    let mut out = vec![0u8; max_side as usize * max_side as usize * 4];
    let (mut width, mut height) = (0u32, 0u32);
    let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: the strings are NUL-terminated and live across the call; `out` holds `cap` bytes; the glue writes at
    // most width * height * 4 <= cap bytes and the two sizes, and keeps no pointer after returning (a late QuickLook
    // answer is dropped under the glue's lock).
    let made = unsafe {
        ffi::szf_mac_thumbnail(
            path.as_ptr(),
            type_identifier.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()),
            max_side,
            timeout_ms,
            out.as_mut_ptr(),
            out.len(),
            &mut width,
            &mut height,
        )
    };
    if made != 1 || width == 0 || height == 0 {
        return None;
    }
    out.truncate(width as usize * height as usize * 4);
    Some((out, width, height))
}

/// The UTI a file name's extension declares ("public.jpeg" for "a.JPG").
pub fn type_identifier(file_name: &str) -> Option<String> {
    let name = CString::new(file_name).ok()?;
    let mut out = vec![0u8; 256];
    // SAFETY: `name` is NUL-terminated; `out` holds its length in bytes and the glue writes a NUL-terminated string
    // within it.
    let length = unsafe { ffi::szf_mac_type_identifier(name.as_ptr(), out.as_mut_ptr().cast::<c_char>(), out.len()) };
    if length <= 0 {
        return None;
    }
    // SAFETY: the glue wrote a NUL within `out`.
    let text = unsafe { CStr::from_ptr(out.as_ptr().cast::<c_char>()) };
    text.to_str().ok().map(str::to_owned)
}

/// Why a picture could not be made (`SZFriendsPictureFailure`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureFailure {
    CropOffImage,
    TooManyBytes,
    TooManyPixels,
    Bomb,
    Unreadable,
    ReceivedInvalid,
    Encode,
}

const OUTPUT_MAX: usize = 48 * 1024;

fn picture_result(code: c_int, mut out: Vec<u8>, length: usize) -> Result<Vec<u8>, PictureFailure> {
    match code {
        0 if length > 0 && length <= out.len() => {
            out.truncate(length);
            Ok(out)
        }
        1 => Err(PictureFailure::CropOffImage),
        2 => Err(PictureFailure::TooManyBytes),
        3 => Err(PictureFailure::TooManyPixels),
        4 => Err(PictureFailure::Bomb),
        5 => Err(PictureFailure::Unreadable),
        6 => Err(PictureFailure::ReceivedInvalid),
        _ => Err(PictureFailure::Encode),
    }
}

/// The person's own photo as their 256 x 256 JPEG: the square `crop` (x, y, side in displayed pixels) or the centred
/// largest square.
pub fn own_picture(bytes: &[u8], crop: Option<(f64, f64, f64)>) -> Result<Vec<u8>, PictureFailure> {
    let mut out = vec![0u8; OUTPUT_MAX];
    let mut length = 0usize;
    let (x, y, side) = crop.unwrap_or((0.0, 0.0, 0.0));
    // SAFETY: `bytes` and `out` are valid for their lengths; the glue writes at most `cap` bytes and the length.
    let code = unsafe {
        ffi::szf_mac_picture_own(
            bytes.as_ptr(),
            bytes.len(),
            c_int::from(crop.is_some()),
            x,
            y,
            side,
            out.as_mut_ptr(),
            out.len(),
            &mut length,
        )
    };
    picture_result(code, out, length)
}

/// A friend's picture, checked and re-encoded so the views only ever decode JPEGs this helper wrote.
pub fn received_picture(bytes: &[u8]) -> Result<Vec<u8>, PictureFailure> {
    let mut out = vec![0u8; OUTPUT_MAX];
    let mut length = 0usize;
    // SAFETY: as in own_picture.
    let code =
        unsafe { ffi::szf_mac_picture_received(bytes.as_ptr(), bytes.len(), out.as_mut_ptr(), out.len(), &mut length) };
    picture_result(code, out, length)
}
