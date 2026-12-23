//! Vertex animation of rigid models (`M` and `A` records): rotors, support
//! legs, doors that fold. Every frame lists the vertices that are not where
//! the model has them, as an offset from there.

use crate::v3o::Model;
use std::collections::HashMap;

/// Offset of a vertex and its normal in one frame.
type Offset = ([f32; 3], Option<[f32; 3]>);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MuscleFrame {
    /// Until the next frame, ms.
    pub duration: f32,
    /// By vertex index.
    pub moved: HashMap<u32, Offset>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MuscleAnimation {
    pub name: String,
    pub frames: Vec<MuscleFrame>,
}

impl MuscleAnimation {
    pub fn duration(&self) -> f32 {
        self.frames.iter().map(|f| f.duration).sum()
    }

    /// The two frames around `time` (ms) and how far it is between them.
    pub fn at(&self, time: f32, looping: bool) -> Option<(&MuscleFrame, &MuscleFrame, f32)> {
        let last = self.frames.last()?;
        let total = self.duration();
        let mut t = match looping && total > 0.0 {
            true => time.rem_euclid(total),
            false => time,
        };
        for (i, f) in self.frames.iter().enumerate() {
            if t < f.duration {
                let next = match self.frames.get(i + 1) {
                    Some(n) => n,
                    None if looping => &self.frames[0],
                    None => f,
                };
                return Some((f, next, t / f.duration));
            }
            t -= f.duration;
        }
        Some((last, last, 0.0))
    }

    /// Where a vertex is at `time`, as offsets of position and normal.
    pub fn offset(a: &MuscleFrame, b: &MuscleFrame, k: f32, vertex: u32) -> Option<Offset> {
        let (x, y) = (a.moved.get(&vertex), b.moved.get(&vertex));
        if x.is_none() && y.is_none() {
            return None;
        }
        let p = |o: Option<&Offset>| o.map_or([0.0; 3], |o| o.0);
        let (pa, pb) = (p(x), p(y));
        let normal = x.or(y).and_then(|o| o.1);
        let position = std::array::from_fn(|i| pa[i] + (pb[i] - pa[i]) * k);
        Some((position, normal))
    }
}

/// `fly12` → `fly`: the exporter numbers the frames.
fn base_name(frame: &str) -> &str {
    frame.trim_end_matches(|c: char| c.is_ascii_digit())
}

pub fn animations(model: &Model) -> Vec<MuscleAnimation> {
    let mut out: Vec<MuscleAnimation> = Vec::new();
    for r in &model.extra {
        let num = |i: usize| r.fields.get(i).and_then(|f| f.trim().parse::<f32>().ok());
        match r.tag.as_str() {
            "M" => {
                let name = r.fields.first().map_or("", |f| f.trim());
                let base = base_name(name).to_lowercase();
                if out.last().is_none_or(|a| a.name != base) {
                    out.push(MuscleAnimation {
                        name: base,
                        frames: Vec::new(),
                    });
                }
                let frame = MuscleFrame {
                    duration: num(1).unwrap_or(0.0).max(0.0),
                    ..Default::default()
                };
                if let Some(a) = out.last_mut() {
                    a.frames.push(frame);
                }
            }
            "A" => {
                let Some(frame) = out.last_mut().and_then(|a| a.frames.last_mut()) else {
                    continue;
                };
                // vertices count from 1
                let v = num(0).unwrap_or(0.0) as u32;
                let (Some(x), Some(y), Some(z)) = (num(1), num(2), num(3)) else {
                    continue;
                };
                let normal = match (num(4), num(5), num(6)) {
                    (Some(x), Some(y), Some(z)) => Some([x / 256.0, y / 256.0, z / 256.0]),
                    _ => None,
                };
                if v > 0 {
                    let offset = [x / 100.0, y / 100.0, z / 100.0];
                    frame.moved.insert(v - 1, (offset, normal));
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_blend_and_loop() {
        let frame = |x: f32| MuscleFrame {
            duration: 100.0,
            moved: HashMap::from([(0, ([x, 0.0, 0.0], None))]),
        };
        let a = MuscleAnimation {
            name: "fly".into(),
            frames: vec![frame(0.0), frame(10.0)],
        };
        let x = |t: f32, looping: bool| {
            let (f, g, k) = a.at(t, looping).unwrap();
            MuscleAnimation::offset(f, g, k, 0).unwrap().0[0]
        };
        assert_eq!(x(50.0, true), 5.0);
        assert_eq!(x(150.0, true), 5.0);
        assert_eq!(x(250.0, true), 5.0);
        assert_eq!(x(900.0, false), 10.0);
        assert_eq!(base_name("dlk_support_out12"), "dlk_support_out");
    }
}
