//! The events of free play: how each begins, what those involved do, and
//! when the player has solved it or lost it. (Part of `App`.)

use super::foes::{Danger, Weapon};
use super::*;
use crate::events::{EventDef, Kind};

/// `OF_USABLE` in the flags of a thing.
const USABLE: i32 = 1 << 2;
/// Crews close by make a suspect run.
const SIGHT: f32 = 900.0;

/// Something that happens during free play, until it is over.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Incident {
    /// What the game's files call the event.
    pub tag: String,
    pub at: [f32; 2],
    /// Seconds since it began.
    pub age: f32,
    /// People who need a doctor and a hospital, or who have to be saved.
    pub patients: Vec<u32>,
    /// People to arrest.
    pub culprits: Vec<u32>,
    /// Objects on fire.
    pub fires: Vec<u32>,
    /// Objects an engineer has to repair.
    pub repairs: Vec<u32>,
    /// The car of a thief.
    pub car: Option<u32>,
    /// The object it is about: a bomb, a house, …
    pub object: Option<u32>,
    /// How far the story is, and the seconds until it goes on.
    pub step: u32,
    pub wait: f32,
    /// The path of the map somebody follows.
    pub line: Option<usize>,
    /// Goes on even with nobody and nothing left to look after: a bomb that
    /// ticks, fireworks.
    #[serde(default)]
    pub going: bool,
    /// No engineer is to be had: the fire brigade repairs it.
    #[serde(default)]
    pub no_engineer: bool,
    /// Somebody died or got away.
    pub lost: bool,
}

impl street::Street {
    /// For the small map: culprits who are still free, and the places of
    /// incidents that nothing else on the map points to.
    pub fn on_the_map(
        &self,
        persons: &[Person],
        vehicles: &[Vehicle],
        fires: &crate::fire::Fires,
    ) -> (Vec<V2>, Vec<V2>) {
        let (mut wanted, mut places) = (Vec::new(), Vec::new());
        for i in &self.incidents {
            let car = |id: Option<u32>| vehicles.iter().find(|v| Some(v.id) == id);
            let of = |all: &[u32]| {
                let all: Vec<&Person> = persons.iter().filter(|p| all.contains(&p.id)).collect();
                all
            };
            let culprits = of(&i.culprits);
            let free = culprits.iter().filter(|p| {
                p.arrested_by.is_none() && !p.is_down() && !p.hidden && !p.health.dead()
            });
            let before = wanted.len();
            wanted.extend(free.map(|p| car(p.in_vehicle).map_or(p.position, |v| v.position)));
            // the car of a thief
            if let Some(v) = car(i.car).filter(|v| v.stolen) {
                wanted.push(v.position);
            }
            let hurt = |p: &&Person| p.health.injured;
            let shown = wanted.len() > before
                || i.fires.iter().any(|f| fires.is_burning(*f as i64))
                || !culprits.is_empty()
                || of(&i.patients).iter().any(hurt);
            if !shown {
                places.push(i.place());
            }
        }
        (wanted, places)
    }
}

impl Incident {
    pub(super) fn new(tag: &str, at: V2) -> Incident {
        Incident {
            tag: tag.to_string(),
            at: at.to_array(),
            age: 0.0,
            patients: Vec::new(),
            culprits: Vec::new(),
            fires: Vec::new(),
            repairs: Vec::new(),
            car: None,
            object: None,
            step: 0,
            wait: 0.0,
            line: None,
            going: false,
            no_engineer: false,
            lost: false,
        }
    }

    fn place(&self) -> V2 {
        V2::from_array(self.at)
    }

    fn open(&self) -> bool {
        self.going
            || !(self.patients.is_empty()
                && self.culprits.is_empty()
                && self.fires.is_empty()
                && self.repairs.is_empty())
    }
}

/// Does the name of a map object belong to `kind`: that word and a number?
fn named(name: &str, kind: &str) -> bool {
    let name = name.to_lowercase();
    name.strip_prefix(kind).is_some_and(|rest| {
        rest.chars()
            .all(|c| c.is_ascii_digit() || c == '_' || c == ' ')
    })
}

/// A line of the map from the point next to `at`, to its end.
fn rest_of_line(line: &[[f32; 3]], at: V2) -> Vec<V2> {
    let line: Vec<V2> = line.iter().map(|p| V2::new(p[0], p[1])).collect();
    let d = |p: &V2| p.distance(at);
    let near = (0..line.len()).min_by(|a, b| d(&line[*a]).total_cmp(&d(&line[*b])));
    let from = near.unwrap_or(0).min(line.len().saturating_sub(2));
    let mut way = vec![at];
    way.extend(&line[from..]);
    way
}

impl App {
    /// Map objects by the names the game's events look for.
    pub(super) fn marked(&self, kind: &str) -> Vec<(u32, V2)> {
        let Some(world) = &self.world else {
            return Vec::new();
        };
        let all = world.map.objects.iter().enumerate();
        all.filter(|(_, o)| named(&o.name, kind))
            .map(|(i, o)| {
                let id = crate::fire::OBJECT_ID_BASE + i as u32;
                (id, V2::new(o.position[0], o.position[1]))
            })
            .filter(|(_, at)| self.in_quarter(*at))
            .collect()
    }

    pub(super) fn any_of<T: Clone>(&mut self, all: &[T]) -> Option<T> {
        let r = self.random();
        all.get((r * all.len() as f32) as usize).cloned()
    }

