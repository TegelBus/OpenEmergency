//! The time of day and the weather: how much light there is and from where,
//! which lamps burn, rain, snow and lightning.

use std::sync::Arc;

use glam::Vec3;
use oe_assets::house::Show;
use oe_assets::world::Lamp;
use oe_assets::{Texture, WorldAsset};
use oe_formats::e4p::Shines;

use crate::mission::Weather;
use crate::world_renderer::{Corona, Pool};

/// What the game's light picture says about the middle of the day.
const NOON_FULL: f32 = 179.0;
const NOON_SHADE: f32 = 68.0;
/// Where the sun is in the middle of the day, and the moon.
const SUN: Vec3 = Vec3::new(0.42, -0.38, 0.82);
const MOON: Vec3 = Vec3::new(-0.35, -0.42, 0.84);
/// The sun is highest at one o'clock, and up for seven hours around that.
const HIGHEST: f32 = 13.0;
const HALF_DAY: f32 = 7.0;

/// Light and weather of one frame. All light is measured against a clear
/// noon, in screen (not linear) values.
#[derive(Clone, Debug)]
pub struct Sky {
    pub sun_dir: Vec3,
    pub sun: Vec3,
    pub shade: Vec3,
    /// Something in full light.
    pub level: Vec3,
    pub lamps_on: bool,
    pub fog: f32,
    pub fog_color: Vec3,
    pub rain: f32,
    pub snow: f32,
    pub hail: f32,
    pub storm: f32,
    pub flash: f32,
    /// Seconds, to move the rain with.
    pub time: f32,
}

impl Default for Sky {
    fn default() -> Sky {
        Sky {
            sun_dir: SUN.normalize(),
            sun: Vec3::ONE,
            shade: Vec3::ONE,
            level: Vec3::ONE,
            lamps_on: false,
            fog: 0.0,
            fog_color: Vec3::ONE,
            rain: 0.0,
            snow: 0.0,
            hail: 0.0,
            storm: 0.0,
            flash: 0.0,
            time: 0.0,
        }
    }
}

/// Light in the shade and in full light at this hour, 0..255. The picture
/// starts at midnight at the top; from left to right a surface gets more
/// light.
fn light_at(picture: &Texture, hour: f32) -> (Vec3, Vec3) {
    let (w, h) = (picture.width as usize, picture.height as usize);
    if w == 0 || h == 0 {
        return (Vec3::splat(NOON_SHADE), Vec3::splat(NOON_FULL));
    }
    let at = (hour / 24.0).rem_euclid(1.0) * h as f32;
    let (row, part) = (at as usize % h, at.fract());
    let pixel = |x: usize, y: usize| {
        let i = (y % h * w + x) * 4;
        let p = &picture.rgba[i..i + 3];
        Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
    };
    let row_at = |x: usize| pixel(x, row).lerp(pixel(x, row + 1), part);
    (row_at(0), row_at(w - 1))
}

/// Direction to the sun or the moon, and how much of a shadow it throws.
fn sun_at(hour: f32) -> (Vec3, f32) {
    let from_noon = (hour - HIGHEST) / HALF_DAY;
    let noon = SUN.normalize();
    if from_noon.abs() >= 1.0 {
        let up = ((from_noon.abs() - 1.0) * HALF_DAY).min(1.0);
        return (MOON.normalize(), up);
    }
    let west = Vec3::new(-0.38, -0.42, 0.0).normalize();
    let (s, c) = (from_noon * 70f32.to_radians()).sin_cos();
    let clear = ((1.0 - from_noon.abs()) * HALF_DAY).min(1.0);
    ((noon * c + west * s).normalize(), clear)
}

impl Sky {
    /// `clock` in seconds since midnight.
    pub fn at(picture: Option<&Texture>, clock: f32, weather: &Weather, flash: f32) -> Sky {
        let mut sky = Sky::default();
        if let Some(p) = picture {
            let hour = (clock / 3600.0).rem_euclid(24.0);
            let (shade, full) = light_at(p, hour);
            let (dir, clear) = sun_at(hour);
            let sun = (full - shade).max(Vec3::ZERO) / (NOON_FULL - NOON_SHADE);
            sky.sun_dir = dir;
            sky.sun = sun * clear;
            // between sun and moon the light comes from everywhere
            sky.shade = shade / NOON_SHADE + sun * (1.0 - clear) * 0.7;
            sky.level = full / NOON_FULL;
            sky.lamps_on = sky.level.element_sum() / 3.0 < 0.62;
        }
        sky.rain = weather.rain.shown();
        sky.snow = weather.snow.shown();
        sky.fog = weather.fog.shown();
        sky.storm = weather.storm.shown();
        // clouds: less sun, softer shadows
        let clouds = (sky.fog.max(sky.rain * 1.6)).min(1.0);
        sky.shade += sky.sun * clouds * 0.3;
        sky.sun *= 1.0 - clouds * 0.75;
        sky.level *= 1.0 - clouds * 0.15;
        if let Some(c) = weather.fog_color {
            sky.fog_color = Vec3::from(c) / 255.0;
        }
        sky.flash = flash;
        sky
    }
}

