//! Particle effects: `Emitters/*.xml` (UTF-16 XML, one `<layer>` per
//! particle stream) and the small flat XML files in `Specs/`.

use std::collections::HashMap;

/// A tag with its attributes, as found by [`xml_tags`].
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub name: String,
    pub attrs: HashMap<String, String>,
    /// `</name>` rather than an opening or empty tag.
    pub closing: bool,
    /// `<name … />`: opens and closes at once.
    pub empty: bool,
}

impl Tag {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.attrs
            .get(&key.to_ascii_lowercase())
            .map(String::as_str)
    }
    pub fn f32(&self, key: &str) -> Option<f32> {
        self.get(key)?.trim().parse().ok()
    }
    pub fn f32_or(&self, key: &str, default: f32) -> f32 {
        self.f32(key).unwrap_or(default)
    }
}

/// Every tag in a (small, well-formed enough) XML document, in order.
/// Attribute names are lower-cased. Comments and `<?…?>` are skipped.
pub fn xml_tags(text: &str) -> Vec<Tag> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        if text[i..].starts_with("<!--") {
            i = text[i..].find("-->").map_or(b.len(), |e| i + e + 3);
            continue;
        }
        let Some(end) = text[i..].find('>').map(|e| i + e) else {
            break;
        };
        let inner = text[i + 1..end].trim();
        i = end + 1;
        if inner.starts_with('?') || inner.starts_with('!') {
            continue;
        }
        let closing = inner.starts_with('/');
        let empty = inner.ends_with('/');
        let inner = inner.trim_start_matches('/').trim_end_matches('/').trim();
        let name_end = inner
            .find(|c: char| c.is_whitespace())
            .unwrap_or(inner.len());
        let name = inner[..name_end].to_string();
        let mut attrs = HashMap::new();
        let mut rest = &inner[name_end..];
        while let Some(eq) = rest.find('=') {
            let key = rest[..eq].trim().to_ascii_lowercase();
            let after = rest[eq + 1..].trim_start();
            let quote = after.chars().next().unwrap_or('"');
            if quote != '"' && quote != '\'' {
                break;
            }
            let Some(close) = after[1..].find(quote) else {
                break;
            };
            // the first of a repeated attribute counts (the game's
            // navigator.xml gives its box `y` twice)
            attrs
                .entry(key)
                .or_insert_with(|| after[1..1 + close].to_string());
            rest = &after[close + 2..];
        }
        out.push(Tag {
            name,
            attrs,
            closing,
            empty,
        });
    }
    out
}

/// A value that changes over a particle's life: evenly spaced points.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curve {
    pub scale: f32,
    pub values: Vec<f32>,
}

impl Curve {
    fn from_tag(t: &Tag) -> Curve {
        let n = t.f32_or("numValues", 0.0) as usize;
        Curve {
            scale: t.f32_or("scale", 1.0),
            values: (0..n).map(|i| t.f32_or(&format!("v{i}"), 0.0)).collect(),
        }
    }

    /// The curve at `t` in 0..=1, times its scale. `None` when empty.
    pub fn at(&self, t: f32) -> Option<f32> {
        match self.values.len() {
            0 => None,
            1 => Some(self.values[0] * self.scale),
            n => {
                let x = t.clamp(0.0, 1.0) * (n - 1) as f32;
                let i = (x as usize).min(n - 2);
                let f = x - i as f32;
                Some((self.values[i] * (1.0 - f) + self.values[i + 1] * f) * self.scale)
            }
        }
    }
}

