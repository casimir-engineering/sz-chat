//! File previews as values (ADR 0008, PROTOCOL.md § Thumbnails; `service/thumbnails/szfriends_qoi.c`,
//! `szfriends_image.c`, `SZFriendsThumbnailCodec.m`): fitting what a platform renderer drew and encoding it as the QOI
//! that travels and the PNG this device shows; checking a friend's QOI and re-encoding it as a PNG. No image library:
//! what a friend sent is decoded by this bounds-checked decoder, strict where the reference decoder is lenient, and
//! views only ever load the PNG written here.

/// Pixels on the longer side.
pub const MAX_SIDE: u32 = 192;
/// Bytes of QOI: a THUMBNAIL frame with its id, width and height stays inside one session frame.
pub const MAX_BYTES: usize = 64_000;
/// No picture after this long means none.
pub const RENDER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
/// Longer sides tried after the first until the QOI fits.
const STEPS: [u32; 8] = [160, 128, 112, 96, 80, 64, 48, 32];

const HEADER: usize = 14;
const END: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];
/// The smallest stream that can hold a pixel: header, one opcode, end marker.
pub const QOI_MIN: usize = HEADER + 1 + END.len();

/// RGBA, 8 bits per channel, straight alpha, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Pixels {
    /// None unless `rgba` holds exactly width × height × 4 bytes and both sides are 1 to 4,096.
    pub fn new(rgba: Vec<u8>, width: u32, height: u32) -> Option<Self> {
        let fits = (1..=4096).contains(&width) && (1..=4096).contains(&height);
        (fits && rgba.len() == width as usize * height as usize * 4).then_some(Self { rgba, width, height })
    }
}

/// A finished preview: the QOI that travels and the PNG this device shows, from the same pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub qoi: Vec<u8>,
    pub png: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Rgba([u8; 4]);

fn hash(p: Rgba) -> usize {
    let [r, g, b, a] = p.0.map(usize::from);
    (r * 3 + g * 5 + b * 7 + a * 11) % 64
}

/// The size within a box of `max_side` on the longer side keeping the aspect ratio, never upscaled, never below 1.
pub fn fit_size(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    if width == 0 || height == 0 || max_side == 0 {
        return (u32::from(width != 0), u32::from(height != 0));
    }
    let longer = width.max(height);
    if longer <= max_side {
        return (width, height);
    }
    let scale =
        |side: u32| ((u64::from(side) * u64::from(max_side) + u64::from(longer) / 2) / u64::from(longer)).max(1);
    (scale(width) as u32, scale(height) as u32)
}

/// Area-average downscale, colours weighted by alpha so transparent pixels do not darken the edges they border.
fn downscale(src: &Pixels, width: u32, height: u32) -> Option<Pixels> {
    if width == 0 || height == 0 || width > src.width || height > src.height {
        return None;
    }
    let (sw, sh) = (src.width as u64, src.height as u64);
    let mut out = vec![0u8; width as usize * height as usize * 4];
    for dy in 0..u64::from(height) {
        let y0 = dy * sh / u64::from(height);
        let y1 = ((dy + 1) * sh / u64::from(height)).max(y0 + 1);
        for dx in 0..u64::from(width) {
            let x0 = dx * sw / u64::from(width);
            let x1 = ((dx + 1) * sw / u64::from(width)).max(x0 + 1);
            let (mut r, mut g, mut b, mut a, mut count) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * sw + x) * 4) as usize;
                    let px = &src.rgba[i..i + 4];
                    let alpha = u64::from(px[3]);
                    r += u64::from(px[0]) * alpha;
                    g += u64::from(px[1]) * alpha;
                    b += u64::from(px[2]) * alpha;
                    a += alpha;
                    count += 1;
                }
            }
            let o = ((dy * u64::from(width) + dx) * 4) as usize;
            if a == 0 {
                continue;
            }
            out[o] = ((r + a / 2) / a) as u8;
            out[o + 1] = ((g + a / 2) / a) as u8;
            out[o + 2] = ((b + a / 2) / a) as u8;
            out[o + 3] = ((a + count / 2) / count) as u8;
        }
    }
    Pixels::new(out, width, height)
}

