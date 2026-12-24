//! Pictures (`avatars/`): set_picture's rules and words (`SZFriendsPictureIntent.m`, `SZFriendsPictureErrors.m`), a
//! friend's picture from their PROFILE, and the content-addressed `<state>/pictures/<sha256>.jpg` both are kept as.
//! Animals work everywhere. Photos are decoded and re-encoded by ImageIO on macOS (szfriends-helper-sys's media.m);
//! Android, iOS and Windows check and re-encode 256 × 256 JPEG avatars. Other targets fall back to initials.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use szfriends_core::intents::{IntentError, Wording};
use szfriends_core::presentation::AnimalSet;
use szfriends_core::store::sync_records::Picture as StoredPicture;
use szfriends_core::wire::{tag, Fields};

use super::intents::Answer;
use super::State;

/// What a person may choose (`SZFriendsPictureMaxInputBytes`), and its base64 length, checked before decoding.
const MAX_INPUT_BYTES: usize = 5 * 1024 * 1024;
const MAX_BASE64: usize = 4 * MAX_INPUT_BYTES.div_ceil(3);
/// What a stored picture may be (`SZFriendsPictureMaxOutputBytes`).
const MAX_OUTPUT_BYTES: usize = 48 * 1024;

/// Why set_picture refused, each with its words for the person (`SZFriendsPictureFailure`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Failure {
    Malformed(&'static str),
    AnimalUnavailable,
    CropOffImage,
    TooManyBytes(Option<String>),
    TooManyPixels,
    Bomb,
    Unreadable,
    NotAFile(String),
    FileMissing(String),
    /// Encoding or writing failed: the catalog's general words for `internal`.
    Internal,
    /// A photo where this helper has no way to decode one yet.
    #[cfg_attr(any(target_os = "macos", target_os = "android", target_os = "ios", windows), allow(dead_code))]
    Unavailable,
}

impl Failure {
    fn error(self) -> IntentError {
        let (code, field, message, path): (&'static str, Option<&'static str>, Option<&'static str>, Option<String>) =
            match self {
                Self::Malformed(field) => (
                    "invalid_field",
                    Some(field),
                    Some("Your picture couldn't be changed. Try choosing it again."),
                    None,
                ),
                Self::AnimalUnavailable => (
                    "invalid_field",
                    Some("picture.index"),
                    Some("That animal isn't available. Choose another one."),
                    None,
                ),
                Self::CropOffImage => (
                    "invalid_field",
                    Some("picture.crop"),
                    Some("The crop doesn't fit inside the picture. Adjust it and try again."),
                    None,
                ),
                Self::TooManyBytes(path) => {
                    ("picture_invalid", None, Some("This picture is over 5 MB. Choose a smaller one."), path)
                }
                Self::TooManyPixels => (
                    "picture_invalid",
                    None,
                    Some("This picture is too large. Choose one under 8,192 pixels on each side."),
                    None,
                ),
                Self::Bomb => {
                    ("picture_invalid", None, Some("This picture can't be used. Choose a different one."), None)
                }
                Self::Unreadable => (
                    "picture_invalid",
                    None,
                    Some("This file can't be read as a picture. Choose a JPEG, PNG or HEIC image."),
                    None,
                ),
                Self::NotAFile(path) => (
                    "picture_invalid",
                    None,
                    Some("This isn't a picture file. Choose a JPEG, PNG or HEIC image."),
                    Some(path),
                ),
                Self::FileMissing(path) => (
                    "file_missing",
                    None,
                    Some("This picture can't be opened. It may have been moved or deleted."),
                    Some(path),
                ),
                Self::Internal => ("internal", None, None, None),
                Self::Unavailable => ("unavailable", None, None, None),
            };
        let mut error = match field {
            Some(field) => IntentError::field(code, field),
            None => IntentError::new(code),
        };
        if let Some(path) = path {
            error.details.insert("path".into(), json!(path));
        }
        match message {
            Some(text) => error.worded(Wording::Fixed(text)),
            None => error,
        }
    }
}

/// A whole JSON number, as `SZFriendsIsWholeNumber` reads one (never a boolean).
fn whole(value: Option<&Value>) -> Option<f64> {
    let number = value?.as_f64()?;
    (number == number.floor() && number.abs() < 9_007_199_254_740_992.0).then_some(number)
}

/// Standard base64 with padding, nothing else accepted (`initWithBase64EncodedString:options:0`).
pub(super) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if bytes.len() % 4 != 0 {
        return None;
    }
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = index + 1 == bytes.len() / 4;
        let padding = chunk.iter().rev().take_while(|c| **c == b'=').count();
        if padding > 2 || (padding > 0 && !last) {
            return None;
        }
        let mut word = 0u32;
        for &c in &chunk[..4 - padding] {
            word = (word << 6) | value(c)?;
        }
        word <<= 6 * padding as u32;
        let decoded = [(word >> 16) as u8, (word >> 8) as u8, word as u8];
        out.extend_from_slice(&decoded[..3 - padding]);
    }
    Some(out)
}

