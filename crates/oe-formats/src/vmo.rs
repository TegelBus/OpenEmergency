//! Skeletal animations: `.vmo`.
//!
//! Every person model has a `.vmo` next to it with at least its bind pose.
//! Most persons share the animations in `Models/Persons/adult_anim.vmo`
//! (walk, run, idle, kneel, use hose, treat injured, …); animals and a few
//! special persons carry their own.
//!
//! ```text
//! "VMOTC"  u8 version (1)  u16 animation count  u32 total frames  u32 bone count
//! per animation:
//!     name           null-terminated
//!     17 bytes       (always zero in the files seen)
//!     u16 frames, u16 bones
//!     frames × 6 i32 bounding box of the pose (min xyz, max xyz)
//!     frames × u32   how long the key frame lasts, in milliseconds
//!     frames × 24 bytes (always zero)
//!     per bone:  name (null-terminated), frames × 16 f32
//!                (4x4 matrix, row-major, relative to the parent bone)
//! ```

use thiserror::Error;

#[derive(Debug, Error, PartialEq)]
pub enum VmoError {
    #[error("not a VMO file")]
    BadMagic,
    #[error("file ends early (at byte {0})")]
    Truncated(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyFrame {
    /// How long this pose is held before blending into the next, in ms.
    pub duration_ms: u32,
    pub bounds: [i32; 6],
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoneTrack {
    pub name: String,
    /// One row-major 4x4 matrix per key frame, relative to the parent bone.
    pub matrices: Vec<[f32; 16]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub name: String,
    pub frames: Vec<KeyFrame>,
    pub bones: Vec<BoneTrack>,
}

impl Animation {
    pub fn duration_ms(&self) -> u32 {
        self.frames.iter().map(|f| f.duration_ms).sum()
    }

    /// Key frame index and blend factor (0..1 towards the next key frame)
    /// at `time_ms`. With `looping` the last frame blends back into the first.
    pub fn frame_at(&self, time_ms: f32, looping: bool) -> (usize, usize, f32) {
        let n = self.frames.len();
        if n <= 1 {
            return (0, 0, 0.0);
        }
        let total = self.duration_ms().max(1) as f32;
        let mut t = if looping {
            time_ms.rem_euclid(total)
        } else {
            time_ms.clamp(0.0, total)
        };
        for (i, f) in self.frames.iter().enumerate() {
            let d = f.duration_ms.max(1) as f32;
            if t < d {
                let next = if i + 1 < n {
                    i + 1
                } else if looping {
                    0
                } else {
                    i
                };
                return (i, next, t / d);
            }
            t -= d;
        }
        (n - 1, n - 1, 0.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnimationSet {
    pub bone_count: usize,
    pub animations: Vec<Animation>,
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], VmoError> {
        let s = self
            .d
            .get(self.p..self.p + n)
            .ok_or(VmoError::Truncated(self.p))?;
        self.p += n;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, VmoError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, VmoError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, VmoError> {
        Ok(self.u32()? as i32)
    }
    fn f32(&mut self) -> Result<f32, VmoError> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn cstr(&mut self) -> Result<String, VmoError> {
        let rest = self.d.get(self.p..).ok_or(VmoError::Truncated(self.p))?;
        let len = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or(VmoError::Truncated(self.p))?;
        let s = rest[..len].iter().map(|&b| b as char).collect();
        self.p += len + 1;
        Ok(s)
    }
}

impl AnimationSet {
    pub fn parse(data: &[u8]) -> Result<AnimationSet, VmoError> {
        if !data.starts_with(b"VMOTC") {
            return Err(VmoError::BadMagic);
        }
        let mut r = Reader { d: data, p: 6 };
        let count = r.u16()? as usize;
        let _total_frames = r.u32()?;
        let bone_count = r.u32()? as usize;
        let mut animations = Vec::with_capacity(count);
        for _ in 0..count {
            let name = r.cstr()?;
            r.take(17)?;
            let frame_count = r.u16()? as usize;
            let bones = r.u16()? as usize;
            let mut bounds = Vec::with_capacity(frame_count);
            for _ in 0..frame_count {
                let mut b = [0i32; 6];
                for v in &mut b {
                    *v = r.i32()?;
                }
                bounds.push(b);
            }
            let mut frames = Vec::with_capacity(frame_count);
            for b in bounds {
                frames.push(KeyFrame {
                    duration_ms: r.u32()?,
                    bounds: b,
                });
            }
            r.take(24 * frame_count)?;
            let mut tracks = Vec::with_capacity(bones);
            for _ in 0..bones {
                let name = r.cstr()?;
                let mut matrices = Vec::with_capacity(frame_count);
                for _ in 0..frame_count {
                    let mut m = [0f32; 16];
                    for v in &mut m {
                        *v = r.f32()?;
                    }
                    matrices.push(m);
                }
                tracks.push(BoneTrack { name, matrices });
            }
            animations.push(Animation {
                name,
                frames,
                bones: tracks,
            });
        }
        Ok(AnimationSet {
            bone_count,
            animations,
        })
    }

    pub fn get(&self, name: &str) -> Option<&Animation> {
        self.animations
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(frames: &[(u32, f32)]) -> Vec<u8> {
        let mut d = b"VMOTC\x01".to_vec();
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&(frames.len() as u32).to_le_bytes());
        d.extend_from_slice(&1u32.to_le_bytes());
        d.extend_from_slice(b"walk\0");
        d.extend_from_slice(&[0; 17]);
        d.extend_from_slice(&(frames.len() as u16).to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        for _ in frames {
            for v in [-1i32, -1, 0, 1, 1, 100] {
                d.extend_from_slice(&v.to_le_bytes());
            }
        }
        for (ms, _) in frames {
            d.extend_from_slice(&ms.to_le_bytes());
        }
        d.extend_from_slice(&vec![0; 24 * frames.len()]);
        d.extend_from_slice(b"anchor\0");
        for (_, z) in frames {
            let mut m = [0f32; 16];
            m[0] = 1.0;
            m[5] = 1.0;
            m[10] = 1.0;
            m[15] = 1.0;
            m[11] = *z;
            for v in m {
                d.extend_from_slice(&v.to_le_bytes());
            }
        }
        d
    }

    #[test]
    fn parses_and_samples() {
        let set = AnimationSet::parse(&build(&[(100, 0.0), (300, 10.0)])).unwrap();
        let a = set.get("WALK").unwrap();
        assert_eq!(a.duration_ms(), 400);
        assert_eq!(a.bones[0].name, "anchor");
        assert_eq!(a.bones[0].matrices[1][11], 10.0);
        assert_eq!(a.frame_at(50.0, true), (0, 1, 0.5));
        let (i, j, _) = a.frame_at(250.0, true);
        assert_eq!((i, j), (1, 0));
        assert_eq!(a.frame_at(1000.0, false).0, 1);
    }

    #[test]
    fn rejects_other_files() {
        assert_eq!(AnimationSet::parse(b"xyz"), Err(VmoError::BadMagic));
    }
}
