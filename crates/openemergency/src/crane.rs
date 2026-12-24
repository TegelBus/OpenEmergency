//! The crane on a truck: a base that turns, sections that slide out of each
//! other ("arm", "arm2", …) and a hook on a cable. The parts are the
//! prototype's superstructures, so cranes of mods work the same way.
//! (The second half is part of `App`.)

use super::*;
use glam::Mat4;
use oe_assets::PartKind;

const TURN: f32 = 0.45;
const RAISE: f32 = 0.35;
const SLIDE: f32 = 160.0;
const WIND: f32 = 90.0;
/// High enough to turn over the cab.
const CLEAR: f32 = 0.45;
const MAX_PITCH: f32 = 1.35;
/// From the end of the arm down to the bottom of the hook, wound up.
const HOOK: f32 = 95.0;
/// How high loads are lifted, cm.
const LIFT: f32 = 130.0;
/// Seconds the support legs take.
const LEGS: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pose {
    pub yaw: f32,
    pub pitch: f32,
    /// How far the last section is out, cm.
    pub out: f32,
    /// Cable let out, cm.
    pub drop: f32,
}

#[derive(Debug, Clone)]
pub struct Crane {
    pub now: Pose,
    /// Where it goes to; `None` is back on the vehicle.
    pub goal: Option<Pose>,
    base: Vec3,
    hinge: Vec3,
    /// End of the arm at rest, straight above the hook.
    tip: Vec3,
    hook: Vec3,
    /// Name of each section and how much of `out` it moves along.
    sections: Vec<(String, f32)>,
    length: f32,
}

fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

impl Crane {
    /// A vehicle with the right parts has a crane.
    pub fn of(asset: &VehicleAsset) -> Option<Crane> {
        let supers = || asset.parts.iter().filter(|p| p.kind == PartKind::Super);
        let at = |n: &str| {
            let p = supers().find(|p| p.name == n)?;
            Some(p.local.w_axis.truncate())
        };
        let mut arms: Vec<_> = supers().filter(|p| p.name.starts_with("arm")).collect();
        let end = |p: &oe_assets::VehiclePart| p.local.w_axis.x + p.model.bounds[3];
        let width = |p: &oe_assets::VehiclePart| p.model.bounds[4] - p.model.bounds[1];
        // the section that holds the hook reaches furthest; the others fit
        // into each other
        arms.sort_by(|a, b| width(b).total_cmp(&width(a)));
        let last = (0..arms.len()).max_by(|a, b| end(arms[*a]).total_cmp(&end(arms[*b])))?;
        let last = arms.remove(last);
        arms.push(last);
        let steps = (arms.len() - 1).max(1) as f32;
        let hook = at("hook")?;
        let hinge = at("arm")?;
        let b = last.model.bounds;
        Some(Crane {
            now: Pose::default(),
            goal: None,
            base: at("base")?,
            hinge,
            tip: Vec3::new(hook.x, hook.y, last.local.w_axis.z),
            hook,
            sections: arms
                .iter()
                .enumerate()
                .map(|(i, p)| (p.name.clone(), i as f32 / steps))
                .collect(),
            length: b[3] - b[0],
        })
    }

    fn max_out(&self) -> f32 {
        (self.sections.len() - 1) as f32 * self.length * 0.8
    }

    fn arm(&self) -> f32 {
        self.tip.x - self.hinge.x
    }

    pub fn at_rest(&self) -> bool {
        self.goal.is_none() && self.arrived(&Pose::default())
    }

    fn arrived(&self, to: &Pose) -> bool {
        let n = &self.now;
        wrap(n.yaw - to.yaw).abs() < 0.01
            && (n.pitch - to.pitch).abs() < 0.01
            && (n.out - to.out).abs() < 1.0
            && (n.drop - to.drop).abs() < 1.0
    }

