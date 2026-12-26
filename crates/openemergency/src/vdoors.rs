//! The doors of vehicles: crew doors, shutters of equipment lockers, rear
//! doors and masts. They open for whoever uses them and close again.

use glam::{Mat4, Vec2, Vec3};
use oe_assets::VehicleAsset;

/// `DAT_…` of the script interface, `ActionType` of a door.
pub const EQUIPMENT: i32 = 1;
pub const PERSON: i32 = 2;
pub const SPECIAL: i32 = 3;

/// The door of a wreck under the shears, bent open bit by bit.
pub const SLICE: &str = "slice";

/// Seconds a door takes, and stays open for somebody.
const SWING: f32 = 0.5;
const STAY: f32 = 1.6;

#[derive(Debug, Clone, Copy, Default)]
struct State {
    /// 0 closed … 1 open.
    open: f32,
    /// Seconds from closed to open.
    time: f32,
    /// Stay open for so many more seconds; `f32::INFINITY` until told.
    stay: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Doors {
    states: Vec<State>,
    /// How far the shears have come with it, 0 to 1.
    pub cut: f32,
}

impl Doors {
    pub fn of(asset: &VehicleAsset) -> Doors {
        Doors {
            states: vec![State::default(); asset.doors.len()],
            cut: 0.0,
        }
    }

    /// Open or close all doors of a kind, as scripts do.
    pub fn set(&mut self, asset: &VehicleAsset, action: i32, open: bool, secs: f32) {
        for (s, d) in self.states.iter_mut().zip(&asset.doors) {
            if d.door.action == action {
                s.stay = if open { f32::INFINITY } else { 0.0 };
                s.time = secs.max(0.05);
            }
        }
    }

    /// Somebody at `from` (seen from the vehicle) uses a door: the nearest of
    /// its kind opens for a moment, both halves of it.
    pub fn use_near(&mut self, asset: &VehicleAsset, action: i32, from: Vec2) {
        let Some(n) = nearest(asset, action, from) else {
            return;
        };
        let used = &asset.doors[n];
        for (s, d) in self.states.iter_mut().zip(&asset.doors) {
            let half = action == SPECIAL && d.door.action == action;
            if std::ptr::eq(d, used) || half {
                s.time = SWING;
                s.stay = s.stay.max(STAY);
            }
        }
    }

    /// Returns whether a door just fell shut.
    pub fn update(&mut self, dt: f32) -> bool {
        let mut shut = false;
        for s in &mut self.states {
            if s.stay <= 0.0 && s.open <= 0.0 {
                continue;
            }
            let step = dt / s.time.max(0.05);
            if s.stay > 0.0 {
                s.open = (s.open + step).min(1.0);
                s.stay -= dt;
            } else {
                s.open = (s.open - step).max(0.0);
                shut |= s.open == 0.0;
            }
        }
        shut
    }

