//! Texture decoding to 8-bit RGBA.
//!
//! DDS files (DXT1/DXT3/DXT5 and uncompressed 24/32-bit) are decoded here;
//! PNG, TGA, BMP and JPEG through the `image` crate.

use std::fmt;

#[derive(Clone)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA, first row is the top of the image.
    pub rgba: Vec<u8>,
    /// True if any pixel is not fully opaque.
    pub has_alpha: bool,
}

impl fmt::Debug for Texture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Texture({}x{}, alpha={})",
            self.width, self.height, self.has_alpha
        )
    }
}

impl Texture {
    fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        let has_alpha = rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
        Texture {
            width,
            height,
            rgba,
            has_alpha,
        }
    }
}

impl Texture {
    /// Halve the size (box filter) until neither side exceeds `max`.
    pub fn limit_size(self, max: u32) -> Texture {
        let mut t = self;
        while (t.width > max || t.height > max) && t.width >= 2 && t.height >= 2 {
            let (w, h) = (t.width / 2, t.height / 2);
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            let src = |x: u32, y: u32, c: u32| t.rgba[((y * t.width + x) * 4 + c) as usize] as u32;
            for y in 0..h {
                for x in 0..w {
                    for c in 0..4 {
                        let sum = src(2 * x, 2 * y, c)
                            + src(2 * x + 1, 2 * y, c)
                            + src(2 * x, 2 * y + 1, c)
                            + src(2 * x + 1, 2 * y + 1, c);
                        out.push((sum / 4) as u8);
                    }
                }
            }
            t = Texture {
                width: w,
                height: h,
                rgba: out,
                has_alpha: t.has_alpha,
            };
        }
        t
    }
}

/// Decode a texture file. `name` is only used to pick the format by extension
/// when the file has no recognizable magic.
pub fn decode_texture(data: &[u8], name: &str) -> Result<Texture, String> {
    if data.starts_with(b"DDS ") {
        return decode_dds(data);
    }
    if name.to_lowercase().ends_with(".tex") {
        return decode_tex(data);
    }
    let format = image::guess_format(data).ok().or_else(|| {
        let ext = name.rsplit('.').next()?.to_lowercase();
        image::ImageFormat::from_extension(ext)
    });
    let img = match format {
        Some(f) => image::load_from_memory_with_format(data, f),
        None => image::load_from_memory(data),
    }
    .map_err(|e| e.to_string())?
    .to_rgba8();
    let (w, h) = img.dimensions();
    Ok(Texture::new(w, h, img.into_raw()))
}

/// Width, height, a short header with the bits per pixel, and the picture
/// from the top left, blue first.
fn decode_tex(data: &[u8]) -> Result<Texture, String> {
    const HEADER: usize = 19;
    let [w0, w1, h0, h1, ..] = data else {
        return Err("empty texture".into());
    };
    let (width, height) = (
        u16::from_le_bytes([*w0, *w1]),
        u16::from_le_bytes([*h0, *h1]),
    );
    let bytes = data.get(11).map_or(0, |b| *b as usize / 8);
    let count = width as usize * height as usize;
    let body = data.get(HEADER..HEADER + count * bytes);
    let body = body.filter(|b| !b.is_empty() && (bytes == 3 || bytes == 4));
    let body = body.ok_or("not a texture this program knows")?;
    let rgba = body
        .chunks_exact(bytes)
        .flat_map(|p| [p[2], p[1], p[0], if bytes == 4 { p[3] } else { 255 }])
        .collect();
    Ok(Texture::new(width as u32, height as u32, rgba))
}

fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

