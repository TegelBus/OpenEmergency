//! Working with the turntable ladder, and equipment in people's hands.
//! (Part of `App`.)

use super::*;
use glam::Mat4;

/// Equipment in scripts, and what it looks like.
const TOOLS: &[(&str, &str)] = &[
    ("EQUIP_FIRE_EXTINGUISHER", "fireextinguisher"),
    ("EQUIP_FIREAXE", "fireaxe"),
    ("EQUIP_CHAINSAW", "chainsaw"),
    ("EQUIP_SHEARS", "jawsoflife"),
    ("EQUIP_FIREHOSE", "firehose01"),
    ("EQUIP_PISTOL", "gun"),
    ("EQUIP_RIFLE", "rifle"),
    ("EQUIP_EMERGENCY_CASE", "emcase"),
    ("EQUIP_FLASHGRENADE", "flashgrenade"),
    ("EQUIP_REDIRECTSIGN", "scoop"),
    ("EQUIP_ROADBLOCK", "roadblock"),
    ("EQUIP_JUMPPAD", "jumppad01"),
    ("EQUIP_STARTERFLAG", "starterflag"),
    ("EQUIP_THW_CASE", "thwbag"),
    ("EQUIP_MEGAPHONE", "megaphone"),
    ("EQUIP_JACKHAMMER", "jackhammer"),
    ("EQUIP_BOTTLE", "bottle"),
    ("EQUIP_LAPTOP", "scoutlaptop01"),
    ("EQUIP_DEALERCASE", "dealerbag"),
    ("EQUIP_TVCAMERA", "tvcamera"),
    ("EQUIP_DUMMYRIFLE", "dummyrifle"),
];

/// Where the ladder has to go for the basket to hang in front of the
/// entrance window of `house`, if it is long enough.
pub(super) fn window_in_reach(
    ladder: &crate::ladder::Ladder,
    vehicle: &Mat4,
    world: &WorldAsset,
    house: usize,
) -> Option<crate::ladder::Reach> {
    let e = world.houses.get(house)?.entrance?;
    let door = e.door.truncate();
    let out = (e.front - door).normalize_or(V2::X);
    let at = (door + out * 75.0).extend(e.door.z);
    let local = vehicle.inverse().transform_point3(at);
    ladder.can_reach(local).then(|| ladder.towards(local))
}

impl App {
    /// The vehicle whose basket person `pi` stands in.
    pub(super) fn ladder_of(&self, pi: usize) -> Option<usize> {
        let id = self.persons[pi].basket?;
        self.vehicles.iter().position(|v| v.id == id)
    }

    pub(super) fn enter_basket(&mut self, pi: usize, vid: u32) {
        let taken = self.persons.iter().any(|p| p.basket == Some(vid));
        let Some(v) = self.vehicles.iter().find(|v| v.id == vid) else {
            return;
        };
        let near = v.position.distance(self.persons[pi].position) < v.half_length() + 300.0;
        let down = v.ladder.as_ref().is_some_and(|l| l.at_rest());
        // or through the window it stands at
        let house = self.persons[pi].house.map(|h| h.0);
        let at_window = house.is_some()
            && house == v.install_target
            && v.ladder.as_ref().is_some_and(|l| l.is_up() && !l.moving());
        if (near && down && house.is_none() || at_window) && !taken {
            let p = &mut self.persons[pi];
            p.stop();
            p.outdoors();
            p.basket = Some(vid);
            p.basket_exit = None;
        }
    }

    /// Whoever is in the basket of `vid` comes down and gets out.
    pub(super) fn leave_basket(&mut self, vid: u32, to: Option<V2>) {
        let Some(v) = self.vehicles.iter().find(|v| v.id == vid) else {
            return;
        };
        let beside = v
            .transform
            .transform_point3(script_host::basket_step(v))
            .truncate();
        for p in self.persons.iter_mut().filter(|p| p.basket == Some(vid)) {
            p.basket_exit = Some(to.unwrap_or(beside));
            p.actions.current = None;
            self.fires.stop_spray(p.id);
        }
    }

    pub(super) fn turn_ladder(&mut self, pi: usize, target: i64) {
        let Some(vi) = self.ladder_of(pi) else { return };
        let from = self.persons[pi].transform.w_axis.truncate();
        let Some(at) = self.fires.nearest_fire(target, from) else {
            return;
        };
        let v = &mut self.vehicles[vi];
        let local = v.transform.inverse().transform_point3(at);
        if let Some(l) = &mut v.ladder {
            let to = l.towards(local);
            if let Some(g) = &mut l.goal {
                g.yaw = to.yaw;
            }
        }
    }

    /// Fight a fire from the basket; false when it is out or out of reach.
    pub(super) fn ladder_cannon(&mut self, pi: usize, target: i64, energy: f32, dt: f32) -> bool {
        let pid = self.persons[pi].id;
        let Some(vi) = self.ladder_of(pi) else {
            return false;
        };
        let v = &self.vehicles[vi];
        let Some(l) = v.ladder.as_ref().filter(|l| l.is_up() && !l.moving()) else {
            return false;
        };
        let nozzle =
            l.stand() + Vec3::Z * 60.0 + Mat4::from_rotation_z(l.now.yaw).x_axis.truncate() * 45.0;
        let from = v.transform.transform_point3(nozzle);
        let range = script_host::LADDER_CANNON_RANGE;
        let going = self.fires.extinguish(target, from, range, energy, dt);
        match (
            going,
            self.fires.nearest_fire(target, from),
            self.vfs.clone(),
        ) {
            (true, Some(to), Some(vfs)) => {
                let d = to - from;
                self.persons[pi].heading = d.y.atan2(d.x);
                self.fires.spray(&vfs, pid, from, to, "waterjet01");
                true
            }
            _ => {
                self.fires.stop_spray(pid);
                false
            }
        }
    }

