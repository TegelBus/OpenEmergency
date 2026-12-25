//! Those who attack: gangsters with weapons, fists, stones or petrol bombs,
//! and animals that bite. Who does what comes from scripts (`SetBehaviour`)
//! or from the events of free play. (Part of `App`.)

use super::*;

/// What those do who are attacked with bare hands.
const HIT_BACK: &str = "fistfight02";

/// How somebody attacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Weapon {
    Gun,
    Fists,
    Stones,
    Molotov,
    Teeth,
}

/// What somebody dangerous is after.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Danger {
    pub weapon: Weapon,
    /// Civilians, too, and not only the player's people.
    pub everybody: bool,
    /// How far they go after somebody.
    pub reach: f32,
    /// What one hit takes; somebody well has a thousand.
    pub power: f32,
}

/// How a script has somebody shoot, and at whom they do.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Aim {
    pub power: Option<f32>,
    pub range: Option<f32>,
    /// Seconds from one shot to the next.
    pub every: Option<f32>,
    pub target: Option<u32>,
}

impl Weapon {
    fn range(self) -> f32 {
        match self {
            Weapon::Gun => 1100.0,
            Weapon::Fists | Weapon::Teeth => 95.0,
            Weapon::Stones | Weapon::Molotov => 900.0,
        }
    }

    /// Seconds from one attack to the next.
    fn pause(self) -> f32 {
        match self {
            Weapon::Gun => 2.2,
            Weapon::Fists | Weapon::Teeth => 1.4,
            Weapon::Stones => 3.0,
            Weapon::Molotov => 14.0,
        }
    }

    fn power(self) -> f32 {
        match self {
            Weapon::Gun => 150.0,
            Weapon::Fists => 130.0,
            Weapon::Stones => 90.0,
            Weapon::Molotov => 200.0,
            Weapon::Teeth => 220.0,
        }
    }

    fn deadly(self) -> bool {
        !matches!(self, Weapon::Fists | Weapon::Stones)
    }

    pub(super) fn animation(self) -> &'static str {
        match self {
            Weapon::Gun => "pistolshoot",
            Weapon::Fists => "fistfight01",
            Weapon::Stones | Weapon::Molotov => "throwgrenade01",
            Weapon::Teeth => "attack",
        }
    }

    pub(super) fn sound(self, n: usize) -> &'static str {
        match self {
            Weapon::Gun => "mod:Audio/FX/equipment/Shot01.wav",
            Weapon::Fists => [
                "mod:Audio/FX/misc/fistfight01.wav",
                "mod:Audio/FX/misc/fistfight02.wav",
            ][n % 2],
            Weapon::Stones => "mod:Audio/FX/destruction/klonk02.wav",
            Weapon::Molotov => "mod:Audio/FX/destruction/molotov01.wav",
            Weapon::Teeth => [
                "mod:Audio/FX/animals/dog01.wav",
                "mod:Audio/FX/animals/dog02.wav",
            ][n % 2],
        }
    }
}

impl Danger {
    pub fn new(weapon: Weapon, everybody: bool, reach: f32) -> Danger {
        Danger {
            weapon,
            everybody,
            reach,
            power: weapon.power(),
        }
    }

    /// What `GetBehaviour` says about a gangster like this.
    pub fn behaviour(&self) -> i64 {
        match (self.weapon, self.everybody) {
            (Weapon::Gun, true) => 0,
            (Weapon::Gun, false) if self.reach > 0.0 => 1,
            (Weapon::Gun, false) => 2,
            (Weapon::Stones, _) => 6,
            (Weapon::Fists, _) if self.reach > 0.0 => 7,
            (Weapon::Fists, _) => 5,
            (Weapon::Molotov, _) => 9,
            (Weapon::Teeth, _) => 10,
        }
    }

