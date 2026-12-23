//! The turntable ladder: a base that turns, sections that slide out of each
//! other, and a basket that stays level. The parts are the prototype's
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
        Some(Ladder {
            now: Reach::default(),
            goal: None,
            base: origin("base")?,
            hinge: origin("l1")?,
            basket: origin("basket")?,
            sections,
            length: b[3] - b[0],
        })
    }

    pub fn max_out(&self) -> f32 {
        (self.sections - 1) as f32 * self.length * 0.85
    }

    pub fn at_rest(&self) -> bool {
        self.goal.is_none() && self.now.pitch < 0.01 && self.now.out < 1.0
    }

    pub fn moving(&self) -> bool {
        let to = self.goal.unwrap_or_default();
        (self.now.pitch - to.pitch).abs() > 0.01
            || (self.now.yaw - to.yaw).abs() > 0.01
            || (self.now.out - to.out).abs() > 1.0
    }

    pub fn is_up(&self) -> bool {
        self.goal.is_some() || !self.at_rest()
    }

    pub fn update(&mut self, dt: f32) {
        let step = |now: &mut f32, to: f32, speed: f32| {
            *now += (to - *now).clamp(-speed * dt, speed * dt);
        };
        let n = &mut self.now;
        let to = self.goal.unwrap_or_default();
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
            step(&mut n.pitch, to.pitch, RAISE);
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
        self.raised(self.now.out).transform_point3(self.basket)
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
        self.basket_at() + Vec3::Z * -4.0
    }

    /// Reach that brings the basket to `target` (vehicle space).
    pub fn towards(&self, target: Vec3) -> Reach {
        let d = target - self.base;
        // the hinge lies behind the turntable's centre
        let behind = (self.hinge - self.base).x;
        let along = (d.truncate().length() - behind).max(1.0);
        let up = target.z - self.hinge.z;
        let arm = self.basket.x - self.hinge.x;
        Reach {
            yaw: wrap(d.y.atan2(d.x)),
            pitch: up.atan2(along).clamp(0.05, MAX_PITCH),
            out: ((along * along + up * up).sqrt() - arm).clamp(0.0, self.max_out()),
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
        assert!(
            l.basket_at().distance(window) < 60.0,
            "{} {window}",
            l.basket_at()
        );
        l.goal = None;
        for _ in 0..3000 {
            l.update(0.02);
        }
        assert!(l.at_rest() && !l.moving());
        assert!(l.basket_at().distance(l.basket) < 2.0);
    }
}