/// A number from 0 to 1 that is always the same for `n`.
pub fn dice(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    x = (x ^ (x >> 15)).wrapping_mul(0x85eb_ca6b);
    x = (x ^ (x >> 13)).wrapping_mul(0xc2b2_ae35);
    (x ^ (x >> 16)) as f32 / u32::MAX as f32
}

/// Is somebody still (or already) up behind window number `n`?
fn awake(n: u32, hour: f32) -> bool {
    let (who, when) = (dice(n * 2), dice(n * 2 + 1));
    let evening = (hour - 16.0).rem_euclid(24.0);
    who < 0.65 && evening < 4.5 + when * 6.0 || who > 0.6 && evening > 12.5 + when
}

/// ARGB to 0..1.
pub fn rgb(c: u32) -> Vec3 {
    Vec3::new(
        ((c >> 16) & 255) as f32,
        ((c >> 8) & 255) as f32,
        (c & 255) as f32,
    ) / 255.0
}

/// A lamp of the map that burns now.
#[derive(Clone)]
struct Burning<T> {
    what: T,
    flash: oe_formats::e4p::Flash,
}

/// What burns on the map, until the next time somebody looks.
#[derive(Clone, Default)]
pub struct Lamps {
    key: Option<(bool, i64, usize, usize, usize)>,
    pools: Vec<Burning<Pool>>,
    coronas: Vec<Burning<Corona>>,
    /// Lit windows: colour and corners.
    pub panes: Arc<Vec<(Vec3, Vec<Vec3>)>>,
    /// Sheets over a room, that make all below them lighter.
    pub veils: Arc<Vec<(Vec3, Vec<Vec3>)>>,
}

type Panes = Arc<Vec<(Vec3, Vec<Vec3>)>>;

/// The sheets that lie over a whole room, and the other panes.
fn apart(panes: Vec<(Vec3, Vec<Vec3>)>) -> (Panes, Panes) {
    let (veils, panes) = panes.into_iter().partition(|(_, p)| {
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        n.z.abs() > 0.9 * n.length() && n.length() > 100_000.0
    });
    (Arc::new(veils), Arc::new(panes))
}

impl Lamps {
    /// Look again which lamps burn, when something may have changed.
    pub fn update(
        &mut self,
        world: &WorldAsset,
        on: bool,
        clock: f32,
        gone: &Arc<std::collections::HashSet<usize>>,
        open: &std::collections::HashSet<usize>,
        lit: &std::collections::BTreeSet<u32>,
    ) {
        let key = (
            on,
            (clock / 300.0) as i64,
            gone.len(),
            open.len(),
            lit.len(),
        );
        if self.key == Some(key) {
            return;
        }
        *self = Lamps {
            key: Some(key),
            ..Default::default()
        };
        let mut panes = Vec::new();
        for (n, lamp) in world.lamps.iter().enumerate() {
            let l = &lamp.light;
            let burns = match l.shines {
                Shines::Always => true,
                Shines::AtNight => on,
                Shines::SomeNights => on && awake(n as u32, clock / 3600.0),
            };
            let there = lamp.instance.is_none_or(|i| {
                !gone.contains(&i)
                    && match world.instances[i].show {
                        Show::Always => true,
                        Show::Closed(h) => !open.contains(&h),
                        Show::Open(h) => open.contains(&h),
                    }
            });
            // scripts switch the special ones; other kinds need a driver
            // (parked cars) or a crossing
            let on = match l.kind {
                0 => burns,
                4 => lit.contains(&(crate::fire::OBJECT_ID_BASE + lamp.object as u32)),
                _ => false,
            };
            if !on || !there {
                continue;
            }
            self.put_on(world, lamp, &mut panes);
        }
        (self.veils, self.panes) = apart(panes);
    }

    /// Exactly those that `on` says.
    pub fn of(world: &WorldAsset, on: impl Fn(&Lamp) -> bool) -> Lamps {
        let mut lamps = Lamps::default();
        let mut panes = Vec::new();
        for lamp in world.lamps.iter().filter(|l| on(l)) {
            lamps.put_on(world, lamp, &mut panes);
        }
        (lamps.veils, lamps.panes) = apart(panes);
        lamps
    }

    fn put_on(&mut self, world: &WorldAsset, lamp: &Lamp, panes: &mut Vec<(Vec3, Vec<Vec3>)>) {
        let l = &lamp.light;
        let flash = l.flash;
        let place = |p: [f32; 3]| lamp.transform.transform_point3(Vec3::from(p));
        if let Some((map, corners)) = &l.pool {
            if let Some(map) = world.lightmaps.get(map) {
                let what = Pool {
                    corners: corners.map(place),
                    color: rgb(l.color),
                    map: map.clone(),
                };
                self.pools.push(Burning { what, flash });
            }
        }
        if l.corona {
            let what = Corona {
                position: place(l.offset),
                color: lamp.glow.map(|c| c * 1.1),
                size: l.corona_size.clamp(4.0, 200.0) * 0.6,
            };
            self.coronas.push(Burning { what, flash });
        }
        let faces = l.panes.iter();
        panes.extend(faces.map(|(c, p)| (rgb(*c), p.iter().map(|p| place(*p)).collect())));
    }

