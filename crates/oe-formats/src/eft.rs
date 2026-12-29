//! Map ground textures (`.eft` belonging to a map).
//!
//! ```text
//! u32 0   u32 0x101   u32 tiles_x   u32 tiles_y
//! u32 table[16 * 16]     data tile shown in each cell of the global 16x16 grid
//! tiles_x * tiles_y tiles of 512 x 512 pixels, DXT1, row-major
//! ```
//!
//! The global grid covers the same area as the height map, x, y in
//! [-16384, 16384], so every cell is 2048 x 2048 cm. Row 0 is north (+Y).
//! Maps smaller than 16x16 tiles repeat in the table.
//!
//! Our own addition: a map with more than 16 tiles a side has a table of
//! tiles_x * tiles_x cells and is as much larger (see `Map::half_size`). The
//! original game cannot load those.

use thiserror::Error;

pub const GRID: usize = 16;
pub const TILE_PIXELS: usize = 512;
pub const TILE_BYTES: usize = TILE_PIXELS * TILE_PIXELS / 2; // DXT1
pub const HEADER_LEN: usize = 16 + GRID * GRID * 4;
/// The largest map we load: twice as wide as the original allows.
pub const MOST_CELLS: usize = 2 * GRID;

#[derive(Debug, Error)]
pub enum EftError {
    #[error("not a map texture: {0}")]
    Format(String),
}

#[derive(Debug, Clone)]
pub struct GroundTexture {
    pub tiles_x: usize,
    pub tiles_y: usize,
    /// Cells of the global grid per side, 16 in maps of the original.
    pub cells: usize,
    /// `table[row * cells + col]` = data tile index for global grid cell.
    pub table: Vec<u32>,
    data: Vec<u8>,
}

impl GroundTexture {
    pub fn parse(data: Vec<u8>) -> Result<GroundTexture, EftError> {
        if data.len() < HEADER_LEN {
            return Err(EftError::Format("file too short".into()));
        }
        let u = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
        if u(4) != 0x101 {
            return Err(EftError::Format(format!("unexpected version {:#x}", u(4))));
        }
        let (tiles_x, tiles_y) = (u(8) as usize, u(12) as usize);
        let cells = tiles_x.max(tiles_y).max(GRID);
        if tiles_x == 0 || tiles_y == 0 || cells > MOST_CELLS {
            return Err(EftError::Format(format!("{tiles_x}x{tiles_y} tiles")));
        }
        let start = 16 + cells * cells * 4;
        if data.len() < start + tiles_x * tiles_y * TILE_BYTES {
            return Err(EftError::Format("tile data too short".into()));
        }
        let table = (0..cells * cells).map(|i| u(16 + 4 * i)).collect();
        Ok(GroundTexture {
            tiles_x,
            tiles_y,
            cells,
            table,
            data,
        })
    }

    pub fn tile_count(&self) -> usize {
        self.tiles_x * self.tiles_y
    }

    /// Raw DXT1 data of a tile (512 x 512).
    pub fn tile(&self, index: usize) -> &[u8] {
        let o = 16 + self.cells * self.cells * 4 + index * TILE_BYTES;
        &self.data[o..o + TILE_BYTES]
    }

    /// Data tile for global grid cell (col, row), row 0 = north.
    pub fn tile_at(&self, col: usize, row: usize) -> Option<usize> {
        let t = *self.table.get(row * self.cells + col)? as usize;
        (t < self.tile_count()).then_some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let mut d = vec![0u8; HEADER_LEN + 2 * TILE_BYTES];
        d[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        d[8..12].copy_from_slice(&2u32.to_le_bytes());
        d[12..16].copy_from_slice(&1u32.to_le_bytes());
        for i in 0..GRID * GRID {
            d[16 + 4 * i..20 + 4 * i].copy_from_slice(&((i % 2) as u32).to_le_bytes());
        }
        d[HEADER_LEN + TILE_BYTES] = 0xAB;
        let t = GroundTexture::parse(d).unwrap();
        assert_eq!(t.tile_count(), 2);
        assert_eq!(t.tile_at(1, 0), Some(1));
        assert_eq!(t.tile(1)[0], 0xAB);
    }

    #[test]
    fn larger_than_the_original() {
        let (cells, start) = (32, 16 + 32 * 32 * 4);
        let mut d = vec![0u8; start + cells * TILE_BYTES];
        d[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        d[8..12].copy_from_slice(&32u32.to_le_bytes());
        d[12..16].copy_from_slice(&1u32.to_le_bytes());
        let last = 16 + 4 * (31 * 32 + 31);
        d[last..last + 4].copy_from_slice(&31u32.to_le_bytes());
        d[start + 31 * TILE_BYTES] = 0xCD;
        let t = GroundTexture::parse(d).unwrap();
        assert_eq!((t.cells, t.tile_at(31, 31)), (32, Some(31)));
        assert_eq!(t.tile(31)[0], 0xCD);
    }
}
