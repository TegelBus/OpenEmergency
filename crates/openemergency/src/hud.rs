//! The in-game HUD built from the game's own layout files
//! (`UI/Game/Navigator/navigator.xml`, `InfoBar/infobar.xml`,
//! `radar/radar.xml`) and their textures, so it looks like the original and
//! follows a mod's changes to them.

use std::collections::HashMap;

use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use oe_formats::emitter::xml_tags;
use oe_vfs::Vfs;

/// The original screen the layouts were made for.
pub const BASE_HEIGHT: f32 = 768.0;

#[derive(Clone, Debug, Default)]
pub struct Images {
    pub normal: Option<String>,
    pub over: Option<String>,
    pub pressed: Option<String>,
    pub on: Option<String>,
    pub disabled: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Button,
    Toggle,
    Bitmap,
    Text,
    Box,
}

#[derive(Clone, Debug)]
pub struct Element {
    pub id: String,
    pub kind: Kind,
    /// In dialog coordinates (boxes already added in).
    pub rect: Rect,
    pub images: Images,
    pub text: Option<String>,
    /// `imagecolor="00ff00:ff"`: tint of the picture.
    pub color: Option<Color32>,
    /// `texthalign`: "left", "center" or "right".
    pub align: Option<String>,
}

/// "rrggbb:aa" (or "rrggbb") as used by the layouts.
fn parse_color(s: &str) -> Option<Color32> {
    let (rgb, a) = s.split_once(':').unwrap_or((s, "ff"));
    let v = u32::from_str_radix(rgb.trim(), 16).ok()?;
    let a = u8::from_str_radix(a.trim(), 16).unwrap_or(255);
    Some(Color32::from_rgba_unmultiplied(
        (v >> 16) as u8,
        (v >> 8) as u8,
        v as u8,
        a,
    ))
}

#[derive(Clone, Debug, Default)]
pub struct Dialog {
    pub pos: Pos2,
    pub size: Vec2,
    /// In file order; the game draws later elements behind earlier ones.
    pub elements: Vec<Element>,
}

fn clean_path(p: &str) -> String {
    let p = p.trim();
    let p = p
        .strip_prefix("base:")
        .or_else(|| p.strip_prefix("mod:"))
        .unwrap_or(p);
    p.replace('\\', "/")
}

fn num(t: &oe_formats::emitter::Tag, k: &str) -> Option<f32> {
    t.f32(k)
}

impl Dialog {
    pub fn load(vfs: &Vfs, path: &str) -> Option<Dialog> {
        let data = vfs.read(path).ok()?;
        let text = oe_formats::modinfo::decode_text(&data);
        Some(Dialog::parse(&text))
    }