    pub fn draw(&self, time: f32, pools: &mut Vec<Pool>, coronas: &mut Vec<Corona>) {
        pools.extend(
            self.pools
                .iter()
                .filter(|b| b.flash.is_lit(time))
                .map(|b| b.what.clone()),
        );
        coronas.extend(
            self.coronas
                .iter()
                .filter(|b| b.flash.is_lit(time))
                .map(|b| b.what),
        );
    }
}

/// Lightning: when the next one comes, and how bright it is now.
#[derive(Clone, Default)]
pub struct Lightning {
    wait: f32,
    age: Option<f32>,
    thunder: Option<f32>,
    count: u32,
}

impl Lightning {
    pub fn strike(&mut self) {
        self.count += 1;
        self.age = Some(0.0);
        // the storm is a few hundred metres away
        self.thunder.get_or_insert(0.4 + dice(self.count) * 2.5);
    }

    /// Let time pass; true when there is thunder to be heard.
    pub fn update(&mut self, dt: f32, amount: f32) -> bool {
        if let Some(a) = &mut self.age {
            *a += dt;
            if *a > 0.6 {
                self.age = None;
            }
        }
        if amount > 0.0 {
            // a full thunderstorm has one every four seconds or so
            self.wait += dt * amount / 4.0;
            if self.wait > 0.4 + dice(self.count.wrapping_add(7919)) * 1.2 {
                self.wait = 0.0;
                self.strike();
            }
        }
        if let Some(t) = &mut self.thunder {
            *t -= dt;
            if *t <= 0.0 {
                self.thunder = None;
                return true;
            }
        }
        false
    }

    /// 0..1: a bright flash and a weaker one right after it.
    pub fn brightness(&self) -> f32 {
        self.age.map_or(0.0, |a| {
            let first = (1.0 - a / 0.15).max(0.0);
            let second = if a > 0.2 {
                (1.0 - (a - 0.2) / 0.4).max(0.0)
            } else {
                0.0
            };
            first.max(second * 0.6)
        })
    }
}

/// Where the drops or flakes are: wrapped around the middle of the view, so
/// that they stay in their place when the camera moves.
pub fn falling(
    amount: f32,
    most: usize,
    middle: Vec3,
    size: f32,
    velocity: Vec3,
    time: f32,
) -> impl Iterator<Item = (u32, Vec3)> {
    let n = (amount.clamp(0.0, 1.0).sqrt() * most as f32) as u32;
    let gone = velocity * time;
    (0..n).map(move |i| {
        let start = Vec3::new(dice(i * 3), dice(i * 3 + 1), dice(i * 3 + 2)) * size;
        let away = start + gone - middle;
        let half = Vec3::splat(size / 2.0);
        (
            i,
            middle + (away + half).rem_euclid(Vec3::splat(size)) - half,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Black at midnight, white at noon; the shade gets a third of it.
    fn picture() -> Texture {
        let mut rgba = Vec::new();
        for y in 0..24 {
            let v = 12 - (12i32 - y).abs();
            for part in [NOON_SHADE, NOON_FULL] {
                let v = (part * v as f32 / 12.0) as u8;
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        Texture {
            width: 2,
            height: 24,
            rgba,
            has_alpha: false,
        }
    }

    #[test]
    fn dark_at_night_and_light_at_noon() {
        let at = |h: f32| Sky::at(Some(&picture()), h * 3600.0, &Weather::default(), 0.0);
        let (noon, night, late) = (at(12.0), at(0.0), at(18.0));
        assert!((noon.level.x - 1.0).abs() < 0.01 && !noon.lamps_on);
        assert!(night.level.x < 0.01 && night.lamps_on);
        assert!(late.level.x > night.level.x && late.level.x < noon.level.x);
        assert!(late.sun_dir.z < noon.sun_dir.z && late.sun_dir.z > 0.0);
    }

    #[test]
    fn thunder_follows_lightning() {
        let mut l = Lightning::default();
        assert!(!l.update(100.0, 0.0));
        l.strike();
        assert!(l.brightness() > 0.9);
        let heard = (0..40).filter(|_| l.update(0.1, 0.0)).count();
        assert_eq!((heard, l.brightness()), (1, 0.0));
    }

    #[test]
    fn rain_stays_around_the_camera() {
        let middle = Vec3::new(5000.0, -300.0, 200.0);
        let v = Vec3::new(100.0, 0.0, -2500.0);
        let all: Vec<_> = falling(1.0, 200, middle, 1000.0, v, 77.0).collect();
        assert_eq!(all.len(), 200);
        for (_, p) in all {
            assert!((p - middle).abs().max_element() <= 500.1);
        }
    }
}
