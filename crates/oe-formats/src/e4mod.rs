//! `.e4mod`: a whole mod in one file, as the original ModInstaller makes it.
//!
//! ```text
//! "E4MP"  00 01 01 00 00
//! text    name of the mod, also the name of its folder in Mods/
//! folder:
//!   u32 number of folders, their names (text)
//!   u32 number of files, for each: text name, u32 offset, u32 size
//!   for every folder in turn: text name, then the same again
//! u32     0
//! data
//! ```
//!
//! A text is a u32 length that counts the closing zero byte, then the text
//! in Windows-1252. A file is a row of blocks at its offset, each with u32
//! packed size, u32 unpacked size (65535 at most) and a zlib stream; the row
//! ends when `size` bytes are there. Empty files have no blocks.

use std::io::{self, Read, Seek, SeekFrom, Write};

use flate2::read::ZlibDecoder;
use thiserror::Error;

const MAGIC: &[u8] = b"E4MP\x00\x01\x01\x00\x00";
const BLOCK: u32 = 0xffff;
/// Longer names and deeper folders than Windows allows are no mod.
const LONGEST_NAME: u32 = 1024;
const DEEPEST: usize = 64;

#[derive(Debug, Error)]
pub enum PackageError {
    #[error("this is not an .e4mod package")]
    NotAPackage,
    #[error("the package is damaged or incomplete ({0})")]
    Damaged(&'static str),
    #[error("the package has a file with a name that is not allowed: {0}")]
    BadName(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Folders and file name, each safe to use on any computer.
    pub path: Vec<String>,
    pub offset: u32,
    pub size: u32,
}

/// What is in a package.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub name: String,
    /// Also the ones without files.
    pub folders: Vec<Vec<String>>,
    pub files: Vec<Entry>,
}

fn number(r: &mut impl Read) -> Result<u32, PackageError> {
    let mut b = [0; 4];
    r.read_exact(&mut b).map_err(cut_off)?;
    Ok(u32::from_le_bytes(b))
}

fn cut_off(e: io::Error) -> PackageError {
    match e.kind() {
        io::ErrorKind::UnexpectedEof => PackageError::Damaged("it stops halfway"),
        _ => e.into(),
    }
}

/// One character of Windows-1252.
fn character(b: u8) -> char {
    const REST: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => REST[b as usize - 0x80],
        _ => b as char,
    }
}

/// A name of one file or folder. Nothing that could lead out of the folder
/// of the mod is let through.
fn name(r: &mut impl Read) -> Result<String, PackageError> {
    let n = number(r)?;
    if n == 0 || n > LONGEST_NAME {
        return Err(PackageError::Damaged("a name has no sensible length"));
    }
    let mut b = vec![0; n as usize];
    r.read_exact(&mut b).map_err(cut_off)?;
    if b.pop() != Some(0) {
        return Err(PackageError::Damaged("a name does not end"));
    }
    let text: String = b.into_iter().map(character).collect();
    let wrong = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    if text.is_empty() || text.ends_with(['.', ' ']) || text.contains(wrong) {
        return Err(PackageError::BadName(text));
    }
    Ok(text)
}

impl Package {
    /// The list of contents; `r` stands at the start of the package.
    pub fn read(r: &mut impl Read) -> Result<Package, PackageError> {
        let mut magic = [0; MAGIC.len()];
        r.read_exact(&mut magic)
            .map_err(|_| PackageError::NotAPackage)?;
        if magic != MAGIC {
            return Err(PackageError::NotAPackage);
        }
        let mut package = Package {
            name: name(r)?,
            folders: Vec::new(),
            files: Vec::new(),
        };
        package.folder(r, &[])?;
        Ok(package)
    }

    fn folder(&mut self, r: &mut impl Read, at: &[String]) -> Result<(), PackageError> {
        if at.len() > DEEPEST {
            return Err(PackageError::Damaged("folders in folders without end"));
        }
        let inside = |n: String| at.iter().cloned().chain([n]).collect::<Vec<_>>();
        let mut folders = Vec::new();
        for _ in 0..number(r)? {
            folders.push(name(r)?);
        }
        for _ in 0..number(r)? {
            self.files.push(Entry {
                path: inside(name(r)?),
                offset: number(r)?,
                size: number(r)?,
            });
        }
        for f in folders {
            if name(r)? != f {
                return Err(PackageError::Damaged("the folders do not match"));
            }
            let path = inside(f);
            self.folders.push(path.clone());
            self.folder(r, &path)?;
        }
        Ok(())
    }

