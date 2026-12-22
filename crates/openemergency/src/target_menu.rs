//! The menu at the mouse: hold the right button on a vehicle, a person or a
//! house and every order that is possible there appears as an icon, e.g. the
//! equipment to take out of a fire engine. A short right-click still gives
//! the most obvious order at once. (Part of `App`.)

use super::*;

/// Seconds to hold the right button.
const HOLD: f64 = 0.28;
const ICON: f32 = 46.0;
const PER_ROW: usize = 5;

pub struct TargetMenu {
    target: i64,
    /// Where on the ground was clicked.
    ground: Vec3,
    at: Pos2,
    /// Command and icon.
    items: Vec<(String, Option<String>)>,
}

impl App {
    /// Orders the selection can carry out on `target`, best first.
    pub(super) fn commands_for(
        &mut self,
        target: i64,
        ground: Vec3,
    ) -> Vec<(String, Option<String>)> {
        let mut out: Vec<(String, Option<String>)> = Vec::new();
        for id in self.selected_ids() {
            let names = match &self.commands {
                Some(c) => script_host::by_priority(c, &self.unit_commands(id)),
                None => return out,
            };
            let caller = id as i64;
            let found = self
                .with_scripts(ground, |c, w| {
                    let mut found = Vec::new();
                    for name in &names {
                        let Some(d) = c.get(name) else { continue };
                        if d.self_execute(w.consts) && target != caller {
                            continue;
                        }
                        let icon = d.icon.clone();
                        if d.engine_allows(caller, w)
                            && d.engine_target(target, w)
                            && c.check_possible(name, caller, w)
                            && c.check_target(name, caller, target, 0, w)
                        {
                            found.push((name.clone(), icon));
                        }
                    }
                    found
                })
                .unwrap_or_default();
            for f in found {
                if !out.iter().any(|o| o.0.eq_ignore_ascii_case(&f.0)) {
                    out.push(f);
                }
            }
        }
        out
    }

    pub(super) fn open_target_menu(&mut self, target: i64, ground: Vec3, at: Pos2) -> bool {
        let items = self.commands_for(target, ground);
        let any = !items.is_empty();
        self.target_menu = any.then_some(TargetMenu {
            target,
            ground,
            at,
            items,
        });
        any
    }

    /// Watch the right button; true while this click belongs to the menu.
    pub(super) fn hold_for_menu(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        aspect: f32,
        world: &WorldAsset,
        over_hud: bool,
    ) -> bool {
        let (down, pressed, now, pos) = ui.input(|i| {
            (
                i.pointer.secondary_down(),
                i.pointer.secondary_pressed(),
                i.time,
                i.pointer.interact_pos(),
            )
        });
        if pressed {
            self.target_menu = None;
            self.menu_opened = false;
            let free = !over_hud && self.placing.is_none() && self.targeting.is_none();
            self.menu_press = pos.filter(|_| free).map(|p| (p, now));
        }
        if let (true, Some((start, since)), Some(p)) = (down, self.menu_press, pos) {
            if p.distance(start) > 6.0 {
                // turning the camera
                self.menu_press = None;
            } else if now - since >= HOLD {
                self.menu_press = None;
                let (origin, dir) = self.pointer_ray(start, rect, aspect);
                let ground = units::pick_ground(&world.map, origin, dir)
                    .map_or(Vec3::ZERO, |g| Vec3::new(g.x, g.y, 0.0));
                let target = self
                    .pick_actor(origin, dir)
                    .map_or(FLOOR_ID, |id| id as i64);
                self.menu_opened = self.open_target_menu(target, ground, start);
            }
        }
        // letting go of the button after the menu opened is not an order
        self.menu_opened && (down || ui.input(|i| i.pointer.secondary_released()))
    }