/// A named photo, read once with its limits: never a pipe left waiting, a folder or a device, nor a file growing past
/// the limit while it is read (`SZFriendsPictureReadFile`).
fn read_file(path: &str) -> Result<Vec<u8>, Failure> {
    let file = open_without_waiting(Path::new(path)).map_err(|_| Failure::FileMissing(path.to_owned()))?;
    let metadata = file.metadata().map_err(|_| Failure::NotAFile(path.to_owned()))?;
    if !metadata.is_file() {
        return Err(Failure::NotAFile(path.to_owned()));
    }
    if metadata.len() > MAX_INPUT_BYTES as u64 {
        return Err(Failure::TooManyBytes(Some(path.to_owned())));
    }
    let mut data = Vec::new();
    file.take(MAX_INPUT_BYTES as u64 + 1).read_to_end(&mut data).map_err(|_| Failure::FileMissing(path.to_owned()))?;
    if data.len() > MAX_INPUT_BYTES {
        return Err(Failure::TooManyBytes(Some(path.to_owned())));
    }
    Ok(data)
}

#[cfg(unix)]
fn open_without_waiting(path: &Path) -> std::io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags};
    // O_NONBLOCK: opening a named pipe would otherwise wait for a writer forever and stall the helper.
    let fd = rustix::fs::open(path, OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK, Mode::empty())?;
    Ok(std::fs::File::from(fd))
}

