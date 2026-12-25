//! Free play: the vehicles at the base, buying and selling them, the choice
//! of map and difficulty, and the end of a challenge. (Part of `App`.)

use super::*;
use crate::events::{Difficulty, Mode};
use oe_formats::{emitter::xml_tags, modinfo::decode_text};

/// Prototype and number of what `Specs/freeplaybase.xml` has at the base.
fn base_list(text: &str) -> Vec<(String, u32)> {
    let plain = |p: &str| p.trim_start_matches("mod:").to_lowercase();
    xml_tags(text)
        .iter()
        .filter(|t| t.name.eq_ignore_ascii_case("vehicle"))
        .filter_map(|t| {
            let n = t.get("count")?.trim().parse().ok()?;
            Some((plain(t.get("prototype")?), n))
        })
        .collect()
}

/// How a challenge ended.
pub struct Finish {
    pub score: i64,
    pub solved: usize,
    pub minutes: u32,
}

impl App {
    pub(super) fn mode(&self) -> Mode {
        Mode {
            challenge: self.challenge,
            deluxe: self.map_path.to_lowercase().contains("dfreeplay"),
        }
    }

    /// What the base has at the start of the game.
    pub(super) fn fill_base(&mut self, vfs: &Vfs) {
        let read = |p: &str| vfs.read(p).map(|d| decode_text(&d)).ok();
        let own = match self.mode().deluxe {
            true => read("Specs/freeplaybase_d.xml"),
            false => None,
        };
        let text = own.or_else(|| read("Specs/freeplaybase.xml"));
        let list = base_list(&text.unwrap_or_default());
        self.fleet = self
            .catalog
            .iter()
            .map(|u| {
                let path = u.prototype.trim_start_matches("mod:").to_lowercase();
                let listed = list.iter().find(|l| l.0 == path).map(|l| l.1);
                (u.key.clone(), listed.or(u.count).unwrap_or(0))
            })
            .collect();
        // some mods begin with more than they have spaces; those are there
        // then, or the player could never buy anything
        let all: u32 = self.fleet.values().sum();
        let parking = &mut self.street.params.parking;
        *parking = all.max(*parking);
        self.finish = None;
        self.last_clock = 0.0;
    }

    /// Does the player have to buy vehicles, instead of paying for each time
    /// one comes?
    pub(super) fn has_base(&self) -> bool {
        self.freeplay && !self.in_mission() && self.round.is_none()
    }

    pub(super) fn owned(&self, unit: &UnitEntry) -> u32 {
        self.fleet.get(&unit.key).copied().unwrap_or(0)
    }

    /// Of those, how many are waiting at the base?
    pub(super) fn at_base(&self, unit: &UnitEntry) -> u32 {
        let away = self.vehicles.iter();
        let away = away.filter(|v| v.from_base.as_ref() == Some(&unit.key));
        self.owned(unit).saturating_sub(away.count() as u32)
    }

    pub(super) fn buying_price(&self, unit: &UnitEntry) -> i64 {
        let p = unit.price.unwrap_or(0) as f32 * self.street.params.buy_factor;
        p.round() as i64
    }

    pub(super) fn selling_price(&self, unit: &UnitEntry) -> i64 {
        (self.buying_price(unit) as f32 * self.street.params.sell_factor).round() as i64
    }

    /// Parking spaces left.
    pub(super) fn free_spaces(&self) -> u32 {
        let all: u32 = self.fleet.values().sum();
        self.street.params.parking.saturating_sub(all)
    }

    /// Why this unit can't be bought now.
    pub(super) fn no_buying(&self, unit: &UnitEntry) -> Option<String> {
        if self.free_spaces() == 0 {
            return Some("The base is full: sell something first".into());
        }
        let price = self.buying_price(unit);
        (price > self.hud.money).then(|| "Not enough money".into())
    }

    pub(super) fn buy(&mut self, unit: &UnitEntry) {
        if let Some(why) = self.no_buying(unit) {
            self.toast(why);
            return;
        }
        self.hud.money -= self.buying_price(unit);
        *self.fleet.entry(unit.key.clone()).or_insert(0) += 1;
    }

    pub(super) fn sell(&mut self, unit: &UnitEntry) {
        if self.at_base(unit) > 0 {
            self.earn(self.selling_price(unit));
            *self.fleet.entry(unit.key.clone()).or_insert(1) -= 1;
        }
    }