    /// What `SetBehaviour` asks for (the numbers of the `BEHAVIOUR_…`
    /// constants), for a gangster or an animal.
    pub fn of_behaviour(role: i32, behaviour: i64) -> Option<Danger> {
        let d = |w, all, reach| Some(Danger::new(w, all, reach));
        match (role, behaviour) {
            (3, 0) => d(Weapon::Gun, true, 1500.0),
            (3, 1) => d(Weapon::Gun, false, 1800.0),
            (3, 8) => d(Weapon::Gun, false, 1300.0),
            (3, 2 | 3) => d(Weapon::Gun, false, 0.0),
            (3, 6) => d(Weapon::Stones, false, 1200.0),
            (3, 7) => d(Weapon::Fists, false, 1500.0),
            (3, 9) => d(Weapon::Molotov, false, 1200.0),
            (5, 10) => d(Weapon::Teeth, true, 2000.0),
            (5, 12) => d(Weapon::Teeth, true, 900.0),
            _ => None,
        }
    }
}

impl App {
    /// One step for everybody who attacks.
    pub(super) fn foes(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let fights = |p: &Person| match p.actions.current {
            Some(Action::Fight(t, _)) => Some(t),
            _ => None,
        };
        let fought: Vec<u32> = self.persons.iter().filter_map(fights).collect();
        for i in 0..self.persons.len() {
            let p = &mut self.persons[i];
            p.reload = (p.reload - dt).max(0.0);
            if p.busy_anim == Some(HIT_BACK) && !fought.contains(&p.id) {
                p.busy_anim = None;
            }
            if fights(p).is_some() || fought.contains(&p.id) {
                continue;
            }
            let Some(mut danger) = p.danger else {
                continue;
            };
            // what they were told to shoot at goes first
            if matches!(p.actions.current, Some(Action::Shoot(_))) {
                continue;
            }
            if let Some(power) = p.aim.power {
                danger.power = power;
            }
            let free = p.on_foot()
                && !p.is_down()
                && !p.hidden
                && !p.in_water
                && p.arrested_by.is_none()
                && p.held <= 0.0
                && p.jump.is_none();
            if !free {
                continue;
            }
            if p.busy_anim == Some(danger.weapon.animation()) && p.reload <= 0.6 {
                p.busy_anim = None;
            }
            if p.reload > 0.0 {
                continue;
            }
            let (id, me, role, house) = (p.id, p.position, p.role, p.house.map(|h| h.0));
            let range = match danger.weapon {
                Weapon::Gun => self.persons[i].aim.range.unwrap_or(danger.weapon.range()),
                w => w.range(),
            };
            let sight = range.max(danger.reach);
            let prey = self
                .persons
                .iter()
                .filter(|q| q.id != id && q.role != role && q.role != 5)
                .filter(|q| q.role == 2 || danger.everybody && q.role == 1)
                .filter(|q| q.on_foot() && !q.is_down() && !q.hidden && !q.in_water)
                .filter(|q| q.house.map(|h| h.0) == house && q.basket.is_none())
                .filter(|q| !self.persons[i].beyond.contains(&q.id))
                .map(|q| (q.id, q.position, q.position.distance(me)))
                .filter(|q| q.2 < sight)
                .min_by(|a, b| a.2.total_cmp(&b.2));
            let Some((target, at, far)) = prey else {
                // look around again in a moment
                self.persons[i].reload = 0.3;
                self.persons[i].aim.target = None;
                continue;
            };
            self.persons[i].aim.target = Some(target);
            if far > range {
                let p = &mut self.persons[i];
                p.reload = 0.4;
                if p.actions.is_idle() && p.path.last().is_none_or(|e| e.distance(at) > range * 0.5)
                {
                    let found = p.walk_to(&world, at);
                    p.running = true;
                    // behind a fence or in the water
                    let end = p.path.last().filter(|_| found);
                    if end.is_none_or(|e| e.distance(at) > range) {
                        p.stop();
                        p.running = false;
                        p.aim.target = None;
                        if p.beyond.len() >= 8 {
                            p.beyond.clear();
                        }
                        p.beyond.push(target);
                    }
                }
                continue;
            }
            self.attack(i, target, at, danger);
        }
    }