#[cfg(not(unix))]
fn open_without_waiting(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// A re-encoded picture kept as `<sha256>.jpg`: an existing file with these exact bytes is the same picture; otherwise
/// written whole under a temporary name and renamed, so readers never see half a picture (`SZFriendsPictureStore`).
pub(crate) fn store_jpeg(jpeg: &[u8], directory: &Path) -> Option<StoredPicture> {
    if jpeg.is_empty() || jpeg.len() > MAX_OUTPUT_BYTES || !directory.is_absolute() {
        return None;
    }
    let digest = Sha256::digest(jpeg).to_vec();
    let path = directory.join(format!("{}.jpg", hex::encode(&digest)));
    let picture = StoredPicture::image(path.to_string_lossy().into_owned(), digest);
    create_private_directory(directory).ok()?;
    if std::fs::read(&path).is_ok_and(|existing| existing == jpeg) {
        return Some(picture);
    }
    let temporary = directory.join(format!(".picture-{}", szfriends_core::store::new_identifier()));
    let written = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(jpeg)?;
        file.sync_all()?;
        std::fs::rename(&temporary, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
        return None;
    }
    Some(picture)
}

fn create_private_directory(directory: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(directory)?;
    // A planted link would send pictures somewhere else.
    if !std::fs::symlink_metadata(directory)?.is_dir() {
        return Err(std::io::Error::other("not a directory"));
    }
    Ok(())
}

/// The person's own photo as their picture, or why not.
#[cfg(target_os = "macos")]
fn normalized_own(bytes: &[u8], crop: Option<(f64, f64, f64)>) -> Result<Vec<u8>, Failure> {
    use szfriends_helper_sys::macos::media::{own_picture, PictureFailure};
    own_picture(bytes, crop).map_err(|failure| match failure {
        PictureFailure::CropOffImage => Failure::CropOffImage,
        PictureFailure::TooManyBytes => Failure::TooManyBytes(None),
        PictureFailure::TooManyPixels => Failure::TooManyPixels,
        PictureFailure::Bomb => Failure::Bomb,
        PictureFailure::Unreadable | PictureFailure::ReceivedInvalid => Failure::Unreadable,
        PictureFailure::Encode => Failure::Internal,
    })
}

/// Android's picker already crops and rotates locally. Treat its JPEG just
/// like an incoming avatar. Reject large or progressive frames before pixel
/// allocation, and re-encode from pixels so no source metadata survives.
#[cfg(any(target_os = "android", target_os = "ios", windows, test))]
fn mobile_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    use jpeg_decoder::{CodingProcess, Decoder, PixelFormat};
    use jpeg_encoder::{ColorType, Encoder};
    const SIDE: u16 = 256;
    const PIXELS: usize = SIDE as usize * SIDE as usize;

    if bytes.len() > MAX_OUTPUT_BYTES || !bytes.starts_with(&[0xff, 0xd8]) || !bytes.ends_with(&[0xff, 0xd9]) {
        return None;
    }
    let mut input = bytes;
    let mut decoder = Decoder::new(&mut input);
    decoder.set_max_decoding_buffer_size(PIXELS * 3);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    if info.width != SIDE || info.height != SIDE || info.coding_process != CodingProcess::DctSequential {
        return None;
    }
    let color = match info.pixel_format {
        PixelFormat::L8 => ColorType::Luma,
        PixelFormat::RGB24 => ColorType::Rgb,
        _ => return None,
    };
    let pixels = decoder.decode().ok()?;
    if !input.is_empty() || pixels.len() != PIXELS * info.pixel_format.pixel_bytes() {
        return None;
    }
    for quality in [90, 82, 72, 60, 45] {
        let mut output = Vec::new();
        Encoder::new(&mut output, quality).encode(&pixels, SIDE, SIDE, color).ok()?;
        if output.len() <= MAX_OUTPUT_BYTES {
            return Some(output);
        }
    }
    None
}

/// The small picture an app made of a file it sends (`thumbnails.rs`): a baseline JPEG up to 512 pixels a side.
#[cfg(any(target_os = "android", target_os = "ios", test))]
#[cfg_attr(test, allow(dead_code))]
pub(super) fn small_jpeg(path: &Path) -> Option<szfriends_core::transfer::thumbnail::Thumbnail> {
    use jpeg_decoder::{Decoder, PixelFormat};
    use szfriends_core::transfer::thumbnail::{from_pixels, Pixels};
    const SIDE: u16 = 512;
    if std::fs::metadata(path).ok()?.len() > 512 * 1024 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut decoder = Decoder::new(bytes.as_slice());
    decoder.set_max_decoding_buffer_size(usize::from(SIDE).pow(2) * 3);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    if info.width > SIDE || info.height > SIDE {
        return None;
    }
    let pixels = decoder.decode().ok()?;
    let rgba = match info.pixel_format {
        PixelFormat::L8 => pixels.iter().flat_map(|l| [*l, *l, *l, 255]).collect(),
        PixelFormat::RGB24 => pixels.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        _ => return None,
    };
    from_pixels(&Pixels::new(rgba, info.width.into(), info.height.into())?)
}

#[cfg(test)]
mod android_picture_tests {
    use super::{mobile_jpeg, MAX_OUTPUT_BYTES};
    use jpeg_encoder::{ColorType, Encoder};

    fn photo(side: u16, progressive: bool, color: ColorType, channels: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = Encoder::new(&mut bytes, 90);
        encoder.set_progressive(progressive);
        encoder.add_app_segment(1, b"Exif\0\0private-location").unwrap();
        let data = vec![120; usize::from(side).pow(2) * channels];
        encoder.encode(&data, side, side, color).unwrap();
        bytes
    }