    /// The line of the map called `kind` and a number that starts nearest.
    fn nearest_line(&self, kind: &str, at: V2) -> Option<usize> {
        let paths = &self.world.as_ref()?.map.paths;
        let far = |i: &usize| {
            let points = paths[*i].points.iter();
            points
                .map(|p| V2::new(p[0], p[1]).distance(at))
                .fold(f32::MAX, f32::min)
        };
        (0..paths.len())
            .filter(|i| paths[*i].points.len() > 1 && named(&paths[*i].name, kind))
            .min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    /// What the map keeps ready for events is not to be seen before.
    pub(super) fn hide_props(&mut self) {
        if !self.freeplay {
            return;
        }
        for kind in ["bomb", "gasexplosion"] {
            for (id, _) in self.marked(kind) {
                let used = self.street.incidents.iter().any(|i| i.object == Some(id));
                self.things.show(id as i64, used);
            }
        }
        let busy: Vec<u32> = self
            .street
            .incidents
            .iter()
            .flat_map(|i| i.patients.iter().copied())
            .collect();
        for p in &mut self.persons {
            if named(&p.name, "person_suicide_window") || named(&p.name, "house_person") {
                p.selectable = false;
                p.ambient = false;
                p.hidden = !busy.contains(&p.id);
            }
        }
    }

    /// Somebody with a weapon or without, whom the police wants.
    pub(super) fn culprit(&mut self, id: u32, danger: Option<Danger>, pace: f32) {
        let armed = danger.is_some_and(|d| d.weapon == Weapon::Gun);
        let pistol = self.consts.as_mut().and_then(|c| c.get("EQUIP_PISTOL"));
        if let Some(p) = self.person_mut(id) {
            p.stop();
            p.name = "CULPRIT".into();
            p.ambient = false;
            p.on_route = false;
            p.role = 3;
            p.pace = pace;
            p.pause = 0.0;
            p.danger = danger;
            // without a weapon: BEHAVIOUR_GANGSTER_CIVILUNARMED
            p.script.behaviour = danger.map_or(5, |d| d.behaviour());
            if armed {
                p.equipment = pistol.unwrap_or(0);
            }
        }
    }

    /// A gangster of the game, or anybody when it has none.
    fn new_gangster(&mut self, at: V2) -> Option<u32> {
        let files = self.vfs.as_ref()?.files();
        let all: Vec<String> = files
            .into_keys()
            .filter(|k| k.starts_with("prototypes/persons/civil") && k.ends_with(".e4p"))
            .filter(|k| k.contains("/gangster"))
            .map(str::to_string)
            .collect();
        let id = self.new_adult(at)?;
        if let Some(asset) = self.any_of(&all).and_then(|p| self.person_asset(&p)) {
            if let Some(p) = self.person_mut(id) {
                p.asset = asset;
            }
        }
        Some(id)
    }

    /// Somebody falls ill or gets hurt.
    fn strike_down(&mut self, id: u32) {
        let life = 450.0 + 350.0 * self.random();
        if let Some(p) = self.person_mut(id) {
            p.stop();
            p.ambient = false;
            p.on_route = false;
            p.busy_anim = None;
            p.health.injure(life);
        }
    }

    /// Not much is left of them; whoever jumped is a patient already.
    pub(super) fn hit_by_train(&mut self, id: u32) {
        self.strike_down(id);
        if let Some(p) = self.person_mut(id) {
            p.health.life = p.health.life.min(200.0);
        }
    }

    /// Passers-by within `radius`, the nearest first.
    fn people_near(&self, at: V2, radius: f32) -> Vec<u32> {
        let mut near: Vec<(f32, u32)> = self
            .persons
            .iter()
            .filter(|p| p.role == 1 && p.on_foot() && !p.is_down() && !p.hidden && !p.in_water)
            .map(|p| (p.position.distance(at), p.id))
            .filter(|p| p.0 < radius)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.into_iter().map(|p| p.1).collect()
    }

    /// An explosion: people around are hurt, things catch fire.
    pub(super) fn blast(&mut self, incident: &mut Incident, at: V2, radius: f32, most: usize) {
        let (Some(world), Some(vfs)) = (self.world.clone(), self.vfs.clone()) else {
            return;
        };
        let spot = at.extend(world.map.height_at(at.x, at.y) + 30.0);
        self.fires.effect(&vfs, "explosionbig01", spot);
        self.sound_at("mod:Audio/FX/destruction/bomb01.wav", spot);
        for _ in 0..most {
            if let Some(id) = self.burnable(Some(spot), radius) {
                self.fires.ignite(id as i64, false);
                incident.fires.push(id);
            }
        }
        for id in self.people_near(at, radius).into_iter().take(5) {
            self.strike_down(id);
            incident.patients.push(id);
        }
        for p in &mut self.persons {
            if p.role != 1 && p.on_foot() && p.position.distance(at) < radius * 0.5 {
                p.health.hurt(500.0);
            }
        }
    }

    /// Let an event of the game happen; where it does, if it can.
    pub(super) fn start_event(&mut self, e: &EventDef) -> Option<V2> {
        let mut i = Incident::new(e.tag, V2::ZERO);
        let at = self.begin(e, &mut i)?;
        i.at = at.to_array();
        i.no_engineer = !i.repairs.is_empty() && !self.has_engineer();
        self.street.incidents.push(i);
        Some(at)
    }

    /// Is there somebody, on the map or at the base, who repairs things?
    fn has_engineer(&mut self) -> bool {
        let able = |all: &[String]| all.iter().any(|c| c == "Use");
        let own = self.persons.iter().filter(|p| p.role == 2 && !p.is_down());
        if own.into_iter().any(|p| able(&p.commands)) {
            return true;
        }
        let all = self.has_base();
        let units = self.catalog.iter().filter(|u| !all || self.at_base(u) > 0);
        let mut crew: Vec<String> = units
            .flat_map(|u| u.personnel.iter().map(|p| p.0.to_uppercase()))
            .collect();
        crew.sort_unstable();
        crew.dedup();
        let known = self.personnel.iter();
        let known = known.filter(|p| crew.contains(&p.id.to_uppercase()));
        let files: Vec<String> = known.map(|p| p.prototype.clone()).collect();
        files.iter().any(|f| {
            let who = self.person_asset(f);
            who.is_some_and(|a| able(&a.commands))
        })
    }

    fn begin(&mut self, e: &EventDef, i: &mut Incident) -> Option<V2> {
        let place = |app: &App, id: u32| {
            let p = app.persons.iter().find(|p| p.id == id);
            p.map(|p| p.position)
        };
        match e.kind {
            Kind::Medical => {
                let id = self.somebody()?;
                self.strike_down(id);
                i.patients.push(id);
                place(self, id)
            }
            Kind::Fire | Kind::SmallFire => {
                // a cigarette falls next to whoever smokes it
                let drop = e.distance("maxdropdistance", 0.0);
                let near = match drop > 0.0 {
                    true => {
                        let id = self.somebody()?;
                        place(self, id).map(|p| (p.extend(0.0), drop.max(600.0)))
                    }
                    false => None,
                };
                let id = (0..40).find_map(|_| {
                    let id = match near {
                        Some((p, d)) => self.burnable(Some(p), d),
                        None => self.burnable(None, 0.0),
                    }?;
                    let o = self.fires.object(id as i64)?;
                    (e.kind == Kind::Fire || !o.house).then_some(id)
                })?;
                self.fires.ignite(id as i64, false);
                i.fires.push(id);
                let (at, house) = {
                    let o = self.fires.object(id as i64)?;
                    (o.center.truncate(), o.house)
                };
                // someone may have been hurt in there
                let hurt = self.random();
                if self.enterable(id) {
                    if hurt < 0.6 {
                        i.patients.extend(self.trapped_inside(id));
                    }
                } else if house && hurt < 0.4 {
                    i.patients.extend(self.casualty(at));
                }
                Some(at)
            }
            Kind::ShortCircuit => {
                let houses: Vec<u32> = self
                    .fires
                    .objects
                    .iter()
                    .filter(|o| o.house)
                    .map(|o| o.id())
                    .filter(|id| self.enterable(*id) && !self.fires.is_burning(*id as i64))
                    .collect();
                let id = self.any_of(&houses)?;
                let r = self.random();
                if r < 0.75 {
                    self.fires.ignite(id as i64, false);
                    i.fires.push(id);
                }
                if r > 0.35 {
                    i.patients.extend(self.trapped_inside(id));
                }
                let at = self.fires.object(id as i64)?.center;
                self.sound_at("mod:Audio/FX/misc/electricity01.wav", at);
                i.open().then_some(at.truncate())
            }
            Kind::Lightning => {
                let id = self.burnable(None, 0.0)?;
                let at = self.fires.object(id as i64)?.center.truncate();
                self.state.strike = true;
                self.fires.ignite(id as i64, false);
                i.fires.push(id);
                let near = self.people_near(at, e.distance("damageradius", 25.0) * 0.4);
                if let Some(p) = near.first() {
                    self.strike_down(*p);
                    i.patients.push(*p);
                }
                Some(at)
            }
            Kind::CarAccident => self.car_accident(i),
            Kind::CarDefect => {
                let fuse = e.number("averagetimetillexplode", 90.0);
                let fuse = fuse * (0.5 + self.random());
                self.car_on_fire(i, fuse)
            }
            Kind::CarTheft => {
                let cars: Vec<u32> = self
                    .vehicles
                    .iter()
                    .filter(|v| named(&v.name, "stolencar") && !v.wreck && !v.is_moving())
                    .map(|v| v.id)
                    .collect();
                let car = self.any_of(&cars)?;
                let at = self.vehicles.iter().find(|v| v.id == car)?.position;
                i.line = Some(self.nearest_line("carthief", at)?);
                let near = self.walkable_near(at, 900.0)?;
                let id = self.new_adult(near)?;
                self.culprit(id, None, 0.8);
                i.culprits.push(id);
                i.car = Some(car);
                Some(at)
            }
            Kind::Drowning => {
                if let Some(id) = self.drowning_person() {
                    i.patients.push(id);
                    return place(self, id);
                }
                // without a place for divers they get no further than the shore
                self.walk_a_line("drowning", i)
            }
            Kind::OnTheRails => {
                i.wait = 100.0;
                match self.walk_a_line("path_suicide_track", i) {
                    Some(at) => Some(at),
                    None => self.onto_the_road(i),
                }
            }
            Kind::AtTheWindow => {
                let all: Vec<u32> = self
                    .persons
                    .iter()
                    .filter(|p| p.hidden && named(&p.name, "person_suicide_window"))
                    .map(|p| p.id)
                    .collect();
                let id = match self.any_of(&all) {
                    Some(id) => id,
                    None => self.someone_upstairs()?,
                };
                self.despair(id);
                i.patients.push(id);
                i.wait = e.number("waitingtime", 200.0);
                let p = self.person_mut(id)?;
                p.hidden = false;
                // on the sill, as the window does not open
                if let Some((at, z)) = p.ledge {
                    p.position = at + V2::from_angle(p.heading) * 50.0;
                    p.ledge = Some((p.position, z));
                }
                place(self, id)
            }
            Kind::Shoplifter | Kind::BankRobber => {
                let shops = match e.kind {
                    Kind::Shoplifter => self.marked("shop"),
                    _ => self.somewhere_like("bank"),
                };
                let (shop, at) = self.any_of(&shops)?;
                let world = self.world.clone()?;
                let door = world
                    .houses
                    .iter()
                    .find(|h| h.object as u32 + crate::fire::OBJECT_ID_BASE == shop)
                    .and_then(|h| h.entrance)
                    .map(|d| d.front);
                let at = match door {
                    Some(p) => p,
                    None => self.walkable_near(at, 1500.0)?,
                };
                let bank = e.kind == Kind::BankRobber;
                for n in 0..if bank { 2 } else { 1 } {
                    let spot = self.walkable_near(at, 60.0 + 120.0 * n as f32)?;
                    let id = match bank {
                        true => self.new_gangster(spot)?,
                        false => self.new_adult(spot)?,
                    };
                    let armed = bank || self.random() * 100.0 < e.number("isarmed", 0.0);
                    let gun = Danger::new(Weapon::Gun, false, 0.0);
                    self.culprit(id, armed.then_some(gun), 0.8);
                    i.culprits.push(id);
                }
                // the owner comes out and waves
                if let Some(v) = self.walkable_near(at, 400.0) {
                    if let Some(p) = self.new_civilian(v).and_then(|id| self.person_mut(id)) {
                        p.busy_anim = Some("wavehelp");
                        p.pause = e.number("victimwavetime", 30.0);
                        p.ambient = true;
                    }
                }
                i.wait = e.number("timeinbank", 1.0);
                i.line = self.nearest_line("escapepath", at);
                Some(at)
            }
            Kind::Pickpocket => {
                let id = self.some_adult()?;
                let at = place(self, id)?;
                let armed = self.random() * 100.0 < e.number("armed", 0.0);
                let gun = Danger::new(Weapon::Gun, false, 0.0);
                self.culprit(id, armed.then_some(gun), 0.8);
                i.culprits.push(id);
                i.line = self.nearest_line("escapepath", at);
                Some(at)
            }
            Kind::Rowdy => {
                let id = self.some_adult()?;
                let reach = e.distance("maxdistance", 25.0);
                self.culprit(id, Some(Danger::new(Weapon::Fists, true, reach)), 0.8);
                i.culprits.push(id);
                place(self, id)
            }
            Kind::RabidDog => {
                let dogs: Vec<u32> = self
                    .persons
                    .iter()
                    .filter(|p| p.role == 5 && named(&p.name, "dog") && !p.is_down())
                    .map(|p| p.id)
                    .collect();
                let id = match self.any_of(&dogs) {
                    Some(id) => id,
                    None => {
                        let at = self.random_place()?;
                        let asset = self.person_asset("Prototypes/Persons/Animals/dog01.e4p")?;
                        let id = self.new_civilian(at)?;
                        let p = self.person_mut(id)?;
                        p.asset = asset;
                        p.role = 5;
                        id
                    }
                };
                let reach = e.distance("maxdistance", 50.0);
                let p = self.person_mut(id)?;
                p.ambient = false;
                p.name = "CULPRIT".into();
                p.danger = Some(Danger::new(Weapon::Teeth, true, reach));
                i.culprits.push(id);
                place(self, id)
            }
            Kind::Arsonist => {
                let id = self.some_adult()?;
                self.culprit(id, None, 0.8);
                i.culprits.push(id);
                i.wait = 5.0;
                place(self, id)
            }
            Kind::Bomber => {
                let bombs = self.marked("bomb");
                let (bomb, at) = self.any_of(&bombs)?;
                let near = self.walkable_near(at, 1500.0)?;
                let id = self.new_gangster(near)?;
                let armed = self.random() * 100.0 < e.number("armed", 75.0);
                let gun = Danger::new(Weapon::Gun, false, 0.0);
                self.culprit(id, armed.then_some(gun), 0.9);
                i.culprits.push(id);
                i.object = Some(bomb);
                Some(at)
            }
            Kind::HostageTaker => {
                let houses: Vec<(u32, V2)> = self
                    .marked("hostages")
                    .into_iter()
                    .filter(|h| self.enterable(h.0))
                    .collect();
                let (house, at) = self.any_of(&houses)?;
                for _ in 0..12 {
                    if !i.culprits.is_empty() && i.patients.len() >= 3 {
                        break;
                    }
                    let Some(id) = self.trapped_inside(house) else {
                        continue;
                    };
                    let p = self.person_mut(id)?;
                    p.health = Default::default();
                    p.busy_anim = Some("hostage_kneel");
                    // the first grown-up has the gun
                    if !i.culprits.is_empty() || street::is_child(&p.asset.prototype) {
                        i.patients.push(id);
                        continue;
                    }
                    p.busy_anim = None;
                    self.culprit(id, Some(Danger::new(Weapon::Gun, false, 0.0)), 1.0);
                    i.culprits.push(id);
                }
                i.object = Some(house);
                (!i.culprits.is_empty()).then_some(at)
            }
            Kind::Demonstration => {
                let targets = self.somewhere_like("demotarget");
                let (target, at) = self.any_of(&targets)?;
                let at = self.walkable_near(at, 2500.0)?;
                for _ in 0..e.number("maxdemonstrants", 10.0) as usize {
                    let Some(spot) = self.walkable_near(at, 450.0) else {
                        continue;
                    };
                    let id = self.new_adult(spot)?;
                    self.culprit(id, None, 0.8);
                    self.person_mut(id)?.busy_anim = Some("demonstrate");
                    i.culprits.push(id);
                }
                i.object = Some(target);
                i.wait = e.number("maxmolcocktime", 30.0);
                (!i.culprits.is_empty()).then_some(at)
            }
            Kind::Amok => {
                let at = self.random_place()?;
                let id = self.new_gangster(at)?;
                // a sniper keeps to one place
                let sniper = e.tag == "EFPSniper";
                let reach = if sniper { 0.0 } else { 1800.0 };
                self.culprit(id, Some(Danger::new(Weapon::Gun, true, reach)), 0.8);
                i.culprits.push(id);
                Some(at)
            }
            Kind::Murderer => {
                let victim = self.somebody()?;
                let at = place(self, victim)?;
                self.strike_down(victim);
                self.person_mut(victim)?.health.life = 350.0;
                i.patients.push(victim);
                let near = self.walkable_near(at, 250.0)?;
                let id = self.new_gangster(near)?;
                self.culprit(id, Some(Danger::new(Weapon::Fists, false, 0.0)), 0.8);
                i.culprits.push(id);
                i.line = self.nearest_line("escapepath", at);
                Some(at)
            }
            Kind::Homicide => {
                let victim = self.somebody()?;
                self.strike_down(victim);
                let v = self.person_mut(victim)?;
                v.health.life = 0.0;
                v.victim = true;
                i.repairs.push(victim);
                place(self, victim)
            }
            Kind::GasExplosion => {
                let marks = self.marked("gasexplosion");
                let at = match self.any_of(&marks) {
                    Some(m) => m.1,
                    None => self.random_place()?,
                };
                self.blast(i, at, 900.0, 3);
                i.open().then_some(at)
            }
            Kind::Earthquake => {
                let at = self.an_eye();
                let quake = e.tag == "EFPEarthquake";
                let sound = match quake {
                    true => "earthquake.wav",
                    false => "hailstorm.wav",
                };
                if let Some(vfs) = self.vfs.clone() {
                    self.audio.play(&vfs, sound, 0.9);
                }
                if !quake {
                    self.street.hail = 25.0;
                }
                if quake {
                    self.street.quake = 6.0;
                    for _ in 0..2 {
                        if let Some(id) = self.burnable(None, 0.0) {
                            self.fires.ignite(id as i64, false);
                            i.fires.push(id);
                        }
                    }
                }
                for _ in 0..3 {
                    if let Some(id) = self.somebody().filter(|id| !i.patients.contains(id)) {
                        self.strike_down(id);
                        i.patients.push(id);
                    }
                }
                let first = i.patients.first().and_then(|id| place(self, *id));
                i.open().then_some(first.unwrap_or(at))
            }
            Kind::TrafficLights | Kind::LevelCrossing | Kind::Hydrant => {
                let all = match e.kind {
                    Kind::TrafficLights => self.marked("trafficobj"),
                    Kind::LevelCrossing => ["railgate_a", "railgate_b"]
                        .iter()
                        .flat_map(|k| self.marked(k))
                        .collect(),
                    _ => {
                        let all = self.street.hydrants.iter();
                        all.map(|h| (h.0, h.1.truncate())).collect()
                    }
                };
                let free: Vec<(u32, V2)> = all
                    .into_iter()
                    .filter(|o| self.things.get(o.0 as i64).is_some())
                    .filter(|o| !self.street.broken(o.0))
                    .collect();
                let (id, at) = self.any_of(&free)?;
                self.things.get_mut(id as i64)?.flags |= USABLE;
                i.repairs.push(id);
                // whoever touches a switch box that is live
                if e.tag == "EFPElectricShock" {
                    if let Some(p) = self.people_near(at, 1200.0).first().copied() {
                        self.strike_down(p);
                        i.patients.push(p);
                    }
                }
                Some(at)
            }
            Kind::Saboteur => self.send_saboteur(i),
            Kind::TrafficJam => self.notice_jam(e, i),
            Kind::Zombies => self.raise_zombies(i),
            Kind::Fireworks => self.light_fireworks(e, i),
            Kind::Missing => {
                let at = self.random_place()?;
                let id = self.new_civilian(at)?;
                self.strike_down(id);
                let p = self.person_mut(id)?;
                p.health.drain = 0.5;
                // out of sight, but not for the nose of a dog
                p.script.flags.push(helpers::HIDDEN);
                i.patients.push(id);
                Some(at)
            }
            Kind::Contamination => {
                let at = self.random_place()?;
                for _ in 0..3 {
                    let spot = self.walkable_near(at, 500.0)?;
                    let id = self.new_civilian(spot)?;
                    self.strike_down(id);
                    self.person_mut(id)?.health.contaminated = true;
                    i.patients.push(id);
                }
                Some(at)
            }
        }
    }

    /// The points of a line of the map.
    fn line(&self, n: usize) -> Vec<V2> {
        let path = self.world.as_ref().and_then(|w| w.map.paths.get(n));
        path.map_or(Vec::new(), |p| {
            p.points.iter().map(|p| V2::new(p[0], p[1])).collect()
        })
    }

    /// Somebody desperate follows one of the lines of the map called `kind`
    /// and a number.
    fn walk_a_line(&mut self, kind: &str, i: &mut Incident) -> Option<V2> {
        let all: Vec<usize> = {
            let paths = self.world.as_ref()?.map.paths.iter().enumerate();
            // one at a time in the same place
            let taken = |n: usize| self.street.incidents.iter().any(|i| i.line == Some(n));
            paths
                .filter(|(n, p)| named(&p.name, kind) && p.points.len() > 1 && !taken(*n))
                .map(|(n, _)| n)
                .collect()
        };
        let line = self.any_of(&all)?;
        let way = self.line(line);
        let id = self.new_civilian(*way.first()?)?;
        self.despair(id);
        i.line = Some(line);
        i.patients.push(id);
        let end = way.last().copied();
        let p = self.person_mut(id)?;
        p.path = way;
        p.next = 1;
        end
    }

    /// Somebody a psychologist has to talk to.
    pub(super) fn despair(&mut self, id: u32) {
        let panic = 6;
        if let Some(p) = self.person_mut(id) {
            p.name = "DESPERATE".into();
            p.ambient = false;
            p.on_route = false;
            p.script.behaviour = panic;
            p.pace = 0.6;
        }
    }

    /// A parked car that burns, and blows up when nobody comes.
    fn car_on_fire(&mut self, i: &mut Incident, fuse: f32) -> Option<V2> {
        let world = self.world.clone()?;
        let cars: Vec<(u32, V2)> = self
            .fires
            .objects
            .iter()
            .filter(|o| o.vehicle)
            .map(|o| (o.id(), o.center.truncate()))
            .filter(|o| !self.fires.is_burning(o.0 as i64) && self.fires.unharmed(o.0 as i64))
            .filter(|o| !self.things.is_hidden(o.0 as i64) && self.in_quarter(o.1))
            .filter(|o| super::street::in_play(&world, o.1))
            .collect();
        let (car, at) = self.any_of(&cars)?;
        self.fires.ignite(car as i64, false);
        self.fires.set_fuse(car as i64, fuse);
        i.fires.push(car);
        // the driver got out in time
        if let Some(p) = self.walkable_near(at, 400.0) {
            if let Some(p) = self.new_civilian(p).and_then(|id| self.person_mut(id)) {
                p.busy_anim = Some("wavehelp2");
                p.pause = 40.0;
                p.ambient = true;
            }
        }
        Some(at)
    }

    /// Everything that is going on, one step further.
    pub(super) fn run_incidents(&mut self, dt: f32) {
        self.street.quake = (self.street.quake - dt).max(0.0);
        self.street.hail = (self.street.hail - dt).max(0.0);
        self.locks.listening.clear();
        if self.street.incidents.is_empty() {
            return;
        }
        let mut open = std::mem::take(&mut self.street.incidents);
        let mut still = Vec::new();
        for mut i in open.drain(..) {
            i.age += dt;
            i.wait -= dt;
            let Some(e) = self.street.params.any_event(&i.tag) else {
                continue;
            };
            self.act(&e, &mut i);
            self.look_after(&mut i, e.kind == Kind::Zombies);
            if i.open() {
                still.push(i);
            } else {
                self.close_event(&e, &i);
            }
        }
        // those that began in the meantime
        still.append(&mut self.street.incidents);
        self.street.incidents = still;
    }

    /// Who and what needs no more help?
    fn look_after(&mut self, i: &mut Incident, undead: bool) {
        let mut lost = false;
        let persons = &self.persons;
        i.patients.retain(|id| {
            // gone with an ambulance
            let Some(p) = persons.iter().find(|p| p.id == *id) else {
                return false;
            };
            if p.health.dead() {
                lost = true;
                return false;
            }
            let waits = ["hostage_kneel", "jumppad_wave"];
            let calm = p.script.behaviour == 0
                && !p
                    .busy_anim
                    .is_some_and(|a| p.house.is_some() && waits.contains(&a));
            let danger = p.drowning || p.trapped_in.is_some() || p.health.contaminated;
            p.health.injured || danger || !calm || p.jump.is_some() || p.is_buried()
        });
        i.culprits.retain(|id| {
            let Some(p) = persons.iter().find(|p| p.id == *id) else {
                return false;
            };
            // an animal only has to be stopped, and so has a zombie
            !(p.health.dead() || (undead || p.role == 5) && p.is_down())
        });
        let fires = &self.fires;
        i.fires.retain(|id| {
            let burning = fires.is_burning(*id as i64);
            lost |= !burning && !fires.unharmed(*id as i64) && fires.object(*id as i64).is_some();
            burning
        });
        i.lost |= lost;
    }

    fn close_event(&mut self, e: &EventDef, i: &Incident) {
        let name = self.event_title(&e.title);
        println!("event over: {name} lost {} after {:.0} s", i.lost, i.age);
        if i.lost {
            let line = self.text("ID_FREEPLAY_EVENT_FAILED");
            self.toast(line.replace("%s", &name));
            return;
        }
        self.street.score += e.score;
        self.earn(e.reward);
        self.street.solved += 1;
        self.round_event(e.tag);
        let line = self.text("ID_FREEPLAY_POINTS");
        let mut said = line
            .replace("%d", &e.score.to_string())
            .replace("%s", &name);
        if !e.solved.is_empty() {
            said = format!("{} {said}", self.text(&e.solved));
        }
        self.toast(said);
    }

    /// Is the player's crew close enough to be noticed?
    fn crew_near(&self, at: V2, radius: f32) -> bool {
        let on_foot = self
            .persons
            .iter()
            .any(|p| p.role == 2 && p.on_foot() && p.position.distance(at) < radius);
        on_foot
            || self
                .vehicles
                .iter()
                .any(|v| v.selectable && v.blue_lights && v.position.distance(at) < radius)
    }

    /// Run along the line of the incident, or away over the nearest road;
    /// true when somebody got away.
    fn flee(&mut self, id: u32, line: Option<usize>) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let Some(p) = self.persons.iter().find(|p| p.id == id) else {
            return false;
        };
        let free = p.on_foot()
            && !p.is_down()
            && p.arrested_by.is_none()
            && p.held <= 0.0
            && p.actions.is_idle();
        if !free {
            return false;
        }
        let at = p.position;
        let seen = self.crew_near(at, SIGHT);
        let moving = p.is_moving();
        let ends: Vec<V2> = match line {
            Some(l) => self.line(l).last().copied().into_iter().collect(),
            None => self.street.gates().to_vec(),
        };
        if !moving {
            if ends.iter().any(|e| e.distance(at) < 350.0) {
                return true;
            }
            let way = match line {
                Some(l) => {
                    let points = world.map.paths[l].points.clone();
                    let mut rest = rest_of_line(&points, at);
                    // around whatever is between here and there
                    let first = rest[1.min(rest.len() - 1)];
                    if let Some(mut to) = world.nav_person.find_path(at, first) {
                        to.extend(rest.drain(2.min(rest.len())..));
                        rest = to;
                    }
                    rest
                }
                None => {
                    let far = |e: &&V2| (e.distance(at) * 10.0) as i64;
                    let to = ends.iter().filter(|e| e.distance(at) > 1500.0);
                    let to = to.min_by_key(far).copied();
                    to.and_then(|to| world.nav_person.find_path(at, to))
                        .unwrap_or_default()
                }
            };
            if let Some(p) = self.person_mut(id) {
                p.path = way;
                p.next = 1;
            }
        }
        if let Some(p) = self.person_mut(id) {
            p.busy_anim = None;
            p.running = seen;
        }
        false
    }

