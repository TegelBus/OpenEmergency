//! The panel that opens when a unit is chosen from the menu: who comes
//! along, and how many of them drive off. (Part of `App`.)

use super::*;

/// At most so many of the same at once.
const MOST: usize = 5;

/// Everybody `unit` brings along unless told otherwise.
fn usual_crew(unit: &UnitEntry) -> Vec<String> {
    let all = unit.personnel.iter();
    all.flat_map(|(id, n)| std::iter::repeat_n(id.to_uppercase(), *n as usize))
        .collect()
}

pub(super) fn seats(unit: &UnitEntry) -> usize {
    let space = unit.space.map_or(0, |s| s.max(0) as usize);
    space.max(usual_crew(unit).len())
}

/// The part of a picture that is used, `height` high.
fn trimmed(
    t: &egui::TextureHandle,
    parts: &HashMap<egui::TextureId, Vec2>,
    height: f32,
) -> egui::Image<'static> {
    let used = parts.get(&t.id()).copied().unwrap_or(t.resolution_vec2());
    let part = (used / t.resolution_vec2()).to_pos2();
    let size = Vec2::new(height * used.x / used.y.max(1.0), height);
    egui::Image::new((t.id(), size))
        .uv(Rect::from_min_max(Pos2::ZERO, part))
        .fit_to_exact_size(size)
}

const FREE_SPACES: &str = "ID_STATIC_REMAINING_PARKING_SPACE";

impl App {
    /// Who comes along with this unit of the menu.
    pub(super) fn crew_of(&self, unit: &UnitEntry) -> Vec<String> {
        let chosen = self.crews.get(&unit.key).cloned();
        chosen.unwrap_or_else(|| usual_crew(unit))
    }

    /// Somebody else in a free seat; says whether there was one.
    pub(super) fn take_along(&mut self, unit: &UnitEntry, who: &str) -> bool {
        let mut crew = self.crew_of(unit);
        let known = unit.personnel.iter();
        let mut known = known.map(|p| p.0.to_uppercase());
        if crew.len() >= seats(unit) || !known.any(|p| p == who.to_uppercase()) {
            return false;
        }
        crew.push(who.to_uppercase());
        self.crews.insert(unit.key.clone(), crew);
        true
    }

    /// A line of the game's own, or ours when it has none.
    fn label(&self, id: &str, ours: &str) -> String {
        match self.texts.get(id) {
            Some(t) if !t.trim().is_empty() => t.trim_end_matches(':').to_string(),
            _ => ours.to_string(),
        }
    }

