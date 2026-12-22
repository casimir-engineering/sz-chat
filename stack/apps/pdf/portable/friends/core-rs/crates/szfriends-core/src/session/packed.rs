//! Bit 13. A zero (never a frame type), u16be decoded length, one LZ4 block.
//! Only independent content frames get this encoding. In particular don't compress
//! credentials, sync records, keys, or handshakes with attacker-controlled content.
use super::channel::SecureChannel;
use crate::transfer::quick;
use szfriends_wire::{
    consts::{CAPABILITY_CONTENT_LZ4, FRAME_PLAINTEXT_MAX},
    FrameType,
};

fn content(bytes: &[u8]) -> bool {
    matches!(
        bytes.first().copied().and_then(FrameType::from_byte),
        Some(FrameType::Message | FrameType::Part | FrameType::Chunk | FrameType::Thumbnail)
    )
}

fn encode(bytes: Vec<u8>, enabled: bool) -> Vec<u8> {
    if enabled && content(&bytes) {
        if let Some(block) = quick::pack(&bytes, 3) {
            let mut encoded = vec![0];
            encoded.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
            encoded.extend(block);
            return encoded;
        }
    }
    bytes
}

fn decode(bytes: Vec<u8>, enabled: bool) -> Option<Vec<u8>> {
    if bytes.first() != Some(&0) {
        return Some(bytes);
    }
    if !enabled || bytes.len() <= 3 {
        return None;
    }
    let len = u16::from_be_bytes([bytes[1], bytes[2]]) as usize;
    let plain = quick::unpack(&bytes[3..], len, FRAME_PLAINTEXT_MAX)?;
    content(&plain).then_some(plain)
}

impl SecureChannel {
    pub(super) fn content_lz4(&self) -> bool {
        self.config.capabilities & self.remote_capabilities & CAPABILITY_CONTENT_LZ4 != 0
    }
    pub(super) fn pack_frame(&self, bytes: Vec<u8>) -> Vec<u8> {
        encode(bytes, self.content_lz4())
    }
    pub(super) fn unpack_frame(&self, bytes: Vec<u8>) -> Option<Vec<u8>> {
        decode(bytes, self.content_lz4())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compression_needs_both_peers_and_only_carries_content() {
        for kind in [FrameType::Message, FrameType::Part, FrameType::Chunk] {
            let plain = vec![kind as u8; 16000];
            assert_eq!(encode(plain.clone(), false), plain);
            let packed = encode(plain.clone(), true);
            assert!(packed.len() < 200);
            assert!(decode(packed.clone(), false).is_none());
            assert_eq!(decode(packed, true).unwrap(), plain);
        }
        let secret = vec![FrameType::PresenceSecret as u8; 400];
        assert_eq!(encode(secret.clone(), true), secret);
        assert!(decode(vec![0, 255, 255, 0], true).is_none());
    }
}