    #[test]
    fn normalizes_color_and_grayscale_without_metadata() {
        for (color, channels) in [(ColorType::Rgb, 3), (ColorType::Luma, 1)] {
            let source = photo(256, false, color, channels);
            let output = mobile_jpeg(&source).unwrap();
            assert!(source.windows(8).any(|v| v == b"location"));
            assert!(!output.windows(8).any(|v| v == b"location"));
            assert!(output.len() <= MAX_OUTPUT_BYTES);
            assert!(mobile_jpeg(&output).is_some());
        }
    }

    #[test]
    fn rejects_non_avatar_inputs_before_storage() {
        for source in [
            photo(257, false, ColorType::Rgb, 3),
            photo(256, true, ColorType::Rgb, 3),
            photo(256, false, ColorType::Cmyk, 4),
            vec![0xff, 0xd8, 0xff, 0xd9],
        ] {
            assert!(mobile_jpeg(&source).is_none());
        }
        let mut image = photo(256, false, ColorType::Rgb, 3);
        assert!(mobile_jpeg(&image[..image.len() - 2]).is_none());
        assert!(mobile_jpeg(&[image.as_slice(), image.as_slice()].concat()).is_none());
        image.resize(MAX_OUTPUT_BYTES + 1, 0);
        image.extend_from_slice(&[0xff, 0xd9]);
        assert!(mobile_jpeg(&image).is_none());
    }
}

/// A friend's photo checked and re-encoded; None draws their initials.
fn normalized_received(jpeg: &[u8]) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    return szfriends_helper_sys::macos::media::received_picture(jpeg).ok();
    #[cfg(any(target_os = "android", target_os = "ios", windows))]
    return mobile_jpeg(jpeg);
    #[cfg(not(any(target_os = "macos", target_os = "android", target_os = "ios", windows)))]
    {
        let _ = jpeg;
        None
    }
}

/// set_picture's object read in the Mac helper's order, the photo's bytes with it.
enum Choice {
    Animal(i64, i64),
    Image(Vec<u8>, Option<(f64, f64, f64)>),
}

fn parse_choice(picture: &Value) -> Result<Choice, Failure> {
    let Some(object) = picture.as_object() else { return Err(Failure::Malformed("picture")) };
    match object.get("kind").and_then(Value::as_str) {
        Some("animal") => {
            let set = whole(object.get("set")).ok_or(Failure::Malformed("picture.set"))?;
            let index = whole(object.get("index")).ok_or(Failure::Malformed("picture.index"))?;
            return Ok(Choice::Animal(set as i64, index as i64));
        }
        Some("image") => {}
        _ => return Err(Failure::Malformed("picture.kind")),
    }
    let (base64, path) = (object.get("data_base64"), object.get("path"));
    // Exactly one source: a photo is either uploaded or named, never both or neither.
    if base64.is_some() == path.is_some() {
        return Err(Failure::Malformed("picture"));
    }
    let crop = match object.get("crop") {
        None | Some(Value::Null) => None,
        Some(Value::Object(crop)) => {
            let x = whole(crop.get("x")).filter(|v| *v >= 0.0).ok_or(Failure::Malformed("picture.crop.x"))?;
            let y = whole(crop.get("y")).filter(|v| *v >= 0.0).ok_or(Failure::Malformed("picture.crop.y"))?;
            let side = whole(crop.get("side")).filter(|v| *v >= 1.0).ok_or(Failure::Malformed("picture.crop.side"))?;
            Some((x, y, side))
        }
        Some(_) => return Err(Failure::Malformed("picture.crop")),
    };
    let bytes = match (base64, path) {
        (Some(base64), _) => {
            let text = base64.as_str().ok_or(Failure::Malformed("picture.data_base64"))?;
            if text.len() > MAX_BASE64 {
                return Err(Failure::TooManyBytes(None));
            }
            base64_decode(text).ok_or(Failure::Malformed("picture.data_base64"))?
        }
        (None, Some(path)) => {
            let path =
                path.as_str().filter(|p| Path::new(p).is_absolute()).ok_or(Failure::Malformed("picture.path"))?;
            read_file(path)?
        }
        (None, None) => return Err(Failure::Malformed("picture")),
    };
    Ok(Choice::Image(bytes, crop))
}

