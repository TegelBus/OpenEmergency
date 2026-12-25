//! Who plays, and the orders they give. (Part of `App`.)
//!
//! What `App` calls the selection and the camera belongs to whoever sits at
//! this PC. Others who play along have a `Seat`; `as_player` puts one of them
//! in front of the game for a moment.

use super::*;

/// An order for units, no matter where it comes from.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Order {
    pub player: u8,
    pub units: Vec<u32>,
    /// The command; none for "whatever fits best" (a right-click).
    pub command: Option<String>,
    /// What it is about; none for the unit itself.
    pub target: Option<i64>,
    /// The door of the target that was clicked, 0 for none.
    pub door: i64,
    pub at: Vec3,
}

/// What a player asks the base or a vehicle's panel for.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum CallFor {
    Buy(String),
    Sell(String),
    Send {
        unit: String,
        crew: Option<Vec<String>>,
        to: Vec3,
    },
    Home(u32),
    Unload(u32),
    StepOut(u32),
    BlueLights(u32),
    Stop(u32),
}

/// A request from a player apart from unit commands.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Call {
    pub player: u8,
    pub what: CallFor,
}

/// Somebody who plays along, but not at this PC.
pub struct Seat {
    pub player: u8,
    selected: Option<u32>,
    group: Vec<u32>,
    groups: [Vec<u32>; 6],
    persons: Vec<u32>,
    crews: HashMap<String, Vec<String>>,
    placing: Option<usize>,
    camera: RtsCamera,
    marker: Option<(Vec3, f32)>,
    help: Option<(String, f32)>,
    /// What the game has to say to them.
    pub notes: Vec<String>,
    /// Supervisor lines `(id, text)` waiting for this player.
    pub comments: Vec<(String, String)>,
    /// Help text windows opened for this player.
    pub help_notes: Vec<String>,
}

impl App {
    /// The seat of `player`; new when they were not there yet.
    fn seat(&mut self, player: u8) -> usize {
        if let Some(i) = self.seats.iter().position(|s| s.player == player) {
            return i;
        }
        self.state.together = true;
        self.seats.push(Seat {
            player,
            selected: None,
            group: Vec::new(),
            groups: Default::default(),
            persons: Vec::new(),
            crews: HashMap::new(),
            placing: None,
            camera: self.camera,
            marker: None,
            help: None,
            notes: Vec::new(),
            comments: Vec::new(),
            help_notes: Vec::new(),
        });
        self.seats.len() - 1
    }

    fn change_seats(&mut self, i: usize) {
        let s = &mut self.seats[i];
        std::mem::swap(&mut self.player, &mut s.player);
        std::mem::swap(&mut self.selected, &mut s.selected);
        std::mem::swap(&mut self.group, &mut s.group);
        std::mem::swap(&mut self.groups, &mut s.groups);
        std::mem::swap(&mut self.selected_persons, &mut s.persons);
        std::mem::swap(&mut self.crews, &mut s.crews);
        std::mem::swap(&mut self.placing, &mut s.placing);
        std::mem::swap(&mut self.camera, &mut s.camera);
        std::mem::swap(&mut self.order_marker, &mut s.marker);
        std::mem::swap(&mut self.help_text, &mut s.help);
    }

    /// Do something with the selection and the camera of `player`.
    pub(super) fn as_player<R>(&mut self, player: u8, f: impl FnOnce(&mut App) -> R) -> R {
        if player == self.player {
            return f(self);
        }
        let i = self.seat(player);
        let before_borrowed = std::mem::replace(&mut self.borrowed_seat, true);
        let before_comments = std::mem::take(&mut self.seat_comments);
        let before_help = self.seats[i].help.as_ref().map(|h| h.0.clone());
        let toast = self.toast.take();
        self.change_seats(i);
        let r = f(self);
        self.change_seats(i);
        self.borrowed_seat = before_borrowed;
        let comments = std::mem::replace(&mut self.seat_comments, before_comments);
        let note = std::mem::replace(&mut self.toast, toast);
        let s = &mut self.seats[i];
        s.notes.extend(note.map(|n| n.0));
        for (id, text) in comments {
            if self.screenshot.is_some() {
                s.notes.push(text.clone());
            }
            s.comments.push((id, text));
        }
        if s.help.as_ref().map(|h| &h.0) != before_help.as_ref() {
            let text = s.help.as_ref().map_or(String::new(), |h| h.0.clone());
            if self.screenshot.is_some() && !text.is_empty() {
                s.notes.push(text.clone());
            }
            s.help_notes.push(text);
        }
        r
    }

