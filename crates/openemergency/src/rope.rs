//! The helicopter's rope: an engineer goes down on it, brings somebody up,
//! or stays below. (Part of `App`.)

use super::*;
use glam::Mat4;

/// How fast the rope runs, cm per second.
const WINCH: f32 = 260.0;
/// Seconds to fasten somebody.
const FASTEN: f32 = 2.5;
/// From the hands on the rope down to the feet; the roping animations hang
/// from the hands.
const BODY: f32 = 190.0;
/// Where the rope leaves the helicopter: out of the side door.
const WINCH_AT: Vec3 = Vec3::new(-10.0, 45.0, 78.0);

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Rope {
    /// The engineer.
    pub who: u32,
    /// Who is to be brought up; nobody: the engineer stays below.
    pub fetch: Option<u32>,
    /// Rope out, cm.
    pub out: f32,
    /// Seconds spent at the bottom.
    pub below: f32,
    pub up: bool,
    /// Fastened to the rope.
    pub loaded: bool,
}

/// The ends of a helicopter's rope, for drawing.
pub fn line(v: &Vehicle) -> Option<[Vec3; 2]> {
    let r = v.rope.as_ref().filter(|r| r.out > 1.0)?;
    let top = v.transform.transform_point3(WINCH_AT);
    Some([top, top - Vec3::Z * r.out])
}

impl App {
    /// The engineer of vehicle `vi` goes to the rope; without one nothing
    /// happens.
    pub(super) fn rope_down(&mut self, vi: usize, fetch: Option<u32>) {
        let id = self.vehicles[vi].id;
        let mut crew = self.persons.iter().filter(|p| p.rides_in(id));
        let Some(who) = crew.find(|p| p.is_engineer()).map(|p| p.id) else {
            return;
        };
        if self.vehicles[vi].rope.is_none() && self.vehicles[vi].altitude > 100.0 {
            self.vehicles[vi].rope = Some(Rope {
                who,
                fetch,
                out: 0.0,
                below: 0.0,
                up: false,
                loaded: false,
            });
        }
    }

    pub(super) fn ropes(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        for vi in 0..self.vehicles.len() {
            let v = &self.vehicles[vi];
            let Some(mut r) = v.rope.clone() else {
                continue;
            };
            let (id, heading) = (v.id, v.heading);
            let top = v.transform.transform_point3(WINCH_AT);
            let at = top.truncate();
            let floor = world.map.height_at(at.x, at.y);
            let mut done = false;
            // they hang from the end of the rope
            let hang = |app: &mut App, who: u32, lower: f32, out: f32| {
                if let Some(p) = app.person_mut(who) {
                    p.stop();
                    p.in_vehicle = None;
                    p.outdoors();
                    let ahead = V2::from_angle(heading) * if lower > 0.0 { 40.0 } else { 0.0 };
                    p.position = at + ahead;
                    p.heading = heading;
                    let z = top.z - out - lower;
                    p.aloft = Some(z);
                    p.transform = Mat4::from_translation(p.position.extend(z))
                        * Mat4::from_rotation_z(heading);
                }
            };
            let bottom = top.z - floor - BODY;
            if !r.up && r.out < bottom {
                r.out = (r.out + WINCH * dt).min(bottom);
                hang(self, r.who, 0.0, r.out);
            } else if !r.up {
                r.below += dt;
                let target = r.fetch.and_then(|t| {
                    let p = self.persons.iter().find(|p| p.id == t)?;
                    let near = p.position.distance(at) < 400.0;
                    (near && p.on_foot() && p.house.is_none()).then_some(t)
                });
                match target {
                    Some(t) => {
                        hang(self, r.who, 0.0, r.out);
                        // they wait for it
                        if let Some(p) = self.person_mut(t) {
                            p.stop();
                            p.held = 1.0;
                        }
                        if r.below >= FASTEN {
                            r.loaded = true;
                            r.up = true;
                        }
                    }
                    // came for nothing: up again
                    None if r.fetch.is_some() => r.up = true,
                    None => {
                        if let Some(p) = self.person_mut(r.who) {
                            p.aloft = None;
                            p.position = world.nav_person.nearest_free(at).unwrap_or(at);
                            p.place(&world.map);
                        }
                        r.up = true;
                    }
                }
            } else {
                r.out = (r.out - WINCH * dt).max(0.0);
                if r.fetch.is_some() {
                    hang(self, r.who, 0.0, r.out);
                }
                if let Some(t) = r.fetch.filter(|_| r.loaded) {
                    hang(self, t, 35.0, r.out);
                }
                done = r.out <= 0.0;
            }
            if done && r.fetch.is_some() {
                let load = r.fetch.filter(|_| r.loaded);
                for who in [Some(r.who), load].into_iter().flatten() {
                    if let Some(p) = self.person_mut(who) {
                        p.aloft = None;
                        p.in_vehicle = Some(id);
                        p.patient = Some(who) == load;
                    }
                }
                if let Some(load) = load {
                    self.deselect(load);
                }
            }
            self.vehicles[vi].rope = (!done).then_some(r);
        }
    }