impl State {
    /// set_picture (`intent_set_picture:`): an animal this app offers, or a photo cropped and re-encoded; then every
    /// friend hears it.
    pub(crate) fn set_picture(&mut self, picture: &Value) -> Answer {
        let chosen = self.chosen_picture(picture).map_err(Failure::error)?;
        self.store.set_profile_picture(&chosen).map_err(|_| IntentError::new("internal"))?;
        self.profile_changed();
        Ok(json!({}))
    }

    /// A photo the person chose for something of theirs, a group or a folder: cropped and re-encoded like their own.
    /// `None`: `{"kind":"none"}`, take the picture away.
    pub(crate) fn chosen_photo(&self, picture: &Value) -> Result<Option<StoredPicture>, IntentError> {
        match picture["kind"].as_str() {
            Some("none") => Ok(None),
            Some("image") => self.chosen_picture(picture).map(Some).map_err(Failure::error),
            _ => Err(IntentError::field("invalid_field", "picture.kind")),
        }
    }

    /// The same as another device sent it: never trusted, but checked and re-encoded.
    pub(crate) fn photo_received(&self, jpeg: &[u8]) -> Option<StoredPicture> {
        let small = (1..=MAX_OUTPUT_BYTES).contains(&jpeg.len());
        store_jpeg(&small.then(|| normalized_received(jpeg)).flatten()?, &self.picture_directory())
    }

    fn chosen_picture(&self, picture: &Value) -> Result<StoredPicture, Failure> {
        match parse_choice(picture)? {
            Choice::Animal(set, index) => {
                // A set newer than ours is a view from a newer build; indexes are permanent, so the index decides.
                let offered = AnimalSet::bundled().is_some_and(|animals| animals.offers(set, index));
                offered.then(|| StoredPicture::animal(set, index)).ok_or(Failure::AnimalUnavailable)
            }
            #[cfg(target_os = "macos")]
            Choice::Image(bytes, crop) => {
                let jpeg = normalized_own(&bytes, crop)?;
                store_jpeg(&jpeg, &self.picture_directory()).ok_or(Failure::Internal)
            }
            #[cfg(any(target_os = "android", target_os = "ios", windows))]
            Choice::Image(bytes, crop) => {
                // Never silently publish pixels outside the user's chosen crop.
                if crop.is_some_and(|rect| rect != (0.0, 0.0, 256.0)) {
                    return Err(Failure::CropOffImage);
                }
                let jpeg = mobile_jpeg(&bytes).ok_or(Failure::Unreadable)?;
                store_jpeg(&jpeg, &self.picture_directory()).ok_or(Failure::Internal)
            }
            #[cfg(not(any(target_os = "macos", target_os = "android", target_os = "ios", windows)))]
            Choice::Image(..) => Err(Failure::Unavailable),
        }
    }

    fn picture_directory(&self) -> PathBuf {
        let directory = self.store.picture_directory();
        std::path::absolute(&directory).unwrap_or(directory)
    }

    /// A friend's picture as their PROFILE gave it (`updatePerson:withProfile:`): their animal, stored even when this
    /// copy lacks it (it draws as initials until an update brings it); their photo, never trusted as sent but checked
    /// and re-encoded; otherwise none.
    pub(crate) fn picture_from_profile(&self, fields: &Fields) -> StoredPicture {
        let number = |tag: u8| {
            let bytes = fields.get(&tag).filter(|b| b.len() == 2)?;
            Some(i64::from(u16::from_be_bytes([bytes[0], bytes[1]])))
        };
        if let (Some(set), Some(index)) = (number(tag::PICTURE_SET), number(tag::PICTURE_INDEX)) {
            return StoredPicture::animal(set, index);
        }
        let stored = fields
            .get(&tag::DATA)
            .and_then(|jpeg| normalized_received(jpeg))
            .and_then(|jpeg| store_jpeg(&jpeg, &self.picture_directory()));
        stored.unwrap_or_else(StoredPicture::placeholder)
    }

    /// A friend's or requester's picture saved after their row: true when it changed.
    pub(crate) fn save_profile_picture_of(&mut self, conversation_id: &str, picture: &StoredPicture) -> bool {
        self.store.set_person_picture(conversation_id, picture).unwrap_or(false)
    }
}
