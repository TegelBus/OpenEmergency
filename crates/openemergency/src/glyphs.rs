//! Icons of the modern look, drawn as lines, and short names for the
//! commands. What is not in the list keeps the picture of the game or mod.

use eframe::egui::{self, Color32, Pos2, Rect};

/// On a field of 24 by 24. M, L: move and line to; C: curve; Z: close;
/// O: circle (middle, radius).
const ICONS: &[(&str, &str)] = &[
    ("fire", "M12 3 C13 6.5 17 8.5 17 13 C17 16 15 18 12 18 C9 18 7 16 7 13 C7 11 8 9.8 9 8.8 C9.4 10.3 10 10.8 10.8 11 C10.5 8 11 5 12 3 Z M9 21 L15 21"),
    ("police", "M12 3 L19 5.5 L19 11 C19 15.500 16 19 12 21 C8 19 5 15.5 5 11 L5 5.5 Z M12 8 L13.2 10.6 L16 11 L14 13 L14.5 15.800 L12 14.4 L9.5 15.8 L10 13 L8 11 L10.8 10.6 Z"),
    ("ambulance", "M12 4 L12 20 M5 8 L19 16 M19 8 L5 16"),
    ("wrench", "M14.5 6.5 C12 5.5 8.5 8 9.5 11.5 L4 17 L7 20 L12.5 14.5 C16 15.5 18.5 12 17.5 9.5 L15 12 L12 9 Z"),
    ("out", "M13 4 L4 4 L4 20 L13 20 M10 12 L20 12 M17 9 L20 12 L17 15"),
    ("in", "M11 4 L20 4 L20 20 L11 20 M3 12 L14 12 M11 9 L14 12 L11 15"),
    ("go", "M12 21 C8 16 6 13 6 10 C6 6.5 8.500 4 12 4 C15.5 4 18 6.5 18 10 C18 13 16 16 12 21 Z O12 10 2.2"),
    ("hose", "O9 11 6 O9 11 2.5 M15 11 L15 19 L21 19"),
    ("plug", "O7 12 3.5 M10.5 12 L14 12 M14 8 L14 16 L20 16 L20 8 Z"),
    ("extinguisher", "M9 9 L15 9 L15 21 L9 21 Z M12 9 L12 5 M7 6 L12 5 L16 3.500 M7 6 L6 10"),
    ("drop", "M12 3 C15 8 18 11 18 15 C18 18.5 15.500 21 12 21 C8.5 21 6 18.5 6 15 C6 11 9 8 12 3 Z"),
    ("shears", "O6 7 2.5 O6 17 2.5 M8 8.5 L20 17 M8 15.5 L20 7"),
    ("axe", "M6 21 L15 6 M13 4 C16 4 19 6 20 9 L16 10 L12 7 Z"),
    ("saw", "M3 9 L10 9 L10 16 L3 16 Z M10 11 L20 11 L21.5 12.5 L20 14 L10 14 M5 9 L5 6 L9 6"),
    ("pad", "M3 13 L21 13 L21 20 L3 20 Z M12 3 L12 9 M9.5 7 L12 9.5 L14.5 7"),
    ("light", "M6 17 L6 13 C6 9.5 8.5 7 12 7 C15.5 7 18 9.5 18 13 L18 17 M4 20 L20 20 L20 17 L4 17 Z M12 4 L12 2.5 M5 7 L3.800 6 M19 7 L20.2 6"),
    ("siren", "M4 10 L4 14 L8 14 L13 18 L13 6 L8 10 Z M16 9 C17.5 10.5 17.5 13.5 16 15 M18.5 6.5 C21.5 9.5 21.5 14.5 18.5 17.5"),
    ("warn", "M12 4 L21 20 L3 20 Z M12 10 L12 14.5 M12 17 L12 17.3"),
    ("lamp", "M8 3 L16 3 L18 9 L6 9 Z M12 9 L12 21 M8 21 L16 21"),
    ("home", "M4 11 L12 4 L20 11 L20 20 L15 20 L15 14 L9 14 L9 20 L4 20 Z"),
    ("ladder", "M6 21 L12 3 M12 21 L18 3 M8 15.5 L14 15.5 M9.700 10.5 L15.7 10.5 M11.3 5.5 L17.3 5.5"),
    ("legs", "M4 8 L20 8 L20 13 L4 13 Z M7 13 L4 20 M2.5 20 L6 20 M17 13 L20 20 M18 20 L21.5 20"),
    ("door", "M6 21 L6 3 L18 3 L18 21 M3 21 L21 21 M14.5 12 L14.5 12.5"),
    ("people", "O8 8 3 O16.5 9 2.5 M2.5 19 C3 15.500 5 13.5 8 13.5 C11 13.5 13 15.5 13.5 19 M15 14 C18.5 13.5 21 15.5 21.5 19"),
    ("person", "O12 7.5 3.5 M5 20 C5.5 16 8.5 14 12 14 C15.5 14 18.500 16 19 20"),
    ("barrier", "M3 8 L21 8 L21 13 L3 13 Z M6 13 L6 20 M18 13 L18 20 M8 13 L11 8 M14 13 L17 8"),
    ("cuffs", "O7 14 4 O17 14 4 M9.5 10.800 L11.5 8.5 L12.500 8.5 L14.5 10.8"),
    ("talk", "M4 5 L20 5 L20 16 L11 16 L7 20 L7 16 L4 16 Z M8 9 L16 9 M8 12 L13 12"),
    ("wave", "M3 12 L15 12 M11 7.5 L15.5 12 L11 16.5 M19 5 L19 19"),
    ("stop", "M8 3 L16 3 L21 8 L21 16 L16 21 L8 21 L3 16 L3 8 Z M8 12 L16 12"),
    ("turn", "M7 20 L7 9 C7 6 9 4 12 4 C15 4 17 6 17 9 L17 16 M13.5 13 L17 16.500 L20.5 13"),
    ("aim", "O12 12 6 M12 3 L12 8 M12 16 L12 21 M3 12 L8 12 M16 12 L21 12"),
    ("shield", "M12 3 L19 5.5 L19 11 C19 15.5 16 19 12 21 C8 19 5 15.5 5 11 L5 5.5 Z"),
    ("heal", "M9 4 L15 4 L15 9 L20 9 L20 15 L15 15 L15 20 L9 20 L9 15 L4 15 L4 9 L9 9 Z"),
    ("pulse", "M2.5 12 L7 12 L9.5 6 L13 18 L15.5 12 L21.5 12"),
    ("stretcher", "M2.5 9 L6 9 L8 12 L21.5 12 M8 12 L16 19 M16 12 L8 19 O7 20 1.3 O17 20 1.3"),
    ("case", "M3 8 L21 8 L21 19 L3 19 Z M9 8 L9 5 L15 5 L15 8 M12 11 L12 16 M9.5 13.5 L14.5 13.5"),
    ("suit", "M8 3 L4 6 L5.5 10 L7.5 9 L7.500 21 L16.5 21 L16.5 9 L18.5 10 L20 6 L16 3 C15 5.5 9 5.5 8 3 Z"),
    ("mask", "M5 8 C8 5 16 5 19 8 L18 14 C16 18 8 18 6 14 Z O12 14 2.300 M8 10 L10.500 10 M13.5 10 L16 10"),
    ("box", "M4 8 L12 4 L20 8 L20 17 L12 21 L4 17 Z M4 8 L12 12 L20 8 M12 12 L12 21"),
    ("hook", "M12 3 L12 9 M12 9 C16 10 17.5 12 17.5 14.500 C17.5 18 15 20.5 12 20.5 C9 20.5 6.5 18.500 6.5 15.5"),
    ("hand", "M8 13 L8 6 M11 12 L11 4 M14 12 L14 5 M17 13 L17 7.500 M17 12 L17 16 C17 19 15 21 12.5 21 C9 21 7 18.500 4.5 14 L8 14"),
    ("rope", "O6 6 3 M8 8 L16 16 O18 18 3"),
    ("dog", "O12 15.5 3.5 O6 11 1.6 O10 7 1.6 O14 7 1.6 O18 11 1.6"),
    ("heli", "M4 5 L20 5 M12 5 L12 8 M6 13 C6 10 8 8 12 8 C16 8 17 11 17 13 L17 15 L8 15 C7 15 6 14 6 13 Z M17 12 L22 10 M7 19 L18 19 M10 15 L10 19 M15 15 L15 19"),
    ("cone", "M4 20 L20 20 M7 20 L11 4 L13 4 L17 20 M9 12.500 L15 12.5 M8 16.5 L16 16.5"),
    ("garage", "M3 21 L3 9 L12 4 L21 9 L21 21 M7 21 L7 12 L17 12 L17 21 M7 15 L17 15 M7 18 L17 18"),
    ("boat", "M3 14 L21 14 L18 19 L6 19 Z M12 14 L12 4 L18 11 L12 11"),
    ("search", "O10 10 6 M14.5 14.500 L21 21"),
    ("vehicle", "M3 16 L3 12 L6 7 L15 7 L19 12 L21 13 L21 16 Z M3 12 L19 12 O7.500 17 1.8 O16.5 17 1.8"),
    ("park", "M4 4 L20 4 L20 20 L4 20 Z M9.5 17 L9.5 7.5 L13 7.5 C16.500 7.5 16.5 13 13 13 L9.5 13"),
    ("camera", "M3 8 L7 8 L9 5 L15 5 L17 8 L21 8 L21 19 L3 19 Z O12 13 3.5"),
];