    /// Those who got away are off the map.
    fn escape(&mut self, i: &mut Incident, id: u32) {
        i.lost = true;
        i.culprits.retain(|c| *c != id);
        self.persons.retain(|p| p.id != id);
    }

    /// What those involved do next.
    fn act(&mut self, e: &EventDef, i: &mut Incident) {
        match e.kind {
            Kind::Shoplifter | Kind::Pickpocket | Kind::BankRobber | Kind::Murderer
                if i.wait <= 0.0 =>
            {
                for id in i.culprits.clone() {
                    if self.flee(id, i.line) {
                        self.escape(i, id);
                    }
                }
            }
            Kind::Homicide => self.murderers(i),
            Kind::Hydrant => self.gush(i),
            Kind::Saboteur => self.sabotage(e, i),
            Kind::TrafficJam => self.traffic_jam(e, i),
            Kind::Zombies => self.zombies(i),
            Kind::Fireworks => self.fireworks(i),
            Kind::CarTheft => self.car_thief(e, i),
            Kind::Rowdy | Kind::RabidDog | Kind::Amok => {
                for id in i.culprits.clone() {
                    self.stroll(id);
                    self.victims_of(id, i);
                }
            }
            Kind::Arsonist => self.arsonist(e, i),
            Kind::Bomber => self.bomber(e, i),
            Kind::HostageTaker => {
                // nobody guards them any more
                let guarded = i.culprits.iter().any(|id| {
                    let p = self.persons.iter().find(|p| p.id == *id);
                    p.is_some_and(|p| p.arrested_by.is_none() && !p.is_down() && p.danger.is_some())
                });
                let house = i.culprits.iter().find_map(|id| {
                    let p = self.persons.iter().find(|p| p.id == *id)?;
                    p.house.filter(|_| guarded)
                });
                if let Some((h, _)) = house {
                    self.locks.listening.insert(h);
                }
                if !guarded {
                    self.free_hostages(i);
                }
            }
            Kind::Demonstration => self.demonstrate(e, i),
            Kind::AtTheWindow => self.at_the_window(i),
            Kind::OnTheRails => self.on_the_rails(e, i),
            Kind::Drowning if i.line.is_some() && i.step == 0 => {
                let Some(id) = i.patients.first().copied() else {
                    return;
                };
                let Some(p) = self.person_mut(id) else { return };
                if p.script.behaviour == 0 {
                    // somebody talked them out of it
                    p.ambient = true;
                } else if !p.is_moving() {
                    p.script.behaviour = 0;
                    self.strike_down(id);
                    i.step = 1;
                }
            }
            _ => {}
        }
    }

