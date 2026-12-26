//! The "packed" container used for models (`.v3o`), mission scripts
//! (`.pscript`) and other files.
//!
//! The official editor calls these files "locked". In reality they are a
//! 20-byte header followed by a plain zlib stream:
//!
//! | offset | type | meaning                                   |
//! |--------|------|-------------------------------------------|
//! | 0      | u32  | magic `0x1337C0D3`                        |
//! | 4      | u32  | version, always `1`                       |
//! | 8      | u32  | size of the data after decompression      |
//! | 12     | u32  | always `0`                                |
//! | 16     | u32  | always `0xECC83F2C` (in all files seen)   |
//! | 20     | ...  | zlib stream                               |
//!
//! The game reads packed and unpacked files alike, so mods contain both.

use std::io::{Read, Write};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use thiserror::Error;

pub const MAGIC: u32 = 0x1337_C0D3;
pub const VERSION: u32 = 1;
/// Constant found at offset 16 in every packed file inspected so far.
pub const TAG: u32 = 0xECC8_3F2C;
pub const HEADER_LEN: usize = 20;

#[derive(Debug, Error)]
pub enum PackedError {
    #[error("not a packed file (bad magic)")]
    NotPacked,
    #[error("file too short for a packed header")]
    TooShort,
    #[error("unsupported packed version {0}")]
    Version(u32),
    #[error("zlib error: {0}")]
    Zlib(#[from] std::io::Error),
    #[error("size mismatch: header says {expected} bytes, got {actual}")]
    SizeMismatch { expected: usize, actual: usize },
}

fn u32_at(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(data[off..off + 4].try_into().unwrap())
}

/// True if `data` starts with the packed-file magic.
pub fn is_packed(data: &[u8]) -> bool {
    data.len() >= 4 && u32_at(data, 0) == MAGIC
}

/// Decompress a packed file.
pub fn unpack(data: &[u8]) -> Result<Vec<u8>, PackedError> {
    if data.len() < 4 || !is_packed(data) {
        return Err(PackedError::NotPacked);
    }
    if data.len() < HEADER_LEN {
        return Err(PackedError::TooShort);
    }
    let version = u32_at(data, 4);
    if version != VERSION {
        return Err(PackedError::Version(version));
    }
    let expected = u32_at(data, 8) as usize;
    let mut out = Vec::with_capacity(expected);
    // Some files (e.g. mission .pscript) end with a zlib *sync* flush instead
    // of a final block. The data is complete, the stream just never says so;
    // read_to_end keeps what it decoded, so accept it if the size matches.
    if let Err(e) = ZlibDecoder::new(&data[HEADER_LEN..]).read_to_end(&mut out) {
        if out.len() != expected {
            return Err(e.into());
        }
    }
    if out.len() != expected {
        return Err(PackedError::SizeMismatch {
            expected,
            actual: out.len(),
        });
    }
    Ok(out)
}

/// Return the contents of a file, unpacking it first if needed.
pub fn unpack_if_packed(data: Vec<u8>) -> Result<Vec<u8>, PackedError> {
    if !is_packed(&data) {
        return Ok(data);
    }
    unpack(&data).or_else(|e| cut_model(&data).ok_or(e))
}

/// Some models the game came with are cut off at a multiple of 64 KiB. Only
/// the end of their animation is gone, so they are used up to there.
fn cut_model(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let r = ZlibDecoder::new(data.get(HEADER_LEN..)?).read_to_end(&mut out);
    let cut = r.is_err_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof);
    if !cut || !out.starts_with(b"[VNUM=") {
        return None;
    }
    // the last line is not whole
    let end = out.iter().rposition(|b| *b == b'\n')?;
    out.truncate(end + 1);
    Some(out)
}

/// Create a packed file that the original game can read.
pub fn pack(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + data.len() / 2);
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&TAG.to_le_bytes());
    let mut enc = ZlibEncoder::new(out, Compression::default());
    enc.write_all(data).expect("writing to a Vec cannot fail");
    enc.finish().expect("writing to a Vec cannot fail")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let text = b"[VNUM=1.43]\r\nD, 1, 2, 3\r\n".repeat(50);
        let packed = pack(&text);
        assert!(is_packed(&packed));
        assert_eq!(unpack(&packed).unwrap(), text);
    }

    #[test]
    fn accepts_stream_without_final_block() {
        // Same as the game's .pscript files: zlib data ending in a sync flush.
        let text = b"namespace _2 { const int PROCESS_ID=98; }".repeat(20);
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&text).unwrap();
        enc.flush().unwrap(); // sync flush, no finish()
        let body = enc.get_ref().clone();
        let mut file = pack(b"");
        file.truncate(HEADER_LEN);
        file[8..12].copy_from_slice(&(text.len() as u32).to_le_bytes());
        file.extend_from_slice(&body);
        assert_eq!(unpack(&file).unwrap(), text);
    }

    #[test]
    fn plain_file_passes_through() {
        let text = b"[VNUM=1.43]".to_vec();
        assert!(!is_packed(&text));
        assert_eq!(unpack_if_packed(text.clone()).unwrap(), text);
    }

    #[test]
    fn keeps_a_cut_model() {
        let row = |i: u32| format!("D, {i}, {}\r\n", i.wrapping_mul(2654435761));
        let text: String = (0..5000).map(row).collect();
        let whole = pack(format!("[VNUM=1.43]\r\n{text}").as_bytes());
        let cut = unpack_if_packed(whole[..whole.len() / 2].to_vec()).unwrap();
        assert!(cut.len() > 1000 && cut.ends_with(b"\n"));
        // anything else has to be whole
        let other = pack(text.as_bytes());
        assert!(unpack_if_packed(other[..other.len() / 2].to_vec()).is_err());
    }

    #[test]
    fn rejects_truncated() {
        assert!(matches!(
            unpack(&MAGIC.to_le_bytes()),
            Err(PackedError::TooShort)
        ));
    }
}
