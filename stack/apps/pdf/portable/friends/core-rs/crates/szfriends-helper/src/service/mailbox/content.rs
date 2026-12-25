//! Encrypted payload: an existing Friends frame and (for an offer) its snapshot.
//! Compress each block independently before sealing. Bound output before allocating.
//! Temporary plaintext is never named or exposed to views.
use super::*;
use std::io::{self, ErrorKind::InvalidData};
use szfriends_core::{
    transfer::quick,
    wire::{consts::FRAME_PLAINTEXT_MAX, Frame},
};
use szfriends_identity::Identity;

const BLOCK: usize = 64 * 1024;
const VERSION: &[u8; 5] = b"SZMB\x01";

fn write_block(out: &mut impl Write, raw: &[u8]) -> io::Result<()> {
    let packed = quick::pack(raw, 0);
    let bytes = packed.as_deref().unwrap_or(raw);
    out.write_all(&(raw.len() as u32).to_be_bytes())?;
    out.write_all(&(bytes.len() as u32).to_be_bytes())?;
    out.write_all(bytes)
}

fn read_block(input: &mut impl Read, max: usize) -> io::Result<Vec<u8>> {
    let mut word = [0; 4];
    input.read_exact(&mut word)?;
    let size = u32::from_be_bytes(word) as usize;
    input.read_exact(&mut word)?;
    let stored = u32::from_be_bytes(word) as usize;
    if stored == 0 || stored > size || size > max {
        return Err(InvalidData.into());
    }
    let mut block = vec![0; stored];
    input.read_exact(&mut block)?;
    if stored == size {
        return Ok(block);
    }
    quick::unpack(&block, size, max).ok_or_else(|| InvalidData.into())
}

pub(super) struct Source {
    pub frame: Frame,
    pub file: Option<(File, u64)>,
}

impl Source {
    fn pack_into(self, mut out: impl Write) -> Option<()> {
        out.write_all(VERSION).ok()?;
        write_block(&mut out, &self.frame.encode().ok()?).ok()?;
        if let Some((mut input, mut left)) = self.file {
            let mut block = vec![0; BLOCK];
            while left > 0 {
                let n = left.min(BLOCK as u64) as usize;
                input.read_exact(&mut block[..n]).ok()?;
                write_block(&mut out, &block[..n]).ok()?;
                left -= n as u64;
            }
        }
        Some(())
    }

    fn pack(self, dir: &Path) -> Option<File> {
        let mut out = tempfile::tempfile_in(dir).ok()?;
        self.pack_into(&mut out)?;
        out.rewind().ok()?;
        Some(out)
    }

    // The radio path has a strict small-picture cap. Avoid file creation,
    // sync and rename on the UI service thread for these short-lived packets.
    pub(super) fn seal_small(
        self,
        identity: &Identity,
        root: &Key,
        device: Key,
        cert: &[u8],
    ) -> Option<(Key, Vec<u8>)> {
        if self.file.as_ref().is_some_and(|(_, n)| *n > 256 * 1024) {
            return None;
        }
        let mut packed = Vec::new();
        self.pack_into(&mut packed)?;
        let mut id = [0; 32];
        szfriends_crypto::random_bytes(&mut id);
        let mut out = vec![];
        crypto::seal_reader(
            identity,
            root,
            &id,
            &[(device, cert.to_vec())],
            packed.len() as u64,
            packed.as_slice(),
            &mut out,
        )
        .ok()?;
        Some((id, out))
    }