    /// Somebody restless walks up and down.
    pub(super) fn stroll(&mut self, id: u32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let Some(p) = self.persons.iter().find(|p| p.id == id) else {
            return;
        };
        let still = p.danger.is_some_and(|d| d.reach <= 0.0);
        let free = p.on_foot()
            && !p.is_down()
            && p.arrested_by.is_none()
            && p.held <= 0.0
            && p.actions.is_idle();
        if still || !free || p.is_moving() || p.reload > 0.4 {
            return;
        }
        let at = p.position;
        if let Some(to) = self.walkable_near(at, 1200.0) {
            if let Some(p) = self.person_mut(id) {
                p.walk_to(&world, to);
                p.running = false;
            }
        }
    }

    /// Whoever got hurt by them is part of the event.
    pub(super) fn victims_of(&mut self, id: u32, i: &mut Incident) {
        let Some(at) = self.persons.iter().find(|p| p.id == id).map(|p| p.position) else {
            return;
        };
        let known = |app: &App, id: u32| {
            app.street
                .incidents
                .iter()
                .any(|o| o.patients.contains(&id))
        };
        let hurt: Vec<u32> = self
            .persons
            .iter()
            .filter(|p| p.role == 1 && p.health.injured && !p.health.dead())
            .filter(|p| p.position.distance(at) < 1600.0 && p.in_vehicle.is_none())
            .map(|p| p.id)
            .filter(|id| !i.patients.contains(id) && !known(self, *id))
            .collect();
        i.patients.extend(hurt);
    }