    pub fn update(&mut self, dt: f32) {
        let step = |now: &mut f32, to: f32, speed: f32| {
            *now += (to - *now).clamp(-speed * dt, speed * dt);
            (to - *now).abs() < 0.001
        };
        let to = self.goal.unwrap_or_default();
        let n = &mut self.now;
        let turn = wrap(to.yaw - n.yaw);
        let around = turn.abs() > 0.005 || (n.out - to.out).abs() > 0.5;
        if around {
            // first up, then around, then down
            if !step(&mut n.drop, 0.0, WIND) {
                return;
            }
            if turn.abs() > 0.005 && n.pitch < CLEAR {
                step(&mut n.pitch, CLEAR, RAISE);
                return;
            }
            n.yaw = wrap(n.yaw + turn.clamp(-TURN * dt, TURN * dt));
            step(&mut n.out, to.out, SLIDE);
            step(&mut n.pitch, to.pitch.max(CLEAR), RAISE);
        } else if step(&mut n.pitch, to.pitch, RAISE) {
            step(&mut n.drop, to.drop, WIND);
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

    fn tip_now(&self) -> Vec3 {
        self.raised(self.now.out).transform_point3(self.tip)
    }

    /// Where a load hangs, in vehicle space.
    pub fn hook_now(&self) -> Vec3 {
        self.tip_now() - Vec3::Z * (HOOK + self.now.drop)
    }

    /// Moves a part from its place on the prototype to where it is now.
    pub fn place(&self, name: &str) -> Mat4 {
        if name == "hook" {
            let hangs = self.tip.z - self.hook.z + self.now.drop;
            return Mat4::from_translation(self.tip_now() - Vec3::Z * hangs)
                * Mat4::from_rotation_z(self.now.yaw)
                * Mat4::from_translation(-self.hook);
        }
        if name == "base" {
            return self.turned();
        }
        match self.sections.iter().find(|s| s.0 == name) {
            Some((_, share)) => self.raised(self.now.out * share),
            None => Mat4::IDENTITY,
        }
    }

    /// The cable between the arm and the hook, in vehicle space.
    pub fn cable(&self) -> [Vec3; 2] {
        let tip = self.tip_now();
        [tip, tip - Vec3::Z * (self.now.drop + HOOK - 70.0)]
    }

    /// Something with its top at `at` (vehicle space) is within reach.
    pub fn can_lift(&self, at: Vec3) -> bool {
        self.reach(at, LIFT).is_some()
    }

    /// The pose that brings the hook to `at` (vehicle space) with `drop`
    /// cable out, if the arm is long enough.
    pub fn reach(&self, at: Vec3, drop: f32) -> Option<Pose> {
        let d = at - self.base;
        let behind = (self.hinge - self.base).x;
        let along = d.truncate().length() - behind;
        let up = (at.z + HOOK + drop - self.hinge.z).max(0.0);
        let arm = self.arm();
        let far = (along * along + up * up).sqrt();
        // the pose must also keep the load off the truck
        if along < arm * MAX_PITCH.cos() || far > arm + self.max_out() {
            return None;
        }
        let pitch = match far < arm {
            // too close for the shortest arm: hold it steeper
            true => (along / arm).clamp(0.0, 1.0).acos(),
            false => up.atan2(along),
        };
        let out = (far - arm).max(0.0);
        // steeper means higher: more cable
        let extra = (pitch.sin() * (arm + out) - up).max(0.0);
        (pitch <= MAX_PITCH).then_some(Pose {
            yaw: wrap(d.y.atan2(d.x)),
            pitch,
            out,
            drop: drop + extra,
        })
    }
}

/// What a crane may lift.
struct Load {
    /// Middle of the top.
    top: Vec3,
    height: f32,
}

impl App {
    fn load_of(&self, target: u32) -> Option<Load> {
        if let Some(t) = self.things.get(target as i64) {
            let (a, b) = t.extent(&t.transform);
            return Some(Load {
                top: Vec3::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5, b.z),
                height: b.z - a.z,
            });
        }
        let v = self.vehicles.iter().find(|v| v.id == target)?;
        Some(Load {
            top: v.center() + Vec3::Z * v.asset.size.z * 0.5,
            height: v.asset.size.z,
        })
    }

    /// What hangs on, or lies on, vehicle `id`.
    pub(super) fn load_on(&self, id: u32) -> Option<u32> {
        let v = self.vehicles.iter().find(|v| v.loaded_on == Some(id));
        v.map(|v| v.id)
            .or_else(|| self.things.carried(id).map(|t| t.id))
    }

    /// Crane `vi` lifts `target`; false when done.
    pub(super) fn crane_lift(&mut self, vi: usize, target: u32) -> bool {
        let v = &self.vehicles[vi];
        let (id, into) = (v.id, v.transform.inverse());
        let Some(crane) = &v.crane else {
            return self.load_up(vi, target);
        };
        let on = self.load_on(id);
        if on.is_some_and(|l| l != target) {
            return false;
        }
        let Some(load) = self.load_of(target) else {
            return false;
        };
        if on.is_some() {
            // hanging: wind the cable in
            let up = Pose {
                drop: (crane.now.drop - LIFT).max(0.0),
                ..crane.now
            };
            let goal = crane.goal.unwrap_or(up);
            if goal.drop + 1.0 >= crane.now.drop {
                return false;
            }
            return true;
        }
        let Some(pose) = crane.reach(into.transform_point3(load.top), LIFT) else {
            self.toast("The crane can't reach that");
            return false;
        };
        let v = &mut self.vehicles[vi];
        v.installed = true;
        v.stop();
        if v.actions.elapsed < LEGS {
            return true;
        }
        let crane = v.crane.as_mut().expect("checked above");
        crane.goal = Some(pose);
        if !crane.arrived(&pose) {
            return true;
        }
        crane.goal = Some(Pose {
            drop: pose.drop - LIFT,
            ..pose
        });
        let arm = v.heading + pose.yaw;
        if let Some(t) = self.things.get(target as i64) {
            let turned = Mat4::from_rotation_z(-arm) * t.turn();
            self.things.take(target as i64, id, turned);
        } else if let Some(t) = self.vehicles.iter_mut().find(|t| t.id == target) {
            t.stop();
            t.loaded_on = Some(id);
            t.hangs = Some(t.heading - arm);
        }
        true
    }

    /// Crane `vi` puts its load down at `at`; false when done.
    pub(super) fn crane_drop(&mut self, vi: usize, at: V2) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let v = &self.vehicles[vi];
        let (id, into) = (v.id, v.transform.inverse());
        let Some(crane) = &v.crane else {
            self.unload_load(vi, Some(at));
            return false;
        };
        let Some(load) = self.load_on(id).and_then(|l| Some((l, self.load_of(l)?))) else {
            return false;
        };
        let (target, load) = load;
        let foot = things::ground(&world.map, at);
        let top = into.transform_point3(foot + Vec3::Z * load.height);
        let Some(pose) = crane.reach(top, LIFT) else {
            self.toast("The crane can't reach that");
            return false;
        };
        let crane = self.vehicles[vi].crane.as_mut().expect("checked above");
        crane.goal = Some(pose);
        if !crane.arrived(&pose) {
            return true;
        }
        crane.goal = None;
        if let Some(t) = self.things.get(target as i64) {
            let place = t.standing(foot, t.turn());
            self.things.put(target as i64, place);
        } else if let Some(t) = self.vehicles.iter_mut().find(|t| t.id == target) {
            t.loaded_on = None;
            t.hangs = None;
            t.position = at;
            t.update_transform(&world.map);
        }
        false
    }

