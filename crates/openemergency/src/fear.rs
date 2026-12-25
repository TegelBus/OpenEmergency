//! What people do when it gets dangerous: they run from flames, from armed
//! people and from the water cannon, scream, and collapse in too much heat.
//! (Part of `App`; scripts call it "resorting".)

use super::*;
use std::collections::BTreeMap;

/// Who runs, runs for so many seconds before looking round.
const RUNS: f32 = 4.0;
/// How far away they want to be.
const AWAY: f32 = 800.0;
/// Civilians keep so far from gangsters, in cm (`CivilsFleeRange`, 10 m).
const FLEE_RANGE: f32 = 500.0;
/// `INJUREREASON_…` that tell apart what somebody can stand.
const FIRE: usize = 1;
pub const SHOT: usize = 2;
/// So much strength goes in a second for every degree that is too hot.
const BURNS: f32 = 0.03;

/// What frightens somebody and what does not.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Nerves {
    /// Seconds they still run away.
    pub resort: f32,
    /// Never runs away.
    pub steadfast: bool,
    /// Heat and blows do nothing.
    pub ignores: bool,
    /// How far civilians keep from this person, in cm.
    pub scares: Option<f32>,
    /// What a script says they can stand, by `INJUREREASON_…`.
    pub resists: BTreeMap<usize, f32>,
}

impl Person {
    /// What their clothes keep out, by `INJUREREASON_…`.
    pub fn resists(&self, reason: usize) -> f32 {
        let worn = self.asset.resistance.get(reason).copied().unwrap_or(0.0);
        self.nerves.resists.get(&reason).copied().unwrap_or(worn)
    }

    /// Sealed off from chemicals, germs and radiation?
    pub fn sealed(&self) -> bool {
        (5..8).all(|n| self.resists(n) > 0.0)
    }

    /// How much heat this person can stand.
    fn stands(&self, fires: &crate::fire::Fires) -> f32 {
        fires.heat_resistance(&self.asset.material) + self.resists(FIRE)
    }

    /// Away from `from`, to somewhere they can walk to.
    fn run_from(&mut self, world: &WorldAsset, from: V2) -> bool {
        let away = (self.position - from).normalize_or(V2::X);
        let turns: [f32; 7] = [0.0, 0.5, -0.5, 1.0, -1.0, 1.6, -1.6];
        turns.into_iter().any(|t| {
            let to = self.position + V2::from_angle(t).rotate(away) * AWAY;
            let to = world.nav_person.near_road(to);
            let further = to.distance(from) > self.position.distance(from) + 150.0;
            let held = std::mem::take(&mut self.held);
            let goes = further && self.walk_to(world, to);
            if goes {
                self.running = true;
                self.busy_anim = None;
                self.nerves.resort = RUNS;
            } else {
                self.held = held;
            }
            goes
        })
    }
}

impl App {
    /// Heat and fright, a few times a second.
    pub(super) fn frighten(&mut self, dt: f32) {
        const EVERY: f32 = 0.4;
        for p in &mut self.persons {
            if p.nerves.resort > 0.0 {
                p.nerves.resort -= dt;
                if p.nerves.resort <= 0.0 || !p.is_moving() {
                    p.nerves.resort = 0.0;
                    p.running &= p.danger.is_some();
                }
            }
        }
        self.fear += dt;
        if self.fear < EVERY {
            return;
        }
        let step = std::mem::take(&mut self.fear);
        let Some(world) = self.world.clone() else {
            return;
        };
        let armed: Vec<(V2, f32)> = self
            .persons
            .iter()
            .filter(|p| p.role == 3 && p.danger.is_some() && p.on_foot() && !p.is_down())
            .filter(|p| !p.hidden && p.arrested_by.is_none() && p.house.is_none())
            .map(|p| (p.position, p.nerves.scares.unwrap_or(FLEE_RANGE)))
            .collect();
        let hot = self.fires.any_burning();
        let (mut screams, mut along) = (Vec::new(), Vec::new());
        for p in &mut self.persons {
            let here = p.on_foot() && !p.hidden && !p.is_down() && !p.in_water && !p.flies();
            if !here || p.house.is_some() || p.nerves.ignores {
                continue;
            }
            let mut from = None;
            if hot {
                let stands = p.stands(&self.fires);
                if let Some((heat, at)) = self.fires.heat_at(p.center()) {
                    let too_much = heat - stands;
                    if heat > stands * 0.25 {
                        from = Some(at.truncate());
                    }
                    if too_much > 0.0 && p.health.hurt((too_much * BURNS).min(80.0) * step) {
                        p.stop();
                        p.ambient = false;
                        p.busy_anim = None;
                        p.actions.clear();
                        screams.push((p.id, "Collapse"));
                        continue;
                    }
                }
            }
            if p.role == 1 && from.is_none() {
                let near = armed.iter().find(|a| a.0.distance(p.position) < a.1);
                from = near.map(|a| a.0);
            }
            let Some(from) = from else { continue };
            if !p.may_run() || self.state.followers.contains_key(&p.id) {
                continue;
            }
            // the map may say where to
            if let Some(n) = self.state.escape.get(&p.id) {
                along.push((p.id, *n));
                screams.push((p.id, "Flee"));
            } else if p.run_from(&world, from) {
                screams.push((p.id, "Flee"));
            }
        }
        for (id, path) in along {
            self.follow_path(id, path, Some(2.0));
        }
        for (n, (id, why)) in screams.into_iter().enumerate() {
            // not all of them at the same time
            if n < 2 {
                self.scream(id, why);
            }
        }
    }

    /// Water from a cannon drives whoever stands there away.
    pub(super) fn drench(&mut self, id: u32, from: V2) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let Some(p) = self.person_mut(id) else { return };
        let rough = p.role == 3 && !p.nerves.steadfast && p.nerves.resort <= 0.0;
        if p.may_run() || rough {
            p.actions.clear();
            if p.run_from(&world, from) {
                self.scream(id, "Flee");
            }
        }
    }

    /// Their voice, from `Audio/FX/voices`.
    pub(super) fn scream(&mut self, id: u32, why: &str) {
        let n = if self.random() < 0.5 { 1 } else { 2 };
        let Some(p) = self.persons.iter().find(|p| p.id == id && p.role != 5) else {
            return;
        };
        let young = ["boy", "girl", "child"];
        let who = p.asset.prototype.to_lowercase();
        let voice = match p.asset.gender {
            _ if young.iter().any(|y| who.contains(y)) => "child/0".to_string(),
            1 => "woman/0".to_string(),
            _ => format!("man/{}", p.asset.voice.clamp(0, 2)),
        };
        let at = p.center();
        self.sound_at(&format!("mod:Audio/FX/voices/{voice}/{why}0{n}.wav"), at);
    }
}

impl Person {
    /// Whether they can and will run away now.
    fn may_run(&self) -> bool {
        self.role == 1
            && !self.selectable
            && !self.nerves.steadfast
            && self.nerves.resort <= 0.0
            && self.actions.is_idle()
            && self.arrested_by.is_none()
            && self.trapped_in.is_none()
            && !self.is_pinned()
            && self.carried_by.is_none()
            && self.jump.is_none()
            && self.ledge.is_none()
    }
}
