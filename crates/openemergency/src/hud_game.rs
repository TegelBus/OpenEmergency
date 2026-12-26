//! The game's HUD (navigator, info bar, radar) wired to the game.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
use glam::Vec3;

use super::{hud_modern, App};
use crate::glyphs;
use crate::hud::{self, Dialog, Place, State, BASE_HEIGHT};
use crate::script_host::FLOOR_ID;

/// The three HUD layouts of the game (or a mod).
pub struct Layouts {
    pub navigator: Dialog,
    pub infobar: Dialog,
    pub radar: Dialog,
}

impl Layouts {
    pub fn load(vfs: &oe_vfs::Vfs) -> Option<Layouts> {
        Some(Layouts {
            navigator: Dialog::load(vfs, "UI/Game/Navigator/navigator.xml")?,
            infobar: Dialog::load(vfs, "UI/Game/InfoBar/infobar.xml")?,
            radar: Dialog::load(vfs, "UI/Game/radar/radar.xml")?,
        })
    }
}

/// HUD state that lives in the app.
#[derive(Default)]
pub struct HudState {
    pub textures: hud::UiTextures,
    pub layouts: Option<Layouts>,
    pub nav_closed: bool,
    pub info_closed: bool,
    pub radar_closed: bool,
    /// The vehicle menu of this department is open (instead of commands).
    pub menu: Option<String>,
    pub page: usize,
    /// The equipment somebody can take is shown instead of the commands.
    pub equipment: bool,
    /// The group button is down: 1–6 store the selection.
    pub group_store: bool,
    /// Radar filters: fires, injured, persons, vehicles.
    pub radar_hide: [bool; 4],
    /// Camera spots 1–3 on the radar.
    pub cams: [Option<(Vec3, f32, f32, f32)>; 3],
    pub money: i64,
    /// Modern look of the same layout (off: the original pictures).
    pub modern: bool,
    /// What the modern look covers now, on the screen.
    pub covers: Vec<Rect>,
    /// Where the order menu is.
    pub menu_at: Option<Rect>,
    /// Short names in Dutch.
    pub dutch: bool,
    /// The commands as they were last, and of whom: a button keeps its place
    /// when it changes from on to off.
    pub last: (Vec<u32>, Vec<(String, String)>),
    /// (test) Steps that wait for the screen, and how far the first is.
    pub presses: std::collections::VecDeque<(String, u16)>,
}

/// A button of the bar: a vehicle to order or a command.
struct Slot {
    key: String,
    picture: Option<egui::TextureHandle>,
    on: bool,
    /// Name of the command's picture.
    icon: String,
}

/// What the info bar tells about.
#[derive(Default)]
struct Chosen {
    any: bool,
    name: String,
    picture: Option<egui::TextureHandle>,
    life: Option<f32>,
    patients: usize,
    seats: Vec<(u32, Option<egui::TextureHandle>)>,
}

/// Look of the services: button, icon, colour, name in English and Dutch.
const SERVICES: [(&str, &str, Color32, [&str; 2]); 4] = [
    (
        "btnFireDept",
        "fire",
        Color32::from_rgb(216, 57, 47),
        ["Fire", "Brandweer"],
    ),
    (
        "btnPolice",
        "police",
        Color32::from_rgb(47, 111, 224),
        ["Police", "Politie"],
    ),
    (
        "btnAmbulance",
        "ambulance",
        Color32::from_rgb(201, 152, 14),
        ["Medical", "Ambulance"],
    ),
    (
        "btnTHW",
        "wrench",
        Color32::from_rgb(224, 122, 31),
        ["Technical", "Techniek"],
    ),
];

const DEPARTMENTS: [(&str, &[&str]); 4] = [
    ("btnFireDept", &["fire", "brandweer", "feuerwehr"]),
    ("btnPolice", &["police", "politie", "polizei"]),
    ("btnAmbulance", &["ambulance", "rettungsdienst"]),
    ("btnTHW", &["tec", "thw"]),
];

/// The navigator button of a `SquadType`.
pub(super) fn service_button(squad: i32) -> Option<&'static str> {
    match squad {
        crate::persons::FIRE_BRIGADE => Some("btnFireDept"),
        crate::persons::POLICE => Some("btnPolice"),
        crate::persons::RESCUE => Some("btnAmbulance"),
        crate::persons::TECHNICAL => Some("btnTHW"),
        _ => None,
    }
}

/// Which navigator button a catalog department belongs to.
pub(super) fn dept_button(department: &str) -> &'static str {
    let d = department.to_lowercase();
    for (b, keys) in DEPARTMENTS {
        if keys.iter().any(|k| d.contains(k)) {
            return b;
        }
    }
    "btnTHW"
}

/// Department of a prototype path: 0 fire, 1 police, 2 ambulance, 3 TEC.
fn dept_of(path: &str) -> usize {
    let p = path.to_lowercase();
    if p.contains("fire") || p.contains("brandweer") || p.contains("feuerwehr") {
        0
    } else if p.contains("police") || p.contains("politie") || p.contains("polizei") {
        1
    } else if p.contains("ambulance") || p.contains("ambu") || p.contains("rettung") {
        2
    } else {
        3
    }
}

impl App {
    /// The scale and the places of the three parts, like the original at
    /// 1024x768, kept to the bottom corners.
    fn hud_places(&self, rect: Rect) -> (Place, Place, Place, f32) {
        // big enough to read, small enough that the three parts fit side by
        // side (navigator 628, info bar 404, radar 250 wide)
        let s = (rect.height() / BASE_HEIGHT)
            .min(rect.width() / 1282.0)
            .clamp(0.6, 2.0);
        let nav = Place {
            origin: Pos2::new(rect.left(), rect.bottom() - 173.0 * s),
            scale: s,
        };
        let info = Place {
            origin: Pos2::new(rect.left() + 628.0 * s, rect.bottom() - 173.0 * s),
            scale: s,
        };
        let radar = Place {
            origin: Pos2::new(rect.right() - 250.0 * s, rect.bottom() - 205.0 * s),
            scale: s,
        };
        (nav, info, radar, s)
    }