    /// Move the ladders and whoever stands on them.
    pub(super) fn ladders(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        for vi in 0..self.vehicles.len() {
            if self.vehicles[vi].ladder.is_none() {
                continue;
            }
            let id = self.vehicles[vi].id;
            let rider = self.persons.iter().position(|p| p.basket == Some(id));
            // not with the ladder out
            let up = self.vehicles[vi].ladder.as_ref().is_some_and(|l| l.is_up());
            if self.vehicles[vi].is_moving() && (up || rider.is_some()) {
                self.vehicles[vi].held_up = 0.3;
                if let Some(l) = &mut self.vehicles[vi].ladder {
                    l.goal = None;
                }
                if rider.is_some_and(|r| self.persons[r].basket_exit.is_none()) {
                    self.leave_basket(id, None);
                }
            } else if self.vehicles[vi].is_moving() {
                self.vehicles[vi].installed = false;
                self.vehicles[vi].install_target = None;
            }
            // an order to walk somewhere: down first
            if let Some(r) = rider {
                let p = &mut self.persons[r];
                if let Some(to) = p.path.last().copied() {
                    p.stop();
                    p.basket_exit = Some(to);
                }
            }
            let v = &mut self.vehicles[vi];
            let ready = v.installed && v.actions.current.is_none();
            let Some(l) = &mut v.ladder else { continue };
            if let Some(r) = rider {
                let leaving = self.persons[r].basket_exit.is_some();
                if leaving {
                    l.goal = None;
                } else if ready && l.goal.is_none() {
                    let window = v
                        .install_target
                        .and_then(|h| window_in_reach(l, &v.transform, &world, h));
                    l.goal = Some(window.unwrap_or_else(|| l.lookout()));
                }
            }
            l.update(dt);
            let Some(r) = rider else { continue };
            let step = v.transform.transform_point3(script_host::basket_step(v));
            let l = v.ladder.as_ref().expect("checked above");
            let stand = v.transform.transform_point3(l.stand());
            let p = &mut self.persons[r];
            if l.at_rest() {
                if let Some(to) = p.basket_exit.take() {
                    p.basket = None;
                    p.position = step.truncate();
                    p.place(&world.map);
                    if to.distance(p.position) > 40.0 {
                        p.walk_to(&world, to);
                    }
                    continue;
                }
            }
            p.position = stand.truncate();
            let turn = if matches!(p.actions.current, Some(Action::CannonExtinguish(..))) {
                p.heading
            } else {
                v.heading + l.now.yaw
            };
            p.heading = turn;
            p.transform = Mat4::from_translation(stand) * Mat4::from_rotation_z(turn);
        }
        // the vehicle under them is gone
        for p in &mut self.persons {
            if p.basket
                .is_some_and(|b| !self.vehicles.iter().any(|v| v.id == b))
            {
                p.basket = None;
                p.basket_exit = None;
            }
        }
    }

    /// Give everybody the model of what they carry.
    pub(super) fn hold_equipment(&mut self) {
        for i in 0..self.persons.len() {
            // the end of the hose, not the roll
            // the roll is laid out once it is connected
            let laid = self.persons[i].hose.is_some() && self.persons[i].equipment != 0;
            let sprays = laid || self.persons[i].busy_anim == Some("usehose");
            let e = match self.persons[i].equipment {
                e if sprays => -e,
                e => e,
            };
            if self.persons[i].in_hand.0 == e {
                continue;
            }
            let nozzle = sprays.then_some("firehose02");
            let file = TOOLS.iter().find_map(|(name, file)| {
                let known = self.consts.as_mut()?.get(name)?;
                (known == e && e != 0).then_some(*file)
            });
            let model = nozzle.or(file).and_then(|f| self.tool_model(f));
            self.persons[i].in_hand = (e, model);
        }
    }

    fn tool_model(&mut self, file: &str) -> Option<Arc<oe_assets::ModelAsset>> {
        // the prototype says which model, so mods can replace it
        self.model_of_prototype(&format!("mod:Prototypes/Objects/Equipment/{file}.e4p"))
    }

    /// The model of a prototype, loaded once.
    pub(super) fn model_of_prototype(
        &mut self,
        prototype: &str,
    ) -> Option<Arc<oe_assets::ModelAsset>> {
        if let Some(m) = self.tools.get(prototype) {
            return m.clone();
        }
        let vfs = self.vfs.clone()?;
        let path = vfs
            .read(prototype)
            .ok()
            .and_then(|d| oe_formats::e4p::Prototype::parse(&d).ok())
            .and_then(|p| p.model_name().map(str::to_string));
        let textures = self
            .vehicle_textures
            .get_or_insert_with(|| TextureCache::new(&vfs));
        let model = path
            .and_then(|p| oe_assets::load_model(&vfs, textures, &p).ok())
            .map(Arc::new);
        self.tools.insert(prototype.to_string(), model.clone());
        model
    }
}