/// Decode the top mip level of a DDS file.
pub fn decode_dds(data: &[u8]) -> Result<Texture, String> {
    if data.len() < 128 || &data[0..4] != b"DDS " {
        return Err("not a DDS file".into());
    }
    let height = u32_at(data, 12);
    let width = u32_at(data, 16);
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err(format!("bad DDS size {width}x{height}"));
    }
    let pf_flags = u32_at(data, 80);
    let fourcc = &data[84..88];
    let body = &data[128..];

    const DDPF_FOURCC: u32 = 0x4;
    const DDPF_RGB: u32 = 0x40;
    const DDPF_ALPHAPIXELS: u32 = 0x1;

    if pf_flags & DDPF_FOURCC != 0 {
        let kind = match fourcc {
            b"DXT1" => Bc::Dxt1,
            b"DXT2" | b"DXT3" => Bc::Dxt3,
            b"DXT4" | b"DXT5" => Bc::Dxt5,
            other => {
                return Err(format!(
                    "unsupported DDS format {:?}",
                    String::from_utf8_lossy(other)
                ))
            }
        };
        let rgba = decode_bc(body, width, height, kind)?;
        return Ok(Texture::new(width, height, rgba));
    }
    if pf_flags & DDPF_RGB != 0 {
        let bits = u32_at(data, 88);
        let masks = [
            u32_at(data, 92),
            u32_at(data, 96),
            u32_at(data, 100),
            u32_at(data, 104),
        ];
        let has_alpha = pf_flags & DDPF_ALPHAPIXELS != 0;
        let bpp = (bits / 8) as usize;
        if !(bpp == 3 || bpp == 4) {
            return Err(format!("unsupported uncompressed DDS with {bits} bits"));
        }
        let n = (width * height) as usize;
        if body.len() < n * bpp {
            return Err("DDS data too short".into());
        }
        let extract = |px: u32, mask: u32| -> u8 {
            if mask == 0 {
                return 255;
            }
            let shift = mask.trailing_zeros();
            let max = mask >> shift;
            (((px & mask) >> shift) * 255 / max) as u8
        };
        let mut rgba = Vec::with_capacity(n * 4);
        for i in 0..n {
            let b = &body[i * bpp..i * bpp + bpp];
            let px = if bpp == 4 {
                u32::from_le_bytes([b[0], b[1], b[2], b[3]])
            } else {
                u32::from_le_bytes([b[0], b[1], b[2], 0])
            };
            rgba.extend_from_slice(&[
                extract(px, masks[0]),
                extract(px, masks[1]),
                extract(px, masks[2]),
                if has_alpha {
                    extract(px, masks[3])
                } else {
                    255
                },
            ]);
        }
        return Ok(Texture::new(width, height, rgba));
    }
    Err(format!(
        "unsupported DDS pixel format (flags {pf_flags:#x})"
    ))
}

/// Decode raw DXT1 blocks (as used by map ground tiles) to RGBA.
pub fn decode_dxt1(data: &[u8], width: u32, height: u32) -> Result<Texture, String> {
    Ok(Texture::new(
        width,
        height,
        decode_bc(data, width, height, Bc::Dxt1)?,
    ))
}

/// Encode RGBA to DXT1 (simple bounding-box encoder; good enough for mip
/// levels). Width and height must be multiples of 4.
pub fn encode_dxt1(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut out = Vec::with_capacity(w * h / 2);
    let to565 = |c: [u8; 3]| -> u16 {
        ((c[0] as u16 >> 3) << 11) | ((c[1] as u16 >> 2) << 5) | (c[2] as u16 >> 3)
    };
    for by in (0..h).step_by(4) {
        for bx in (0..w).step_by(4) {
            let mut px = [[0u8; 3]; 16];
            for (i, p) in px.iter_mut().enumerate() {
                let (x, y) = ((bx + i % 4).min(w - 1), (by + i / 4).min(h - 1));
                let o = (y * w + x) * 4;
                *p = [rgba[o], rgba[o + 1], rgba[o + 2]];
            }
            let mut lo = [255u8; 3];
            let mut hi = [0u8; 3];
            for p in &px {
                for c in 0..3 {
                    lo[c] = lo[c].min(p[c]);
                    hi[c] = hi[c].max(p[c]);
                }
            }
            let (mut c0, mut c1) = (to565(hi), to565(lo));
            if c0 < c1 {
                std::mem::swap(&mut c0, &mut c1);
            }
            out.extend_from_slice(&c0.to_le_bytes());
            out.extend_from_slice(&c1.to_le_bytes());
            if c0 == c1 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let (a, b) = (rgb565(c0), rgb565(c1));
            let pal: [[i32; 3]; 4] = [
                [a[0] as i32, a[1] as i32, a[2] as i32],
                [b[0] as i32, b[1] as i32, b[2] as i32],
                [
                    (2 * a[0] as i32 + b[0] as i32) / 3,
                    (2 * a[1] as i32 + b[1] as i32) / 3,
                    (2 * a[2] as i32 + b[2] as i32) / 3,
                ],
                [
                    (a[0] as i32 + 2 * b[0] as i32) / 3,
                    (a[1] as i32 + 2 * b[1] as i32) / 3,
                    (a[2] as i32 + 2 * b[2] as i32) / 3,
                ],
            ];
            let mut bits = 0u32;
            for (i, p) in px.iter().enumerate() {
                let best = (0..4)
                    .min_by_key(|&k| {
                        (0..3)
                            .map(|c| (p[c] as i32 - pal[k][c]).pow(2))
                            .sum::<i32>()
                    })
                    .unwrap();
                bits |= (best as u32) << (2 * i);
            }
            out.extend_from_slice(&bits.to_le_bytes());
        }
    }
    out
}

