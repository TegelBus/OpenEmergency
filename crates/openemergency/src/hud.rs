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
                (
                    ctx.load_texture(format!("ui/{key}"), img, egui::TextureOptions::LINEAR),
                    size,
                )
            });
        self.cache.insert(key, t.clone());
        t
    }

    pub fn clear(&mut self) {
        self.cache.clear();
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
}

#[derive(Default)]
pub struct Clicks {
    pub left: Vec<String>,
    pub right: Vec<String>,
    /// An element the pointer is over (for wheel scrolling and tooltips).
    pub hovered: Vec<String>,
}

const SKIP_DRAW: [&str; 1] = ["."];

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
            let screen = fit(pic.resolution_vec2());
            let tint = if st.disabled {
                Color32::from_gray(110)
            } else if hovered || st.on {
                Color32::WHITE
            } else {
                Color32::from_gray(225)
            };
            painter.image(
                pic.id(),
                screen,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                tint,
            );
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