/// What kind of thing a command is, for the colour of its icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Plain,
    Gear,
    Care,
    Force,
    Home,
}

impl Tone {
    pub fn color(self) -> Color32 {
        match self {
            Tone::Plain => Color32::from_rgb(127, 180, 255),
            Tone::Gear => Color32::from_rgb(255, 146, 128),
            Tone::Care => Color32::from_rgb(255, 214, 102),
            Tone::Force => Color32::from_rgb(178, 160, 255),
            Tone::Home => Color32::from_rgb(111, 220, 154),
        }
    }
}

use Tone::{Care, Force, Gear, Home, Plain};

/// Pictures of commands by file name: icon, kind, short name in English and
/// in Dutch. `*` at the end: whatever begins like that.
const COMMANDS: &[(&str, &str, Tone, &str, &str)] = &[
    ("emptycar", "out", Plain, "Crew out", "Uitstappen"),
    ("moveto", "go", Plain, "Move", "Ga naar"),
    ("getfirehose", "hose", Gear, "Hose", "Slang"),
    ("attachfirehose", "plug", Gear, "Connect", "Aansluiten"),
    ("attachefirehose", "plug", Gear, "Connect", "Aansluiten"),
    ("removefirehose", "plug", Gear, "Disconnect", "Afkoppelen"),
    (
        "getextinguisher",
        "extinguisher",
        Gear,
        "Extinguisher",
        "Blusser",
    ),
    ("extinguish", "drop", Gear, "Extinguish", "Blussen"),
    ("cool", "drop", Gear, "Cool", "Koelen"),
    ("getshears", "shears", Gear, "Cutter", "Schaar"),
    ("useshears", "shears", Gear, "Cut open", "Knippen"),
    ("getaxe", "axe", Gear, "Axe", "Bijl"),
    ("useaxe", "axe", Gear, "Break in", "Openbreken"),
    ("getchainsaw", "saw", Gear, "Chainsaw", "Zaag"),
    ("usechainsaw", "saw", Gear, "Saw", "Zagen"),
    ("getjumppad", "pad", Gear, "Jump pad", "Kussen"),
    ("usejumppad", "pad", Gear, "Set up pad", "Neerleggen"),
    ("blauw", "light", Plain, "Blue lights", "Zwaailicht"),
    ("gelblicht", "light", Care, "Beacon", "Geel licht"),
    ("siren*", "siren", Plain, "Siren", "Sirene"),
    ("autosiren*", "siren", Plain, "Auto siren", "Autosirene"),
    ("warning*", "warn", Care, "Hazards", "Alarmlicht"),
    ("belichting*", "lamp", Care, "Lights", "Verlichting"),
    ("light*", "lamp", Care, "Lights", "Verlichting"),
    ("gohome", "home", Home, "Go home", "Naar huis"),
    ("enterbasket", "ladder", Gear, "Basket", "In de bak"),
    ("basketup", "ladder", Gear, "Ladder up", "Ladder uit"),
    ("basketdown", "ladder", Gear, "Ladder down", "Ladder in"),
    ("install", "legs", Gear, "Set up", "Opstellen"),
    ("deinstall", "legs", Gear, "Pack up", "Inpakken"),
    ("entercar", "in", Plain, "Get in", "Instappen"),
    ("enterhouse", "door", Plain, "Go inside", "Naar binnen"),
    ("scouthouse", "search", Plain, "Search", "Doorzoeken"),
    ("evacuate*", "people", Plain, "Evacuate", "Ontruimen"),
    ("getroadblock", "barrier", Force, "Barrier", "Hek"),
    ("useroadblock", "barrier", Force, "Block road", "Afzetten"),
    ("arrest", "cuffs", Force, "Arrest", "Aanhouden"),
    ("releasearrested", "cuffs", Force, "Release", "Vrijlaten"),
    ("askperson", "talk", Force, "Question", "Ondervragen"),
    ("negotiate", "talk", Force, "Negotiate", "Praten"),
    ("sendpeople", "wave", Force, "Send away", "Wegsturen"),
    ("driveawayperson", "wave", Force, "Lead away", "Wegleiden"),
    ("haltvehicle", "stop", Force, "Stop cars", "Verkeer stop"),
    ("halt", "stop", Force, "Halt", "Halt"),
    ("stop", "stop", Force, "Stop", "Stop"),
    ("redirect", "turn", Force, "Redirect", "Omleiden"),
    ("drawweapon", "aim", Force, "Draw gun", "Wapen"),
    ("holsterweapon", "aim", Force, "Holster", "Wapen weg"),
    ("shoot", "aim", Force, "Shoot", "Schieten"),
    ("aim", "aim", Force, "Aim", "Richten"),
    ("aimend", "aim", Force, "Lower gun", "Laten zakken"),
    ("shield", "shield", Force, "Shield", "Schild"),
    ("follow", "go", Plain, "Follow", "Volgen"),
    ("patrol", "go", Plain, "Patrol", "Patrouille"),
    ("heal", "heal", Care, "Treat", "Behandelen"),
    ("checkvictim", "search", Care, "Examine", "Onderzoeken"),
    ("monitor", "pulse", Care, "Monitor", "Monitor"),
    ("reanimatie*", "pulse", Care, "Revive", "Reanimeren"),
    ("brancard*", "stretcher", Care, "Stretcher", "Brancard"),
    ("liftperson", "stretcher", Care, "Pick up", "Oppakken"),
    ("drop", "stretcher", Care, "Put down", "Neerleggen"),
    ("koffer", "case", Care, "Case", "Koffer"),
    ("putintocar", "in", Plain, "Put in car", "Inladen"),
    ("putintent", "in", Care, "To the tent", "Naar tent"),
    ("unloadperson", "out", Care, "Unload", "Uitladen"),
    ("masker*", "mask", Gear, "Mask", "Masker"),
    ("clothes", "suit", Plain, "Clothes", "Kleding"),
    ("geenkleren", "suit", Plain, "Own clothes", "Omkleden"),
    ("duiker", "mask", Gear, "Dive suit", "Duikpak"),
    ("dive", "mask", Gear, "Dive", "Duiken"),
    ("gowache", "park", Home, "Park", "Parkeren"),
    ("park*", "park", Home, "Park", "Parkeren"),
    ("get", "box", Gear, "Equipment", "Uitrusting"),
    ("repair", "wrench", Gear, "Repair", "Repareren"),
    ("use", "hand", Plain, "Operate", "Bedienen"),
    ("liftwithcrane", "hook", Gear, "Lift", "Optakelen"),
    ("uploadvehicle", "hook", Gear, "Load", "Opladen"),
    ("unloadvehicle", "hook", Gear, "Unload", "Lossen"),
    ("wlfloadup", "hook", Gear, "Load", "Opladen"),
    ("wlfunload", "hook", Gear, "Unload", "Lossen"),
    ("senddog", "dog", Force, "Send dog", "Hond zoek"),
    ("calldog", "dog", Force, "Call dog", "Hond terug"),
    ("flytolanding", "heli", Plain, "Land", "Landen"),
    ("letdownengineer", "rope", Plain, "Winch down", "Man omlaag"),
    ("liftpersonrope", "rope", Care, "Winch up", "Ophijsen"),
    ("wateron", "drop", Gear, "Water on", "Water aan"),
    ("wateroff", "drop", Gear, "Water off", "Water uit"),
    ("stopusecannon", "drop", Gear, "Stop water", "Water uit"),
    ("traffic*", "cone", Force, "Cones", "Pionnen"),
    ("garagedoor*", "garage", Plain, "Garage", "Garagedeur"),
];

