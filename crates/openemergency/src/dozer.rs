//! The bulldozer and the truck that brings it, and loads on trucks.
//! (Part of `App`.)

use super::*;
use crate::units::Bucket;
use glam::Mat4;

/// Seconds the bucket takes to go up or down.
const BUCKET: f32 = 3.4;
/// Seconds it takes to flatten something.
const FLATTEN: f32 = 5.3;

impl App {
    /// Vehicles, wrecks and things on a truck, in a bucket or on a hook go
    /// where that goes.
    pub(super) fn carry_loads(&mut self) {
        /// Where the load is: the point it hangs from or stands on.
        enum Place {
            Hook(Vec3, f32),
            On(Vec3, f32),
        }
        /// Where the cab of a truck ends, as part of its length from the middle.
        const CAB: f32 = 0.25;
        // `long`: how far the load reaches along the truck
        let place = |v: &Vehicle, radius: f32, long: f32| {
            if let Some(c) = &v.crane {
                let at = v.transform.transform_point3(c.hook_now());
                return Place::Hook(at, v.heading + c.now.yaw);
            }
            let local = match &v.bucket {
                Some(b) => Vec3::new(
                    v.asset.center.x + v.asset.size.x * 0.5 + radius * 0.6,
                    0.0,
                    8.0 + 45.0 * b.height(),
                ),
                None => {
                    // a long one sticks out behind, not into the cab
                    let size = v.asset.size;
                    let most = v.asset.center.x + size.x * CAB - long * 0.5;
                    Vec3::new((-size.x * 0.12).min(most), 0.0, size.z * 0.45)
                }
            };
            Place::On(v.transform.transform_point3(local), v.heading)
        };
        for i in 0..self.vehicles.len() {
            let Some(c) = self.vehicles[i].loaded_on else {
                continue;
            };
            let v = &self.vehicles[i];
            let Some(at) = self
                .vehicles
                .iter()
                .find(|t| t.id == c)
                .map(|t| place(t, v.half_length(), v.asset.size.x))
            else {
                self.vehicles[i].loaded_on = None;
                self.vehicles[i].hangs = None;
                continue;
            };
            let v = &mut self.vehicles[i];
            let (at, heading) = match at {
                Place::Hook(p, turn) => {
                    let below = Vec3::Z * (v.asset.center.z + v.asset.size.z * 0.5);
                    (p - below, turn + v.hangs.unwrap_or(0.0))
                }
                Place::On(p, turn) => (p, turn),
            };
            v.transform = Mat4::from_translation(at) * Mat4::from_rotation_z(heading);
            v.position = at.truncate();
            v.heading = heading;
            v.waiting = 0.0;
        }
        let mut lost = Vec::new();
        for t in self.things.list.iter_mut().filter(|t| !t.gone) {
            let Some(c) = t.on else {
                continue;
            };
            if let Some(v) = self.vehicles.iter().find(|v| v.id == c) {
                let (low, high) = t.extent(&t.turned);
                t.transform = match place(v, t.radius(), high.x - low.x) {
                    Place::Hook(p, turn) => t.hanging(p, Mat4::from_rotation_z(turn) * t.turned),
                    Place::On(p, turn) => t.standing(p, Mat4::from_rotation_z(turn) * t.turned),
                };
            } else if !self.persons.iter().any(|p| p.id == c) {
                // it left the map with whoever took it
                lost.push(t.id as i64);
            }
        }
        for id in lost {
            self.things.remove(id);
        }
    }

    /// Lower the bucket of bulldozer `vi`, or raise it; false when done.
    pub(super) fn move_bucket(&mut self, vi: usize, up: bool) -> bool {
        let v = &mut self.vehicles[vi];
        let Some(b) = &mut v.bucket else {
            return false;
        };
        b.down = !up;
        b.time < BUCKET
    }

