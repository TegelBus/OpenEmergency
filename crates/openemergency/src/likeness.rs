//! A small picture of a vehicle for the information window, for those the
//! game and the mod have none of: drawn from its model, without the GPU.

use eframe::egui::{Color32, ColorImage};
use glam::{Mat4, Vec3};

use crate::units::Vehicle;

const WIDTH: usize = 220;
const HEIGHT: usize = 190;
/// Every pixel is made of so many by so many.
const FINE: usize = 3;

/// What the camera sees: colour and depth of every fine pixel.
struct Canvas {
    w: usize,
    h: usize,
    color: Vec<[f32; 3]>,
    depth: Vec<f32>,
}

/// A corner on the canvas: x and y in pixels, depth, texture place.
type Corner = (Vec3, [f32; 2]);

impl Canvas {
    fn new(w: usize, h: usize) -> Canvas {
        // light above, dark below, like the game's own
        let row = |y: usize| {
            let t = y as f32 / h as f32;
            [0.30 - 0.18 * t, 0.42 - 0.24 * t, 0.55 - 0.28 * t]
        };
        Canvas {
            w,
            h,
            color: (0..w * h).map(|i| row(i / w)).collect(),
            depth: vec![f32::MAX; w * h],
        }
    }

    fn triangle(&mut self, c: [Corner; 3], paint: impl Fn(f32, f32) -> Option<[f32; 3]>) {
        let [a, b, d] = c.map(|c| c.0);
        let area = (b.x - a.x) * (d.y - a.y) - (b.y - a.y) * (d.x - a.x);
        if area.abs() < 1e-6 {
            return;
        }
        let span = |lo: f32, hi: f32, most: usize| {
            (lo.max(0.0) as usize)..((hi.max(0.0).ceil() as usize + 1).min(most))
        };
        let across = span(a.x.min(b.x).min(d.x), a.x.max(b.x).max(d.x), self.w);
        for y in span(a.y.min(b.y).min(d.y), a.y.max(b.y).max(d.y), self.h) {
            for x in across.clone() {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let v = ((px - a.x) * (d.y - a.y) - (py - a.y) * (d.x - a.x)) / area;
                let w = ((b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x)) / area;
                let u = 1.0 - v - w;
                if u < 0.0 || v < 0.0 || w < 0.0 {
                    continue;
                }
                let (i, z) = (y * self.w + x, u * a.z + v * b.z + w * d.z);
                if z >= self.depth[i] {
                    continue;
                }
                let at = |k: usize| u * c[0].1[k] + v * c[1].1[k] + w * c[2].1[k];
                if let Some(color) = paint(at(0), at(1)) {
                    self.color[i] = color;
                    self.depth[i] = z;
                }
            }
        }
    }

    fn image(&self) -> ColorImage {
        let (w, h) = (self.w / FINE, self.h / FINE);
        let pixel = |i: usize| {
            let (x, y) = (i % w * FINE, i / w * FINE);
            let mut sum = [0.0; 3];
            for k in 0..FINE * FINE {
                let c = self.color[(y + k / FINE) * self.w + x + k % FINE];
                (0..3).for_each(|n| sum[n] += c[n]);
            }
            let [r, g, b] = sum.map(|c| (c / (FINE * FINE) as f32 * 255.0).min(255.0) as u8);
            Color32::from_rgb(r, g, b)
        };
        ColorImage::new([w, h], (0..w * h).map(pixel).collect())
    }
}

/// The vehicle seen from ahead, a little from the side and above.
pub fn of(vehicle: &Vehicle) -> ColorImage {
    let mut canvas = Canvas::new(WIDTH * FINE, HEIGHT * FINE);
    let asset = &vehicle.asset;
    let look = Vec3::new(-0.80, 0.52, -0.34).normalize();
    let view = Mat4::look_to_rh(asset.center - look * 5000.0, look, Vec3::Z);
    // as large as fits
    let half = asset.size * 0.5;
    let (mut most, sides) = (glam::Vec2::ONE, [-1.0f32, 1.0]);
    for x in sides {
        for y in sides {
            for z in sides {
                let p = asset.center + half * Vec3::new(x, y, z);
                most = most.max(view.transform_point3(p).truncate().abs());
            }
        }
    }
    let (w, h) = (canvas.w as f32, canvas.h as f32);
    let scale = (w * 0.46 / most.x).min(h * 0.44 / most.y);
    let sun = Vec3::new(0.45, -0.45, 0.77).normalize();
    for part in asset.parts.iter().filter(|p| vehicle.shows(p)) {
        for s in &part.model.surfaces {
            let corner = |i: u32| {
                let v = &s.vertices[i as usize];
                let p = part.local.transform_point3(Vec3::new(v[0], v[1], v[2]));
                let q = view.transform_point3(p);
                let at = Vec3::new(w * 0.5 + q.x * scale, h * 0.5 - q.y * scale, -q.z);
                (p, (at, [v[6], v[7]]))
            };
            for t in s.indices.as_chunks::<3>().0 {
                let [a, b, c] = [corner(t[0]), corner(t[1]), corner(t[2])];
                let n = (b.0 - a.0).cross(c.0 - a.0).normalize_or_zero();
                // whichever side is seen
                let n = if n.dot(look) > 0.0 { -n } else { n };
                let light = 0.55 + 0.75 * n.dot(sun).max(0.0);
                canvas.triangle([a.1, b.1, c.1], |u, v| {
                    let Some(tex) = &s.texture else {
                        return Some([0.5 * light; 3]);
                    };
                    let (tw, th) = (tex.width as usize, tex.height as usize);
                    let x = (u.rem_euclid(1.0) * tw as f32) as usize;
                    let y = (v.rem_euclid(1.0) * th as f32) as usize;
                    let i = (y.min(th - 1) * tw + x.min(tw - 1)) * 4;
                    let c = &tex.rgba[i..i + 4];
                    if s.has_holes() && c[3] < 128 {
                        return None;
                    }
                    Some([c[0], c[1], c[2]].map(|c| c as f32 / 255.0 * light))
                });
            }
        }
    }
    canvas.image()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_nearer_covers() {
        let mut c = Canvas::new(FINE, FINE);
        let full = |z: f32| {
            let far = 4.0 * FINE as f32;
            [(0.0, 0.0), (far, 0.0), (0.0, far)].map(|(x, y)| (Vec3::new(x, y, z), [0.0; 2]))
        };
        c.triangle(full(5.0), |_, _| Some([1.0, 0.0, 0.0]));
        c.triangle(full(9.0), |_, _| Some([0.0, 1.0, 0.0]));
        assert_eq!(c.image().pixels()[0], Color32::from_rgb(255, 0, 0));
        c.triangle(full(1.0), |_, _| None);
        assert_eq!(c.image().pixels()[0], Color32::from_rgb(255, 0, 0));
    }
}