    /// Bytes of all files together, unpacked.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size as u64).sum()
    }
}

/// Unpack one file of the package `r` into `to`.
pub fn unpack(
    r: &mut (impl Read + Seek),
    file: &Entry,
    to: &mut impl Write,
) -> Result<(), PackageError> {
    if file.size == 0 {
        return Ok(());
    }
    r.seek(SeekFrom::Start(file.offset as u64))?;
    let mut left = file.size;
    while left > 0 {
        let (packed, size) = (number(r)?, number(r)?);
        if size == 0 || size > BLOCK || size > left || packed > 2 * BLOCK {
            return Err(PackageError::Damaged("a block has no sensible size"));
        }
        let mut data = vec![0; packed as usize];
        r.read_exact(&mut data).map_err(cut_off)?;
        let mut out = Vec::with_capacity(size as usize);
        ZlibDecoder::new(&data[..])
            .take(size as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|_| PackageError::Damaged("a block cannot be unpacked"))?;
        if out.len() != size as usize {
            return Err(PackageError::Damaged("a block has another size"));
        }
        to.write_all(&out)?;
        left -= size;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Cursor;

    fn text(b: &mut Vec<u8>, t: &[u8]) {
        b.extend((t.len() as u32 + 1).to_le_bytes());
        b.extend(t);
        b.push(0);
    }

    fn blocks(data: &[u8]) -> Vec<u8> {
        let mut all = Vec::new();
        for d in data.chunks(BLOCK as usize) {
            let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
            z.write_all(d).unwrap();
            let z = z.finish().unwrap();
            all.extend((z.len() as u32).to_le_bytes());
            all.extend((d.len() as u32).to_le_bytes());
            all.extend(z);
        }
        all
    }

    /// `Specs/<file>` with `data`, and an empty file and folder.
    fn package(file: &[u8], data: &[u8]) -> Vec<u8> {
        let make = |offset: u32| {
            let mut b = MAGIC.to_vec();
            text(&mut b, b"My Mod");
            b.extend(2u32.to_le_bytes());
            text(&mut b, b"Specs");
            text(&mut b, b"Empty");
            b.extend(1u32.to_le_bytes());
            text(&mut b, b"nothing.txt");
            b.extend(offset.to_le_bytes());
            b.extend(0u32.to_le_bytes());
            text(&mut b, b"Specs");
            b.extend(0u32.to_le_bytes());
            b.extend(1u32.to_le_bytes());
            text(&mut b, file);
            b.extend(offset.to_le_bytes());
            b.extend((data.len() as u32).to_le_bytes());
            text(&mut b, b"Empty");
            b.extend([0; 12]);
            b
        };
        let mut b = make(make(0).len() as u32);
        b.extend(blocks(data));
        b
    }

    #[test]
    fn reads_and_unpacks() {
        let data: Vec<u8> = (0..150_000u32).map(|i| (i / 7) as u8).collect();
        let mut r = Cursor::new(package(b"\xfcber.xml", &data));
        let p = Package::read(&mut r).unwrap();
        assert_eq!(p.name, "My Mod");
        assert_eq!(p.folders, [["Specs"], ["Empty"]]);
        assert_eq!(p.files[1].path, ["Specs", "über.xml"]);
        assert_eq!(p.size(), 150_000);
        let mut out = Vec::new();
        unpack(&mut r, &p.files[0], &mut out).unwrap();
        assert!(out.is_empty());
        unpack(&mut r, &p.files[1], &mut out).unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn refuses_names_that_lead_elsewhere() {
        for bad in [&b".."[..], b"../a", b"..\\a", b"C:x", b"/etc", b"", b"a\nb"] {
            let r = Package::read(&mut Cursor::new(package(bad, b"x")));
            assert!(matches!(r, Err(PackageError::BadName(_))), "{bad:?}");
        }
    }

    #[test]
    fn notices_damage() {
        let read = |b: &[u8]| {
            let mut r = Cursor::new(b.to_vec());
            let p = Package::read(&mut r)?;
            unpack(&mut r, &p.files[1], &mut Vec::new())
        };
        let good = package(b"a.xml", &[7; 1000]);
        assert!(read(&good).is_ok());
        for n in 0..good.len() {
            assert!(read(&good[..n]).is_err(), "cut off at {n}");
        }
        assert!(matches!(
            read(b"PK\x03\x04 a zip"),
            Err(PackageError::NotAPackage)
        ));
    }
}
