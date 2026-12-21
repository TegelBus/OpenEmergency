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

use thiserror::Error;

pub const GRID: usize = 16;
pub const TILE_PIXELS: usize = 512;
pub const TILE_BYTES: usize = TILE_PIXELS * TILE_PIXELS / 2; // DXT1
pub const HEADER_LEN: usize = 16 + GRID * GRID * 4;

#[derive(Debug, Error)]
pub enum EftError {
    #[error("not a map texture: {0}")]
    Format(String),
}

#[derive(Debug, Clone)]
pub struct GroundTexture {
    pub tiles_x: usize,
    pub tiles_y: usize,
    /// `table[row * 16 + col]` = data tile index for global grid cell.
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
        if tiles_x == 0 || tiles_y == 0 || tiles_x > GRID || tiles_y > GRID {
            return Err(EftError::Format(format!("{tiles_x}x{tiles_y} tiles")));
        }
        if data.len() < HEADER_LEN + tiles_x * tiles_y * TILE_BYTES {
            return Err(EftError::Format("tile data too short".into()));
        }
        let table = (0..GRID * GRID).map(|i| u(16 + 4 * i)).collect();
        Ok(GroundTexture {
            tiles_x,
            tiles_y,
            table,
            data,
        })
    }

    pub fn tile_count(&self) -> usize {
        self.tiles_x * self.tiles_y
    }

    /// Raw DXT1 data of a tile (512 x 512).
    pub fn tile(&self, index: usize) -> &[u8] {
        let o = HEADER_LEN + index * TILE_BYTES;
        &self.data[o..o + TILE_BYTES]
    }

    /// Data tile for global grid cell (col, row), row 0 = north.
    pub fn tile_at(&self, col: usize, row: usize) -> Option<usize> {
        let t = *self.table.get(row * GRID + col)? as usize;
        (t < self.tile_count()).then_some(t)
    }

    /// World bounds of global grid cell (col, row): min x, min y, max x, max y.
    pub fn cell_bounds(col: usize, row: usize) -> [f32; 4] {
        let size = 2.0 * crate::e4m::WORLD_HALF_SIZE / GRID as f32;
        let x0 = -crate::e4m::WORLD_HALF_SIZE + col as f32 * size;
        let y1 = crate::e4m::WORLD_HALF_SIZE - row as f32 * size;
        [x0, y1 - size, x0 + size, y1]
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
        assert_eq!(
            GroundTexture::cell_bounds(0, 0),
            [-16384.0, 14336.0, -14336.0, 16384.0]
        );
    }
}