/// One particle stream of an effect.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layer {
    /// Particles per second.
    pub birthrate: f32,
    /// Spawn volume around `center`.
    pub radius: [f32; 3],
    pub speed_start: f32,
    pub speed_end: f32,
    pub speed_variation: f32,
    pub direction: [f32; 3],
    /// Random spread added to `direction`.
    pub spread: [f32; 3],
    pub worldspace: bool,
    pub gravity: [f32; 3],
    pub rot_speed: f32,
    pub rot_var: f32,
    pub size_start: f32,
    pub size_end: f32,
    pub lifetime: f32,
    pub lifetime_variation: f32,
    pub max_particles: usize,
    /// 0: added (flames, sparks), 1: blended (smoke).
    pub blending: u32,
    pub texture: String,
    /// An effect that every particle takes along: sparks behind a rocket.
    pub emitter: String,
    pub kind: u32,
    pub enabled: bool,
    /// Seconds before the layer starts.
    pub delay: f32,
    pub center: [f32; 3],
    pub start_color: [f32; 4],
    pub end_color: [f32; 4],
    pub red: Curve,
    pub green: Curve,
    pub blue: Curve,
    pub alpha: Curve,
    pub size: Curve,
    pub speed: Curve,
    pub detail: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Effect {
    pub layers: Vec<Layer>,
}

fn xyz(t: &Tag) -> [f32; 3] {
    [t.f32_or("x", 0.0), t.f32_or("y", 0.0), t.f32_or("z", 0.0)]
}

fn rgba(t: &Tag) -> [f32; 4] {
    [
        t.f32_or("r", 255.0) / 255.0,
        t.f32_or("g", 255.0) / 255.0,
        t.f32_or("b", 255.0) / 255.0,
        t.f32_or("a", 255.0) / 255.0,
    ]
}

impl Effect {
    /// Parse an effect file (raw bytes, UTF-16 or UTF-8).
    pub fn parse(data: &[u8]) -> Effect {
        let text = crate::modinfo::decode_text(data);
        Effect::parse_str(&text)
    }

    pub fn parse_str(text: &str) -> Effect {
        let mut layers = Vec::new();
        let mut cur: Option<Layer> = None;
        for t in xml_tags(text) {
            let name = t.name.to_ascii_lowercase();
            if name == "layer" {
                if t.closing {
                    layers.extend(cur.take());
                } else {
                    cur = Some(Layer {
                        enabled: true,
                        start_color: [1.0; 4],
                        end_color: [1.0; 4],
                        ..Layer::default()
                    });
                }
                continue;
            }
            let Some(l) = cur.as_mut() else { continue };
            match name.as_str() {
                "birthrate" => l.birthrate = t.f32_or("value", 0.0),
                "radius" => l.radius = xyz(&t),
                "speed" => {
                    l.speed_start = t.f32_or("start", 0.0);
                    l.speed_end = t.f32_or("end", 0.0);
                    l.speed_variation = t.f32_or("variation", 0.0);
                }
                "direction" => {
                    l.direction = xyz(&t);
                    l.spread = [
                        t.f32_or("vx", 0.0),
                        t.f32_or("vy", 0.0),
                        t.f32_or("vz", 0.0),
                    ];
                    l.worldspace = t.f32_or("worldspace", 0.0) != 0.0;
                }
                "gravity" => l.gravity = xyz(&t),
                "rotation" => {
                    l.rot_speed = t.f32_or("startspeed", 0.0);
                    l.rot_var = t.f32_or("startvar", 0.0);
                }
                "size" => {
                    l.size_start = t.f32_or("start", 10.0);
                    l.size_end = t.f32_or("end", 10.0);
                }
                "lifetime" => {
                    l.lifetime = t.f32_or("time", 1.0);
                    l.lifetime_variation = t.f32_or("variation", 0.0);
                }
                "maxparticles" => l.max_particles = t.f32_or("count", 0.0) as usize,
                "blending" => l.blending = t.f32_or("mode", 0.0) as u32,
                "texname" => l.texture = t.get("TexName").unwrap_or_default().to_string(),
                "emitter" => l.emitter = t.get("name").unwrap_or_default().to_string(),
                "type" => l.kind = t.f32_or("Type", 0.0) as u32,
                "enabled" => l.enabled = t.f32_or("Enabled", 1.0) != 0.0,
                "delay" => l.delay = t.f32_or("time", 0.0),
                "center" => l.center = xyz(&t),
                "startcolor" => l.start_color = rgba(&t),
                "endcolor" => l.end_color = rgba(&t),
                "colorred" => l.red = Curve::from_tag(&t),
                "colorgreen" => l.green = Curve::from_tag(&t),
                "colorblue" => l.blue = Curve::from_tag(&t),
                "coloralpha" => l.alpha = Curve::from_tag(&t),
                "newsize" => l.size = Curve::from_tag(&t),
                "newspeed" => l.speed = Curve::from_tag(&t),
                "detail" => l.detail = t.f32_or("value", 0.0) as u32,
                _ => {}
            }
        }
        layers.extend(cur);
        Effect { layers }
    }
}