    fn car_thief(&mut self, e: &EventDef, i: &mut Incident) {
        let Some(&thief) = i.culprits.first() else {
            return;
        };
        let (Some(world), Some(car)) = (self.world.clone(), i.car) else {
            return;
        };
        let Some(vi) = self.vehicles.iter().position(|v| v.id == car) else {
            // left the map with it
            if i.step == 1 {
                self.escape(i, thief);
            }
            return;
        };
        match i.step {
            0 => {
                let at = self.vehicles[vi].position;
                let Some(p) = self.person_mut(thief) else {
                    return;
                };
                if p.arrested_by.is_some() || p.is_down() {
                    return;
                }
                if p.position.distance(at) > 260.0 {
                    if !p.is_moving() {
                        p.walk_to(&world, at);
                    }
                    return;
                }
                p.stop();
                p.in_vehicle = Some(car);
                let line = i.line.map(|l| self.line(l)).unwrap_or_default();
                let v = &mut self.vehicles[vi];
                let ahead = V2::from_angle(v.heading);
                let (way, _) = street::rest_of_route(&line, at, ahead);
                v.path = way;
                v.next = 1;
                v.route = None;
                v.leaving = true;
                v.stolen = true;
                v.max_speed = 620.0;
                v.waiting = 0.0;
                i.step = 1;
            }
            1 => {
                let dt = 1.0 / 30.0;
                let blocked = self.vehicles[vi].speed < 25.0;
                let v = &mut self.vehicles[vi];
                v.waiting = if blocked { v.waiting + dt } else { 0.0 };
                let (at, ahead) = (v.position, V2::from_angle(v.heading));
                let (fast, half) = (v.speed > 150.0, v.half_length());
                i.at = at.to_array();
                if fast {
                    // nobody is safe in front of a mad driver
                    let mad = e.tag == "EFPAmokDrive";
                    for id in self.people_near(at + ahead * half, 110.0) {
                        if mad {
                            self.strike_down(id);
                            i.patients.push(id);
                        }
                    }
                }
                let v = &self.vehicles[vi];
                let stuck = v.waiting > 2.5 && self.crew_near(at, 1500.0);
                let barrier = street::barrier_gap(v, &self.dummies);
                if v.wreck || stuck || barrier.is_some_and(|g| g < 60.0) {
                    // out, and away on foot
                    let v = &mut self.vehicles[vi];
                    v.stop();
                    v.leaving = false;
                    v.stolen = false;
                    let spot = self.exit_spot(&self.vehicles[vi], 0, &world);
                    if let Some(p) = self.person_mut(thief) {
                        p.in_vehicle = None;
                        (p.position, p.heading) = spot;
                        p.place(&world.map);
                    }
                    i.line = self.nearest_line("escapepath", at);
                    i.step = 2;
                }
            }
            _ => {
                if self.flee(thief, i.line) {
                    self.escape(i, thief);
                }
            }
        }
    }