/// QOI with `channels` in the header (3 when every pixel is opaque); None when it would exceed `limit` bytes.
pub fn qoi_encode(pixels: &Pixels, channels: u8, limit: usize) -> Option<Vec<u8>> {
    if !(channels == 3 || channels == 4) || limit < QOI_MIN {
        return None;
    }
    let budget = limit - END.len();
    let mut out = Vec::with_capacity(budget.min(pixels.rgba.len() + HEADER + END.len()));
    out.extend_from_slice(b"qoif");
    out.extend_from_slice(&pixels.width.to_be_bytes());
    out.extend_from_slice(&pixels.height.to_be_bytes());
    out.extend_from_slice(&[channels, 0]);
    let mut index = [Rgba([0; 4]); 64];
    let mut previous = Rgba([0, 0, 0, 255]);
    let mut run = 0u8;
    let count = pixels.rgba.len() / 4;
    let push = |out: &mut Vec<u8>, bytes: &[u8]| -> Option<()> {
        (out.len() + bytes.len() <= budget).then(|| out.extend_from_slice(bytes))
    };
    for i in 0..count {
        let c = &pixels.rgba[i * 4..i * 4 + 4];
        let px = Rgba([c[0], c[1], c[2], if channels == 4 { c[3] } else { 255 }]);
        let last = i + 1 == count;
        if px == previous {
            run += 1;
            if run == 62 || last {
                push(&mut out, &[0xc0 | (run - 1)])?;
                run = 0;
            }
            continue;
        }
        if run > 0 {
            push(&mut out, &[0xc0 | (run - 1)])?;
            run = 0;
        }
        let slot = hash(px);
        if index[slot] == px {
            push(&mut out, &[slot as u8])?;
        } else {
            index[slot] = px;
            let [r, g, b, a] = px.0;
            let [pr, pg, pb, pa] = previous.0;
            if a == pa {
                let vr = i32::from(r.wrapping_sub(pr) as i8);
                let vg = i32::from(g.wrapping_sub(pg) as i8);
                let vb = i32::from(b.wrapping_sub(pb) as i8);
                let (vg_r, vg_b) = (vr - vg, vb - vg);
                if (-2..2).contains(&vr) && (-2..2).contains(&vg) && (-2..2).contains(&vb) {
                    push(&mut out, &[(0x40 | ((vr + 2) << 4) | ((vg + 2) << 2) | (vb + 2)) as u8])?;
                } else if (-8..8).contains(&vg_r) && (-32..32).contains(&vg) && (-8..8).contains(&vg_b) {
                    push(&mut out, &[(0x80 | (vg + 32)) as u8, (((vg_r + 8) << 4) | (vg_b + 8)) as u8])?;
                } else {
                    push(&mut out, &[0xfe, r, g, b])?;
                }
            } else {
                push(&mut out, &[0xff, r, g, b, a])?;
            }
        }
        previous = px;
    }
    out.extend_from_slice(&END);
    Some(out)
}

/// The header alone, before anything is allocated: magic, sides 1 to the caps, 3 or 4 channels, colorspace 0 or 1.
fn qoi_header(data: &[u8], max_side: u32) -> Option<(u32, u32)> {
    if data.len() < QOI_MIN || &data[..4] != b"qoif" {
        return None;
    }
    let width = u32::from_be_bytes(data[4..8].try_into().ok()?);
    let height = u32::from_be_bytes(data[8..12].try_into().ok()?);
    let sides = (1..=max_side).contains(&width) && (1..=max_side).contains(&height);
    (sides && matches!(data[12], 3 | 4) && data[13] <= 1).then_some((width, height))
}