    /// Where door `n` has moved, as a change of the vehicle's own space.
    pub fn moved(&self, asset: &VehicleAsset, n: usize) -> Mat4 {
        let (Some(s), Some(d)) = (self.states.get(n), asset.doors.get(n)) else {
            return Mat4::IDENTITY;
        };
        if s.open <= 0.0 {
            return Mat4::IDENTITY;
        }
        // slow at both ends
        let k = s.open * s.open * (3.0 - 2.0 * s.open);
        let turn = if d.door.shutter {
            // rolls up under its upper edge
            let top = Mat4::from_translation(Vec3::new(0.0, 0.0, d.bounds[5]));
            top * Mat4::from_scale(Vec3::new(1.0, 1.0, (1.0 - k).max(0.02))) * top.inverse()
        } else {
            let axis = Vec3::from(d.door.axis).try_normalize().unwrap_or(Vec3::Z);
            Mat4::from_axis_angle(axis, (d.door.angle * k).to_radians())
        };
        d.hinge * turn * d.hinge.inverse()
    }
}

/// Where one cuts somebody out of a wreck, in the car's own space.
pub fn cut_spot(asset: &VehicleAsset, from: Vec2) -> Option<Vec2> {
    let kinds = [SPECIAL, PERSON, EQUIPMENT];
    kinds.iter().find_map(|k| spot(asset, *k, from))
}

/// The door of a kind nearest to a point beside the vehicle.
fn nearest(asset: &VehicleAsset, action: i32, from: Vec2) -> Option<usize> {
    let far = |n: &usize| asset.doors[*n].center.truncate().distance(from);
    (0..asset.doors.len())
        .filter(|&n| asset.doors[n].door.action == action)
        .min_by(|a, b| far(a).total_cmp(&far(b)))
}

/// Where one stands to use that door, in the vehicle's own space.
pub fn spot(asset: &VehicleAsset, action: i32, from: Vec2) -> Option<Vec2> {
    let at = asset.doors[nearest(asset, action, from)?].center.truncate();
    let (c, half) = (asset.center.truncate(), asset.size.truncate() * 0.5);
    let d = at - c;
    // the outside it is closest to
    let back = d.x + half.x;
    let side = half.y - d.y.abs();
    if back < side {
        return Some(Vec2::new(c.x - half.x - 45.0, c.y));
    }
    Some(Vec2::new(at.x, c.y + d.y.signum() * (half.y + 40.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(doors: Vec<oe_assets::VehicleDoor>) -> VehicleAsset {
        VehicleAsset {
            prototype: String::new(),
            name: String::new(),
            parts: Vec::new(),
            lights: Vec::new(),
            doors,
            size: Vec3::new(400.0, 200.0, 200.0),
            center: Vec3::ZERO,
            commands: Vec::new(),
            task_type: 0,
            material: String::new(),
            flags: 0,
            transports: 0,
            seats: 0,
            mover: oe_assets::Mover::Land,
        }
    }

    fn door(action: i32, x: f32, y: f32) -> oe_assets::VehicleDoor {
        oe_assets::VehicleDoor {
            door: oe_formats::e4p::Door {
                axis: [0.0, 0.0, 1.0],
                angle: 90.0,
                entrance: false,
                action,
                shutter: false,
            },
            hinge: Mat4::from_translation(Vec3::new(x, y, 0.0)),
            center: Vec3::new(x, y, 0.0),
            bounds: [0.0; 6],
        }
    }

    #[test]
    fn the_nearest_door_opens_and_shuts() {
        let a = asset(vec![
            door(PERSON, 100.0, 95.0),
            door(PERSON, 100.0, -95.0),
            door(SPECIAL, -195.0, 40.0),
        ]);
        let mut d = Doors::of(&a);
        d.use_near(&a, PERSON, Vec2::new(90.0, 150.0));
        d.update(1.0);
        assert_ne!(d.moved(&a, 0), Mat4::IDENTITY);
        assert_eq!(d.moved(&a, 1), Mat4::IDENTITY);
        d.update(1.0);
        assert!(d.update(1.0));
        assert_eq!(d.moved(&a, 0), Mat4::IDENTITY);
        d.set(&a, SPECIAL, true, 0.6);
        for _ in 0..100 {
            d.update(1.0);
        }
        assert_ne!(d.moved(&a, 2), Mat4::IDENTITY);
    }

    #[test]
    fn one_stands_outside_the_door() {
        let a = asset(vec![door(PERSON, 100.0, 95.0), door(SPECIAL, -195.0, 40.0)]);
        let s = spot(&a, PERSON, Vec2::ZERO).unwrap();
        assert_eq!(s, Vec2::new(100.0, 140.0));
        assert_eq!(spot(&a, SPECIAL, Vec2::ZERO).unwrap().x, -245.0);
        assert_eq!(spot(&a, EQUIPMENT, Vec2::ZERO), None);
    }
}