    pub fn seal(self, identity: &Identity, root: &Key, keys: Vec<(Key, Vec<u8>)>, path: &Path) -> Option<Value> {
        let dir = path.parent()?;
        let packed = self.pack(dir)?;
        let len = packed.metadata().ok()?.len();
        let mut id = [0; 32];
        szfriends_crypto::random_bytes(&mut id);
        let mut out = tempfile::NamedTempFile::new_in(dir).ok()?;
        crypto::seal_reader(identity, root, &id, &keys, len, packed, &mut out).ok()?;
        let size = out.as_file().metadata().ok()?.len();
        out.as_file().sync_all().ok()?;
        out.persist(path).ok()?;
        let devices: Vec<_> = keys.into_iter().map(|(k, _)| hex::encode(k)).collect();
        Some(
            json!({"type":"mailbox_begin","id":hex::encode(id),"size":size,"devices":devices,"recipient":hex::encode(root)}),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Unopened {
    Storage,
    Invalid,
}

pub(super) struct Content {
    pub frame: Frame,
    /// The frame's bytes as they came.
    pub raw: Vec<u8>,
    packed: File,
}

impl Content {
    pub fn open(identity: &Identity, me: &Key, device: &Key, id: &Key, input: File, dir: &Path) -> Option<Self> {
        Self::open_checked(identity, me, device, id, input, dir).ok()
    }

    /// The bytes may be fine and this device out of room: that says nothing about the item.
    pub fn open_checked(
        identity: &Identity,
        me: &Key,
        device: &Key,
        id: &Key,
        input: File,
        dir: &Path,
    ) -> Result<Self, Unopened> {
        let mut packed = tempfile::tempfile_in(dir).map_err(|_| Unopened::Storage)?;
        crypto::open_reader(identity, device, me, id, input, &mut packed).map_err(|error| match error {
            crypto::Error::Io(e) if e.kind() != io::ErrorKind::UnexpectedEof => Unopened::Storage,
            _ => Unopened::Invalid,
        })?;
        packed.rewind().map_err(|_| Unopened::Storage)?;
        Self::unpack(packed).ok_or(Unopened::Invalid)
    }

    fn unpack(mut packed: File) -> Option<Self> {
        let mut version = [0; 5];
        packed.read_exact(&mut version).ok()?;
        if &version != VERSION {
            return None;
        }
        let raw = read_block(&mut packed, FRAME_PLAINTEXT_MAX).ok()?;
        let frame = Frame::decode(&raw).ok()?;
        Some(Self { frame, raw, packed })
    }

    pub(super) fn prefix(&mut self) -> Option<Vec<u8>> {
        let offset = self.packed.stream_position().ok()?;
        let data = read_block(&mut self.packed, BLOCK).ok()?;
        self.packed.seek(SeekFrom::Start(offset)).ok()?;
        Some(data)
    }

    pub fn eof(&mut self) -> bool {
        self.packed.read(&mut [0]).ok() == Some(0)
    }

    pub fn copy(&mut self, store: &mut Store, item: &str, conv: &str, size: u64, resume: u64) -> Option<()> {
        let mut offset = 0;
        while offset < size {
            let n = (size - offset).min(BLOCK as u64) as usize;
            let raw = read_block(&mut self.packed, n).ok()?;
            if raw.len() != n {
                return None;
            }
            let skip = resume.saturating_sub(offset).min(n as u64) as usize;
            if skip < n {
                store.append_chunk(item, offset + skip as u64, &raw[skip..], conv).ok()?;
            }
            offset += n as u64;
        }
        self.eof().then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lossless_blocks_with_raw_fallback_and_decode_limits() {
        let mut noise = vec![0; BLOCK];
        szfriends_crypto::random_bytes(&mut noise);
        for data in [vec![0; BLOCK], noise, b"Hi".to_vec()] {
            let mut buf = vec![];
            write_block(&mut buf, &data).unwrap();
            if data[0] == 0 && data.iter().all(|b| *b == 0) {
                assert!(buf.len() < 512);
            }
            assert!(buf.len() <= data.len() + 8);
            assert_eq!(read_block(&mut buf.as_slice(), BLOCK).unwrap(), data);
            assert!(read_block(&mut buf.as_slice(), data.len() - 1).is_err());
            assert!(read_block(&mut &buf[..buf.len() - 1], BLOCK).is_err());
        }
    }
}