    /// Bulldozer `vi` takes something in its bucket; false when done.
    pub(super) fn scoop(&mut self, vi: usize, target: u32) -> bool {
        let v = &self.vehicles[vi];
        let (id, at, heading, reach) = (v.id, v.position, v.heading, v.half_length() + 500.0);
        if v.actions.elapsed < 0.7 {
            return true;
        }
        let Some(t) = self.things.get(target as i64) else {
            return false;
        };
        let near = t.center().truncate().distance(at) < reach + t.radius();
        if near && self.load_on(id).is_none() {
            let turned = Mat4::from_rotation_z(-heading) * t.turn();
            self.things.take(target as i64, id, turned);
        }
        false
    }

    /// The bulldozer drives its bucket through something until it is flat;
    /// false when it is.
    pub(super) fn flatten(&mut self, vi: usize, target: u32) -> bool {
        let v = &mut self.vehicles[vi];
        let (at, reach, elapsed) = (v.position, v.half_length() + 500.0, v.actions.elapsed);
        let Some(b) = &mut v.bucket else {
            return false;
        };
        let near = self
            .things
            .get(target as i64)
            .filter(|t| t.center().truncate().distance(at) < reach + t.radius())
            .map(|t| t.center());
        let Some(center) = near else {
            b.working = false;
            return false;
        };
        let started = !std::mem::replace(&mut b.working, elapsed < FLATTEN);
        if started && elapsed < FLATTEN {
            self.effect_at("rockdust01", center);
        }
        if elapsed < FLATTEN {
            return true;
        }
        self.fires.douse(target as i64);
        self.things.remove(target as i64);
        self.effect_at("thud01", center);
        false
    }