    pub fn parse(text: &str) -> Dialog {
        let mut d = Dialog::default();
        // offsets of the open boxes
        let mut stack: Vec<Vec2> = vec![Vec2::ZERO];
        // the button whose state images are being read
        let mut open: Option<usize> = None;
        for t in xml_tags(text) {
            let name = t.name.to_ascii_lowercase();
            if t.closing {
                match name.as_str() {
                    "box" => {
                        if stack.len() > 1 {
                            stack.pop();
                        }
                    }
                    "button" | "togglebutton" => open = None,
                    _ => {}
                }
                continue;
            }
            let base = *stack.last().unwrap();
            let rect = |t: &oe_formats::emitter::Tag| {
                let x = num(t, "x").unwrap_or(0.0);
                let y = num(t, "y").unwrap_or(0.0);
                let w = num(t, "width").unwrap_or(0.0);
                let h = num(t, "height").unwrap_or(0.0);
                Rect::from_min_size(Pos2::new(base.x + x, base.y + y), Vec2::new(w, h))
            };
            match name.as_str() {
                "dialog" => {
                    d.pos = Pos2::new(num(&t, "x").unwrap_or(0.0), num(&t, "y").unwrap_or(0.0));
                    d.size = Vec2::new(
                        num(&t, "width").unwrap_or(0.0),
                        num(&t, "height").unwrap_or(0.0),
                    );
                }
                "box" => {
                    let r = rect(&t);
                    d.elements.push(Element {
                        id: t.get("id").unwrap_or_default().to_string(),
                        kind: Kind::Box,
                        rect: r,
                        images: Images::default(),
                        text: None,
                        color: None,
                        align: None,
                    });
                    if !t.empty {
                        stack.push(r.min.to_vec2());
                    }
                }
                "button" | "togglebutton" => {
                    d.elements.push(Element {
                        id: t.get("id").unwrap_or_default().to_string(),
                        kind: if name == "button" {
                            Kind::Button
                        } else {
                            Kind::Toggle
                        },
                        rect: rect(&t),
                        images: Images::default(),
                        text: None,
                        color: None,
                        align: None,
                    });
                    open = (!t.empty).then_some(d.elements.len() - 1);
                }
                "normal" | "highlighted" | "pressed" | "true" | "disabled" => {
                    if let Some(i) = open {
                        let img = t.get("image").map(clean_path);
                        let e = &mut d.elements[i];
                        if e.text.is_none() {
                            e.text = t.get("text").map(str::to_string);
                        }
                        match name.as_str() {
                            "normal" => e.images.normal = img,
                            "highlighted" => e.images.over = img,
                            "pressed" => e.images.pressed = img,
                            "true" => e.images.on = img,
                            _ => e.images.disabled = img,
                        }
                    }
                }
                "staticbitmap" => {
                    let mut r = rect(&t);
                    let img = t.get("image").map(clean_path);
                    // no size given: the picture's own size (filled in later)
                    if r.width() == 0.0 {
                        r.max.x = r.min.x - 1.0;
                    }
                    d.elements.push(Element {
                        id: t.get("id").unwrap_or_default().to_string(),
                        kind: Kind::Bitmap,
                        rect: r,
                        images: Images {
                            normal: img,
                            ..Images::default()
                        },
                        text: None,
                        color: t.get("imagecolor").and_then(parse_color),
                        align: None,
                    });
                }
                "statictext" | "em3blinktext" => {
                    d.elements.push(Element {
                        id: t.get("id").unwrap_or_default().to_string(),
                        kind: Kind::Text,
                        rect: rect(&t),
                        images: Images::default(),
                        text: t.get("text").map(str::to_string),
                        color: None,
                        align: t.get("texthalign").map(str::to_lowercase),
                    });
                }
                _ => {}
            }
        }
        d
    }

    pub fn get(&self, id: &str) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }

    /// Elements with this id inside the box `parent` (boxes reuse ids).
    pub fn in_box(&self, parent: &str, id: &str) -> Option<&Element> {
        let b = self.get(parent)?;
        self.elements
            .iter()
            .find(|e| e.id == id && b.rect.contains(e.rect.center()))
    }
}

/// UI textures, loaded once.
#[derive(Default)]
pub struct UiTextures {
    cache: HashMap<String, Option<(egui::TextureHandle, Vec2)>>,
    /// The part of each texture that holds the picture (from the corner).
    content: HashMap<String, Vec2>,
}

/// Size of the picture inside a power-of-two texture: the box (from the
/// top-left corner) that holds every pixel that is not fully clear.
pub fn content_of(t: &oe_assets::Texture) -> Vec2 {
    let (w, h) = (t.width as usize, t.height as usize);
    let (mut mx, mut my) = (0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if t.rgba[(y * w + x) * 4 + 3] > 8 {
                mx = mx.max(x + 1);
                my = my.max(y + 1);
            }
        }
    }
    if mx == 0 || my == 0 {
        Vec2::new(w as f32, h as f32)
    } else {
        Vec2::new(mx as f32, my as f32)
    }
}