/// Full DXT1 mip chain (level 0 first, down to 4x4) for a square DXT1 image.
pub fn dxt1_mip_chain(level0: &[u8], size: u32) -> Vec<Vec<u8>> {
    let mut levels = vec![level0.to_vec()];
    let Ok(mut img) = decode_dxt1(level0, size, size) else {
        return levels;
    };
    while img.width > 4 {
        let half = img.width / 2;
        img = img.limit_size(half);
        levels.push(encode_dxt1(&img.rgba, img.width, img.height));
    }
    levels
}

#[derive(Clone, Copy, PartialEq)]
enum Bc {
    Dxt1,
    Dxt3,
    Dxt5,
}

fn rgb565(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 31) as u32;
    let g = ((c >> 5) & 63) as u32;
    let b = (c & 31) as u32;
    [
        (r * 255 / 31) as u8,
        (g * 255 / 63) as u8,
        (b * 255 / 31) as u8,
    ]
}

fn decode_color_block(block: &[u8], out: &mut [[u8; 4]; 16], dxt1: bool) {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let (a, b) = (rgb565(c0), rgb565(c1));
    let mix = |wa: u32, wb: u32, d: u32| -> [u8; 4] {
        [
            ((a[0] as u32 * wa + b[0] as u32 * wb) / d) as u8,
            ((a[1] as u32 * wa + b[1] as u32 * wb) / d) as u8,
            ((a[2] as u32 * wa + b[2] as u32 * wb) / d) as u8,
            255,
        ]
    };
    let palette: [[u8; 4]; 4] = if c0 > c1 || !dxt1 {
        [
            [a[0], a[1], a[2], 255],
            [b[0], b[1], b[2], 255],
            mix(2, 1, 3),
            mix(1, 2, 3),
        ]
    } else {
        [
            [a[0], a[1], a[2], 255],
            [b[0], b[1], b[2], 255],
            mix(1, 1, 2),
            [0, 0, 0, 0],
        ]
    };
    let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    for (i, px) in out.iter_mut().enumerate() {
        *px = palette[((bits >> (2 * i)) & 3) as usize];
    }
}