    /// One step of a fight with bare hands; false when it is over. Both get
    /// hurt, those who are trained for it less.
    pub(super) fn fight(&mut self, pi: usize, target: u32, most: f32, dt: f32) -> bool {
        const BLOW: f32 = 1.2;
        let Some(world) = self.world.clone() else {
            return false;
        };
        let foe = self.persons.iter().find(|p| p.id == target);
        let foe = foe.filter(|p| p.on_foot() && !p.is_down() && !p.hidden);
        let foe = foe.filter(|p| p.arrested_by.is_none()).map(|p| {
            // whether they hit by themselves already
            let hits = matches!(p.actions.current, Some(Action::Fight(..)));
            (p.position, p.role, hits)
        });
        let p = &mut self.persons[pi];
        let long = p.actions.elapsed;
        let over = p.is_down() || long > 60.0 || most > 0.0 && p.work > most;
        let (Some((at, role, hits)), false) = (foe, over) else {
            p.busy_anim = None;
            p.work = 0.0;
            p.stop();
            return false;
        };
        let to = at - p.position;
        if to.length() > Weapon::Fists.range() + 15.0 {
            p.busy_anim = None;
            if p.path.last().is_none_or(|e| e.distance(at) > 90.0) {
                if !p.walk_to(&world, at) {
                    return false;
                }
                p.running = true;
            }
            return true;
        }
        p.stop();
        p.heading = to.y.atan2(to.x);
        p.busy_anim = Some(Weapon::Fists.animation());
        let before = (p.work / BLOW) as i32;
        p.work += dt;
        let blow = (p.work / BLOW) as i32 != before;
        let (me, from, mine) = (p.id, p.center(), p.role);
        let back = p.actions.takes.unwrap_or(1.0);
        if let Some(t) = self.person_mut(target) {
            t.stop();
            t.heading = (-to.y).atan2(-to.x);
            // no time for anything else
            t.pause = t.pause.max(0.5);
            t.reload = if hits { t.reload } else { t.reload.max(0.7) };
            if !hits {
                t.busy_anim = Some(HIT_BACK);
            }
        }
        if !blow {
            return true;
        }
        let n = self.incident_rng.next_u32() as usize;
        self.sound_at(Weapon::Fists.sound(n), from);
        let takes = |role: i32| if role == 2 { 0.4 } else { 1.0 };
        let power = Weapon::Fists.power() * (0.7 + 0.6 * (n % 100) as f32 / 100.0);
        self.knock(target, power * takes(role));
        self.has_hit(me, target);
        if !hits && back > 0.0 {
            self.knock(me, power * back * takes(mine));
        }
        true
    }

    fn knock(&mut self, who: u32, power: f32) {
        let Some(t) = self.person_mut(who) else {
            return;
        };
        if t.health.hurt(power) {
            t.stop();
            t.ambient = false;
            t.busy_anim = None;
            self.scream(who, "Shot");
        }
    }

    fn attack(&mut self, i: usize, target: u32, at: V2, danger: Danger) {
        let n = self.incident_rng.next_u32() as usize;
        let p = &mut self.persons[i];
        let to = at - p.position;
        if p.actions.is_idle() || danger.weapon.range() < 100.0 {
            p.stop();
        }
        p.heading = to.y.atan2(to.x);
        p.busy_anim = Some(danger.weapon.animation());
        let every = p.aim.every.filter(|_| danger.weapon == Weapon::Gun);
        let every = every.unwrap_or(danger.weapon.pause());
        p.reload = every * (0.8 + 0.4 * (n % 100) as f32 / 100.0);
        let from = p.center();
        if self.holds(i, "EQUIP_DUMMYRIFLE") {
            self.persons[i].busy_anim = None;
            self.dummy_shoots(i, target);
        } else {
            self.sound_at(danger.weapon.sound(n), from);
        }
        // not every shot hits
        let misses = !matches!(danger.weapon, Weapon::Fists | Weapon::Teeth) && n % 5 < 2;
        if danger.weapon == Weapon::Molotov {
            self.throw_molotov(at);
        }
        if misses {
            return;
        }
        let me = self.persons[i].id;
        if let Some(t) = self.person_mut(target) {
            let vest = match danger.weapon {
                Weapon::Gun => t.resists(super::fear::SHOT),
                _ => 0.0,
            };
            if t.health.hurt((danger.power - vest).max(0.0)) {
                t.stop();
                t.ambient = false;
                t.busy_anim = None;
                self.scream(target, "Shot");
            }
        }
        self.has_hit(me, target);
    }