/// What the game shows of the large pictures of units: mods often leave
/// something in the rest.
pub fn portrait_part(t: &oe_assets::Texture) -> Vec2 {
    let shown = Vec2::new(110.0, 95.0) * (t.width as f32 / 128.0);
    match content_of(t) {
        c if t.width == t.height => c.min(shown),
        c => c,
    }
}

impl UiTextures {
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        vfs: &Vfs,
        path: &str,
    ) -> Option<(egui::TextureHandle, Vec2)> {
        let key = path.to_lowercase();
        if let Some(t) = self.cache.get(&key) {
            return t.clone();
        }
        let t = vfs
            .read(path)
            .ok()
            .and_then(|d| oe_assets::decode_texture(&d, path).ok())
            .map(|t| {
                let img = egui::ColorImage::from_rgba_unmultiplied(
                    [t.width as usize, t.height as usize],
                    &t.rgba,
                );
                let size = Vec2::new(t.width as f32, t.height as f32);
                self.content.insert(key.clone(), content_of(&t));
                (
                    ctx.load_texture(format!("ui/{key}"), img, egui::TextureOptions::LINEAR),
                    size,
                )
            });
        self.cache.insert(key, t.clone());
        t
    }

    /// The picture part of a loaded texture (see [`content_of`]).
    pub fn content(&self, path: &str) -> Option<Vec2> {
        self.content.get(&path.to_lowercase()).copied()
    }

    pub fn clear(&mut self) {
        self.cache.clear();
        self.content.clear();
    }
}

/// How a dialog sits on screen: its origin and scale.
#[derive(Clone, Copy)]
pub struct Place {
    pub origin: Pos2,
    pub scale: f32,
}

impl Place {
    pub fn rect(&self, r: Rect) -> Rect {
        Rect::from_min_size(
            self.origin + r.min.to_vec2() * self.scale,
            r.size() * self.scale,
        )
    }
}

