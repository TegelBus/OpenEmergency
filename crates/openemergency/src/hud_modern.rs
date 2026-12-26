//! Where everything of the game's HUD is in the modern look: a bar at the
//! top, services and groups bottom left, what is selected bottom centre and
//! the map bottom right. The elements stay those of the layout files, so
//! that all buttons do what they always did.

use eframe::egui::{Pos2, Rect, Vec2};

use super::hud_game::Layouts;
use crate::hud::{Dialog, Kind};

/// What is open, and how much there is to show.
#[derive(Clone, Copy, Default, Debug)]
pub struct Shown {
    /// The order menu instead of the commands.
    pub menu: bool,
    /// Buttons on this page.
    pub slots: usize,
    /// Something is selected.
    pub selected: bool,
    /// More than fits: a button for the next page.
    pub pages: bool,
    pub seats: usize,
    /// How healthy or whole that is, 0 to 1.
    pub life: f32,
    pub nav_closed: bool,
    pub info_closed: bool,
    pub radar_closed: bool,
}

pub struct Arranged {
    pub navigator: Dialog,
    pub infobar: Dialog,
    pub radar: Dialog,
    pub nav_panels: Vec<Rect>,
    pub info_panels: Vec<Rect>,
    pub radar_panels: Vec<Rect>,
    /// Where the title of the order menu goes.
    pub title: Option<Rect>,
    /// The button for the next page.
    pub next: Option<Rect>,
}

pub const EDGE: f32 = 14.0;
const PAD: f32 = 10.0;
const GAP: f32 = 7.0;
const MAP: Vec2 = Vec2::new(290.0, 300.0);
const TILE: f32 = 64.0;

/// Size of the units of the layout on a screen this big.
pub fn scale(screen: Vec2) -> f32 {
    (screen.y / 900.0).min(screen.x / 1340.0).clamp(0.5, 2.0)
}

/// Free space for messages starts this far from the top.
pub const BELOW_BAR: f32 = EDGE + 50.0 + 12.0;

pub fn map_size(closed: bool) -> Vec2 {
    match closed {
        true => Vec2::new(60.0, 20.0),
        false => MAP,
    }
}

fn at(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
}

/// Everything out of sight, to be put in its place one by one.
fn blank(d: &Dialog) -> Dialog {
    let mut d = d.clone();
    for e in &mut d.elements {
        e.rect = Rect::from_min_size(Pos2::new(-1e5, -1e5), Vec2::ZERO);
    }
    d
}

fn put(d: &mut Dialog, id: &str, r: Rect) {
    for e in d.elements.iter_mut().filter(|e| e.id == id) {
        e.rect = r;
    }
}