/// How a command shows in the modern look, by the file name of its picture.
pub fn command(picture: &str, dutch: bool) -> Option<(&'static str, Tone, &'static str)> {
    let name = picture.to_lowercase();
    let fits = |k: &str| match k.strip_suffix('*') {
        Some(start) => name.starts_with(start),
        None => name == k,
    };
    let c = COMMANDS.iter().find(|c| fits(c.0))?;
    Some((c.1, c.2, if dutch { c.4 } else { c.3 }))
}

/// Is Dutch one of the languages of whoever uses this computer?
pub fn dutch() -> bool {
    let of = |v: &str| std::env::var(v).is_ok_and(|l| l.starts_with("nl"));
    of("LC_ALL") || of("LANG") || listed()
}

/// Is it in the list of languages of the system?
#[cfg(target_os = "macos")]
fn listed() -> bool {
    let all = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output();
    all.is_ok_and(|o| {
        let all = String::from_utf8_lossy(&o.stdout).into_owned();
        all.split(['"', ' ', '\n']).any(|l| l.starts_with("nl"))
    })
}

#[cfg(not(target_os = "macos"))]
fn listed() -> bool {
    false
}

/// The lines of an icon: points on the field, and whether it is closed.
fn lines(icon: &str) -> Vec<(Vec<[f32; 2]>, bool)> {
    let Some((_, path)) = ICONS.iter().find(|i| i.0 == icon) else {
        return Vec::new();
    };
    let mut out: Vec<(Vec<[f32; 2]>, bool)> = Vec::new();
    let mut words = path.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let (what, first) = word.split_at(1);
        let mut n: Vec<f32> = first.parse().into_iter().collect();
        while let Some(v) = words.peek().and_then(|w| w.parse().ok()) {
            n.push(v);
            words.next();
        }
        match (what, &n[..]) {
            ("M", [x, y]) => out.push((vec![[*x, *y]], false)),
            ("L", [x, y]) => {
                if let Some(l) = out.last_mut() {
                    l.0.push([*x, *y]);
                }
            }
            ("C", [ax, ay, bx, by, x, y]) => {
                if let Some(l) = out.last_mut() {
                    let [sx, sy] = l.0[l.0.len() - 1];
                    for i in 1..=8 {
                        let t = i as f32 / 8.0;
                        let u = 1.0 - t;
                        let at = |s: f32, a: f32, b: f32, e: f32| {
                            u * u * u * s
                                + 3.0 * u * u * t * a
                                + 3.0 * u * t * t * b
                                + t * t * t * e
                        };
                        l.0.push([at(sx, *ax, *bx, *x), at(sy, *ay, *by, *y)]);
                    }
                }
            }
            ("Z", []) => {
                if let Some(l) = out.last_mut() {
                    l.1 = true;
                }
            }
            ("O", [x, y, r]) => {
                let round = (0..20).map(|i| {
                    let (s, c) = (i as f32 / 20.0 * std::f32::consts::TAU).sin_cos();
                    [x + r * c, y + r * s]
                });
                out.push((round.collect(), true));
            }
            _ => debug_assert!(false, "icon {icon}: {word} {n:?}"),
        }
    }
    out
}