    /// Put down what vehicle `vi` carries: in front of the bucket, behind a
    /// truck, or at `at`.
    pub(super) fn put_down(&mut self, vi: usize, at: Option<V2>) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let v = &self.vehicles[vi];
        let (id, ahead) = (v.id, V2::from_angle(v.heading));
        let t = self.things.carried(id);
        let Some(t) = t else {
            return;
        };
        let front = v.asset.center.x + v.asset.size.x * 0.5;
        let spot = at
            .filter(|p| p.distance(v.position) < 1500.0)
            .unwrap_or_else(|| match v.bucket {
                Some(_) => v.position + ahead * (front + t.radius() * 0.6),
                None => v.position - ahead * (v.half_length() * 1.3 + t.radius()),
            });
        let (target, to) = (
            t.id as i64,
            t.standing(things::ground(&world.map, spot), t.turn()),
        );
        self.things.put(target, to);
    }

    /// The game's (or mod's) bulldozer.
    fn bulldozer(&mut self) -> Option<(UnitEntry, Arc<VehicleAsset>)> {
        let kind = self.consts.as_mut()?.get("VT_THW_FGRR_RL");
        let mut units = self.catalog.clone();
        units.sort_by_key(|u| !u.hidden);
        units.into_iter().find_map(|u| {
            let a = self.vehicle_asset(&u.prototype).ok()?;
            (Some(a.task_type as i64) == kind).then_some((u, a))
        })
    }

    /// The bulldozer drives off its truck.
    pub(super) fn unload_dozer(&mut self, vi: usize) {
        let Some(world) = self.world.clone() else {
            return;
        };
        if self.vehicles[vi].boat_gone {
            return;
        }
        let Some((unit, asset)) = self.bulldozer() else {
            self.toast("This mod has no bulldozer");
            return;
        };
        let v = &mut self.vehicles[vi];
        v.boat_gone = true;
        let back = V2::from_angle(v.heading) * (v.half_length() + asset.size.x * 0.9);
        let mut d = Vehicle::new(
            self.next_id,
            &unit.name,
            asset,
            unit.speed.unwrap_or(60.0),
            v.position - back,
            v.heading,
        );
        d.blue_lights = v.blue_lights;
        self.next_id += 1;
        d.update_transform(&world.map);
        self.vehicles.push(d);
    }

    /// Bulldozer `vi` drives onto truck `target`; false when done.
    pub(super) fn drive_onto(&mut self, vi: usize, target: u32) -> bool {
        let v = &self.vehicles[vi];
        if v.actions.elapsed < 2.0 {
            return true;
        }
        let (id, at) = (v.id, v.position);
        if self.load_on(id).is_some() {
            return false;
        }
        let Some(t) = self.vehicles.iter_mut().find(|t| t.id == target) else {
            return false;
        };
        if !t.boat_gone || t.position.distance(at) > t.half_length() + 900.0 {
            return false;
        }
        t.boat_gone = false;
        let v = &mut self.vehicles[vi];
        v.stop();
        v.speed = 0.0;
        // the lists are in use: it goes with the next step
        v.leaving = true;
        self.select_instead(id, target);
        false
    }

    /// (test) The bulldozer comes off its truck, flattens and carries things,
    /// and goes back.
    pub(super) fn test_dozer(&mut self, vid: u32) {
        let run = |app: &mut App, secs: usize, until: &dyn Fn(&App) -> bool| {
            for s in 0..secs * 30 {
                if until(app) {
                    return s / 30;
                }
                app.simulate(1.0 / 30.0);
            }
            secs
        };
        let stop = std::env::var("OE_STOP").unwrap_or_default();
        self.selected_persons.clear();
        self.selected = Some(vid);
        let ok = self.run_command("UnloadVehicle", None, Vec3::ZERO);
        println!("UnloadVehicle -> {ok}");
        run(self, 2, &|_| false);
        let Some(d) = self.vehicles.iter().find(|v| v.bucket.is_some()) else {
            println!("no bulldozer");
            return;
        };
        let (dozer, from) = (d.id, d.position);
        self.selected = Some(dozer);
        let commands: Vec<String> = self.available_commands().into_iter().map(|c| c.0).collect();
        println!("bulldozer: {}", commands.join(" "));
        for (command, flag, until) in [
            ("Planate", "OF_BULLDOZABLE", "flat"),
            ("PickUp", "OF_CARRYABLE_BY_BULLDOZER", "bucket"),
        ] {
            let far = |t: &things::Thing| t.center().truncate().distance(from);
            let mut near: Vec<_> = (self.things.list.iter())
                .filter(|t| !t.gone && t.has(flag) && far(t) < 8000.0)
                .map(|t| (far(t), t.id, t.prototype.clone()))
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            println!("{} things for {command}", near.len());
            let found = near
                .into_iter()
                .filter(|(_, id, _)| {
                    let (Some(t), Some(w)) = (self.things.get(*id as i64), &self.world) else {
                        return false;
                    };
                    let (at, most) = (t.center().truncate(), 350.0 + t.radius());
                    w.nav.nearest_where(at, |p| p.distance(at) < most).is_some()
                })
                .take(40)
                .collect::<Vec<_>>()
                .into_iter()
                .find(|(_, id, _)| self.run_command(command, Some(*id as i64), Vec3::ZERO));
            let Some((_, id, name)) = found else {
                println!("{command} is not possible");
                continue;
            };
            let idle = |a: &App| {
                let v = a.vehicles.iter().find(|v| v.id == dozer);
                v.is_some_and(|v| v.actions.is_idle())
            };
            if stop == "push" && command == "Planate" {
                run(self, 90, &|a| {
                    let v = a.vehicles.iter().find(|v| v.id == dozer);
                    v.is_some_and(|v| v.bucket.as_ref().is_some_and(|b| b.working && b.time > 2.0))
                });
                return;
            }
            let t = run(self, 120, &idle);
            println!(
                "{command} {name}: {} after {t} s",
                if self.things.get(id as i64).is_none() {
                    "gone"
                } else if self.load_on(dozer) == Some(id) {
                    "in the bucket"
                } else {
                    "still there"
                }
            );
            if stop == until {
                return;
            }
        }
        println!("Drop -> {}", self.run_command("Drop", None, Vec3::ZERO));
        run(self, 2, &|_| false);
        println!("still carries: {:?}", self.load_on(dozer));
        let ok = self.run_command("UploadVehicle", Some(vid as i64), Vec3::ZERO);
        println!("UploadVehicle -> {ok}");
        let t = run(self, 90, &|a| !a.vehicles.iter().any(|v| v.id == dozer));
        println!("back on the truck after {t} s");
    }
}

impl Bucket {
    /// 0 on the ground, 1 all the way up.
    pub fn height(&self) -> f32 {
        let part = (self.time / BUCKET).clamp(0.0, 1.0);
        if self.down {
            1.0 - part
        } else {
            part
        }
    }
}