    /// Draw the original HUD. Returns false when the game has no layout
    /// files (then the simple panels are used).
    pub(super) fn draw_hud(&mut self, ui: &mut egui::Ui, rect: Rect) -> bool {
        let Some(vfs) = self.vfs.clone() else {
            return false;
        };
        if self.hud.layouts.is_none() {
            self.hud.layouts = Layouts::load(&vfs);
            if self.hud.layouts.is_none() {
                return false;
            }
        }
        let slots = self.hud_slots(ui.ctx());
        let chosen = self.hud_chosen();
        let layouts = self.hud.layouts.take().unwrap();
        self.hud.covers.clear();
        if self.hud.modern {
            self.draw_modern_hud(ui, rect, &vfs, &layouts, &slots, &chosen);
        } else {
            let (nav, info, radar, _) = self.hud_places(rect);
            self.hud_navigator(ui, &vfs, &layouts.navigator, nav, &[], &slots);
            self.hud_infobar(ui, &vfs, &layouts.infobar, info, &[], &chosen);
            self.hud_radar(ui, &vfs, &layouts.radar, radar, &[]);
        }
        self.hud.layouts = Some(layouts);
        true
    }

    fn draw_modern_hud(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        vfs: &oe_vfs::Vfs,
        layouts: &Layouts,
        slots: &[Slot],
        chosen: &Chosen,
    ) {
        let place = Place {
            origin: rect.min,
            scale: hud_modern::scale(rect.size()),
        };
        let pages = slots.len().div_ceil(20).max(1);
        self.hud.page = self.hud.page.min(pages - 1);
        let shown = hud_modern::Shown {
            menu: self.hud.menu.is_some(),
            // the last page as large as the others, or the buttons jump
            slots: if pages > 1 { 20 } else { slots.len() },
            pages: pages > 1,
            selected: chosen.any,
            seats: chosen.seats.len(),
            life: chosen.life.unwrap_or(1.0),
            nav_closed: self.hud.nav_closed,
            info_closed: self.hud.info_closed,
            radar_closed: self.hud.radar_closed,
        };
        let a = hud_modern::arrange(layouts, rect.size() / place.scale, shown);
        let all = [&a.nav_panels, &a.info_panels, &a.radar_panels];
        let all = all.into_iter().flatten();
        self.hud.covers = all.map(|r| place.rect(*r)).collect();
        self.hud.menu_at = a.title.and(a.nav_panels.last()).map(|r| place.rect(*r));
        // the info bar first: its panel is also behind the commands
        self.hud_infobar(ui, vfs, &a.infobar, place, &a.info_panels, chosen);
        self.hud_navigator(ui, vfs, &a.navigator, place, &a.nav_panels, slots);
        self.hud_radar(ui, vfs, &a.radar, place, &a.radar_panels);
        let font = |px: f32| egui::FontId::proportional((px * place.scale).max(9.0));
        if let Some(t) = a.title.map(|t| place.rect(t)) {
            let of = SERVICES
                .iter()
                .find(|d| self.hud.menu.as_deref() == Some(d.0));
            if let Some(d) = of {
                let mark = Rect::from_min_size(t.min, Vec2::splat(t.height()));
                glyphs::draw(ui.painter(), mark, d.1, d.2);
                ui.painter().text(
                    mark.right_center() + Vec2::new(8.0 * place.scale, 0.0),
                    egui::Align2::LEFT_CENTER,
                    d.3[self.hud.dutch as usize],
                    font(15.0),
                    hud::theme::TEXT,
                );
            }
        }
        if let Some(r) = a.next.map(|r| place.rect(r)) {
            let hit = ui.interact(r, ui.scope_id().with("next_page"), egui::Sense::click());
            let fill = match hit.hovered() {
                true => hud::theme::TILE_HOVER,
                false => hud::theme::TILE,
            };
            ui.painter().rect_filled(r, 6.0 * place.scale, fill);
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                format!("{} / {pages}  >", self.hud.page + 1),
                font(11.0),
                hud::theme::TEXT,
            );
            if hit.clicked() {
                self.hud.page = (self.hud.page + 1) % pages;
            }
        }
    }

    /// What the bar at the top of the modern look takes: 0 without it.
    pub(super) fn hud_top(&self, rect: Rect) -> f32 {
        let shown = self.hud.modern && self.hud.layouts.is_some() && !self.state.lesson.no_hud;
        match shown {
            true => hud_modern::BELOW_BAR * hud_modern::scale(rect.size()) - 14.0,
            false => 0.0,
        }
    }

    /// Where the crew of a vehicle to order is chosen: a corner of the
    /// screen and how far from it.
    pub(super) fn beside_the_menu(&self, rect: Rect) -> (egui::Align2, Vec2) {
        if !self.hud.modern || self.hud.layouts.is_none() {
            let up = Vec2::new(12.0, -self.hud_height(rect) - 12.0);
            return (egui::Align2::LEFT_BOTTOM, up);
        }
        let s = hud_modern::scale(rect.size());
        let map = hud_modern::map_size(self.hud.radar_closed) * s;
        let edge = hud_modern::EDGE * s;
        let menu = self.hud.menu_at.map_or(0.0, |m| m.right() - rect.left());
        // between the menu and the map, or else above the map
        if menu > 0.0 && menu + 324.0 + 24.0 < rect.width() - map.x - edge {
            return (egui::Align2::LEFT_BOTTOM, Vec2::new(menu + 12.0, -edge));
        }
        (
            egui::Align2::RIGHT_BOTTOM,
            Vec2::new(-edge, -edge - map.y - 12.0),
        )
    }

    /// How much of the bottom of the screen the HUD takes.
    pub(super) fn hud_height(&self, rect: Rect) -> f32 {
        if self.hud.layouts.is_none() {
            return 110.0;
        }
        173.0 * self.hud_places(rect).3
    }

    /// Rectangles the HUD covers (clicks there are not for the world).
    pub(super) fn hud_covers(&self, rect: Rect, p: Pos2) -> bool {
        if self.hud.layouts.is_none() {
            return false;
        }
        if self.hud.modern {
            return self.hud.covers.iter().any(|r| r.contains(p));
        }
        let (nav, _, radar, s) = self.hud_places(rect);
        let nav_h = if self.hud.nav_closed && self.hud.info_closed {
            14.0
        } else {
            170.0
        };
        let navr = Rect::from_min_size(
            Pos2::new(nav.origin.x, rect.bottom() - nav_h * s),
            Vec2::new(1032.0 * s, nav_h * s),
        );
        let rr = Rect::from_min_size(radar.origin, Vec2::new(250.0 * s, 205.0 * s));
        navr.contains(p) || rr.contains(p)
    }

    fn hud_slots(&mut self, ctx: &egui::Context) -> Vec<Slot> {
        // what the 20 buttons show: vehicles of a department, or commands
        let mut slots: Vec<Slot> = Vec::new();
        let menu = self.hud.menu.clone();
        if let Some(dep) = &menu {
            // those the player has come first: mods give several units the same
            // picture
            let mut units: Vec<_> = self.catalog.iter().enumerate().collect();
            if self.has_base() {
                units.sort_by_key(|(_, u)| self.owned(u) == 0);
            }
            for (i, u) in units.into_iter().filter(|u| !u.1.hidden) {
                if dept_button(&u.department) != dep.as_str() {
                    continue;
                }
                let key = format!("{}/{}", u.department, u.key);
                slots.push(Slot {
                    key: format!("unit:{i}"),
                    picture: self.unit_icons.get(&key).cloned(),
                    on: self.placing == Some(i),
                    icon: String::new(),
                });
            }
        } else {
            // what can be taken from a vehicle is behind a button of its own
            let (gear, all): (Vec<_>, Vec<_>) = self
                .available_commands()
                .into_iter()
                .partition(|(name, _)| self.takes_gear(name));
            self.hud.equipment &= !gear.is_empty();
            if !gear.is_empty() {
                slots.push(Slot {
                    key: "cmd:GetEquipment".into(),
                    picture: self.command_icon(ctx, "get"),
                    on: self.hud.equipment,
                    icon: "get".into(),
                });
            }
            let open = self.hud.equipment;
            for (name, icon) in if open { gear } else { all } {
                slots.push(Slot {
                    picture: self.command_icon(ctx, &icon),
                    on: self.targeting.as_deref() == Some(name.as_str()),
                    key: format!("cmd:{name}"),
                    icon,
                });
            }
            if self.hud.modern {
                self.keep_in_place(&mut slots);
            }
        }
        slots
    }

    /// Buttons stay where they were, also when "on" becomes "off".
    fn keep_in_place(&mut self, slots: &mut [Slot]) {
        let ids = self.selected_ids();
        let look = |s: &Slot| {
            glyphs::command(&s.icon, false)
                .map_or("", |l| l.2)
                .to_string()
        };
        if self.hud.last.0 == ids {
            let old = &self.hud.last.1;
            let gone = |k: &String| slots.iter().all(|s| s.key != *k);
            let ranks: Vec<(String, usize)> = slots
                .iter()
                .map(|s| {
                    let same = old.iter().position(|o| o.0 == s.key);
                    let mine = look(s);
                    let instead = || {
                        old.iter()
                            .position(|o| !mine.is_empty() && o.1 == mine && gone(&o.0))
                    };
                    (s.key.clone(), same.or_else(instead).unwrap_or(usize::MAX))
                })
                .collect();
            slots.sort_by_key(|s| ranks.iter().find(|r| r.0 == s.key).map_or(0, |r| r.1));
        }
        self.hud.last = (
            ids,
            slots.iter().map(|s| (s.key.clone(), look(s))).collect(),
        );
    }

    fn hud_navigator(
        &mut self,
        ui: &mut egui::Ui,
        vfs: &oe_vfs::Vfs,
        d: &Dialog,
        mut place: Place,
        panels: &[Rect],
        slots: &[Slot],
    ) {
        let modern = self.hud.modern;
        if self.hud.nav_closed && !modern {
            // only the open button shows, at the bottom edge
            place.origin.y = ui.max_rect().bottom() - 13.0 * place.scale;
            let clicks = hud::draw_any(
                modern,
                ui,
                &mut self.hud.textures,
                vfs,
                d,
                place,
                "nav",
                &[],
                |e| State {
                    hidden: e.id != "btnOpen",
                    ..State::default()
                },
            );
            if clicks.left.iter().any(|c| c == "btnOpen") {
                self.hud.nav_closed = false;
            }
            return;
        }
        let menu = self.hud.menu.clone();
        let pages = slots.len().div_ceil(20).max(1);
        self.hud.page = self.hud.page.min(pages - 1);
        let page = self.hud.page;
        let has_dept: Vec<&str> = self
            .catalog
            .iter()
            .map(|u| dept_button(&u.department))
            .collect();
        let speed = if self.paused_by_speed {
            0
        } else {
            self.game_speed
        };
        let injured = self.injured_count();
        let clock = {
            let minutes = (self.state.clock / 60.0) as i64;
            format!("{:02}:{:02}", minutes / 60, minutes % 60)
        };
        let money = format_money(self.hud.money);
        let groups_filled: Vec<bool> = self.groups.iter().map(|g| !g.is_empty()).collect();
        let catalog_names: Vec<String> = self.catalog.iter().map(|u| u.name.clone()).collect();
        let stock: Option<Vec<(u32, u32)>> = self.has_base().then(|| {
            let all = self.catalog.iter();
            all.map(|u| (self.at_base(u), self.owned(u))).collect()
        });
        let icon_content = &self.icon_content;
        let closed = &self.state.lesson.closed;
        let dutch = self.hud.dutch;
        // short names, unless two commands would get the same one
        let looks: Vec<_> = slots
            .iter()
            .map(|s| glyphs::command(&s.icon, dutch))
            .collect();
        let long = |name: &str| self.texts.get(name).cloned();
        let nav_closed = self.hud.nav_closed;
        // what is on now
        let car = self
            .selected
            .and_then(|id| self.vehicles.iter().find(|v| v.id == id));
        let is_on = |icon: &str| {
            let icon = icon.to_lowercase();
            let Some(v) = car else { return false };
            match glyphs::command(&icon, false).map(|l| l.0) {
                Some("light") => v.blue_lights,
                Some("lamp") => v.light_on,
                Some("warn") => v.blinker == 3,
                Some("siren") if icon.starts_with("auto") => icon.ends_with("off"),
                Some("siren") => v.siren,
                _ => false,
            }
        };
        let clicks = hud::draw_any(
            modern,
            ui,
            &mut self.hud.textures,
            vfs,
            d,
            place,
            "nav",
            panels,
            |e| {
                let id = e.id.as_str();
                let mut st = State::default();
                if let Some(n) = id
                    .strip_prefix("button")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    match slots.get(page * 20 + n) {
                        Some(slot) => {
                            let (key, tex) = (&slot.key, &slot.picture);
                            st.on = slot.on;
                            st.picture = tex.clone();
                            st.picture_content = tex
                                .as_ref()
                                .and_then(|t| icon_content.get(&t.id()).copied());
                            if tex.is_none() {
                                // no icon: a short name that fits the button
                                let l = slot_label(key, &catalog_names);
                                let short = l.rsplit('_').next().unwrap_or(&l);
                                st.text = Some(short.chars().take(7).collect());
                            }
                            st.tooltip = Some(slot_label(key, &catalog_names));
                            let unit_slot = key.starts_with("unit:");
                            if modern {
                                st.text = None;
                                st.on |= is_on(&slot.icon);
                                let name = slot_label(key, &catalog_names);
                                let full = long(&name).unwrap_or_else(|| match unit_slot {
                                    true => name.clone(),
                                    false => spaced(&name),
                                });
                                let look = looks[page * 20 + n];
                                st.glyph = look.map(|l| (l.0, l.1.color()));
                                let once = |l: &str| {
                                    looks.iter().flatten().filter(|x| x.2 == l).count() == 1
                                };
                                let short = look.map(|l| l.2).filter(|l| once(l));
                                st.label = Some(short.map_or(full.clone(), String::from));
                                st.tooltip = Some(full);
                            }
                            let unit = key.strip_prefix("unit:").and_then(|n| n.parse().ok());
                            let left = stock.as_ref().zip(unit);
                            if let Some((here, all)) =
                                left.and_then(|(s, n): (_, usize)| s.get(n).copied())
                            {
                                st.faint = here == 0;
                                st.badge = Some(here.to_string());
                                let name = slot_label(key, &catalog_names);
                                st.tooltip = Some(match all {
                                    0 => format!("{name}: none, buy one first"),
                                    _ => format!("{name}: {here} of {all} at the base"),
                                });
                            }
                        }
                        None => st.hidden = true,
                    }
                    return st;
                }
                if id.starts_with("buttonEqu") || id == "btnOpen" && !(modern && nav_closed) {
                    st.hidden = true;
                    return st;
                }
                match id {
                    "btnFireDept" | "btnPolice" | "btnAmbulance" | "btnTHW" => {
                        st.on = menu.as_deref() == Some(id);
                        let name = match id {
                            "btnFireDept" => "fire",
                            "btnPolice" => "police",
                            "btnAmbulance" => "ambulance",
                            _ => "tec",
                        };
                        st.disabled = !has_dept.contains(&id) || closed.contains(name);
                        if let Some(d) = SERVICES.iter().find(|d| modern && d.0 == id) {
                            st.glyph = Some((d.1, Color32::WHITE));
                            st.fill = Some(d.2);
                            st.label = Some(d.3[dutch as usize].to_string());
                        }
                    }
                    "btnGroup" => {
                        st.on = self.hud.group_store;
                        if modern {
                            st.text = Some(["Save", "Opslaan"][dutch as usize].into());
                            st.tooltip = Some(
                                "Click here, then a number: that group is what is selected now"
                                    .into(),
                            );
                        }
                    }
                    "btnSpeed0" => st.on = speed == 0,
                    "btnSpeed1" => st.on = speed == 1,
                    "btnSpeed2" => st.on = speed == 2,
                    "btnSpeed3" => st.on = speed == 3,
                    "budget" => {
                        st.text = Some(if modern {
                            format!("€ {money}")
                        } else {
                            money.clone()
                        });
                    }
                    "timeofday" => {
                        st.text = Some(clock.clone());
                        st.caption = Some(["Time", "Tijd"][dutch as usize]);
                    }
                    "survivors" => {
                        st.text = Some(injured.to_string());
                        st.caption = Some(["Injured", "Gewond"][dutch as usize]);
                    }
                    "countdown" => {
                        st.text = Some(self.street.score.to_string());
                        st.caption = Some("Score");
                    }
                    "bmpCountdownBG" => {}
                    _ => {}
                }
                if let Some(g) = id
                    .strip_prefix("btnGroup")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    let filled = groups_filled
                        .get(g.wrapping_sub(1))
                        .copied()
                        .unwrap_or(false);
                    st.text_color = Some(if filled {
                        Color32::WHITE
                    } else {
                        Color32::from_gray(140)
                    });
                }
                st
            },
        );
        let shown: Vec<String> = slots
            .iter()
            .skip(page * 20)
            .take(20)
            .map(|s| s.key.clone())
            .collect();
        self.attention_in_bar(ui, d, place, &shown);
        // mouse wheel over the buttons: next / previous page
        if clicks.hovered.iter().any(|h| h.starts_with("button")) && pages > 1 {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel < -2.0 {
                self.hud.page = (self.hud.page + 1) % pages;
            } else if wheel > 2.0 {
                self.hud.page = (self.hud.page + pages - 1) % pages;
            }
        }
        for c in clicks.left {
            let id = c.as_str();
            if let Some(n) = id
                .strip_prefix("button")
                .and_then(|n| n.parse::<usize>().ok())
            {
                if let Some(slot) = slots.get(page * 20 + n) {
                    self.slot_clicked(&slot.key);
                }
                continue;
            }
            match id {
                "btnFireDept" | "btnPolice" | "btnAmbulance" | "btnTHW" => {
                    self.hud.menu = if self.hud.menu.as_deref() == Some(id) {
                        None
                    } else {
                        Some(id.to_string())
                    };
                    self.hud.page = 0;
                }
                "btnGroup" => self.hud.group_store = !self.hud.group_store,
                "btnSpeed0" if !self.is_guest() => self.paused_by_speed = !self.paused_by_speed,
                "btnSpeed1" | "btnSpeed2" | "btnSpeed3" if !self.is_guest() => {
                    self.paused_by_speed = false;
                    self.game_speed = id[8..].parse().unwrap_or(1);
                }
                "btnClose" => self.hud.nav_closed = true,
                "btnOpen" => self.hud.nav_closed = false,
                _ => {
                    if let Some(g) = id
                        .strip_prefix("btnGroup")
                        .and_then(|n| n.parse::<usize>().ok())
                    {
                        let g = g.saturating_sub(1).min(5);
                        if self.hud.group_store || ui.input(|i| i.modifiers.command) {
                            self.assign_group(g);
                            self.hud.group_store = false;
                        } else {
                            self.select_group(g);
                        }
                    }
                }
            }
        }
    }

    /// Is this a command to take equipment from a vehicle?
    fn takes_gear(&mut self, name: &str) -> bool {
        match (&self.commands, &mut self.consts) {
            (Some(c), Some(k)) => c.get(name).is_some_and(|d| d.takes_gear(k)),
            _ => false,
        }
    }

    pub(super) fn slot_clicked(&mut self, key: &str) {
        if let Some(i) = key
            .strip_prefix("unit:")
            .and_then(|n| n.parse::<usize>().ok())
        {
            self.placing = if self.placing == Some(i) {
                None
            } else {
                Some(i)
            };
            return;
        }
        if key == "cmd:GetEquipment" {
            self.hud.equipment = !self.hud.equipment;
            self.hud.page = 0;
            return;
        }
        if let Some(name) = key.strip_prefix("cmd:") {
            let name = name.to_string();
            self.hud.equipment = false;
            let self_exec = match (&self.commands, &mut self.consts) {
                (Some(c), Some(k)) => c.get(&name).is_some_and(|d| d.self_execute(k)),
                _ => false,
            };
            if self_exec {
                self.targeting = None;
                self.run_command(&name, None, Vec3::ZERO);
            } else if self.targeting.as_deref() == Some(name.as_str()) {
                self.targeting = None;
                // a second click on such a command does it on the spot
                // (lay the patient down, holster the weapon, …)
                let twice = self
                    .commands
                    .as_ref()
                    .and_then(|c| c.get(&name))
                    .is_some_and(|d| d.double_clickable());
                if twice {
                    self.run_command(&name, None, Vec3::ZERO);
                }
            } else {
                self.targeting = Some(name);
            }
        }
    }

    fn hud_chosen(&mut self) -> Chosen {
        // what is selected: a vehicle (with its crew) or a person
        let vehicle = self
            .selected
            .and_then(|id| self.vehicles.iter().find(|v| v.id == id));
        let person = self
            .selected_persons
            .first()
            .and_then(|id| self.persons.iter().find(|p| p.id == *id));
        let mut picture = None;
        let mut life = None;
        let mut patients = 0;
        let mut name = String::new();
        let mut seats: Vec<(u32, Option<egui::TextureHandle>)> = Vec::new();
        if let Some(v) = vehicle {
            name = if v.name != v.unit {
                format!("{} ({})", v.unit, v.name)
            } else {
                v.unit.clone()
            };
            picture = self
                .catalog
                .iter()
                .find(|u| u.name == v.unit || u.prototype.eq_ignore_ascii_case(&v.asset.prototype))
                .and_then(|u| {
                    self.unit_icons
                        .get(&format!("{}/{}", u.department, u.key))
                        .cloned()
                });
            // none in the game's files: one of its model
            if picture.is_none() {
                let key = format!("likeness/{}", v.asset.prototype.to_lowercase());
                let made = self.unit_icons.entry(key.clone()).or_insert_with(|| {
                    let image = crate::likeness::of(v);
                    let smooth = egui::TextureOptions::LINEAR;
                    self.ctx.load_texture(&key, image, smooth)
                });
                picture = Some(made.clone());
            }
            for p in self.persons.iter().filter(|p| p.rides_in(v.id)) {
                seats.push((p.id, self.portrait_of(p)));
            }
        } else if let Some(p) = person {
            name = p.title.clone();
            picture = self.portrait_of(p);
            let hurt = match p.actions.current {
                // a doctor shows how the patient is doing
                Some(crate::actions::Action::Heal(t)) => {
                    self.persons.iter().find(|x| x.id == t).unwrap_or(p)
                }
                _ => self
                    .persons
                    .iter()
                    .find(|x| x.carried_by == Some(p.id))
                    .unwrap_or(p),
            };
            if hurt.health.dead() {
                name = format!("{name}: dead");
            } else if hurt.health.injured {
                name = format!("{name}: patient {}%", hurt.health.percent());
                life = Some(hurt.health.life / crate::persons::MAX_LIFE);
            }
            let more = self.selected_persons.len();
            if more > 1 {
                name = format!("{name} +{}", more - 1);
            }
        }
        if let Some(v) = vehicle {
            patients = self
                .persons
                .iter()
                .filter(|p| p.patient && p.in_vehicle == Some(v.id))
                .count();
        }
        if let Some(v) = vehicle.filter(|v| v.energy < crate::units::MAX_ENERGY) {
            name = format!("{name}: damaged, {:.0}%", v.energy);
            life = Some(v.energy / crate::units::MAX_ENERGY);
        }
        Chosen {
            any: vehicle.is_some() || person.is_some(),
            name,
            picture,
            life,
            patients,
            seats,
        }
    }

    fn hud_infobar(
        &mut self,
        ui: &mut egui::Ui,
        vfs: &oe_vfs::Vfs,
        d: &Dialog,
        mut place: Place,
        panels: &[Rect],
        chosen: &Chosen,
    ) {
        let modern = self.hud.modern;
        if self.hud.info_closed && !modern {
            place.origin.y = ui.max_rect().bottom() - 13.0 * place.scale;
            let clicks = hud::draw_any(
                modern,
                ui,
                &mut self.hud.textures,
                vfs,
                d,
                place,
                "info",
                &[],
                |e| State {
                    hidden: e.id != "btnOpen",
                    ..State::default()
                },
            );
            if clicks.left.iter().any(|c| c == "btnOpen") {
                self.hud.info_closed = false;
            }
            return;
        }
        let patient_icon = self
            .hud
            .textures
            .get(ui.ctx(), vfs, "UI/Game/infobar/icon_civil_on.dds")
            .map(|t| t.0);
        let Chosen {
            any: has_sel,
            name,
            picture,
            life,
            patients,
            seats,
        } = chosen;
        let (has_sel, patients) = (*has_sel, *patients);
        let info_closed = self.hud.info_closed;
        let icon_content = self.icon_content.clone();
        let clicks = hud::draw_any(
            modern,
            ui,
            &mut self.hud.textures,
            vfs,
            d,
            place,
            "info",
            panels,
            |e| {
                let id = e.id.as_str();
                let mut st = State::default();
                let in_sel = d.in_box("selection", id).is_some_and(|x| x.rect == e.rect);
                let in_pass = d.in_box("passengers", id).is_some_and(|x| x.rect == e.rect);
                match id {
                    "btnOpen" => st.hidden = !(modern && info_closed),
                    "selected" if in_sel => {
                        st.hidden = !has_sel;
                        st.picture = picture.clone();
                        st.picture_content = picture
                            .as_ref()
                            .and_then(|t| icon_content.get(&t.id()).copied());
                    }
                    "selstate" if in_sel => {
                        st.hidden = !has_sel;
                        st.tint = life.map(|k: f32| {
                            Color32::from_rgb(
                                (230.0 * (1.0 - k)) as u8,
                                (60.0 + 170.0 * k) as u8,
                                40,
                            )
                        });
                        if modern && life.is_none() {
                            st.tint = Some(Color32::from_rgb(90, 200, 120));
                        }
                    }
                    "infotext" => {
                        st.text = Some(name.clone());
                        st.plain = modern;
                    }
                    _ if id.starts_with("trans") || id == "contam" || id == "repair" => {
                        st.hidden = true
                    }
                    "selectedinfo" | "selstate" | "0" | "1" => st.hidden = true,
                    _ => {}
                }
                if in_pass {
                    if let Some(n) = id
                        .strip_prefix("seat")
                        .and_then(|r| r.trim_end_matches("state").parse::<usize>().ok())
                    {
                        match seats.get(n) {
                            Some((_, tex)) => {
                                if !id.ends_with("state") {
                                    st.picture = tex.clone();
                                    st.picture_content = tex
                                        .as_ref()
                                        .and_then(|t| icon_content.get(&t.id()).copied());
                                    st.text = tex.is_none().then(|| format!("{}", n + 1));
                                }
                            }
                            None => st.hidden = true,
                        }
                    }
                }
                if d.in_box("transports", id).is_some_and(|x| x.rect == e.rect) {
                    let seat = id
                        .strip_prefix("seat")
                        .and_then(|r| r.parse::<usize>().ok());
                    st.hidden = seat.is_none_or(|n| n >= patients);
                    st.picture = patient_icon.clone();
                }
                st
            },
        );
        for c in clicks.left {
            if c == "btnClose" {
                self.hud.info_closed = true;
            } else if c == "btnOpen" {
                self.hud.info_closed = false;
            } else if let Some(n) = c.strip_prefix("seat").and_then(|r| r.parse::<usize>().ok()) {
                // a passenger: let that one get out
                if let Some((pid, _)) = seats.get(n) {
                    self.call(super::players::CallFor::StepOut(*pid));
                }
            }
        }
    }

    fn hud_radar(
        &mut self,
        ui: &mut egui::Ui,
        vfs: &oe_vfs::Vfs,
        d: &Dialog,
        mut place: Place,
        panels: &[Rect],
    ) {
        let modern = self.hud.modern;
        if self.hud.radar_closed {
            if !modern {
                place.origin.y = ui.max_rect().bottom() - 201.0 * place.scale;
            }
            let clicks = hud::draw_any(
                modern,
                ui,
                &mut self.hud.textures,
                vfs,
                d,
                place,
                "radar",
                &[],
                |e| State {
                    hidden: e.id != "btnOpen",
                    ..State::default()
                },
            );
            if clicks.left.iter().any(|c| c == "btnOpen") {
                self.hud.radar_closed = false;
            }
            return;
        }
        let hide = self.hud.radar_hide;
        let cams = self.hud.cams;
        let clicks = hud::draw_any(
            modern,
            ui,
            &mut self.hud.textures,
            vfs,
            d,
            place,
            "radar",
            panels,
            |e| {
                let mut st = State::default();
                match e.id.as_str() {
                    "btnOpen" | "radar_square" => st.hidden = true,
                    "radar_fires" => st.on = hide[0],
                    "radar_injuries" => st.on = hide[1],
                    "radar_men" => st.on = hide[2],
                    "radar_vehicles" => st.on = hide[3],
                    "radar_position1" => st.on = cams[0].is_some(),
                    "radar_position2" => st.on = cams[1].is_some(),
                    "radar_position3" => st.on = cams[2].is_some(),
                    _ => {}
                }
                if modern {
                    let of = [
                        (
                            "radar_fires",
                            "fire",
                            "Fires",
                            Color32::from_rgb(255, 130, 90),
                        ),
                        (
                            "radar_injuries",
                            "heal",
                            "Injured",
                            Color32::from_rgb(255, 214, 102),
                        ),
                        ("radar_men", "person", "People", hud::theme::TEXT),
                        ("radar_vehicles", "vehicle", "Vehicles", hud::theme::TEXT),
                    ];
                    if let Some(k) = of.iter().position(|o| o.0 == e.id) {
                        st.on = false;
                        st.faint = hide[k];
                        st.glyph = Some((of[k].1, of[k].3));
                        st.tooltip = Some(format!("{} on the map", of[k].2));
                    } else if let Some(n) = e.id.strip_prefix("radar_position") {
                        st.text = Some(n.to_string());
                        st.tooltip = Some(format!(
                            "Camera {n}: click to store, then to go there; right-click stores again"
                        ));
                    }
                }
                st
            },
        );
        // the map itself
        let Some(world) = self.world.clone() else {
            return;
        };
        let Some(area) = d.get("radar_map").map(|e| place.rect(e.rect)) else {
            return;
        };
        if let Some(tex) = &self.minimap {
            let [tw, th] = tex.resolution();
            let fit = (area.width() / tw as f32).min(area.height() / th as f32);
            let size = Vec2::new(tw as f32, th as f32) * fit;
            let map_rect = Rect::from_center_size(area.center(), size);
            let painter = ui.painter_at(area);
            painter.image(
                tex.id(),
                map_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            let b = world.map.bounds();
            let to_map = |x: f32, y: f32| {
                Pos2::new(
                    map_rect.left() + (x - b[0]) / (b[3] - b[0]) * size.x,
                    map_rect.top() + (b[4] - y) / (b[4] - b[1]) * size.y,
                )
            };
            let ctx = ui.ctx().clone();
            let shown: Vec<&crate::units::Vehicle> = self
                .vehicles
                .iter()
                .filter(|v| v.selectable && !v.leaving && !self.waits_outside(v))
                .collect();
            let mut dot = |path: &str, p: Pos2, px: f32| {
                if let Some((t, _)) = self.hud.textures.get(&ctx, vfs, path) {
                    painter.image(
                        t.id(),
                        Rect::from_center_size(p, Vec2::splat(px * place.scale)),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    painter.circle_filled(
                        p,
                        px * 0.4 * place.scale,
                        Color32::from_rgb(90, 160, 255),
                    );
                }
            };
            const V: [&str; 4] = ["fir_v", "pol_v", "amb_v", "tec_v"];
            const P: [&str; 4] = ["fir_p", "pol_p", "amb_p", "tec_p"];
            if !hide[3] {
                for v in &shown {
                    let k = dept_of(&v.asset.prototype);
                    dot(
                        &format!("UI/Game/radar/e3gui_radar_map_{}_nos3tc.tga", V[k]),
                        to_map(v.position.x, v.position.y),
                        8.0,
                    );
                }
            }
            if !hide[2] {
                for p in self.persons.iter().filter(|p| p.on_foot() && p.selectable) {
                    let k = match p.asset.squad_type {
                        1 => 0,
                        2 => 1,
                        3 => 2,
                        _ => 3,
                    };
                    dot(
                        &format!("UI/Game/radar/e3gui_radar_map_{}_nos3tc.tga", P[k]),
                        to_map(p.position.x, p.position.y),
                        4.0,
                    );
                }
            }
            if !hide[1] {
                for p in &self.persons {
                    if p.health.injured && !p.health.dead() && p.in_vehicle.is_none() {
                        dot(
                            "UI/Game/radar/e3gui_radar_map_injured_nos3tc.tga",
                            to_map(p.position.x, p.position.y),
                            8.0,
                        );
                    }
                }
            }
            if !hide[0] {
                let blink = (self.sim_time * 3.0).sin() > -0.3;
                for o in &self.fires.objects {
                    if blink && self.fires.is_burning(o.id() as i64) {
                        dot(
                            "UI/Game/radar/e3gui_radar_map_fire_nos3tc.tga",
                            to_map(o.center.x, o.center.y),
                            9.0,
                        );
                    }
                }
            }
            // whom the police look for, and where else something is going on
            let (wanted, mut places) =
                self.street
                    .on_the_map(&self.persons, &self.vehicles, &self.fires);
            places.extend(self.script_events.iter().filter_map(|e| e.at));
            let rings = places.clone();
            for (all, icon) in [(wanted, "fleeing"), (places, "point")] {
                for at in all {
                    let path = format!("UI/Game/radar/e3gui_radar_map_{icon}_nos3tc.tga");
                    dot(&path, to_map(at.x, at.y), 10.0);
                }
            }
            // rings that grow, to find them among all the others
            let grown = (self.sim_time * 0.8).fract();
            for at in rings {
                let color = Color32::from_rgb(255, 210, 60).gamma_multiply(1.0 - grown);
                let r = (4.0 + 10.0 * grown) * place.scale;
                painter.circle_stroke(to_map(at.x, at.y), r, Stroke::new(2.0, color));
            }
            // what the camera sees
            let (forward, right) = self.camera.ground_axes();
            let reach = self.camera.distance * 0.55;
            let t = self.camera.target;
            let corner = |f: f32, r: f32| {
                let p = t + forward * (f * reach) + right * (r * reach);
                to_map(p.x, p.y)
            };
            painter.add(egui::Shape::closed_line(
                vec![
                    corner(-0.6, -0.8),
                    corner(-0.6, 0.8),
                    corner(1.0, 1.3),
                    corner(1.0, -1.3),
                ],
                Stroke::new(1.2, Color32::WHITE),
            ));
            // click or drag on the map moves the camera
            let resp = ui.interact(
                area,
                ui.scope_id().with("radar_map_drag"),
                egui::Sense::click_and_drag(),
            );
            if let Some(p) = resp
                .interact_pointer_pos()
                .filter(|_| resp.clicked() || resp.dragged())
            {
                let x = b[0] + (p.x - map_rect.left()) / size.x * (b[3] - b[0]);
                let y = b[4] - (p.y - map_rect.top()) / size.y * (b[4] - b[1]);
                self.camera.target.x = x;
                self.camera.target.y = y;
            }
            // right-click on the map: send the selection there
            if resp.secondary_clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let x = b[0] + (p.x - map_rect.left()) / size.x * (b[3] - b[0]);
                    let y = b[4] - (p.y - map_rect.top()) / size.y * (b[4] - b[1]);
                    let at = Vec3::new(x, y, world.map.height_at(x, y));
                    let mine = self.selected_ids();
                    let mine = mine.iter().all(|id| self.may_use(self.player, *id));
                    if !self.default_command(FLOOR_ID, at) && mine && !self.is_guest() {
                        self.send_selected(at);
                    }
                }
            }
        }
        let store = ui.input(|i| i.modifiers.command);
        for c in clicks.left.iter().chain(clicks.right.iter()) {
            let right = clicks.right.contains(c);
            match c.as_str() {
                "btnClose" => self.hud.radar_closed = true,
                "radar_fires" => self.hud.radar_hide[0] ^= true,
                "radar_injuries" => self.hud.radar_hide[1] ^= true,
                "radar_men" => self.hud.radar_hide[2] ^= true,
                "radar_vehicles" => self.hud.radar_hide[3] ^= true,
                p if p.starts_with("radar_position") => {
                    let n = p[14..].parse::<usize>().unwrap_or(1).clamp(1, 3) - 1;
                    let cam = &mut self.camera;
                    if right || store || self.hud.cams[n].is_none() {
                        self.hud.cams[n] = Some((cam.target, cam.distance, cam.yaw, cam.pitch));
                        self.toast(format!("Camera {} stored", n + 1));
                    } else if let Some((t, d, y, p)) = self.hud.cams[n] {
                        cam.target = t;
                        cam.distance = d;
                        cam.yaw = y;
                        cam.pitch = p;
                    }
                }
                _ => {}
            }
        }
    }
}