    fn arsonist(&mut self, e: &EventDef, i: &mut Incident) {
        let Some(&id) = i.culprits.first() else {
            return;
        };
        let Some(p) = self.persons.iter().find(|p| p.id == id) else {
            return;
        };
        let (at, moving) = (p.position, p.is_moving());
        let free = p.on_foot()
            && !p.is_down()
            && p.arrested_by.is_none()
            && p.held <= 0.0
            && p.actions.is_idle();
        if !free {
            return;
        }
        i.at = at.to_array();
        let Some(target) = i.object else {
            if i.wait > 0.0 {
                self.stroll(id);
                return;
            }
            let far = e.distance("maxdistance", 50.0);
            i.object = self.burnable(Some(at.extend(0.0)), far);
            i.wait = 60.0;
            return;
        };
        let Some((to, near)) = self.fires.object(target as i64).map(|o| {
            let c = o.center.truncate();
            (c, c.distance(at) < o.radius + 250.0)
        }) else {
            i.object = None;
            return;
        };
        if near || i.wait < 0.0 {
            if near {
                self.fires.ignite(target as i64, false);
                i.fires.push(target);
                self.sound_at("mod:Audio/FX/destruction/molotov01.wav", at.extend(0.0));
            }
            i.object = None;
            i.wait = e.number("timetonextarson", 45.0);
        } else if !moving {
            if let (Some(world), Some(p)) = (self.world.clone(), self.person_mut(id)) {
                p.walk_to(&world, to);
            }
        }
    }

