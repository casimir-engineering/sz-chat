//! Validate bounded access-unit framing before handing bytes to a platform decoder.
//! Encoders use one progressive, low-delay layer, with parameter sets on every random access frame.
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(super) enum Codec {
    Avc = 1,
    Hevc = 2,
    Av1 = 4,
}
impl Codec {
    pub fn name(self) -> &'static str {
        match self {
            Self::Avc => "avc",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }
    fn select(mask: u8) -> Option<Self> {
        [Self::Av1, Self::Hevc, Self::Avc].into_iter().find(|c| mask & *c as u8 != 0)
    }
    fn mask(v: &Value) -> u8 {
        let mut mask = 0;
        for name in v.as_array().into_iter().flatten().take(16) {
            mask |= match name.as_str() {
                Some("avc") => 1,
                Some("hevc") => 2,
                Some("av1") => 4,
                _ => 0,
            };
        }
        mask
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Caps {
    pub enc: u8,
    pub dec: u8,
    pub v2: bool,
}
impl Caps {
    pub const LEGACY: Self = Self { enc: 1, dec: 1, v2: false };
    pub fn local(v: &Value) -> Self {
        if v.get("video_encoders").is_none() && v.get("video_decoders").is_none() {
            return Self::LEGACY;
        }
        Self { enc: Codec::mask(&v["video_encoders"]), dec: Codec::mask(&v["video_decoders"]), v2: true }
    }
    pub fn select(self, peer: Self) -> Option<Codec> {
        Codec::select(self.enc & peer.dec)
    }
}

type Size = (u16, u16);
fn size(w: u32, h: u32) -> Option<Size> {
    (w.min(h) >= 2 && w.max(h) <= 1920 && w.min(h) <= 1080).then_some((w as u16, h as u16))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Format {
    pub codec: Codec,
    pub width: u16,
    pub height: u16,
    pub key: bool,
}
impl Format {
    pub fn write(self, dst: &mut Vec<u8>) {
        dst.push(self.codec as u8 | if self.key { 128 } else { 0 });
        dst.extend_from_slice(&self.width.to_be_bytes());
        dst.extend_from_slice(&self.height.to_be_bytes());
    }
    pub fn read(data: &[u8], codec: Codec) -> Option<Self> {
        let &[flags, a, b, c, d] = data else { return None };
        if flags & 127 != codec as u8 {
            return None;
        }
        let (width, height) = size(u16::from_be_bytes([a, b]).into(), u16::from_be_bytes([c, d]).into())?;
        Some(Self { codec, width, height, key: flags & 128 != 0 })
    }
    pub fn matches(self, v: &Value) -> bool {
        v["video_codec"] == self.codec.name()
            && v["video_key"] == self.key
            && v["video_width"].as_u64() == Some(self.width.into())
            && v["video_height"].as_u64() == Some(self.height.into())
    }
    pub fn validate(codec: Codec, data: &[u8], prior: Option<Self>) -> Option<Self> {
        if data.len() < 5 || data.len() > super::MAX {
            return None;
        }
        let dimensions = match codec {
            Codec::Av1 => av1(data)?,
            _ => annex_b(data, codec == Codec::Hevc)?,
        };
        if let Some((width, height)) = dimensions {
            Some(Self { codec, width, height, key: true })
        } else {
            Some(Self { key: false, ..prior.filter(|p| p.codec == codec)? })
        }
    }
}

struct Bits<'a>(&'a [u8], usize);
impl Bits<'_> {
    fn n(&mut self, n: usize) -> Option<u32> {
        if n > 32 || self.1 + n > self.0.len() * 8 {
            return None;
        }
        let mut value = 0;
        for _ in 0..n {
            value = (value << 1) | u32::from((self.0[self.1 / 8] >> (7 - self.1 % 8)) & 1);
            self.1 += 1;
        }
        Some(value)
    }
    fn ue(&mut self) -> Option<u32> {
        let mut n = 0;
        while self.n(1)? == 0 {
            n += 1;
            if n > 23 {
                return None;
            }
        }
        Some((1 << n) - 1 + self.n(n)?)
    }
}

fn sps(bytes: &[u8], hevc: bool) -> Option<Size> {
    if bytes.len() > 4096 {
        return None;
    }
    let mut rbsp = Vec::with_capacity(bytes.len());
    for (i, &b) in bytes.iter().enumerate() {
        if b == 3 && i >= 2 && bytes[i - 2..i] == [0, 0] {
            continue;
        }
        rbsp.push(b);
    }
    let mut bits = Bits(&rbsp, 0);
    let (w, h) = if hevc {
        bits.n(4)?;
        let layers = bits.n(3)? as usize;
        if layers > 6 || bits.n(1)? == 0 && layers == 0 {
            return None;
        }
        // profile_tier_level, including any temporal sub-layer descriptors.
        bits.n(3)?;
        if bits.n(5)? != 1 {
            return None;
        } // HEVC Main
        bits.1 += 88;
        if layers != 0 {
            let mut skip = 0;
            for _ in 0..layers {
                skip += 88 * bits.n(1)? + 8 * bits.n(1)?;
            }
            bits.1 += 2 * (8 - layers) + skip as usize;
        }
        if bits.ue()? > 15 || bits.ue()? != 1 {
            return None;
        }
        (bits.ue()?, bits.ue()?)
    } else {
        if bits.n(8)? != 66 {
            return None;
        } // constrained baseline or baseline
        bits.n(16)?;
        if bits.ue()? > 31 || bits.ue()? > 12 {
            return None;
        }
        match bits.ue()? {
            0 => {
                bits.ue()?;
            }
            1 => {
                bits.n(1)?;
                bits.ue()?;
                bits.ue()?;
                let count = bits.ue()?;
                if count > 255 {
                    return None;
                }
                for _ in 0..count {
                    bits.ue()?;
                }
            }
            2 => {}
            _ => return None,
        }
        bits.ue()?;
        bits.n(1)?;
        let wh = ((bits.ue()? + 1) * 16, (bits.ue()? + 1) * 16);
        if bits.n(1)? != 1 {
            return None;
        }
        bits.n(1)?;
        wh
    };
    // Bound coded storage as well as the visible rectangle. Encoders can pad the short edge to 1088.
    if w.max(h) > 1920 || w.min(h) > 1088 {
        return None;
    }
    let visible = if bits.n(1)? == 0 {
        size(w, h)?
    } else {
        size(w.checked_sub(2 * (bits.ue()? + bits.ue()?))?, h.checked_sub(2 * (bits.ue()? + bits.ue()?))?)?
    };
    if hevc && (bits.ue()? != 0 || bits.ue()? != 0) {
        return None;
    } // 8-bit only
    Some(visible)
}

fn start(bytes: &[u8]) -> Option<(usize, usize)> {
    let i = bytes.windows(3).position(|w| w == [0, 0, 1])?;
    Some((if i > 0 && bytes[i - 1] == 0 { i - 1 } else { i }, i + 3))
}

// Outer Option is structural validity. Inner Some is a self-contained key picture.
fn annex_b(bytes: &[u8], hevc: bool) -> Option<Option<Size>> {
    let (0, mut at) = start(bytes)? else { return None };
    let (mut vps, mut dim, mut pps, mut key, mut delta) = (false, None, false, false, false);
    for _ in 0..128 {
        let rest = bytes.get(at..)?;
        let next = start(rest);
        let unit = &rest[..next.map_or(rest.len(), |p| p.0)];
        let first = *unit.first()?;
        if first & 128 != 0 || unit.len() < 2 {
            return None;
        }
        if hevc {
            if unit.len() < 3 || first & 1 != 0 || unit[1] & 0xf8 != 0 || unit[1] & 7 == 0 {
                return None;
            }
            match first >> 1 {
                32 if !vps && !delta && unit.len() <= 4096 => vps = true,
                33 if vps && dim.is_none() => dim = Some(sps(&unit[2..], true)?),
                34 if dim.is_some() && !pps && unit.len() <= 4096 => pps = true,
                19..=20 if pps && !delta => key = true,
                0..=9 if !vps => delta = true,
                35 | 38..=40 => {}
                _ => return None,
            }
        } else {
            match first & 31 {
                7 if dim.is_none() && !delta => dim = Some(sps(&unit[1..], false)?),
                8 if dim.is_some() && !pps && unit.len() <= 4096 => pps = true,
                5 if pps && !delta => key = true,
                1 if dim.is_none() => delta = true,
                6 | 9 | 12 => {}
                _ => return None,
            }
        }
        let Some((_, end)) = next else {
            return (key != delta).then_some(dim);
        };
        at += end;
    }
    None
}

fn av1_sequence(payload: &[u8]) -> Option<Size> {
    let mut b = Bits(payload, 0);
    // Main profile, live sequence (no still picture or reduced header).
    if b.n(5)? != 0 {
        return None;
    }
    let mut model = None;
    if b.n(1)? != 0 {
        b.n(32)?;
        b.n(32)?;
        if b.n(1)? != 0 {
            b.ue()?;
        }
        if b.n(1)? != 0 {
            model = Some(b.n(5)? as usize + 1);
            b.1 += 42;
        }
    }
    let delay = b.n(1)? != 0;
    for _ in 0..=b.n(5)? {
        b.n(12)?;
        if b.n(5)? > 7 {
            b.n(1)?;
        }
        if let Some(len) = model {
            if b.n(1)? != 0 {
                b.1 += len * 2 + 1;
            }
        }
        if delay && b.n(1)? != 0 {
            b.n(4)?;
        }
    }
    let w = b.n(4)? as usize + 1;
    let h = b.n(4)? as usize + 1;
    let dims = size(b.n(w)? + 1, b.n(h)? + 1)?;
    if b.n(1)? != 0 {
        b.n(7)?;
    }
    b.n(7)?;
    let order = b.n(1)? != 0;
    if order {
        b.n(2)?;
    }
    let screen_tools = b.n(1)? != 0 || b.n(1)? != 0;
    if screen_tools && b.n(1)? == 0 {
        b.n(1)?;
    }
    if order {
        b.n(3)?;
    }
    b.n(3)?;
    if b.n(1)? != 0 {
        return None;
    } // high_bitdepth
    Some(dims)
}

fn av1(mut bytes: &[u8]) -> Option<Option<Size>> {
    let (mut dim, mut frame, mut tile) = (None, false, false);
    for _ in 0..128 {
        let (&header, rest) = bytes.split_first()?;
        if header & 0x83 != 2 {
            return None;
        } // no forbidden/reserved bit, size field mandatory
        bytes = rest;
        if header & 4 != 0 {
            let (&ext, rest) = bytes.split_first()?;
            if ext & 0x1f != 0 {
                return None;
            }
            bytes = rest;
        }
        let mut n = 0usize;
        for shift in (0..56).step_by(7) {
            let (&byte, rest) = bytes.split_first()?;
            bytes = rest;
            if shift >= 21 && byte & 127 != 0 {
                return None;
            }
            if shift < 21 {
                n |= usize::from(byte & 127) << shift;
            }
            if byte & 128 == 0 {
                break;
            }
            if shift == 49 {
                return None;
            }
        }
        let payload = bytes.get(..n)?;
        bytes = &bytes[n..];
        match (header >> 3) & 15 {
            1 if !frame && dim.is_none() && n <= 4096 => {
                dim = Some(av1_sequence(payload)?);
            }
            2 if !frame && n == 0 => {}
            3 | 6 if !frame && n >= 2 => {
                // show_existing_frame=0, frame_type=KEY_FRAME (00), show_frame=1
                let key = payload[0] & 0xf0 == 0x10;
                if key != dim.is_some() || payload[0] & 0x90 != 0x10 {
                    return None;
                }
                frame = true;
                tile = (header >> 3) & 15 == 6;
            }
            4 if frame && n > 0 => tile = true,
            5 | 15 => {}
            _ => return None,
        }
        if bytes.is_empty() {
            return (frame && tile).then_some(dim);
        }
    }
    None
}