fn slot_label(key: &str, names: &[String]) -> String {
    if let Some(i) = key
        .strip_prefix("unit:")
        .and_then(|n| n.parse::<usize>().ok())
    {
        return names.get(i).cloned().unwrap_or_default();
    }
    key.strip_prefix("cmd:").unwrap_or(key).to_string()
}

/// "PCmdChangeToDiver" -> "Change to diver".
fn spaced(name: &str) -> String {
    let lower = name.to_lowercase();
    let cut = ["pcmd", "vcmd"].iter().find(|p| lower.starts_with(*p));
    let mut out = String::new();
    let mut before = ' ';
    for c in name.chars().skip(cut.map_or(0, |p| p.len())) {
        let new = c.is_uppercase() && before.is_lowercase();
        if new || c == '_' {
            out.push(' ');
        }
        if c != '_' {
            match new {
                true => out.extend(c.to_lowercase()),
                false => out.push(c),
            }
        }
        before = c;
    }
    out
}

/// 8000000 -> "8.000.000,-" like the original.
pub fn format_money(m: i64) -> String {
    let s = m.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    format!("{}{out},-", if m < 0 { "-" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_commands() {
        assert_eq!(spaced("PCmdChangeToDiver"), "Change to diver");
        assert_eq!(spaced("ParkAtBase"), "Park at base");
    }

    #[test]
    fn money() {
        assert_eq!(format_money(8_000_000), "8.000.000,-");
        assert_eq!(format_money(950), "950,-");
    }

    #[test]
    fn navigator_layout() {
        let xml = r#"<dialog x="0" y="0" width="630" height="455">
            <box id="boxNavigator" x="0" y="0" width="1024" y="200" height="455">
              <box id="boxCommands" x="361" y="26" width="245" height="135">
                <togglebutton id="button0" x="0" y="0" width="45" height="30"/>
              </box>
              <button id="btnGroup1" x="203" y="30" width="32" height="16">
                <normal text="1" image="base:UI/Game/Navigator/selgroup_on.dds"/>
              </button>
              <staticbitmap id="selstate" x="1" y="2" width="7" height="90" image="base:UI/Game/white4x4.dds" imagecolor="00ff00:ff"/>
            </box></dialog>"#;
        let d = Dialog::parse(xml);
        // the first `y` of the box counts
        let b = d.get("button0").unwrap();
        assert_eq!(b.rect.min, Pos2::new(361.0, 26.0));
        let g = d.get("btnGroup1").unwrap();
        assert_eq!(g.text.as_deref(), Some("1"));
        assert_eq!(
            g.images.normal.as_deref(),
            Some("UI/Game/Navigator/selgroup_on.dds")
        );
        assert_eq!(
            d.get("selstate").unwrap().color,
            Some(Color32::from_rgb(0, 255, 0))
        );
    }
}