/// A fire material from `Specs/materials.xml`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Material {
    pub name: String,
    /// Heat it takes to catch fire.
    pub combustion: f32,
    pub max_temp: f32,
    /// Seconds it burns before it is burned out.
    pub burn_time: f32,
    /// Seconds from catching fire to full blaze.
    pub charge_time: f32,
    /// How much water it takes to cool down.
    pub cooling: f32,
    pub heat_resistance: f32,
    /// Heat given to the surroundings, and how far.
    pub force: f32,
    pub force_radius: f32,
    pub explode: bool,
}

/// Read `Specs/materials.xml`. Names are lower-cased as keys.
pub fn parse_materials(data: &[u8]) -> HashMap<String, Material> {
    let text = crate::modinfo::decode_text(data);
    xml_tags(&text)
        .into_iter()
        .filter(|t| t.name.eq_ignore_ascii_case("material") && !t.closing)
        .filter_map(|t| {
            let name = t.get("name")?.to_string();
            Some((
                name.to_lowercase(),
                Material {
                    combustion: t.f32_or("combustion", 1000.0),
                    max_temp: t.f32_or("maxtemp", 500.0),
                    burn_time: t.f32_or("burntime", 200.0),
                    charge_time: t.f32_or("chargetime", 60.0),
                    cooling: t.f32_or("cooling", 50.0),
                    heat_resistance: t.f32_or("heatres", 0.0),
                    force: t.f32_or("force", 3.0),
                    force_radius: t.f32_or("forceradius", 3.0),
                    explode: t.f32_or("explode", 0.0) != 0.0,
                    name,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" ?>
<effect version="0.1">
    <layer>
        <birthrate value="3.000000" />
        <radius x="10.0" y="10.0" z="10.0" />
        <direction worldspace="0" x="0.0" y="0.0" z="1.0" vx="0.1" vy="0.2" vz="0.0" />
        <lifetime time="2.7" variation="0.3" />
        <blending mode="1" />
        <TexName TexName="mod:Emitters/smoke_003.dds" />
        <colorAlpha numValues="3" scale="255.0" v0="0.0" v1="1.0" v2="0.0" />
    </layer>
    <layer>
        <birthrate value="5.0" />
    </layer>
</effect>"#;

    #[test]
    fn effect() {
        let e = Effect::parse_str(SAMPLE);
        assert_eq!(e.layers.len(), 2);
        let l = &e.layers[0];
        assert_eq!(l.birthrate, 3.0);
        assert_eq!(l.blending, 1);
        assert_eq!(l.texture, "mod:Emitters/smoke_003.dds");
        assert_eq!(l.spread, [0.1, 0.2, 0.0]);
        assert_eq!(l.alpha.at(0.5), Some(255.0));
        assert_eq!(l.alpha.at(0.25), Some(127.5));
    }

    #[test]
    fn materials() {
        let xml = r#"<Materials><material name="HouseLarge" combustion="200000.00" maxtemp="3500.00" burntime="360.00" explode="0" /></Materials>"#;
        let m = parse_materials(xml.as_bytes());
        assert_eq!(m["houselarge"].combustion, 200000.0);
        assert!(!m["houselarge"].explode);
    }
}