/// `screen` in units of the layout.
pub fn arrange(l: &Layouts, screen: Vec2, s: Shown) -> Arranged {
    let (w, h) = (screen.x, screen.y);
    let bottom = h - EDGE;
    let mut nav = blank(&l.navigator);
    let mut info = blank(&l.infobar);
    let mut radar = blank(&l.radar);
    let (mut nav_panels, mut info_panels, mut radar_panels) = (Vec::new(), Vec::new(), Vec::new());

    // the bar at the top: values, and how fast time goes
    let wide = [
        ("budget", 138.0),
        ("timeofday", 112.0),
        ("survivors", 112.0),
        ("countdown", 124.0),
    ];
    let speeds = 4.0 * 42.0;
    let total = wide.iter().map(|v| v.1 + 4.0).sum::<f32>() + speeds + 2.0 * PAD + 6.0;
    let bar = at((w - total) * 0.5, EDGE, total, 50.0);
    nav_panels.push(bar);
    let mut x = bar.left() + PAD;
    for (id, long) in wide {
        put(&mut nav, id, at(x, bar.top() + 9.0, long, 32.0));
        x += long + 4.0;
    }
    x += 6.0;
    for n in 0..4 {
        put(
            &mut nav,
            &format!("btnSpeed{n}"),
            at(x, bar.top() + 8.0, 38.0, 34.0),
        );
        x += 42.0;
    }

    // services and groups
    let mut left = EDGE;
    if s.nav_closed {
        put(&mut nav, "btnOpen", at(EDGE, bottom - 20.0, 60.0, 20.0));
        left += 60.0 + 12.0;
    } else {
        let tall = 4.0 * 62.0 + 3.0 * GAP + 2.0 * PAD;
        let p = at(EDGE, bottom - tall, 190.0, tall);
        nav_panels.push(p);
        for (n, id) in ["btnFireDept", "btnPolice", "btnAmbulance", "btnTHW"]
            .iter()
            .enumerate()
        {
            let y = p.top() + PAD + n as f32 * (62.0 + GAP);
            put(&mut nav, id, at(p.left() + PAD, y, 84.0, 62.0));
        }
        let gx = p.left() + PAD + 84.0 + 10.0;
        let (cell, deep) = (34.0, 52.0);
        for g in 0..6 {
            let (c, r) = ((g % 2) as f32, (g / 2) as f32);
            let spot = at(
                gx + c * (cell + 6.0),
                p.top() + PAD + r * (deep + 6.0),
                cell,
                deep,
            );
            put(&mut nav, &format!("btnGroup{}", g + 1), spot);
        }
        let below = p.top() + PAD + 3.0 * (deep + 6.0);
        put(&mut nav, "btnGroup", at(gx, below, 74.0, 56.0));
        put(
            &mut nav,
            "btnClose",
            at(gx, p.bottom() - PAD - 20.0, 74.0, 20.0),
        );
        left = p.right() + 12.0;
    }

    // the map
    let mut right = w - EDGE;
    if s.radar_closed {
        put(
            &mut radar,
            "btnOpen",
            at(right - 60.0, bottom - 20.0, 60.0, 20.0),
        );
        right -= 60.0 + 12.0;
    } else {
        let p = at(right - MAP.x, bottom - MAP.y, MAP.x, MAP.y);
        radar_panels.push(p);
        let inner = MAP.x - 2.0 * PAD;
        put(
            &mut radar,
            "radar_map",
            at(p.left() + PAD, p.top() + PAD, inner, 222.0),
        );
        let ids = [
            "radar_fires",
            "radar_injuries",
            "radar_men",
            "radar_vehicles",
            "radar_position1",
            "radar_position2",
            "radar_position3",
        ];
        let one = (inner - 6.0 * 5.0) / 7.0;
        for (n, id) in ids.iter().enumerate() {
            let x = p.left() + PAD + n as f32 * (one + 5.0);
            put(&mut radar, id, at(x, p.top() + PAD + 229.0, one, 32.0));
        }
        put(
            &mut radar,
            "btnClose",
            at(p.center().x - 30.0, p.bottom() - 17.0, 60.0, 14.0),
        );
        right = p.left() - 12.0;
    }

    let room = right - left;
    let (mut title, mut next) = (None, None);
    if s.menu {
        // vehicles to order, five in a row
        let columns = 5.min(((room - 2.0 * PAD) / 112.0) as usize).max(3);
        let one = ((room - 2.0 * PAD + GAP) / columns as f32 - GAP).min(124.0);
        let rows = s.slots.max(1).div_ceil(columns) as f32;
        let long = columns as f32 * (one + GAP) - GAP + 2.0 * PAD;
        // on a low screen the rows get lower
        let most = (h - BELOW_BAR - 40.0 - 3.0 * PAD) / rows - GAP;
        let high = 94.0f32.min(most);
        let tall = 34.0 + rows * (high + GAP) - GAP + 2.0 * PAD;
        let p = at(left, bottom - tall, long, tall);
        nav_panels.push(p);
        if s.pages {
            next = Some(at(p.right() - PAD - 64.0, p.top() + PAD, 64.0, 22.0));
        }
        title = Some(at(
            p.left() + PAD,
            p.top() + PAD - 2.0,
            long - 2.0 * PAD,
            26.0,
        ));
        for n in 0..20.min(s.slots) {
            let (c, r) = ((n % columns) as f32, (n / columns) as f32);
            let x = p.left() + PAD + c * (one + GAP);
            let y = p.top() + PAD + 34.0 + r * (high + GAP);
            put(&mut nav, &format!("button{n}"), at(x, y, one, high));
        }
    } else if s.selected || s.slots > 0 {
        // what is selected and what it can do
        let side = match s.info_closed || !s.selected {
            true => 0.0,
            false => 186.0,
        };
        let long = match side > 0.0 {
            true => room.min(860.0),
            // no wider than the buttons need
            false => room.min((s.slots.clamp(1, 10) as f32) * 85.0 - GAP + 2.0 * PAD),
        };
        let grid = long - 2.0 * PAD - side - if side > 0.0 { 12.0 } else { 0.0 };
        let columns = ((grid + GAP) / (78.0 + GAP)).floor().max(1.0);
        let one = (grid + GAP) / columns - GAP;
        let rows = (s.slots as f32 / columns).ceil();
        let seats = s.seats.min(12).div_ceil(6) as f32;
        let card = 127.0 + if seats > 0.0 { 6.0 + seats * 31.0 } else { 0.0 };
        let tall = (rows * (TILE + GAP) - GAP).max(if side > 0.0 { card } else { 0.0 }) + 2.0 * PAD;
        // a little out of the middle rather than over something else
        let x = ((w - long) * 0.5).clamp(left, (right - long).max(left));
        let p = at(x, bottom - tall, long, tall);
        info_panels.push(p);
        if s.pages {
            let r = at(p.right() - PAD - 64.0, p.top() - 24.0, 64.0, 22.0);
            info_panels.push(r);
            next = Some(r);
        }
        if s.selected {
            let toggle = if s.info_closed { "btnOpen" } else { "btnClose" };
            put(
                &mut info,
                toggle,
                at(p.left() + PAD, p.top() - 16.0, 60.0, 14.0),
            );
        }
        if side > 0.0 {
            seat_card(&l.infobar, &mut info, p.min + Vec2::splat(PAD), side, s);
        }
        let gx = p.right() - PAD - grid;
        for n in 0..20.min(s.slots) {
            let (c, r) = (n as f32 % columns, (n as f32 / columns).floor());
            let spot = at(
                gx + c * (one + GAP),
                p.top() + PAD + r * (TILE + GAP),
                one,
                TILE,
            );
            put(&mut nav, &format!("button{n}"), spot);
        }
    }
    Arranged {
        navigator: nav,
        infobar: info,
        radar,
        nav_panels,
        info_panels,
        radar_panels,
        title,
        next,
    }
}

