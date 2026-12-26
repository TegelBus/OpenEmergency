//! The turntable ladder: a base that turns, sections that slide out of each
//! other, and a basket at the end that folds out and stays level. The parts are the prototype's
//! superstructures "base", "l1", "l2", …, "basket" and "cannon", so ladders
//! of mods work the same way.

use glam::{Mat4, Vec3};
use oe_assets::{PartKind, VehicleAsset};

const TURN: f32 = 0.55;
const RAISE: f32 = 0.35;
const SLIDE: f32 = 150.0;
/// Clear of the cab before turning.
const CLEAR: f32 = 0.18;
const MAX_PITCH: f32 = 1.3;
/// Seconds the basket takes to fold out.
const FOLD: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Reach {
    pub yaw: f32,
    pub pitch: f32,
    /// How far the last section is out, cm.
    pub out: f32,
}

#[derive(Debug, Clone)]
pub struct Ladder {
    pub now: Reach,
    /// Where it goes to; `None` is back on the vehicle.
    pub goal: Option<Reach>,
    base: Vec3,
    hinge: Vec3,
    basket: Vec3,
    /// End of the last section.
    tip: Vec3,
    /// How far the basket is folded out, 0..1.
    fold: f32,
    /// Its floor, from its origin: folded, and hanging at the end.
    floors: [Vec3; 2],
    /// Number of sections.
    sections: usize,
    /// Length of one section.
    length: f32,
}

fn section(name: &str) -> Option<usize> {
    name.strip_prefix('l')?.parse().ok().filter(|n| *n > 0)
}

impl Ladder {
    /// A vehicle with the right parts has a ladder.
    pub fn of(asset: &VehicleAsset) -> Option<Ladder> {
        let part = |n: &str| {
            asset
                .parts
                .iter()
                .find(|p| p.kind == PartKind::Super && p.name == n)
        };
        let origin = |n: &str| part(n).map(|p| p.local.w_axis.truncate());
        let sections = asset
            .parts
            .iter()
            .filter(|p| p.kind == PartKind::Super)
            .filter_map(|p| section(&p.name))
            .max()?;
        let b = part("l1")?.model.bounds;
        let last = part(&format!("l{sections}"))?;
        let e = last.model.bounds;
        let end = Vec3::new(e[3], (e[1] + e[4]) * 0.5, (e[2] + e[5]) * 0.5);
        let floors = floors(&part("basket")?.model);
        Some(Ladder {
            now: Reach::default(),
            goal: None,
            base: origin("base")?,
            hinge: origin("l1")?,
            basket: origin("basket")?,
            tip: last.local.transform_point3(end),
            fold: 0.0,
            floors,
            sections,
            length: b[3] - b[0],
        })
    }

    pub fn max_out(&self) -> f32 {
        (self.sections - 1) as f32 * self.length * 0.85
    }

    pub fn at_rest(&self) -> bool {
        self.goal.is_none() && self.now.pitch < 0.01 && self.now.out < 1.0 && self.fold < 0.01
    }

    pub fn moving(&self) -> bool {
        let to = self.goal.unwrap_or_default();
        (self.now.pitch - to.pitch).abs() > 0.01
            || (self.now.yaw - to.yaw).abs() > 0.01
            || (self.now.out - to.out).abs() > 1.0
            || (self.fold - f32::from(self.goal.is_some())).abs() > 0.01
    }

    pub fn is_up(&self) -> bool {
        self.goal.is_some() || !self.at_rest()
    }

    /// Put it where it was in a saved game.
    pub fn put(&mut self, now: Reach) {
        self.now = now;
        self.fold = f32::from(now.pitch > CLEAR);
    }

    /// How far the basket is folded out, for its animation.
    pub fn folded_out(&self) -> f32 {
        self.fold
    }

    pub fn update(&mut self, dt: f32) {
        let step = |now: &mut f32, to: f32, speed: f32| {
            *now += (to - *now).clamp(-speed * dt, speed * dt);
        };
        let n = &mut self.now;
        let to = self.goal.unwrap_or_default();
        // the basket folds clear of the cab, with the ladder in
        let clear = n.pitch >= CLEAR.min(to.pitch) - 0.01;
        match self.goal.is_some() {
            true if clear => step(&mut self.fold, 1.0, 1.0 / FOLD),
            false if n.out < 1.0 => step(&mut self.fold, 0.0, 1.0 / FOLD),
            _ => {}
        }
        let turning = (n.yaw - to.yaw).abs() > 0.02;
        if turning || self.goal.is_none() {
            // first in, then around, clear of the cab
            step(&mut n.out, 0.0, SLIDE);
        }
        if turning {
            if n.pitch < CLEAR {
                step(&mut n.pitch, CLEAR + 0.01, RAISE);
            } else if n.out < 1.0 || self.goal.is_some() {
                step(&mut n.yaw, to.yaw, TURN);
            }
            return;
        }
        n.yaw = to.yaw;
        if self.goal.is_some() || n.out < 1.0 {
            let lowest = if self.goal.is_none() && self.fold > 0.0 {
                CLEAR.min(n.pitch)
            } else {
                0.0
            };
            step(&mut n.pitch, to.pitch.max(lowest), RAISE);
        }
        if (n.pitch - to.pitch).abs() < 0.3 {
            step(&mut n.out, to.out, SLIDE);
        }
    }