/// What the app wants an element to look like this frame.
#[derive(Default, Clone)]
pub struct State {
    pub hidden: bool,
    pub on: bool,
    pub disabled: bool,
    /// Draw this picture instead (unit or command icon).
    pub picture: Option<egui::TextureHandle>,
    pub text: Option<String>,
    pub text_color: Option<Color32>,
    pub tooltip: Option<String>,
    /// Tint for the element's own picture (health bars).
    pub tint: Option<Color32>,
    /// The used part of `picture` (it may be padded).
    pub picture_content: Option<Vec2>,
    /// There is none of it now, but it can be clicked.
    pub faint: bool,
    /// How many there are, in the corner of the picture.
    pub badge: Option<String>,
    /// A small caption in the modern look (e.g. "Budget").
    pub caption: Option<&'static str>,
    /// Modern look: a drawn icon in this colour instead of the picture.
    pub glyph: Option<(&'static str, Color32)>,
    /// Modern look: the name under the picture.
    pub label: Option<String>,
    /// Modern look: colour of the button.
    pub fill: Option<Color32>,
    /// Modern look: text without a field behind it, over two lines.
    pub plain: bool,
}

#[derive(Default)]
pub struct Clicks {
    pub left: Vec<String>,
    pub right: Vec<String>,
    /// An element the pointer is over (for wheel scrolling and tooltips).
    pub hovered: Vec<String>,
}

const SKIP_DRAW: [&str; 1] = ["."];

/// The number in the corner of a button.
fn draw_badge(painter: &egui::Painter, tile: Rect, text: Option<&str>, scale: f32) {
    let Some(text) = text else { return };
    let font = egui::FontId::proportional((9.0 * scale).max(9.0));
    let text = painter.layout_no_wrap(text.to_string(), font, Color32::WHITE);
    let size = text.size() + Vec2::new(4.0, 0.0);
    let r = Rect::from_min_size(tile.right_bottom() - size, size);
    painter.rect_filled(r, 2.0, Color32::from_black_alpha(190));
    painter.galley(r.min + Vec2::new(2.0, 0.0), text, Color32::WHITE);
}

/// Draw a dialog and report clicks on its buttons. `state` says per element
/// id how it should look; ids it marks hidden are neither drawn nor clicked.
pub fn draw(
    ui: &mut egui::Ui,
    textures: &mut UiTextures,
    vfs: &Vfs,
    dialog: &Dialog,
    place: Place,
    key: &str,
    mut state: impl FnMut(&Element) -> State,
) -> Clicks {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    let mut clicks = Clicks::default();
    // back to front: the file lists the background last
    for (n, e) in dialog.elements.iter().enumerate().rev() {
        if e.kind == Kind::Box || SKIP_DRAW.contains(&e.id.as_str()) && e.kind != Kind::Button {
            continue;
        }
        let st = state(e);
        if st.hidden {
            continue;
        }
        let mut rect = e.rect;
        if e.kind == Kind::Bitmap && rect.width() < 0.0 {
            if let Some((_, size)) = e
                .images
                .normal
                .as_deref()
                .and_then(|p| textures.get(&ctx, vfs, p))
            {
                rect = Rect::from_min_size(rect.min, size);
            } else {
                continue;
            }
        }
        let screen = place.rect(rect);
        let mut response = None;
        if matches!(e.kind, Kind::Button | Kind::Toggle) && !st.disabled {
            let r = ui.interact(
                screen,
                ui.scope_id().with((key, n, &e.id)),
                egui::Sense::click(),
            );
            if r.hovered() {
                clicks.hovered.push(e.id.clone());
            }
            if r.clicked() {
                clicks.left.push(e.id.clone());
            }
            if r.secondary_clicked() {
                clicks.right.push(e.id.clone());
            }
            if let Some(t) = &st.tooltip {
                r.clone().on_hover_text(t);
            }
            response = Some(r);
        }
        let hovered = response.as_ref().is_some_and(|r| r.hovered());
        let down = response
            .as_ref()
            .is_some_and(|r| r.is_pointer_button_down_on());
        let img = &e.images;
        let path = if st.disabled {
            img.disabled.as_ref().or(img.normal.as_ref())
        } else if down {
            img.pressed
                .as_ref()
                .or(img.on.as_ref())
                .or(img.normal.as_ref())
        } else if st.on {
            img.on
                .as_ref()
                .or(img.pressed.as_ref())
                .or(img.normal.as_ref())
        } else if hovered {
            img.over.as_ref().or(img.normal.as_ref())
        } else {
            img.normal.as_ref()
        };
        // The game's pictures are padded to powers of two and drawn at their
        // own size from the element's corner (a 102x27 button sits in a
        // 128x32 texture). Only small fill textures (white4x4) are stretched.
        let frame = screen;
        let fit = |size: Vec2| {
            if size.x + 0.5 >= rect.width() && size.y + 0.5 >= rect.height() {
                Rect::from_min_size(screen.min, size * place.scale)
            } else {
                screen
            }
        };
        if let Some(pic) = &st.picture {
            let size = pic.resolution_vec2();
            let content = st.picture_content.unwrap_or(size);
            // mods have pictures much larger than their place
            let large = content.x > rect.width() * 1.3 || content.y > rect.height() * 1.3;
            let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            let (screen, part) = match large {
                true => (
                    fit_aspect(screen, content.x / content.y.max(1.0)),
                    uv_of(content, size),
                ),
                false => (fit(size), whole),
            };
            let tint = if st.disabled || st.faint {
                Color32::from_gray(110)
            } else if hovered || st.on {
                Color32::WHITE
            } else {
                Color32::from_gray(225)
            };
            painter.image(pic.id(), screen, part, tint);
            draw_badge(&painter, frame, st.badge.as_deref(), place.scale);
            if st.on {
                painter.rect_stroke(
                    frame.shrink(0.5),
                    2.0,
                    egui::Stroke::new(2.0, Color32::from_rgb(255, 220, 90)),
                    egui::StrokeKind::Inside,
                );
            } else if hovered {
                painter.rect_stroke(
                    frame.shrink(0.5),
                    2.0,
                    egui::Stroke::new(1.0, Color32::from_rgb(200, 230, 255)),
                    egui::StrokeKind::Inside,
                );
            }
        } else if let Some((tex, size)) = path.and_then(|p| textures.get(&ctx, vfs, p)) {
            let screen = fit(size);
            painter.image(
                tex.id(),
                screen,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                st.tint.or(e.color).unwrap_or(Color32::WHITE),
            );
        }
        let text = st.text.clone().or_else(|| e.text.clone());
        if let Some(t) = text {
            let size = (10.5 * place.scale).max(9.0);
            let color = st.text_color.unwrap_or(Color32::WHITE);
            let font = egui::FontId::new(size, egui::FontFamily::Proportional);
            let (anchor, pos) = if e.kind == Kind::Text {
                match e.align.as_deref() {
                    Some("left") => (
                        egui::Align2::LEFT_CENTER,
                        screen.left_center() + Vec2::new(4.0, 0.0),
                    ),
                    Some("center") => (egui::Align2::CENTER_CENTER, screen.center()),
                    _ => (
                        egui::Align2::RIGHT_CENTER,
                        screen.right_center() - Vec2::new(4.0, 0.0),
                    ),
                }
            } else {
                (egui::Align2::CENTER_CENTER, screen.center())
            };
            painter.text(
                pos + Vec2::new(1.0, 1.0),
                anchor,
                &t,
                font.clone(),
                Color32::BLACK,
            );
            painter.text(pos, anchor, &t, font, color);
        }
    }
    clicks
}

/// Colours of the modern look.
pub mod theme {
    use eframe::egui::Color32;
    pub const PANEL: Color32 = Color32::from_rgba_premultiplied(12, 16, 24, 230);
    pub const PANEL_EDGE: Color32 = Color32::from_rgba_premultiplied(40, 48, 62, 255);
    pub const TILE: Color32 = Color32::from_rgba_premultiplied(30, 36, 48, 235);
    pub const TILE_HOVER: Color32 = Color32::from_rgba_premultiplied(46, 56, 74, 240);
    pub const ACCENT: Color32 = Color32::from_rgb(64, 150, 255);
    pub const ACCENT_FILL: Color32 = Color32::from_rgba_premultiplied(26, 62, 108, 240);
    pub const TEXT: Color32 = Color32::from_rgb(235, 240, 248);
    pub const MUTED: Color32 = Color32::from_rgb(140, 152, 170);
}

fn uv_of(content: Vec2, size: Vec2) -> Rect {
    Rect::from_min_max(
        Pos2::ZERO,
        Pos2::new(
            (content.x / size.x.max(1.0)).min(1.0),
            (content.y / size.y.max(1.0)).min(1.0),
        ),
    )
}

/// `inner` shrunk to keep `aspect` (width / height), centred.
fn fit_aspect(inner: Rect, aspect: f32) -> Rect {
    let w = inner.width().min(inner.height() * aspect);
    let h = w / aspect.max(0.01);
    Rect::from_center_size(inner.center(), Vec2::new(w, h))
}

fn speed_glyph(painter: &egui::Painter, r: Rect, n: u8, color: Color32) {
    let c = r.center();
    let h = r.height() * 0.32;
    let tri = |x: f32| {
        vec![
            Pos2::new(x - h * 0.45, c.y - h),
            Pos2::new(x + h * 0.75, c.y),
            Pos2::new(x - h * 0.45, c.y + h),
        ]
    };
    match n {
        0 => {
            for dx in [-h * 0.45, h * 0.45] {
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(c.x + dx, c.y), Vec2::new(h * 0.5, h * 2.0)),
                    1.0,
                    color,
                );
            }
        }
        _ => {
            let k = n as f32;
            for i in 0..n {
                let x = c.x + (i as f32 - (k - 1.0) / 2.0) * h * 1.1;
                painter.add(egui::Shape::convex_polygon(
                    tri(x),
                    color,
                    egui::Stroke::NONE,
                ));
            }
        }
    }
}