    fn bomber(&mut self, e: &EventDef, i: &mut Incident) {
        let Some(bomb) = i.object else {
            for id in i.culprits.clone() {
                if self.flee(id, i.line) {
                    self.escape(i, id);
                }
            }
            return;
        };
        let at = i.place();
        let free = i.culprits.first().and_then(|id| {
            let p = self.persons.iter().find(|p| p.id == *id)?;
            let free = p.on_foot() && !p.is_down() && p.arrested_by.is_none();
            free.then_some((p.id, p.position, p.is_moving()))
        });
        if i.step == 0 {
            // caught before anything happened
            let Some((id, me, moving)) = free else {
                i.going = false;
                i.object = None;
                return;
            };
            if me.distance(at) < 250.0 || i.age > 60.0 {
                self.things.show(bomb as i64, true);
                let (a, b) = (
                    e.number("minbombtime", 90.0),
                    e.number("maxbombtime", 120.0),
                );
                i.wait = a + (b - a) * self.random();
                i.line = self.nearest_line("escapepath", at);
                i.step = 1;
                i.going = true;
            } else if !moving {
                if let (Some(world), Some(p)) = (self.world.clone(), self.person_mut(id)) {
                    p.walk_to(&world, at);
                }
            }
            return;
        }
        if free.is_none() && !i.lost {
            // the police has the bomber, who tells how to stop it
            self.things.show(bomb as i64, false);
            i.object = None;
            i.going = false;
            return;
        }
        if i.wait <= 0.0 {
            self.things.show(bomb as i64, false);
            i.object = None;
            i.going = false;
            self.blast(i, at, 1100.0, 3);
            self.toast("ID_FREEPLAY_EVENT_BOMB_EXPLOSION");
            return;
        }
        if let Some((id, _, _)) = free {
            if self.flee(id, i.line) {
                self.escape(i, id);
            }
        }
    }

    fn free_hostages(&mut self, i: &mut Incident) {
        let Some(world) = self.world.clone() else {
            return;
        };
        for id in i.patients.clone() {
            let Some(p) = self.person_mut(id) else {
                continue;
            };
            if p.busy_anim != Some("hostage_kneel") {
                continue;
            }
            p.busy_anim = None;
            p.unseen = false;
            p.ambient = true;
            let out = p
                .house
                .and_then(|h| world.houses[h.0].entrance)
                .map(|d| d.front);
            if let Some(to) = out {
                p.walk_to(&world, to);
            }
        }
    }

    fn demonstrate(&mut self, e: &EventDef, i: &mut Incident) {
        let target = i.object.and_then(|o| {
            let world = self.world.as_ref()?;
            let n = o.checked_sub(crate::fire::OBJECT_ID_BASE)? as usize;
            let p = world.map.objects.get(n)?.position;
            Some(V2::new(p[0], p[1]))
        });
        // whom a megaphone reached goes home
        let mut home = Vec::new();
        for id in &i.culprits {
            let Some(p) = self.persons.iter_mut().find(|p| p.id == *id) else {
                continue;
            };
            if p.held > 1.5 && p.arrested_by.is_none() && !p.is_down() {
                home.push(*id);
            } else if !p.is_moving() && p.reload <= 0.0 && p.arrested_by.is_none() && !p.is_down() {
                p.busy_anim = Some("demonstrate");
                if let Some(t) = target {
                    let d = t - p.position;
                    p.heading = d.y.atan2(d.x);
                }
            }
        }
        if let Some(first) = home.first().copied() {
            // and those around with them
            let at = self.persons.iter().find(|p| p.id == first);
            let at = at.map_or(V2::ZERO, |p| p.position);
            let around: Vec<u32> = self
                .persons
                .iter()
                .filter(|p| i.culprits.contains(&p.id) && p.position.distance(at) < 350.0)
                .filter(|p| p.arrested_by.is_none() && !p.is_down())
                .map(|p| p.id)
                .collect();
            for id in around {
                i.culprits.retain(|c| *c != id);
                if let Some(p) = self.person_mut(id) {
                    p.role = 1;
                    p.held = 0.0;
                    p.pause = 0.0;
                    p.busy_anim = None;
                    p.ambient = true;
                }
            }
        }
        if i.wait > 0.0 {
            return;
        }
        i.wait = e.number("maxmolcocktime", 30.0) * (0.7 + 0.6 * self.random());
        let all = i.culprits.clone();
        let Some(id) = self.any_of(&all) else {
            return;
        };
        let Some(at) = self
            .persons
            .iter_mut()
            .find(|p| p.id == id && p.arrested_by.is_none() && !p.is_down())
            .map(|p| {
                p.busy_anim = Some(Weapon::Molotov.animation());
                p.reload = 1.5;
                p.position
            })
        else {
            return;
        };
        // at whatever burns well close by
        if let Some(o) = self.burnable(Some(at.extend(0.0)), 1300.0) {
            let to = self.fires.object(o as i64).map(|o| o.center.truncate());
            let lit = self.throw_molotov(to.unwrap_or(at));
            if let Some(id) = lit.filter(|id| !i.fires.contains(id)) {
                i.fires.push(id);
            }
        }
    }