    /// Nobody has this unit selected any more.
    pub(super) fn deselect(&mut self, id: u32) {
        self.selected_persons.retain(|p| *p != id);
        self.group.retain(|v| *v != id);
        for g in &mut self.groups {
            g.retain(|u| *u != id);
        }
        self.selected = self.selected.filter(|v| *v != id);
        for s in &mut self.seats {
            s.persons.retain(|p| *p != id);
            s.group.retain(|v| *v != id);
            for g in &mut s.groups {
                g.retain(|u| *u != id);
            }
            s.selected = s.selected.filter(|v| *v != id);
        }
    }

    /// Whoever had `old` selected has `new` now.
    pub(super) fn select_instead(&mut self, old: u32, new: u32) {
        let mine = std::iter::once(&mut self.selected);
        for s in mine.chain(self.seats.iter_mut().map(|s| &mut s.selected)) {
            if *s == Some(old) {
                *s = Some(new);
            }
        }
    }

    /// Vehicles that are gone are not selected any more.
    pub(super) fn forget_gone_vehicles(&mut self) {
        let there = |id: &u32| self.vehicles.iter().any(|v| v.id == *id);
        self.selected = self.selected.filter(there);
    }

    /// The others have only selected what is still there.
    pub(super) fn tidy_seats(&mut self) {
        for s in &mut self.seats {
            let vehicle = |id: &u32| self.vehicles.iter().any(|v| v.id == *id);
            let person = |id: &u32| self.persons.iter().any(|p| p.id == *id);
            s.selected = s.selected.filter(vehicle);
            s.group.retain(vehicle);
            s.persons.retain(person);
            for g in &mut s.groups {
                g.retain(|id| vehicle(id) || person(id));
            }
        }
    }

    /// Selected by somebody: what scripts know that run by themselves.
    /// A script for an order sees the selection of who gave it.
    pub(super) fn selected_by_all(&self) -> Vec<i64> {
        let mut all: Vec<i64> = self.selected_persons.iter().map(|&i| i as i64).collect();
        all.extend(self.selected.map(i64::from));
        if !self.ordering {
            for s in &self.seats {
                all.extend(s.persons.iter().chain(&s.selected).map(|&i| i as i64));
            }
        }
        all
    }

    /// A script selects a unit (for whoever it belongs to), or lets go of it.
    pub(super) fn script_selects(&mut self, id: u32, on: bool) {
        if !on {
            self.deselect(id);
            return;
        }
        // with nobody else there it is always for who sits here
        let player = match self.seats.is_empty() {
            true => self.player,
            false => self.owner_of(id),
        };
        self.as_player(player, |a| a.select_also(id, true));
    }

    pub(super) fn owner_of(&self, id: u32) -> u8 {
        self.state.owners.get(&id).copied().unwrap_or(0)
    }

    /// Where players look, and how far they see.
    pub(super) fn eyes(&self) -> Vec<(V2, f32)> {
        let all = std::iter::once(&self.camera).chain(self.seats.iter().map(|s| &s.camera));
        all.map(|c| (c.target.truncate(), c.distance)).collect()
    }

    /// Where one of the players looks.
    pub(super) fn an_eye(&mut self) -> V2 {
        let all = self.eyes();
        match all.len() {
            1 => all[0].0,
            n => all[(self.random() * n as f32) as usize % n].0,
        }
    }