fn chevron(painter: &egui::Painter, r: Rect, up: bool, color: Color32) {
    let c = r.center();
    let w = r.height() * 0.45;
    let dy = if up { -w * 0.35 } else { w * 0.35 };
    painter.line_segment(
        [Pos2::new(c.x - w, c.y - dy), Pos2::new(c.x, c.y + dy)],
        egui::Stroke::new(1.8, color),
    );
    painter.line_segment(
        [Pos2::new(c.x, c.y + dy), Pos2::new(c.x + w, c.y - dy)],
        egui::Stroke::new(1.8, color),
    );
}

/// The same layout, drawn in a modern flat look: panels behind the groups
/// of controls (`panels`, in dialog coordinates), rounded tiles for
/// buttons, the game's pictures cropped to what they show.
#[allow(clippy::too_many_arguments)]
pub fn draw_modern(
    ui: &mut egui::Ui,
    textures: &mut UiTextures,
    vfs: &Vfs,
    dialog: &Dialog,
    place: Place,
    key: &str,
    panels: &[Rect],
    mut state: impl FnMut(&Element) -> State,
) -> Clicks {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    let s = place.scale;
    let radius = 6.0 * s;
    for p in panels {
        let r = place.rect(*p);
        painter.rect_filled(
            r.translate(Vec2::new(0.0, 2.0 * s)),
            radius + 2.0,
            Color32::from_black_alpha(70),
        );
        painter.rect(
            r,
            radius + 2.0,
            theme::PANEL,
            egui::Stroke::new(1.0, theme::PANEL_EDGE),
            egui::StrokeKind::Inside,
        );
    }
    let mut clicks = Clicks::default();
    let font = |px: f32| egui::FontId::new((px * s).max(9.0), egui::FontFamily::Proportional);
    // front-to-back order does not matter here: nothing overlaps
    for (n, e) in dialog.elements.iter().enumerate() {
        if e.kind == Kind::Box {
            continue;
        }
        let path = e.images.normal.clone().unwrap_or_default().to_lowercase();
        // the old backdrops and frames are replaced by the panels
        if e.kind == Kind::Bitmap
            && (path.contains("background")
                || path.contains("textarea")
                || path.contains("black4x4"))
            && e.id != "selected"
        {
            continue;
        }
        let st = state(e);
        if st.hidden {
            continue;
        }
        let screen = place.rect(e.rect);
        if screen.width() <= 0.0 || screen.height() <= 0.0 {
            continue;
        }
        let mut response = None;
        if matches!(e.kind, Kind::Button | Kind::Toggle) && !st.disabled {
            let r = ui.interact(
                screen,
                ui.scope_id().with((key, n, &e.id)),
                egui::Sense::click(),
            );
            if r.hovered() {
                clicks.hovered.push(e.id.clone());
            }
            if r.clicked() {
                clicks.left.push(e.id.clone());
            }
            if r.secondary_clicked() {
                clicks.right.push(e.id.clone());
            }
            if let Some(t) = &st.tooltip {
                r.clone().on_hover_text(t);
            }
            response = Some(r);
        }
        let hovered = response.as_ref().is_some_and(|r| r.hovered());
        let down = response
            .as_ref()
            .is_some_and(|r| r.is_pointer_button_down_on());
        let text = st.text.clone().or_else(|| e.text.clone());
        match e.kind {
            Kind::Button | Kind::Toggle => {
                if e.id == "btnOpen" || e.id == "btnClose" {
                    let pill =
                        Rect::from_center_size(screen.center(), Vec2::new(46.0 * s, 12.0 * s));
                    painter.rect_filled(
                        pill,
                        6.0 * s,
                        if hovered {
                            theme::TILE_HOVER
                        } else {
                            theme::TILE
                        },
                    );
                    chevron(&painter, pill, e.id == "btnOpen", theme::TEXT);
                    continue;
                }
                let fill = if let Some(c) = st.fill {
                    c.gamma_multiply(match (st.disabled, st.on || hovered) {
                        (true, _) => 0.25,
                        (_, true) => 1.0,
                        _ => 0.82,
                    })
                } else if st.on || down {
                    theme::ACCENT_FILL
                } else if hovered {
                    theme::TILE_HOVER
                } else {
                    theme::TILE
                };
                let edge = if st.on && st.fill.is_some() {
                    egui::Stroke::new(2.0, Color32::WHITE)
                } else if st.on {
                    egui::Stroke::new(1.5, theme::ACCENT)
                } else {
                    egui::Stroke::new(
                        1.0,
                        Color32::from_white_alpha(if hovered { 40 } else { 14 }),
                    )
                };
                let tile = screen.shrink(0.5);
                painter.rect(tile, 4.0 * s, fill, edge, egui::StrokeKind::Inside);
                let dim = if st.disabled || st.faint {
                    Color32::from_gray(90)
                } else {
                    Color32::WHITE
                };
                // the name goes below the picture
                let mut art = tile.shrink(3.0 * s);
                if let Some(l) = &st.label {
                    // a second row where one is not enough
                    let one = shortened(&painter, l, font(10.5), theme::TEXT, art.width(), 1);
                    let rows = match one.elided && tile.height() > 56.0 * s {
                        true => 2,
                        false => 1,
                    };
                    let color = if dim == Color32::WHITE {
                        theme::TEXT
                    } else {
                        theme::MUTED
                    };
                    let g = shortened(&painter, l, font(10.5), color, art.width(), rows);
                    let line = g.size().y / g.rows.len().max(1) as f32;
                    let room = line * rows as f32;
                    let y = art.bottom() - (room + g.size().y) * 0.5;
                    painter.galley(Pos2::new(art.center().x, y), g, color);
                    art.max.y -= room + 1.0 * s;
                }
                if let Some((icon, c)) = st.glyph {
                    let c = if st.on { Color32::WHITE } else { c };
                    let c = match st.disabled || st.faint {
                        true => c.gamma_multiply(0.35),
                        false => c,
                    };
                    let most = Vec2::splat(30.0 * s).min(art.size());
                    let r = Rect::from_center_size(art.center(), most);
                    crate::glyphs::draw(&painter, r, icon, c);
                    draw_badge(&painter, tile, st.badge.as_deref(), s);
                } else if let Some(sp) =
                    e.id.strip_prefix("btnSpeed")
                        .and_then(|x| x.parse::<u8>().ok())
                {
                    speed_glyph(
                        &painter,
                        tile,
                        sp,
                        if st.on { Color32::WHITE } else { theme::TEXT },
                    );
                } else if let Some(pic) = &st.picture {
                    let size = pic.resolution_vec2();
                    let content = st.picture_content.unwrap_or(size);
                    let r = fit_aspect(art, content.x / content.y.max(1.0));
                    painter.image(pic.id(), r, uv_of(content, size), dim);
                    draw_badge(&painter, tile, st.badge.as_deref(), s);
                } else if text.is_none() {
                    if let Some(p) = &e.images.normal {
                        if let Some((tex, size)) = textures.get(&ctx, vfs, p) {
                            let content = textures.content(p).unwrap_or(size);
                            let r = fit_aspect(art, content.x / content.y.max(1.0));
                            painter.image(tex.id(), r, uv_of(content, size), dim);
                        }
                    }
                }
                if let Some(t) = text {
                    let color = st.text_color.unwrap_or(theme::TEXT);
                    painter.text(
                        tile.center(),
                        egui::Align2::CENTER_CENTER,
                        t,
                        font(11.0),
                        color,
                    );
                }
            }
            Kind::Text if st.plain => {
                if let Some(t) = text {
                    let color = st.text_color.unwrap_or(theme::TEXT);
                    let g = shortened(&painter, &t, font(12.0), color, screen.width(), 2);
                    let y = screen.center().y - g.size().y * 0.5;
                    painter.galley(Pos2::new(screen.center().x, y), g, color);
                }
            }
            Kind::Text => {
                let chip = screen.expand2(Vec2::new(0.0, 1.0 * s));
                painter.rect_filled(chip, 4.0 * s, theme::TILE);
                if let Some(c) = st.caption {
                    painter.text(
                        chip.left_center() + Vec2::new(6.0 * s, 0.0),
                        egui::Align2::LEFT_CENTER,
                        c,
                        font(9.0),
                        theme::MUTED,
                    );
                }
                if let Some(t) = text {
                    let (anchor, pos) = match (e.align.as_deref(), st.caption) {
                        (Some("left"), None) => (
                            egui::Align2::LEFT_CENTER,
                            chip.left_center() + Vec2::new(8.0 * s, 0.0),
                        ),
                        (Some("center"), None) => (egui::Align2::CENTER_CENTER, chip.center()),
                        _ => (
                            egui::Align2::RIGHT_CENTER,
                            chip.right_center() - Vec2::new(6.0 * s, 0.0),
                        ),
                    };
                    painter.text(
                        pos,
                        anchor,
                        t,
                        font(11.0),
                        st.text_color.unwrap_or(theme::TEXT),
                    );
                }
            }
            Kind::Bitmap => {
                if let Some(pic) = &st.picture {
                    painter.rect_filled(screen, 4.0 * s, theme::TILE);
                    let size = pic.resolution_vec2();
                    let content = st.picture_content.unwrap_or(size);
                    let r = fit_aspect(screen.shrink(3.0 * s), content.x / content.y.max(1.0));
                    painter.image(pic.id(), r, uv_of(content, size), Color32::WHITE);
                } else if let Some(c) = st.tint.or(e.color) {
                    // state bars and the like: a rounded bar
                    painter.rect_filled(screen, screen.width().min(screen.height()) * 0.5, c);
                } else if e.id == "selected" {
                    painter.rect_filled(screen, 4.0 * s, theme::TILE);
                } else if let Some(p) = &e.images.normal {
                    if let Some((tex, size)) = textures.get(&ctx, vfs, p) {
                        let content = textures.content(p).unwrap_or(size);
                        let r = Rect::from_min_size(screen.min, content * s);
                        painter.image(tex.id(), r, uv_of(content, size), Color32::WHITE);
                    }
                }
                if let Some(t) = text {
                    painter.text(
                        screen.center(),
                        egui::Align2::CENTER_CENTER,
                        t,
                        font(11.0),
                        theme::TEXT,
                    );
                }
            }
            Kind::Box => {}
        }
    }
    clicks
}

/// Text in the middle of `wide`, cut off after so many rows.
fn shortened(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: Color32,
    wide: f32,
    rows: usize,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, wide);
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    job.halign = egui::Align::Center;
    painter.layout_job(job)
}

/// Draw in the chosen look (`modern` or the original).
#[allow(clippy::too_many_arguments)]
pub fn draw_any(
    modern: bool,
    ui: &mut egui::Ui,
    textures: &mut UiTextures,
    vfs: &Vfs,
    dialog: &Dialog,
    place: Place,
    key: &str,
    panels: &[Rect],
    state: impl FnMut(&Element) -> State,
) -> Clicks {
    if modern {
        draw_modern(ui, textures, vfs, dialog, place, key, panels, state)
    } else {
        draw(ui, textures, vfs, dialog, place, key, state)
    }
}