    /// Can the crane of vehicle `vi` get at this point, where it stands now?
    pub(super) fn crane_step(&mut self, dt: f32) {
        for v in &mut self.vehicles {
            if let Some(c) = &mut v.crane {
                c.update(dt);
            }
        }
    }

    /// (test) Lift the nearest thing that can be lifted, put it down next to
    /// the truck.
    pub(super) fn test_crane(&mut self, vid: u32) {
        let at = |app: &App| {
            app.vehicles
                .iter()
                .find(|v| v.id == vid)
                .map(|v| v.position)
        };
        let Some(from) = at(self) else {
            return;
        };
        self.selected_persons.clear();
        self.selected = Some(vid);
        let far = |t: &things::Thing| t.center().truncate().distance(from);
        let mut near: Vec<_> = (self.things.list.iter())
            .filter(|t| t.has("OF_RECOVERABLE") && far(t) < 8000.0)
            .map(|t| (far(t), t.id, t.prototype.clone()))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        println!("{} things to lift", near.len());
        let run = |app: &mut App, secs: usize, until: &dyn Fn(&App) -> bool| {
            for s in 0..secs * 30 {
                if until(app) {
                    return s / 30;
                }
                app.simulate(1.0 / 30.0);
            }
            secs
        };
        let Some((d, id, name)) = near
            .into_iter()
            .find(|(_, id, _)| self.run_command("LiftWithCrane", Some(*id as i64), Vec3::ZERO))
        else {
            println!("LiftWithCrane is not possible on any of them");
            return;
        };
        println!("lift {name}, {:.0} m away", d / 100.0);
        let stop = std::env::var("OE_STOP").unwrap_or_default();
        let t = run(self, 120, &|a| a.load_on(vid).is_some());
        println!("on the hook: {} after {t} s", self.load_on(vid).is_some());
        run(self, 5, &|_| false);
        self.test_look = at(self);
        if stop == "hook" {
            return;
        }
        let v = self
            .vehicles
            .iter()
            .find(|v| v.id == vid)
            .expect("still there");
        let world = self.world.clone().expect("a map");
        let spot = (0..32)
            .map(|i| v.position + V2::from_angle(v.heading + 2.0 + i as f32 * 0.2) * 520.0)
            .find(|p| world.nav_person.is_free(*p))
            .unwrap_or(v.position);
        let ok = self.run_command(
            "DropWithCrane",
            Some(FLOOR_ID),
            things::ground(&world.map, spot),
        );
        println!("DropWithCrane -> {ok}");
        let t = run(self, 60, &|a| a.load_on(vid).is_none());
        let there = self.things.get(id as i64).map(|t| t.center().truncate());
        println!(
            "put down after {t} s, {:.0} cm from the spot",
            there.map_or(-1.0, |p| p.distance(spot))
        );
        if stop == "drop" {
            return;
        }
        run(self, 30, &|a| {
            let v = a.vehicles.iter().find(|v| v.id == vid);
            v.is_some_and(|v| v.crane.as_ref().is_some_and(|c| c.at_rest()))
        });
        let to = v_ahead(self, vid);
        println!(
            "MoveTo -> {}",
            self.run_command("MoveTo", Some(FLOOR_ID), to)
        );
        run(self, 12, &|_| false);
        println!(
            "drove {:.0} cm",
            at(self).map_or(0.0, |p| p.distance(to.truncate()))
        );
    }
}