/// Draw an icon in the middle of `r`.
pub fn draw(painter: &egui::Painter, r: Rect, icon: &str, color: Color32) {
    let size = r.width().min(r.height());
    let k = size / 24.0;
    let corner = r.center() - egui::vec2(size, size) * 0.5;
    let stroke = egui::Stroke::new((1.8 * k).max(1.2), color);
    for (points, closed) in lines(icon) {
        let points: Vec<Pos2> = points
            .iter()
            .map(|p| corner + egui::vec2(p[0], p[1]) * k)
            .collect();
        painter.add(match closed {
            true => egui::Shape::closed_line(points, stroke),
            false => egui::Shape::line(points, stroke),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_can_be_drawn() {
        for (name, _) in ICONS {
            let all = lines(name);
            assert!(!all.is_empty(), "{name}");
            for p in all.iter().flat_map(|l| &l.0) {
                assert!(p.iter().all(|v| (0.0..=24.0).contains(v)), "{name} {p:?}");
            }
        }
        for c in COMMANDS {
            assert!(ICONS.iter().any(|i| i.0 == c.1), "{} has no {}", c.0, c.1);
        }
    }

    #[test]
    fn commands_by_their_picture() {
        assert_eq!(command("GetFirehose", true).unwrap().2, "Slang");
        assert_eq!(command("sirensnel", false).unwrap().0, "siren");
        assert_eq!(command("aimend", false).unwrap().2, "Lower gun");
        assert!(command("send_tas", true).is_none());
    }
}