    /// An order for what is selected now.
    fn order(&self, command: Option<&str>, target: Option<i64>, at: Vec3) -> Order {
        Order {
            player: self.player,
            units: self.selected_ids(),
            command: command.map(str::to_string),
            target,
            door: target.map_or(0, |t| self.clicked_door(t)),
            at,
        }
    }

    /// Carry out `command` for every selected unit that has it.
    pub(super) fn run_command(&mut self, command: &str, target: Option<i64>, at: Vec3) -> bool {
        let order = self.order(Some(command), target, at);
        self.carry_out(&order)
    }

    /// Right-click: each selected unit does the best command for the target.
    pub(super) fn default_command(&mut self, target: i64, at: Vec3) -> bool {
        let order = self.order(None, Some(target), at);
        self.carry_out(&order)
    }

    /// The one way in which units get orders. False when nobody could.
    pub(super) fn carry_out(&mut self, o: &Order) -> bool {
        self.as_player(o.player, |a| {
            let before = std::mem::replace(&mut a.ordering, true);
            let mut done = false;
            for &id in &o.units {
                // whoever gives the orders has the unit; the host's need no note
                if o.player != 0 {
                    a.state.owners.insert(id, o.player);
                }
                done |= match &o.command {
                    Some(c) => a.obey(id, c, o.target.unwrap_or(id as i64), o.door, o.at),
                    None => a.do_what_fits(id, o.target.unwrap_or(FLOOR_ID), o.door, o.at),
                };
            }
            a.ordering = before;
            done
        })
    }

    /// One unit gets a command. False when it cannot.
    fn obey(&mut self, id: u32, command: &str, target: i64, door: i64, at: Vec3) -> bool {
        let all = self.unit_commands(id);
        if !all.iter().any(|c| c.eq_ignore_ascii_case(command)) {
            return false;
        }
        let caller = id as i64;
        let ok = self
            .with_scripts(at, |c, w| {
                let engine = c
                    .get(command)
                    .is_some_and(|d| d.engine_allows(caller, w) && d.engine_target(target, w));
                if !engine || !c.check_possible(command, caller, w) {
                    return false;
                }
                c.check_target(command, caller, target, door, w)
            })
            .unwrap_or(false)
            && self.may_command(command, caller, target, at);
        if ok {
            self.with_scripts(at, |c, w| c.push_actions(command, caller, target, door, w));
            self.after_command(command, caller, target, at);
            return true;
        }
        self.hose_first(id, target, at).unwrap_or(false)
    }

    /// One unit does the best command for the target.
    fn do_what_fits(&mut self, id: u32, target: i64, door: i64, at: Vec3) -> bool {
        let names = match &self.commands {
            Some(c) => script_host::by_priority(c, &self.unit_commands(id)),
            None => return false,
        };
        if names.is_empty() {
            return false;
        }
        let caller = id as i64;
        // who can put out the fire does that; the door is for going in
        let burns = self.fires.is_burning(target) && door == 0;
        if burns {
            // nobody walks into a burning house with a loose hose
            if let Some(ok) = self.hose_first(id, target, at) {
                return ok;
            }
        }
        let found = self
            .with_scripts(at, |c, w| {
                let mut fits = c.fitting(&names, caller, target, door, w);
                // less than nothing: only when it is asked for
                fits.retain(|f| f.0 >= 0);
                if burns {
                    fits.sort_by_key(|f| !c.get(&f.1).is_some_and(|d| d.for_fires(w.consts)));
                }
                let (rank, first) = fits.first()?;
                // with the shears in hand a wreck is for cutting open,
                // not for the extinguisher it has on board
                let held = w.equipment_of(caller);
                let work = match held != 0 && c.get(first)?.takes_gear(w.consts) {
                    true => fits
                        .iter()
                        .find(|f| f.0 == *rank && c.get(&f.1).is_some_and(|d| d.works_with(held))),
                    false => None,
                };
                Some(work.map_or(first, |f| &f.1).clone())
            })
            .flatten();
        let Some(name) = found else { return false };
        if !self.may_command(&name, caller, target, at) {
            return false;
        }
        self.with_scripts(at, |c, w| c.push_actions(&name, caller, target, door, w));
        self.after_command(&name, caller, target, at);
        true
    }