fn v_ahead(app: &App, vid: u32) -> Vec3 {
    let v = app.vehicles.iter().find(|v| v.id == vid);
    v.map_or(Vec3::ZERO, |v| {
        v.transform.transform_point3(Vec3::new(1200.0, 0.0, 0.0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crane() -> Crane {
        Crane {
            now: Pose::default(),
            goal: None,
            base: Vec3::new(-95.0, 0.0, 63.0),
            hinge: Vec3::new(-99.0, 0.0, 111.0),
            tip: Vec3::new(158.0, 0.0, 105.0),
            hook: Vec3::new(158.0, 0.0, 53.0),
            sections: vec![("arm".into(), 0.0), ("arm2".into(), 1.0)],
            length: 640.0,
        }
    }

    #[test]
    fn the_hook_gets_to_the_load_and_back() {
        let mut c = crane();
        for to in [
            Vec3::new(-200.0, 400.0, 120.0),
            Vec3::new(-95.0, -240.0, 90.0),
            Vec3::new(350.0, 300.0, 250.0),
        ] {
            c.goal = Some(c.reach(to, 130.0).unwrap());
            for _ in 0..3000 {
                c.update(1.0 / 30.0);
            }
            let d = c.hook_now().distance(to);
            assert!(d < 15.0, "{d} away from {to}");
        }
        assert!(c.reach(Vec3::new(2000.0, 0.0, 0.0), 130.0).is_none());
        c.goal = None;
        for _ in 0..3000 {
            c.update(1.0 / 30.0);
        }
        assert!(c.at_rest());
        assert!(c.place("hook").transform_point3(c.hook).distance(c.hook) < 0.5);
    }
}