    pub(super) fn draw_target_menu(&mut self, ui: &egui::Ui, rect: Rect) {
        let Some(menu) = self.target_menu.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let icons: Vec<Option<egui::TextureHandle>> = menu
            .items
            .iter()
            .map(|(_, icon)| icon.as_ref().and_then(|i| self.command_icon(&ctx, i)))
            .collect();
        let columns = menu.items.len().min(PER_ROW);
        let rows = menu.items.len().div_ceil(PER_ROW);
        let size = Vec2::new(
            columns as f32 * (ICON + 6.0) + 22.0,
            rows as f32 * (ICON + 6.0) + 46.0,
        );
        // next to the mouse, but on the screen
        let mut corner = menu.at + Vec2::new(12.0, -size.y * 0.5);
        corner.x = corner.x.min(rect.right() - size.x - 8.0).max(rect.left());
        corner.y = corner.y.min(rect.bottom() - size.y - 8.0).max(rect.top());
        let mut chosen = None;
        let area = egui::Area::new(egui::Id::unique("target_menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(corner)
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0, ACCENT))
                    .corner_radius(8.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                        let mut label = None;
                        for row in 0..rows {
                            ui.horizontal(|ui| {
                                let first = row * PER_ROW;
                                let last = (first + PER_ROW).min(menu.items.len());
                                for (k, icon) in icons.iter().enumerate().take(last).skip(first) {
                                    let (r, resp) = ui.allocate_exact_size(
                                        Vec2::splat(ICON),
                                        egui::Sense::click(),
                                    );
                                    let name = &menu.items[k].0;
                                    let fill = if resp.hovered() {
                                        label = Some(name.clone());
                                        ACCENT.gamma_multiply(0.45)
                                    } else {
                                        Color32::from_rgb(34, 40, 54)
                                    };
                                    ui.painter().rect_filled(r, 6.0, fill);
                                    match icon {
                                        Some(t) => {
                                            let used = self
                                                .icon_content
                                                .get(&t.id())
                                                .copied()
                                                .map_or(Vec2::splat(1.0), |px| {
                                                    px / t.resolution_vec2()
                                                });
                                            ui.painter().image(
                                                t.id(),
                                                r.shrink(3.0),
                                                Rect::from_min_size(Pos2::ZERO, used),
                                                Color32::WHITE,
                                            );
                                        }
                                        None => {
                                            ui.painter().text(
                                                r.center(),
                                                Align2::CENTER_CENTER,
                                                name.chars().take(7).collect::<String>(),
                                                FontId::proportional(10.0),
                                                Color32::WHITE,
                                            );
                                        }
                                    }
                                    if resp.clicked() || resp.secondary_clicked() {
                                        chosen = Some(name.clone());
                                    }
                                }
                            });
                        }
                        let text = label.map_or("Choose an order".to_string(), |l| readable(&l));
                        ui.label(
                            RichText::new(text)
                                .size(13.0)
                                .color(Color32::from_gray(225)),
                        );
                    });
            })
            .response;
        if let Some(name) = chosen {
            if self.run_command(&name, Some(menu.target), menu.ground) {
                self.radio_call(&name);
            }
            return;
        }
        let outside = ui.input(|i| {
            i.pointer.primary_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !area.rect.contains(p))
        });
        if !outside {
            self.target_menu = Some(menu);
        }
    }
}

/// `GetExtinguisher` → "Get extinguisher"; mods' prefixes are dropped.
fn readable(name: &str) -> String {
    let short = ["PCmd", "VCmd", "Pcmd", "Vcmd"]
        .iter()
        .find_map(|p| name.strip_prefix(p))
        .filter(|s| !s.is_empty())
        .unwrap_or(name);
    let mut out = String::new();
    let mut lower_before = false;
    for c in short.chars() {
        let c = if c == '_' { ' ' } else { c };
        if c.is_uppercase() && lower_before {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
        lower_before = c.is_lowercase();
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_are_readable() {
        assert_eq!(super::readable("GetExtinguisher"), "Get extinguisher");
        assert_eq!(super::readable("VcmdSiren_On"), "Siren On");
        assert_eq!(super::readable("loadup"), "loadup");
    }
}