fn decode_bc(data: &[u8], width: u32, height: u32, kind: Bc) -> Result<Vec<u8>, String> {
    let bw = width.div_ceil(4) as usize;
    let bh = height.div_ceil(4) as usize;
    let block_size = if kind == Bc::Dxt1 { 8 } else { 16 };
    if data.len() < bw * bh * block_size {
        return Err("DDS data too short".into());
    }
    let (w, h) = (width as usize, height as usize);
    let mut rgba = vec![0u8; w * h * 4];
    let mut px = [[0u8; 4]; 16];
    for by in 0..bh {
        for bx in 0..bw {
            let block = &data[(by * bw + bx) * block_size..][..block_size];
            match kind {
                Bc::Dxt1 => decode_color_block(block, &mut px, true),
                Bc::Dxt3 => {
                    decode_color_block(&block[8..], &mut px, false);
                    for (i, p) in px.iter_mut().enumerate() {
                        let nibble = (block[i / 2] >> ((i % 2) * 4)) & 0xF;
                        p[3] = nibble * 17;
                    }
                }
                Bc::Dxt5 => {
                    decode_color_block(&block[8..], &mut px, false);
                    let (a0, a1) = (block[0] as u32, block[1] as u32);
                    let mut alphas = [a0, a1, 0, 0, 0, 0, 0, 0];
                    if a0 > a1 {
                        for k in 1..7 {
                            alphas[k + 1] = ((7 - k as u32) * a0 + k as u32 * a1) / 7;
                        }
                    } else {
                        for k in 1..5 {
                            alphas[k + 1] = ((5 - k as u32) * a0 + k as u32 * a1) / 5;
                        }
                        alphas[6] = 0;
                        alphas[7] = 255;
                    }
                    let mut bits = 0u64;
                    for (k, &byte) in block[2..8].iter().enumerate() {
                        bits |= (byte as u64) << (8 * k);
                    }
                    for (i, p) in px.iter_mut().enumerate() {
                        p[3] = alphas[((bits >> (3 * i)) & 7) as usize] as u8;
                    }
                }
            }
            for (i, p) in px.iter().enumerate() {
                let x = bx * 4 + i % 4;
                let y = by * 4 + i / 4;
                if x < w && y < h {
                    rgba[(y * w + x) * 4..][..4].copy_from_slice(p);
                }
            }
        }
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dds_header(w: u32, h: u32, fourcc: &[u8; 4]) -> Vec<u8> {
        let mut d = vec![0u8; 128];
        d[0..4].copy_from_slice(b"DDS ");
        d[4..8].copy_from_slice(&124u32.to_le_bytes());
        d[12..16].copy_from_slice(&h.to_le_bytes());
        d[16..20].copy_from_slice(&w.to_le_bytes());
        d[76..80].copy_from_slice(&32u32.to_le_bytes());
        d[80..84].copy_from_slice(&4u32.to_le_bytes());
        d[84..88].copy_from_slice(fourcc);
        d
    }

    #[test]
    fn dxt1_solid_red() {
        let mut d = dds_header(4, 4, b"DXT1");
        // c0 = pure red (0xF800), c1 = black, all indices 0
        d.extend_from_slice(&[0x00, 0xF8, 0x00, 0x00, 0, 0, 0, 0]);
        let t = decode_dds(&d).unwrap();
        assert_eq!((t.width, t.height), (4, 4));
        assert_eq!(&t.rgba[0..4], &[255, 0, 0, 255]);
        assert!(!t.has_alpha);
    }

    #[test]
    fn dxt1_transparent_index() {
        let mut d = dds_header(4, 4, b"DXT1");
        // c0 <= c1 -> index 3 is transparent; all pixels use index 3
        d.extend_from_slice(&[0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        let t = decode_dds(&d).unwrap();
        assert_eq!(t.rgba[3], 0);
        assert!(t.has_alpha);
    }

    #[test]
    fn dxt5_alpha() {
        let mut d = dds_header(4, 4, b"DXT5");
        // alpha0=255, alpha1=0, all alpha indices 1 -> alpha 0
        let mut block = vec![255, 0];
        block.extend_from_slice(&[
            0b0100_1001,
            0b1001_0010,
            0b0010_0100,
            0b0100_1001,
            0b1001_0010,
            0b0010_0100,
        ]);
        block.extend_from_slice(&[0xFF, 0xFF, 0, 0, 0, 0, 0, 0]);
        d.extend_from_slice(&block);
        let t = decode_dds(&d).unwrap();
        assert!(t.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0));
        assert_eq!(&t.rgba[0..3], &[255, 255, 255]);
    }

    #[test]
    fn dxt1_roundtrip_and_mips() {
        let mut rgba = Vec::new();
        for y in 0..16u32 {
            for x in 0..16u32 {
                rgba.extend_from_slice(&[if x < 8 { 255 } else { 0 }, (y * 16) as u8, 0, 255]);
            }
        }
        let enc = encode_dxt1(&rgba, 16, 16);
        assert_eq!(enc.len(), 16 * 16 / 2);
        let dec = decode_dxt1(&enc, 16, 16).unwrap();
        // red half stays red-ish, other half has no red
        assert!(dec.rgba[0] > 200);
        assert!(dec.rgba[(15 * 4) as usize] < 50);
        let chain = dxt1_mip_chain(&enc, 16);
        assert_eq!(
            chain.iter().map(|l| l.len()).collect::<Vec<_>>(),
            vec![128, 32, 8]
        );
    }

    #[test]
    fn limits_size() {
        let t = Texture::new(8, 4, vec![200; 8 * 4 * 4]).limit_size(2);
        assert_eq!((t.width, t.height), (2, 1));
        assert_eq!(t.rgba.len(), 8);
        assert_eq!(t.rgba[0], 200);
    }

    #[test]
    fn non_multiple_of_four() {
        let mut d = dds_header(2, 2, b"DXT1");
        d.extend_from_slice(&[0x00, 0xF8, 0x00, 0x00, 0, 0, 0, 0]);
        let t = decode_dds(&d).unwrap();
        assert_eq!(t.rgba.len(), 2 * 2 * 4);
    }
}