    pub(super) fn find_unit(&self, key: &str) -> Option<usize> {
        self.catalog
            .iter()
            .position(|u| u.key.eq_ignore_ascii_case(key) || u.name.eq_ignore_ascii_case(key))
    }

    /// Ask the base or a vehicle's panel for `what`, as the local player.
    pub(super) fn call(&mut self, what: CallFor) -> bool {
        let c = Call {
            player: self.player,
            what,
        };
        self.answer_call(&c)
    }

    /// The one way in which base and vehicle-panel actions happen.
    pub(super) fn answer_call(&mut self, c: &Call) -> bool {
        self.as_player(c.player, |a| match &c.what {
            CallFor::Buy(key) => {
                let Some(i) = a.find_unit(key) else {
                    return false;
                };
                let unit = a.catalog[i].clone();
                let before = a.owned(&unit);
                a.buy(&unit);
                a.owned(&unit) > before
            }
            CallFor::Sell(key) => {
                let Some(i) = a.find_unit(key) else {
                    return false;
                };
                let unit = a.catalog[i].clone();
                let before = a.owned(&unit);
                a.sell(&unit);
                a.owned(&unit) < before
            }
            CallFor::Send { unit, crew, to } => {
                let Some(i) = a.find_unit(unit) else {
                    return false;
                };
                if !a.may_send(*to) {
                    return false;
                }
                let entry = a.catalog[i].clone();
                if a.has_base() && a.at_base(&entry) == 0 {
                    a.toast(format!("No {} at the base: buy one first", entry.name));
                    return false;
                }
                let before = a.vehicles.len();
                a.order_unit_with(i, *to, crew.clone());
                a.vehicles.len() > before
            }
            CallFor::Home(id) => a.send_vehicle_home(*id),
            CallFor::Unload(id) => {
                if !a.vehicles.iter().any(|v| v.id == *id && v.selectable) {
                    return false;
                }
                if c.player != 0 {
                    a.state.owners.insert(*id, c.player);
                }
                a.unload(*id);
                true
            }
            CallFor::StepOut(pid) => {
                let Some(p) = a
                    .persons
                    .iter_mut()
                    .find(|p| p.id == *pid && p.in_vehicle.is_some())
                else {
                    return false;
                };
                p.actions
                    .push(crate::actions::Push::NewList, Action::LeaveCar);
                if c.player != 0 {
                    a.state.owners.insert(*pid, c.player);
                }
                true
            }
            CallFor::BlueLights(id) => {
                let Some(v) = a.vehicles.iter_mut().find(|v| v.id == *id && v.selectable) else {
                    return false;
                };
                v.blue_lights = !v.blue_lights;
                true
            }
            CallFor::Stop(id) => {
                let Some(v) = a.vehicles.iter_mut().find(|v| v.id == *id && v.selectable) else {
                    return false;
                };
                v.stop();
                true
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_and_calls_roundtrip_as_json() {
        let o = Order {
            player: 2,
            units: vec![10, 11],
            command: Some("Extinguish".into()),
            target: Some(42),
            door: 0,
            at: Vec3::new(100.0, -200.0, 0.0),
        };
        let s = serde_json::to_string(&o).unwrap();
        assert_eq!(serde_json::from_str::<Order>(&s).unwrap(), o);

        let c = Call {
            player: 1,
            what: CallFor::Send {
                unit: "RTW".into(),
                crew: Some(vec!["DOCTOR".into(), "PARAMEDICS".into()]),
                to: Vec3::new(500.0, 600.0, 0.0),
            },
        };
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Call>(&s).unwrap(), c);
    }
}