    pub(super) fn earn(&mut self, money: i64) {
        // the start of a mod's game may already lie above the most
        let most = self.street.params.max_budget.max(self.hud.money);
        self.hud.money = (self.hud.money + money).min(most);
    }

    /// The town pays once a day; a challenge brings points as long as things
    /// go well, and ends when they don't.
    pub(super) fn accounts(&mut self, dt: f32) {
        if self.in_mission() {
            return;
        }
        let before = std::mem::replace(&mut self.last_clock, self.state.clock);
        if self.state.clock < before - 3600.0 {
            let money = self.street.params.earnings;
            if money > 0 {
                self.earn(money);
                let line = self.text("ID_FREEPLAY_EARNING");
                self.toast(line.replace("%d", &money.to_string()));
            }
        }
        if !self.challenge || self.finish.is_some() {
            return;
        }
        let p = &self.street.params;
        let limit = p.limit(self.difficulty) + p.growth * self.sim_time;
        let pressure = self.pressure();
        let well = (1.0 - pressure / limit.max(1.0)).max(0.0);
        self.points += p.score_per_minute * well * dt / 60.0;
        let whole = self.points.floor();
        self.points -= whole;
        self.street.score += whole as i64;
        if pressure > limit + self.street.params.abort {
            self.finish = Some(Finish {
                score: self.street.score,
                solved: self.street.solved,
                minutes: (self.sim_time / 60.0) as u32,
            });
            self.paused = true;
        }
    }

    /// The challenge is over.
    pub(super) fn finish_window(&mut self, ui: &egui::Ui) {
        let Some(f) = &self.finish else { return };
        let ctx = ui.ctx().clone();
        let mut menu = false;
        egui::Area::new(ui.scope_id().with("finish"))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Foreground)
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(24.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new("The challenge is over").size(26.0).strong());
                        ui.label("Too much was going on at the same time.");
                        ui.add_space(12.0);
                        ui.label(RichText::new(format!("{} points", f.score)).size(20.0));
                        ui.label(format!("{} events solved", f.solved));
                        ui.label(format!("{} minutes", f.minutes));
                        ui.add_space(12.0);
                        menu = ui.button("To the menu").clicked();
                    });
            });
        if menu {
            self.finish = None;
            self.paused = false;
            self.world = None;
            self.screen = Screen::Menu;
        }
    }

    pub(super) fn freeplay_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let there = |p: &str| self.vfs.as_ref().is_some_and(|v| v.exists(p));
        let maps: Vec<(&str, &str)> = [
            ("Maps/freeplay.e4m", "Free Play"),
            ("Maps/dfreeplay.e4m", "Free Play Deluxe"),
        ]
        .into_iter()
        .filter(|m| there(m.0))
        .collect();
        let (mut challenge, mut level) = (self.challenge, self.difficulty);
        let (back, choice) = Self::page(ui, "Free Play", |ui| {
            let head = |ui: &mut egui::Ui, t: &str| {
                ui.label(RichText::new(t).small().strong().color(Color32::GRAY));
            };
            head(ui, "HOW");
            ui.radio_value(&mut challenge, false, "Endless: play as long as you like");
            ui.radio_value(
                &mut challenge,
                true,
                "Challenge: it gets busier, keep the town safe for as long as you can",
            );
            ui.add_space(12.0);
            head(ui, "HOW MUCH HAPPENS");
            ui.horizontal(|ui| {
                for (d, name) in Difficulty::ALL {
                    ui.radio_value(&mut level, d, name);
                }
            });
            ui.add_space(16.0);
            let mut choice = None;
            for (path, name) in &maps {
                if Self::big_button(ui, name, true).clicked() {
                    choice = Some((*path, *name));
                }
                ui.add_space(8.0);
            }
            choice
        });
        self.challenge = challenge;
        self.difficulty = level;
        if back {
            self.screen = Screen::Menu;
        }
        if let Some((path, name)) = choice {
            self.start_loading(&ctx, path, name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_base() {
        let list = base_list(
            r#"<freeplaybase><vehicle prototype="mod:Prototypes/A/rtw.e4p" count="3" />
            <!-- <vehicle prototype="mod:x" count="1"/> --><vehicle prototype="mod:B/nef.e4p" count="0"/>
            </freeplaybase>"#,
        );
        assert_eq!(
            list,
            [
                ("prototypes/a/rtw.e4p".to_string(), 3),
                ("b/nef.e4p".to_string(), 0)
            ]
        );
    }
}