    /// `--scenario rope`: the helicopter brings somebody up, then puts the
    /// engineer down.
    pub(super) fn test_rope(&mut self, vid: u32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let stop = std::env::var("OE_STOP").unwrap_or_default();
        let Some(v) = self.vehicles.iter().find(|v| v.id == vid) else {
            return;
        };
        let at = v.position;
        // everybody got out: in again, and up
        for p in self.persons.iter_mut().filter(|p| p.is_engineer()) {
            p.stop();
            p.actions.clear();
            p.in_vehicle = Some(vid);
        }
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) {
            v.actions.clear();
            v.altitude = 700.0;
        }
        self.simulate(1.0 / 30.0);
        let engineer = |app: &App| {
            let mut all = app.persons.iter();
            all.any(|p| p.is_engineer() && p.rides_in(vid))
        };
        println!("engineer aboard: {}", engineer(self));
        self.selected_persons.clear();
        self.selected = Some(vid);
        let commands: Vec<String> = self.available_commands().into_iter().map(|c| c.0).collect();
        println!("can: {}", commands.join(" "));
        let run = |app: &mut App, secs: usize, until: &dyn Fn(&App) -> bool| {
            for s in 0..secs * 30 {
                if until(app) {
                    return s / 30;
                }
                app.simulate(1.0 / 30.0);
            }
            secs
        };
        let idle = |a: &App| {
            let v = a.vehicles.iter().find(|v| v.id == vid);
            v.is_some_and(|v| v.actions.is_idle())
        };
        for (command, hurt) in [("LiftWithRope", true), ("EvacuatePerson", false)] {
            let spot = world.nav_person.near_road(at + V2::new(1200.0, 900.0));
            let Some(victim) = self.new_civilian(spot) else {
                return;
            };
            if let Some(p) = self.person_mut(victim) {
                p.stop();
                p.actions.clear();
                p.ambient = false;
                p.held = 60.0;
                if hurt {
                    p.health.injure(700.0);
                }
            }
            run(self, 1, &|_| false);
            let ok = self.run_command(command, Some(victim as i64), spot.extend(0.0));
            println!("{command} -> {ok}");
            if stop == "lift" && hurt {
                run(self, 60, &|a| {
                    let v = a.vehicles.iter().find(|v| v.id == vid);
                    let r = v.and_then(|v| v.rope.as_ref());
                    r.is_some_and(|r| r.loaded && r.out < 330.0)
                });
                self.test_look = Some(spot);
                return;
            }
            let t = run(self, 60, &idle);
            let p = self.persons.iter().find(|p| p.id == victim);
            println!(
                "  after {t} s aboard: {}, engineer aboard: {}",
                p.is_some_and(|p| p.in_vehicle == Some(vid) && p.patient),
                engineer(self)
            );
        }
        let spot = world.nav_person.near_road(at - V2::new(900.0, 600.0));
        let height = world.map.height_at(spot.x, spot.y);
        let ok = self.run_command("LetDownEngineer", Some(FLOOR_ID), spot.extend(height));
        println!("LetDownEngineer -> {ok}");
        let t = run(self, 60, &idle);
        let below = self
            .persons
            .iter()
            .find(|p| p.is_engineer() && p.on_foot() && p.aloft.is_none())
            .map(|p| p.position.distance(spot));
        println!("  after {t} s; engineer {below:?} cm from the spot");
        self.test_look = Some(spot);
    }
}