/// Picture, name, state and the people in it. Boxes use the same names for
/// their elements, so these go by the box they were in.
fn seat_card(old: &Dialog, d: &mut Dialog, corner: Pos2, wide: f32, s: Shown) {
    let picture = Rect::from_min_size(corner, Vec2::new(wide, 84.0));
    let seats = Rect::from_min_size(corner + Vec2::new(0.0, 133.0), Vec2::new(wide, 62.0));
    let was_in = |parent: &str, n: usize| {
        let e = &old.elements[n];
        old.in_box(parent, &e.id).is_some_and(|x| x.rect == e.rect)
    };
    for n in 0..old.elements.len() {
        let id = old.elements[n].id.clone();
        let seat = id
            .strip_prefix("seat")
            .and_then(|k| k.parse::<usize>().ok());
        let r = match id.as_str() {
            "selection" if old.elements[n].kind == Kind::Box => at(corner.x, corner.y, wide, 130.0),
            "passengers" if old.elements[n].kind == Kind::Box => seats,
            "selected" if was_in("selection", n) => picture,
            "infotext" => at(corner.x, corner.y + 87.0, wide, 32.0),
            "selstate" if was_in("selection", n) => at(
                corner.x,
                corner.y + 122.0,
                wide * s.life.clamp(0.02, 1.0),
                5.0,
            ),
            _ => match seat {
                Some(k) if was_in("passengers", n) => {
                    let (c, r) = ((k % 6) as f32, (k / 6) as f32);
                    at(corner.x + c * 31.2, seats.top() + r * 31.0, 29.0, 29.0)
                }
                // patients on board, over the picture
                Some(k) if was_in("transports", n) && k < 6 => at(
                    corner.x + 5.0 + k as f32 * 29.0,
                    corner.y + 54.0,
                    26.0,
                    26.0,
                ),
                _ => continue,
            },
        };
        d.elements[n].rect = r;
    }
    // so that what is in a box can still be told
    put(d, "transports", at(corner.x, corner.y + 50.0, wide, 34.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layouts() -> Layouts {
        let of = |ids: Vec<String>| {
            let all: String = ids
                .iter()
                .map(|i| format!(r#"<button id="{i}" x="1" y="1" width="9" height="9"/>"#))
                .collect();
            Dialog::parse(&format!(r#"<dialog x="0" y="0">{all}</dialog>"#))
        };
        let mut nav: Vec<String> = (0..20).map(|n| format!("button{n}")).collect();
        nav.extend((0..4).map(|n| format!("btnSpeed{n}")));
        nav.extend((1..7).map(|n| format!("btnGroup{n}")));
        let rest = "btnGroup btnFireDept btnPolice btnAmbulance btnTHW btnOpen btnClose \
                    budget timeofday survivors countdown";
        nav.extend(rest.split_whitespace().map(String::from));
        let map = "radar_map radar_fires radar_position3 btnOpen btnClose";
        Layouts {
            navigator: of(nav),
            infobar: of(vec!["btnOpen".into(), "btnClose".into(), "infotext".into()]),
            radar: of(map.split_whitespace().map(String::from).collect()),
        }
    }

    #[test]
    fn nothing_overlaps_on_any_screen() {
        let l = layouts();
        for (w, h) in [
            (1024.0, 600.0),
            (1024.0, 768.0),
            (1280.0, 800.0),
            (1440.0, 900.0),
            (1920.0, 1080.0),
            (3440.0, 1440.0),
            (800.0, 1200.0),
        ] {
            let k = scale(Vec2::new(w, h));
            let screen = Vec2::new(w, h) / k;
            for n in 0..64 {
                let s = Shown {
                    menu: n & 1 > 0,
                    slots: if n & 2 > 0 { 20 } else { 3 },
                    selected: n & 4 > 0,
                    pages: n & 8 > 0,
                    seats: 9,
                    life: 1.0,
                    nav_closed: n & 16 > 0,
                    info_closed: n & 32 > 0,
                    radar_closed: n & 32 > 0,
                };
                let a = arrange(&l, screen, s);
                let panels: Vec<Rect> = [&a.nav_panels, &a.info_panels, &a.radar_panels]
                    .into_iter()
                    .flatten()
                    .copied()
                    .collect();
                let whole = Rect::from_min_size(Pos2::ZERO, screen).expand(0.5);
                for (i, p) in panels.iter().enumerate() {
                    assert!(whole.contains_rect(*p), "{w}x{h} {s:?} {p:?}");
                    for q in &panels[i + 1..] {
                        assert!(!p.intersects(*q), "{w}x{h} {s:?}: {p:?} {q:?}");
                    }
                }
                let on = |d: &Dialog| -> Vec<Rect> {
                    let all = d.elements.iter().map(|e| e.rect);
                    all.filter(|r| r.width() > 0.0).collect()
                };
                let mut all = on(&a.navigator);
                all.extend(on(&a.infobar));
                all.extend(on(&a.radar));
                all.extend(a.next);
                for (i, p) in all.iter().enumerate() {
                    assert!(whole.contains_rect(*p), "{w}x{h} {s:?} {p:?}");
                    for q in &all[i + 1..] {
                        assert!(!p.intersects(*q), "{w}x{h} {s:?}: {p:?} {q:?}");
                    }
                }
            }
        }
    }
}