    pub(super) fn crew_panel(&mut self, ui: &egui::Ui, rect: Rect) {
        let Some(unit) = self.placing.and_then(|i| self.catalog.get(i)).cloned() else {
            return;
        };
        let crew = self.crew_of(&unit);
        let base = self.has_base();
        let price = match base {
            true => self.buying_price(&unit),
            false => unit.price.unwrap_or(0) as i64,
        };
        let sold = self.selling_price(&unit);
        let (at_base, owned, spaces) = (self.at_base(&unit), self.owned(&unit), self.free_spaces());
        let can_buy = self.no_buying(&unit).is_none();
        let room = self
            .no_buying(&unit)
            .unwrap_or_else(|| format!("{} {spaces}", self.label(FREE_SPACES, "Free spaces:")));
        let (mut buy, mut sell) = (false, false);
        let icon = self
            .unit_icons
            .get(&format!("{}/{}", unit.department, unit.key))
            .cloned();
        let name = |id: &str| {
            let p = self.personnel.iter();
            let mut p = p.filter(|p| p.id.eq_ignore_ascii_case(id));
            p.next().map_or(id.to_string(), |p| p.name.clone())
        };
        let (on_board, can_come) = (
            self.label("ID_STATIC_SEATS", "On board"),
            self.label("ID_STATIC_POTENTIAL_CREW", "Can come along"),
        );
        let mut send = false;
        let (mut out, mut add, mut count) = (None, None, self.send_count.clamp(1, MOST));
        let ctx = ui.ctx().clone();
        let face = |ui: &mut egui::Ui, id: &str, on: bool| {
            let title = name(id);
            let button = match self.portraits.get(id) {
                Some(t) => egui::Button::image(trimmed(t, &self.icon_content, 34.0)),
                None => egui::Button::new(RichText::new(&title).small()),
            };
            ui.add_enabled(on, button).on_hover_text(title)
        };
        let height = self.hud_height(rect);
        egui::Area::new(ui.scope_id().with("crew"))
            .anchor(egui::Align2::LEFT_BOTTOM, Vec2::new(12.0, -height - 12.0))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.set_width(300.0);
                        ui.horizontal(|ui| {
                            if let Some(t) = &icon {
                                ui.add(trimmed(t, &self.icon_content, 40.0));
                            }
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&unit.name).size(18.0).strong());
                                if base {
                                    let t = format!("At the base: {at_base} of {owned}");
                                    let c = if at_base > 0 { Color32::GRAY } else { WARN };
                                    ui.label(RichText::new(t).color(c));
                                } else if price > 0 {
                                    let all = hud_game::format_money(price * count as i64);
                                    ui.label(RichText::new(all).color(Color32::GRAY));
                                }
                            });
                        });
                        if base {
                            ui.horizontal(|ui| {
                                let money = hud_game::format_money;
                                let t = format!("Buy {}", money(price));
                                buy = ui.add_enabled(can_buy, egui::Button::new(t)).clicked();
                                let t = format!("Sell {}", money(sold));
                                sell = ui.add_enabled(at_base > 0, egui::Button::new(t)).clicked();
                            });
                            let c = if can_buy { Color32::GRAY } else { WARN };
                            ui.label(RichText::new(&room).color(c));
                        }
                        ui.add_space(6.0);
                        let free = seats(&unit).saturating_sub(crew.len());
                        ui.label(format!("{on_board} {}/{}", crew.len(), seats(&unit)));
                        ui.horizontal_wrapped(|ui| {
                            for (n, c) in crew.iter().enumerate() {
                                if face(ui, c, true).clicked() {
                                    out = Some(n);
                                }
                            }
                            for _ in 0..free {
                                let (r, _) = ui.allocate_exact_size(
                                    Vec2::new(54.0, 40.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(
                                    r.shrink(2.0),
                                    4.0,
                                    Color32::from_white_alpha(18),
                                );
                            }
                        });
                        if unit.personnel.len() > 1 || free > 0 {
                            ui.add_space(4.0);
                            ui.label(can_come);
                            ui.horizontal_wrapped(|ui| {
                                for (id, _) in &unit.personnel {
                                    let r = face(ui, &id.to_uppercase(), free > 0);
                                    if r.clicked() {
                                        add = Some(id.clone());
                                    }
                                    let what = format!("crew:{}", id.to_lowercase());
                                    self.attention(ui, r.rect, &what);
                                }
                            });
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("How many");
                            if ui.small_button("-").clicked() {
                                count = (count - 1).max(1);
                            }
                            ui.label(RichText::new(count.to_string()).strong());
                            if ui.small_button("+").clicked() {
                                count = (count + 1).min(MOST);
                            }
                            if !base {
                                ui.add_space(12.0);
                                let r = ui.button("Send to the rallying point");
                                send = r.clicked();
                                self.attention(ui, r.rect, "send");
                            }
                        });
                    });
            });
        self.send_count = count;
        if send {
            if let (Some(_), Some(to)) = (self.placing.take(), self.rally()) {
                let crew = Some(self.crew_of(&unit));
                for _ in 0..count {
                    self.call(players::CallFor::Send {
                        unit: unit.key.clone(),
                        crew: crew.clone(),
                        to,
                    });
                }
                self.send_count = 1;
            }
        }
        if buy {
            self.call(players::CallFor::Buy(unit.key.clone()));
        }
        if sell {
            self.call(players::CallFor::Sell(unit.key.clone()));
        }
        if let Some(n) = out {
            let mut crew = crew;
            crew.remove(n);
            self.crews.insert(unit.key.clone(), crew);
        } else if let Some(who) = add {
            self.take_along(&unit, &who);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_comes_along() {
        let unit = UnitEntry {
            department: String::new(),
            key: String::new(),
            name: String::new(),
            prototype: String::new(),
            levels: Vec::new(),
            price: None,
            speed: None,
            icon: None,
            id: String::new(),
            space: Some(4),
            loadspace: None,
            personnel: vec![("Policeman".into(), 2), ("Shooter".into(), 0)],
            count: None,
            hidden: false,
            flies_over: false,
        };
        assert_eq!(usual_crew(&unit), ["POLICEMAN", "POLICEMAN"]);
        assert_eq!(seats(&unit), 4);
    }
}