    /// Once the body has been looked at it is known who did it.
    fn murderers(&mut self, i: &mut Incident) {
        if i.step == 0 {
            // the body went away with somebody: then nobody finds out
            i.repairs.retain(|v| {
                self.persons
                    .iter()
                    .any(|p| p.id == *v && p.in_vehicle.is_none())
            });
            if !i.repairs.is_empty() {
                return;
            }
            i.step = 1;
            i.wait = 3.0;
            let most = 1 + (self.random() * 2.0) as usize;
            for _ in 0..most {
                let near = (0..6).find_map(|_| self.walkable_near(i.place(), 2500.0));
                let Some(id) = near.and_then(|at| self.new_gangster(at)) else {
                    continue;
                };
                self.culprit(id, Some(Danger::new(Weapon::Fists, false, 0.0)), 0.8);
                i.culprits.push(id);
            }
            return;
        }
        for id in i.culprits.clone() {
            if i.wait <= 0.0 && self.flee(id, i.line) {
                self.escape(i, id);
            }
        }
    }

    fn at_the_window(&mut self, i: &mut Incident) {
        let Some(&id) = i.patients.first() else {
            return;
        };
        let world = self.world.clone();
        let pads: Vec<V2> = self
            .things
            .list
            .iter()
            .filter(|t| t.is_jumppad() && !t.gone && t.on.is_none() && t.blown >= 1.0)
            .map(|t| t.center().truncate())
            .collect();
        let (Some(world), Some(p)) = (world, self.person_mut(id)) else {
            return;
        };
        match i.step {
            0 => {
                p.busy_anim = Some("jumppad_wave");
                if p.script.behaviour == 0 {
                    // back inside, and safe
                    p.hidden = true;
                    i.patients.clear();
                    return;
                }
                let at = p.position;
                let from = p.transform.w_axis.truncate();
                let pad = pads.iter().copied().find(|q| q.distance(at) < 700.0);
                if i.wait > 0.0 && pad.is_none() {
                    return;
                }
                let ahead = at + V2::from_angle(p.heading) * 250.0;
                let to = pad.unwrap_or(world.nav_person.near_road(ahead));
                let up = if pad.is_some() { 90.0 } else { 0.0 };
                p.stop();
                p.outdoors();
                p.busy_anim = Some("jump");
                p.jump = Some(helpers::Jump {
                    from,
                    to: to.extend(world.map.height_at(to.x, to.y) + up),
                    time: 0.0,
                });
                i.step = if pad.is_some() { 1 } else { 2 };
            }
            _ if p.jump.is_some() => {}
            1 => p.script.behaviour = 0,
            2 => {
                p.script.behaviour = 0;
                p.stop();
                p.ambient = false;
                p.health.injure(250.0);
                i.step = 3;
            }
            _ => {}
        }
    }

    fn on_the_rails(&mut self, e: &EventDef, i: &mut Incident) {
        let Some(&id) = i.patients.first() else {
            return;
        };
        let change = self.random() * 100.0 < e.number("chancechangemind", 50.0);
        let Some(p) = self.person_mut(id) else { return };
        if p.arrested_by.is_some() {
            // taken along by an officer: safe
            p.script.behaviour = 0;
        }
        if p.script.behaviour == 0 {
            if p.arrested_by.is_none() && !p.is_down() {
                p.ambient = true;
                p.pause = 0.0;
                p.held = 0.0;
            }
            return;
        }
        if i.wait > 0.0 {
            return;
        }
        if change {
            p.script.behaviour = 0;
            p.ambient = true;
        } else {
            i.wait = 60.0;
        }
    }

    /// Water comes out of a broken hydrant until it is mended.
    fn gush(&mut self, i: &Incident) {
        let Some(vfs) = self.vfs.clone() else {
            return;
        };
        for id in &i.repairs {
            let Some(at) = self.street.hydrants.iter().find(|h| h.0 == *id) else {
                continue;
            };
            let from = at.1 + Vec3::Z * 40.0;
            self.fires
                .spray(&vfs, *id, from, from + Vec3::Z, "fountain01");
        }
    }

    /// An engineer is done with `object`.
    pub(super) fn used(&mut self, object: i64) {
        let mut done = false;
        for i in &mut self.street.incidents {
            let before = i.repairs.len();
            i.repairs.retain(|r| *r as i64 != object);
            done |= i.repairs.len() < before;
        }
        if done {
            self.fires.stop_spray(object as u32);
            if let Some(t) = self.things.get_mut(object) {
                t.flags &= !USABLE;
            }
        }
    }

    /// Everybody in the house gives up.
    pub(super) fn talk_to_house(&mut self, object: u32) {
        for i in 0..self.street.incidents.len() {
            if self.street.incidents[i].object != Some(object) {
                continue;
            }
            for id in self.street.incidents[i].culprits.clone() {
                let world = self.world.clone();
                if let (Some(world), Some(p)) = (world, self.person_mut(id)) {
                    p.danger = None;
                    p.unseen = false;
                    p.equipment = 0;
                    let door = p.house.and_then(|h| world.houses[h.0].entrance);
                    if let Some(d) = door {
                        p.walk_to(&world, d.front);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_numbers() {
        assert!(named("bomb12", "bomb"));
        assert!(named("Trafficobj_3", "trafficobj"));
        assert!(named("shop 2", "shop"));
        assert!(!named("shopping_mall", "shop"));
        assert!(!named("a bomb", "bomb"));
    }

    #[test]
    fn a_line_from_the_nearest_point() {
        let line = [[0.0; 3], [100.0, 0.0, 0.0], [200.0, 0.0, 0.0]];
        let way = rest_of_line(&line, V2::new(110.0, 50.0));
        assert_eq!(way.len(), 3);
        assert_eq!(way[1], V2::new(100.0, 0.0));
        // at the end there is still somewhere to go
        assert_eq!(rest_of_line(&line, V2::new(300.0, 0.0)).len(), 3);
    }
}