/// Strict decode: a stream ending early, a run past the last pixel, or anything but exactly the end marker after the
/// last opcode fails.
fn qoi_decode(data: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let count = width as usize * height as usize;
    let mut rgba = Vec::with_capacity(count * 4);
    let mut index = [Rgba([0; 4]); 64];
    let mut px = Rgba([0, 0, 0, 255]);
    let end = data.len() - END.len();
    let mut p = HEADER;
    let mut written = 0;
    while written < count {
        if p >= end {
            return None;
        }
        let b1 = data[p];
        p += 1;
        let mut run = 1;
        match b1 {
            0xfe => {
                let bytes = data.get(p..p + 3).filter(|_| end - p >= 3)?;
                px.0[..3].copy_from_slice(bytes);
                p += 3;
            }
            0xff => {
                let bytes = data.get(p..p + 4).filter(|_| end - p >= 4)?;
                px.0.copy_from_slice(bytes);
                p += 4;
            }
            _ => match b1 & 0xc0 {
                0x00 => px = index[usize::from(b1)],
                0x40 => {
                    px.0[0] = px.0[0].wrapping_add((b1 >> 4) & 3).wrapping_sub(2);
                    px.0[1] = px.0[1].wrapping_add((b1 >> 2) & 3).wrapping_sub(2);
                    px.0[2] = px.0[2].wrapping_add(b1 & 3).wrapping_sub(2);
                }
                0x80 => {
                    if end - p < 1 {
                        return None;
                    }
                    let b2 = data[p];
                    p += 1;
                    let vg = i32::from(b1 & 0x3f) - 32;
                    px.0[0] = (i32::from(px.0[0]) + vg - 8 + i32::from((b2 >> 4) & 0x0f)) as u8;
                    px.0[1] = (i32::from(px.0[1]) + vg) as u8;
                    px.0[2] = (i32::from(px.0[2]) + vg - 8 + i32::from(b2 & 0x0f)) as u8;
                }
                _ => {
                    run = usize::from(b1 & 0x3f) + 1;
                    if run > count - written {
                        return None;
                    }
                }
            },
        }
        index[hash(px)] = px;
        for _ in 0..run {
            rgba.extend_from_slice(&px.0);
        }
        written += run;
    }
    (p == end && data[end..] == END).then_some(rgba)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { 0xedb8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    crc ^ 0xffff_ffff
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// An 8-bit RGBA PNG with stored (uncompressed) deflate blocks and filter 0 on every row: about 148 KB at 192 × 192,
/// and an encoder small enough to read in one sitting.
pub fn png_encode(pixels: &Pixels) -> Vec<u8> {
    let row = pixels.width as usize * 4;
    let mut raw = Vec::with_capacity(pixels.height as usize * (row + 1));
    for line in pixels.rgba.chunks(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        let length = block.len() as u16;
        zlib.push(u8::from(i + 1 == blocks.len()));
        zlib.extend_from_slice(&length.to_le_bytes());
        zlib.extend_from_slice(&(!length).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&pixels.width.to_be_bytes());
    header.extend_from_slice(&pixels.height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn at_side(pixels: &Pixels, side: u32) -> Option<Thumbnail> {
    let (width, height) = fit_size(pixels.width, pixels.height, side);
    let scaled = if (width, height) == (pixels.width, pixels.height) {
        pixels.clone()
    } else {
        downscale(pixels, width, height)?
    };
    let opaque = scaled.rgba.chunks(4).all(|p| p[3] == 255);
    let qoi = qoi_encode(&scaled, if opaque { 3 } else { 4 }, MAX_BYTES)?;
    Some(Thumbnail { width, height, png: png_encode(&scaled), qoi })
}

/// Fits what a renderer drew to [`MAX_SIDE`] and encodes it, smaller sizes tried until the QOI fits [`MAX_BYTES`].
pub fn from_pixels(pixels: &Pixels) -> Option<Thumbnail> {
    let longer = pixels.width.max(pixels.height);
    at_side(pixels, MAX_SIDE).or_else(|| {
        // A step at or above the picture's own size would encode the same pixels again.
        STEPS.iter().filter(|step| **step < longer.min(MAX_SIDE)).find_map(|step| at_side(pixels, *step))
    })
}

/// A friend's QOI with the sides its frame declared, as PNG bytes for the cache; every bound is checked before the
/// pixels are allocated. The reason for the log otherwise.
pub fn png_from_received(qoi: &[u8], width: u64, height: u64) -> Result<(Vec<u8>, u32, u32), &'static str> {
    if qoi.len() < QOI_MIN || qoi.len() > MAX_BYTES {
        return Err("the preview's size is out of bounds");
    }
    let side = 1..=u64::from(MAX_SIDE);
    if !side.contains(&width) || !side.contains(&height) {
        return Err("the declared sides are out of bounds");
    }
    let (w, h) = qoi_header(qoi, MAX_SIDE).ok_or("not a QOI header within the limits")?;
    if (u64::from(w), u64::from(h)) != (width, height) {
        return Err("the QOI header disagrees with the declared size");
    }
    let rgba = qoi_decode(qoi, w, h).ok_or("malformed QOI")?;
    let pixels = Pixels::new(rgba, w, h).ok_or("malformed QOI")?;
    Ok((png_encode(&pixels), w, h))
}

/// Writes `png` into `directory` (made 0700, refused unless a real directory) under a fresh random name, created
/// exclusively without following a link and flushed. The new file's path.
pub fn write_file(png: &[u8], directory: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    match std::fs::create_dir(directory) {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700));
    }
    // A planted link would send pictures of a friend's documents somewhere else.
    if !std::fs::symlink_metadata(directory)?.is_dir() {
        return Err(std::io::Error::other("the thumbnail directory is not a directory"));
    }
    let path = directory.join(format!("{}.png", crate::store::new_identifier()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_CREAT | O_EXCL fails on any existing name, a link included, so nothing is followed.
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    let written = file.write_all(png).and_then(|()| file.sync_all());
    if let Err(error) = written {
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}