    pub(super) fn holds(&self, i: usize, what: &str) -> bool {
        let what = self.consts.as_ref().and_then(|c| c.known(what));
        what == Some(self.persons[i].equipment)
    }

    /// A machine gun stands in front of them, and does the shooting.
    pub(super) fn dummy_shoots(&mut self, i: usize, target: u32) {
        let (id, from) = (self.persons[i].id, self.persons[i].center());
        let args = vec![self.handle(id), self.handle(target)];
        self.mission_call(from, "OnDummyRifleShoot", args);
    }

    /// `OnHit`: somebody or something was hit by a shot, a stone or a fist.
    pub(super) fn has_hit(&mut self, shooter: u32, target: u32) {
        if !self.hears("OnHit") {
            return;
        }
        let person = self.persons.iter().find(|p| p.id == target);
        let vehicle = || self.vehicles.iter().find(|v| v.id == target);
        let at = person
            .map(|p| p.center())
            .or_else(|| Some(vehicle()?.transform.w_axis.truncate()))
            .or_else(|| Some(self.things.get(target as i64)?.center()))
            .unwrap_or_default();
        let point = oe_script::Value::Vec3([at.x, at.y, at.z].map(f64::from));
        let args = vec![self.handle(shooter), self.handle(target), point];
        self.mission_call(at, "OnHit", args);
    }

    /// Flames where a bottle of petrol breaks; what caught fire, if anything.
    pub(super) fn throw_molotov(&mut self, at: V2) -> Option<u32> {
        let (Some(world), Some(vfs)) = (self.world.clone(), self.vfs.clone()) else {
            return None;
        };
        let spot = at.extend(world.map.height_at(at.x, at.y) + 10.0);
        self.fires.effect(&vfs, "molotov01", spot);
        let far = |o: &crate::fire::FireObject| o.center.truncate().distance(at);
        let near = self.fires.objects.iter();
        let near = near.filter(|o| far(o) < o.radius + 150.0);
        let id = near.min_by(|a, b| far(a).total_cmp(&far(b)))?.id();
        self.fires.ignite(id as i64, false);
        self.fires.is_burning(id as i64).then_some(id)
    }

    /// Officers with a weapon in their hands shoot at whoever is a danger to
    /// life; fists and stones are no reason to.
    pub(super) fn cover(&mut self) {
        let weapon = |app: &App, e: i64| {
            let c = app.consts.as_ref();
            e != 0
                && ["EQUIP_PISTOL", "EQUIP_RIFLE"]
                    .iter()
                    .any(|n| c.and_then(|c| c.known(n)) == Some(e))
        };
        for i in 0..self.persons.len() {
            let p = &self.persons[i];
            let ready = p.role == 2
                && p.on_foot()
                && !p.is_down()
                && p.reload <= 0.0
                && p.actions.is_idle()
                && !p.is_moving()
                && weapon(self, p.equipment);
            if !ready {
                continue;
            }
            let (me, house) = (p.position, p.house.map(|h| h.0));
            let foe = self
                .persons
                .iter()
                .filter(|q| q.danger.is_some_and(|d| d.weapon.deadly()))
                .filter(|q| q.on_foot() && !q.is_down() && !q.hidden && q.arrested_by.is_none())
                .filter(|q| q.held <= 0.0 && q.house.map(|h| h.0) == house)
                .map(|q| (q.id, q.position.distance(me)))
                .filter(|q| q.1 < 1200.0)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let p = &mut self.persons[i];
            p.reload = 0.5;
            if let Some((id, _)) = foe {
                p.reload = 3.0;
                p.actions
                    .push(crate::actions::Push::Append, Action::Shoot(id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn behaviours_of_scripts() {
        let d = Danger::of_behaviour(3, 7).expect("fights");
        assert_eq!((d.weapon, d.everybody), (Weapon::Fists, false));
        // a civilian with the same number is no danger
        assert_eq!(Danger::of_behaviour(1, 7), None);
        assert_eq!(Danger::of_behaviour(3, 4), None);
        assert!(Danger::of_behaviour(5, 10).is_some());
    }
}