    fn turned(&self) -> Mat4 {
        Mat4::from_translation(self.base)
            * Mat4::from_rotation_z(self.now.yaw)
            * Mat4::from_translation(-self.base)
    }

    fn raised(&self, out: f32) -> Mat4 {
        self.turned()
            * Mat4::from_translation(self.hinge)
            * Mat4::from_rotation_y(-self.now.pitch)
            * Mat4::from_translation(Vec3::X * out - self.hinge)
    }

    /// Where the basket's origin is, in vehicle space.
    fn basket_at(&self) -> Vec3 {
        // it hangs level at the end, whatever the slope of the ladder
        let end = self.raised(self.now.out).transform_point3(self.tip);
        let turn = Mat4::from_rotation_z(self.now.yaw);
        end + turn.transform_vector3(self.basket - self.tip)
    }

    /// Moves a part from its place on the prototype to where it is now.
    pub fn place(&self, name: &str) -> Mat4 {
        match name {
            "base" => self.turned(),
            "basket" | "cannon" => {
                Mat4::from_translation(self.basket_at())
                    * Mat4::from_rotation_z(self.now.yaw)
                    * Mat4::from_translation(-self.basket)
            }
            n => match section(n) {
                Some(k) => {
                    let share = (k - 1) as f32 / (self.sections - 1).max(1) as f32;
                    self.raised(self.now.out * share)
                }
                None => Mat4::IDENTITY,
            },
        }
    }

    /// Floor of the basket, in vehicle space.
    pub fn stand(&self) -> Vec3 {
        let floor = self.floors[0].lerp(self.floors[1], self.fold);
        self.basket_at() + Mat4::from_rotation_z(self.now.yaw).transform_vector3(floor)
    }

    /// Reach that brings the floor of the basket to `target` (vehicle space).
    pub fn towards(&self, target: Vec3) -> Reach {
        let d = target - self.base;
        // the hinge lies behind the turntable's centre
        let behind = (self.hinge - self.base).x;
        let hangs = self.basket - self.tip + self.floors[1];
        let along = (d.truncate().length() - behind - hangs.x).max(1.0);
        let up = target.z - hangs.z - self.hinge.z;
        let end = self.tip - self.hinge;
        let far = (along * along + up * up).sqrt();
        Reach {
            yaw: wrap(d.y.atan2(d.x)),
            pitch: (up.atan2(along) - (end.z / far).clamp(-0.5, 0.5)).clamp(0.05, MAX_PITCH),
            out: (far - end.x).clamp(0.0, self.max_out()),
        }
    }

    /// Can the basket get to `target` (vehicle space)?
    pub fn can_reach(&self, target: Vec3) -> bool {
        let far = target.distance(self.hinge);
        far < self.max_out() + (self.basket.x - self.hinge.x) + 40.0
    }

    /// Up without a building to go to: a good place to fight fires from.
    pub fn lookout(&self) -> Reach {
        Reach {
            yaw: self.now.yaw,
            pitch: 0.95,
            out: self.max_out() * 0.55,
        }
    }
}

/// The floor of a basket from its origin, folded and hanging.
fn floors(model: &oe_assets::ModelAsset) -> [Vec3; 2] {
    let b = model.bounds;
    let floor = |lo: Vec3, hi: Vec3| {
        let m = (lo + hi) * 0.5;
        Vec3::new(m.x, m.y, lo.z + 4.0)
    };
    let folded = floor(Vec3::new(b[0], b[1], b[2]), Vec3::new(b[3], b[4], b[5]));
    let hangs = basket_way(model).and_then(|name| {
        let end = model.length(name)? * 1000.0;
        let all = model.posed(name, end, false)?;
        let mut all = all.iter().flatten().map(|v| Vec3::new(v[0], v[1], v[2]));
        let first = all.next()?;
        let (lo, hi) = all.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
        Some(floor(lo, hi))
    });
    [folded, hangs.unwrap_or(folded)]
}

/// The animation with which a basket, and the cannon on it, folds out.
pub fn basket_way(model: &oe_assets::ModelAsset) -> Option<&str> {
    let mut all = model.animations.iter().map(|a| a.name.as_str());
    all.find(|n| n.ends_with("basket_down"))
}

fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ladder() -> Ladder {
        Ladder {
            now: Reach::default(),
            goal: None,
            base: Vec3::new(-86.0, -4.0, 60.0),
            hinge: Vec3::new(-147.0, -4.0, 121.0),
            basket: Vec3::new(185.0, -4.0, 144.0),
            tip: Vec3::new(162.0, -4.0, 145.0),
            fold: 0.0,
            floors: [Vec3::Z * -4.0, Vec3::Z * -115.0],
            sections: 4,
            length: 304.0,
        }
    }

    #[test]
    fn reaches_a_window_and_comes_back() {
        let mut l = ladder();
        let window = Vec3::new(-300.0, 500.0, 600.0);
        l.goal = Some(l.towards(window));
        for _ in 0..3000 {
            l.update(0.02);
        }
        assert!(!l.moving());
        assert!(l.stand().distance(window) < 30.0, "{} {window}", l.stand());
        l.goal = None;
        for _ in 0..3000 {
            l.update(0.02);
        }
        assert!(l.at_rest() && !l.moving());
        assert!(l.basket_at().distance(l.basket) < 2.0);
    }
}
