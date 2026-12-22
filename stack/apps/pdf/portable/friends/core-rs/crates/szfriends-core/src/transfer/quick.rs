//! Independent LZ4 blocks. Never share a dictionary between content and credentials.
//! A short sample avoids a full compression pass over high-entropy media.
const SAMPLE: usize = 4096;

pub fn pack(data: &[u8], overhead: usize) -> Option<Vec<u8>> {
    if data.len() < 64 {
        return None;
    }
    if data.len() > SAMPLE * 2 && lz4_flex::block::compress(&data[..SAMPLE]).len() >= SAMPLE * 97 / 100 {
        return None;
    }
    let packed = lz4_flex::block::compress(data);
    (packed.len().checked_add(overhead)? < data.len()).then_some(packed)
}

pub fn unpack(data: &[u8], size: usize, max: usize) -> Option<Vec<u8>> {
    if size > max || data.len() >= size {
        return None;
    }
    let mut plain = vec![0; size];
    (lz4_flex::block::decompress_into(data, &mut plain).ok()? == size).then_some(plain)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_and_lossless() {
        let data = b"send me the file ".repeat(3000);
        let packed = pack(&data, 3).unwrap();
        assert_eq!(unpack(&packed, data.len(), 65535).unwrap(), data);
        assert!(unpack(&packed, data.len() - 1, 65535).is_none());
        assert!(unpack(&packed, usize::MAX, 65535).is_none());
        assert!(pack(b"hello", 3).is_none());
    }

    #[test]
    #[ignore = "timing sample; run with --release --ignored --nocapture"]
    fn compression_cost() {
        let mut media = vec![0u8; 61440];
        szfriends_crypto::random_bytes(&mut media);
        for data in [b"hello".repeat(100), vec![65; 61440], media] {
            let start = std::time::Instant::now();
            let count = 8192;
            let mut size = 0;
            for _ in 0..count {
                size = pack(std::hint::black_box(&data), 3).map_or(data.len(), |v| v.len() + 3);
            }
            eprintln!("{} -> {} bytes, {:?}/block", data.len(), size, start.elapsed() / count);
        }
    }
}
