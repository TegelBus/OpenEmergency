//! The fire plane: called for a spot, it flies over, drops its water in one
//! go and has to fetch more before it can come again. Everything whose
//! `unit.xml` says `<sendmode value="2"/>` works this way.

use super::*;
use glam::Mat4;

/// How high it flies, cm above the target.
const HEIGHT: f32 = 1700.0;
/// Half the length and width of what gets wet.
const LONG: f32 = 1600.0;
const WIDE: f32 = 550.0;
/// The water takes this long to get down, seconds.
const FALLS: f32 = 0.8;
/// Fetching water, seconds.
const REFILL: f32 = 120.0;

/// Where a plane drops its water, and whether it did.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Raid {
    target: [f32; 3],
    dropped: bool,
}

/// How far `p` is along the way through `target`, when it is in the strip
/// that gets wet.
fn in_strip(p: V2, target: V2, way: V2) -> bool {
    let d = p - target;
    d.dot(way).abs() < LONG && d.dot(way.perp()).abs() < WIDE
}

impl App {
    /// Seconds until the plane is full again.
    pub(super) fn plane_wait(&self) -> Option<f32> {
        (self.state.plane_wait > 0.0).then_some(self.state.plane_wait)
    }

    pub(super) fn order_plane(&mut self, unit: &UnitEntry, asset: Arc<VehicleAsset>, to: Vec3) {
        let Some(world) = self.world.clone() else {
            return;
        };
        if let Some(t) = self.plane_wait() {
            let (m, s) = (t as u32 / 60, t as u32 % 60);
            let known = self.texts.get("ID_PLANE_DURATION");
            let text = known.map_or("Available in\n%d:%02d", |t| t.as_str());
            let text = text.replacen("%d", &m.to_string(), 1);
            let text = text.replacen("%02d", &format!("{s:02}"), 1);
            self.toast(text.replace("\\n", " ").replace('\n', " "));
            return;
        }
        let price = match self.has_base() {
            true => 0,
            false => unit.price.unwrap_or(0) as i64,
        };
        if price > self.hud.money {
            self.toast(format!("Not enough money for the {}", unit.name));
            return;
        }
        let b = world.map.bounds();
        let to = to.truncate();
        if to.x < b[0] || to.y < b[1] || to.x > b[3] || to.y > b[4] {
            self.toast("Not possible here");
            return;
        }
        self.hud.money -= price;
        self.radio_call("Spawn");
        let way = V2::from_angle(self.incident_rng.next_u32() as f32 % 6283.0 / 1000.0);
        let far = V2::new(b[3] - b[0], b[4] - b[1]).length() * 0.5;
        let start = to - way * far;
        let speed = unit.speed.unwrap_or(140.0);
        let heading = way.y.atan2(way.x);
        let mut v = Vehicle::new(self.next_id, &unit.name, asset, speed, start, heading);
        self.next_id += 1;
        v.from_base = self.has_base().then(|| unit.key.clone());
        v.selectable = false;
        v.flies = true;
        v.leaving = true;
        v.altitude = HEIGHT;
        v.flight = Some((to + way * far, false));
        let z = world.map.top_at(to.x, to.y);
        v.raid = Some(Raid {
            target: [to.x, to.y, z],
            dropped: false,
        });
        self.order_marker = Some((to.extend(z), 0.0));
        self.vehicles.push(v);
        self.state.plane_wait = REFILL;
    }

    /// One step of the planes; helicopters fly in `fly`.
    pub(super) fn fly_planes(&mut self, dt: f32) {
        self.state.plane_wait = (self.state.plane_wait - dt).max(0.0);
        for i in 0..self.vehicles.len() {
            let v = &mut self.vehicles[i];
            let (Some(mut raid), Some((exit, _))) = (v.raid, v.flight) else {
                continue;
            };
            let way = V2::from_angle(v.heading);
            // faster than anything on the road
            v.speed = v.max_speed * 1.8;
            v.position += way * v.speed * dt;
            let [x, y, z] = raid.target;
            let target = V2::new(x, y);
            let at = v.position.extend(z + HEIGHT);
            v.transform = Mat4::from_translation(at) * Mat4::from_rotation_z(v.heading);
            // the water keeps going forward while it falls
            let ahead = (target - v.position).dot(way) - v.speed * FALLS;
            let (id, speed) = (v.id, v.speed);
            if (exit - v.position).dot(way) <= 0.0 {
                v.flight = None;
                v.speed = 0.0;
            }
            if ahead.abs() < LONG {
                if let Some(vfs) = self.vfs.clone() {
                    let to = at + way.extend(-1.0) * HEIGHT;
                    self.fires.spray(&vfs, id, at, to, "watercloud01");
                }
            } else {
                self.fires.stop_spray(id);
            }
            if !raid.dropped && ahead < -LONG - speed * FALLS {
                raid.dropped = true;
                self.vehicles[i].raid = Some(raid);
                self.water_falls(target, way);
            }
        }
    }

    /// The water comes down.
    fn water_falls(&mut self, target: V2, way: V2) {
        self.fires.drench(|p| in_strip(p, target, way));
        for p in &mut self.persons {
            let outside = p.in_vehicle.is_none() && p.house.is_none() && !p.hidden;
            if outside && in_strip(p.position, target, way) {
                // tons of water: it can knock people down
                p.health.hurt(crate::persons::MAX_LIFE * 0.6);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strip_along_the_way() {
        let (t, way) = (V2::new(100.0, 0.0), V2::X);
        assert!(in_strip(V2::new(1500.0, 300.0), t, way));
        assert!(!in_strip(V2::new(1800.0, 0.0), t, way));
        assert!(!in_strip(V2::new(100.0, 700.0), t, way));
        assert!(in_strip(V2::new(100.0, 700.0), t, V2::Y));
    }
}
