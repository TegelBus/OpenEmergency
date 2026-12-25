//! How well a mission went, and the awards for that. (Part of `App`.)

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use oe_formats::e4m::Scoring;

/// An award of `Specs/awards.xml`: for a few missions that all went well, or
/// without conditions for whoever has all the others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Award {
    pub id: String,
    pub text: String,
    pub image: String,
    /// Index of the mission and the efficiency it takes, 0..1.
    pub needs: Vec<(i32, f32)>,
}

pub fn read_awards(text: &str) -> Vec<Award> {
    let mut all: Vec<Award> = Vec::new();
    for t in oe_formats::emitter::xml_tags(text) {
        let get = |k: &str| t.attrs.get(k).cloned().unwrap_or_default();
        if t.name.eq_ignore_ascii_case("award") && !get("id").is_empty() {
            all.push(Award {
                id: get("id"),
                text: get("text"),
                image: get("image"),
                needs: Vec::new(),
            });
        } else if t.name.eq_ignore_ascii_case("condition") {
            let mission = get("missionindex").trim().parse();
            let least = get("minefficiency").trim().parse::<f32>();
            if let (Some(a), Ok(m), Ok(e)) = (all.last_mut(), mission, least) {
                a.needs.push((m, e / 100.0));
            }
        }
    }
    all
}

/// Which awards belong to these results (best efficiency by mission index).
pub fn earned(awards: &[Award], best: &BTreeMap<i32, f32>) -> BTreeSet<String> {
    let reached = |&(m, e): &(i32, f32)| best.get(&m).is_some_and(|b| b + 0.0005 >= e);
    let mut have: BTreeSet<String> = awards
        .iter()
        .filter(|a| !a.needs.is_empty() && a.needs.iter().all(reached))
        .map(|a| a.id.clone())
        .collect();
    let mut others = awards.iter().filter(|a| !a.needs.is_empty()).peekable();
    if others.peek().is_some() && others.all(|a| have.contains(&a.id)) {
        have.extend(awards.iter().map(|a| a.id.clone()));
    }
    have
}

/// The parts of a result, each 0..1; nothing for what does not count.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Result {
    pub time: Option<f32>,
    pub budget: Option<f32>,
    pub persons: Option<f32>,
    pub things: Option<f32>,
    pub total: f32,
}

/// What a mission cost.
#[derive(Debug, Clone, Copy, Default)]
pub struct Costs {
    pub injured: f32,
    pub dead: f32,
    pub houses: f32,
    pub vehicles: f32,
    pub objects: f32,
    /// Minutes.
    pub time: f32,
    pub budget: f32,
}

/// Up to the least everything is fine, from the most on nothing is left of
/// it. Each part has its share in the whole.
pub fn result(s: &Scoring, c: &Costs) -> Result {
    let parts = [
        (&s.injured, c.injured),
        (&s.dead, c.dead),
        (&s.houses, c.houses),
        (&s.vehicles, c.vehicles),
        (&s.objects, c.objects),
        (&s.time, c.time),
        (&s.budget, c.budget),
    ];
    let good = parts.map(|(r, n)| {
        let (least, most) = (r.least as f32, r.most as f32);
        let k = match n {
            n if n <= least => 1.0,
            n if n >= most => 0.0,
            n => (most - n) / (most - least),
        };
        (k, r.share as f32)
    });
    let of = |parts: &[(f32, f32)]| {
        let whole: f32 = parts.iter().map(|p| p.1).sum();
        let sum: f32 = parts.iter().map(|p| p.0 * p.1).sum();
        (whole > 0.0).then_some(sum / whole)
    };
    Result {
        persons: of(&good[..2]),
        things: of(&good[2..5]),
        time: of(&good[5..6]),
        budget: of(&good[6..]),
        total: of(&good).unwrap_or(1.0),
    }
}

/// The picture of an award. The one it names is not in the game itself;
/// that has `medal_<what>.dds` instead.
fn picture(vfs: &Vfs, award: &Award) -> String {
    let image = award.image.to_lowercase().replace('\\', "/");
    let own = image.rsplit(':').next().unwrap_or(&image).to_string();
    if vfs.exists(&own) {
        return own;
    }
    let folder = "ui/game/missionresult/medal_";
    let word = award.id.split(' ').next().unwrap_or_default();
    let like = format!("{folder}{}", word.to_lowercase());
    let all = vfs.files();
    let found = all.keys().find(|k| k.starts_with(&like));
    found.map_or(format!("{folder}final.dds"), |k| k.to_string())
}

impl App {
    pub(super) fn load_awards(&mut self, vfs: &Vfs) {
        let specs = vfs.read("specs/awards.xml").unwrap_or_default();
        self.awards = read_awards(&oe_formats::modinfo::decode_text(&specs));
        for a in &mut self.awards {
            a.image = picture(vfs, a);
        }
    }

    /// The best results so far, by index of the mission.
    fn best_results(&self) -> BTreeMap<i32, f32> {
        let of = |m: &campaign::CampaignMission| Some((m.index, *self.best.get(&m.name)?));
        self.campaign.iter().filter_map(of).collect()
    }

    pub(super) fn awards_earned(&self) -> Vec<&Award> {
        let have = earned(&self.awards, &self.best_results());
        let all = self.awards.iter();
        all.filter(|a| have.contains(&a.id)).collect()
    }

    /// Keep the result of a mission; the awards that are new come back.
    pub(super) fn keep_result(&mut self, mission: &str, efficiency: f32) -> Vec<Award> {
        let old = earned(&self.awards, &self.best_results());
        let best = self.best.entry(mission.to_string()).or_insert(0.0);
        *best = best.max(efficiency);
        let have = earned(&self.awards, &self.best_results());
        let new = |a: &&Award| have.contains(&a.id) && !old.contains(&a.id);
        let new: Vec<Award> = self.awards.iter().filter(new).cloned().collect();
        for a in &new {
            println!("award: {}", a.id);
            let n = self.awards.iter().position(|b| b.id == a.id);
            let id = format!("ID_SUPERV_AWARD{:02}", n.unwrap_or(0) + 1);
            if let Some(t) = self.texts.get(&id).cloned() {
                self.comment(&id, t);
            }
        }
        new
    }

    /// The picture of an award, this high.
    pub(super) fn award_picture(
        &mut self,
        ctx: &egui::Context,
        award: &Award,
        high: f32,
    ) -> Option<egui::Image<'static>> {
        let vfs = self.vfs.clone()?;
        let (texture, size) = self.hud.textures.get(ctx, &vfs, &award.image)?;
        let part = self.hud.textures.content(&award.image).unwrap_or(size);
        let uv = Rect::from_min_size(Pos2::ZERO, part / size);
        let shown = Vec2::new(high * part.x / part.y.max(1.0), high);
        Some(egui::Image::new((texture.id(), shown)).uv(uv))
    }

    /// One of the parts of a result, with its bar and its mark.
    pub(super) fn result_row(
        &mut self,
        ui: &mut egui::Ui,
        what: (&str, &str),
        shown: &str,
        k: f32,
    ) {
        let name = self.texts.get(what.0).cloned();
        let mark = match k {
            k if k >= 0.75 => "good",
            k if k >= 0.4 => "medium",
            _ => "bad",
        };
        let path = format!("UI/Game/MissionResult/{mark}.dds");
        let ctx = ui.ctx().clone();
        let mark = self.vfs.clone();
        let mark = mark.and_then(|v| self.hud.textures.get(&ctx, &v, &path));
        ui.horizontal(|ui| {
            let name = name.unwrap_or(what.1.to_string());
            let left = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(Vec2::new(190.0, 22.0), left, |ui| {
                ui.set_width(190.0);
                ui.label(name);
            });
            let bar = egui::ProgressBar::new(k).desired_width(230.0);
            ui.add(bar.fill(ACCENT).text(shown.to_string()));
            if let Some((t, _)) = mark {
                ui.image((t.id(), Vec2::splat(20.0)));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oe_formats::e4m::Range;

    #[test]
    fn awards_for_good_missions() {
        let all = read_awards(
            r#"<awards><award id="a" text="A" image="x"><condition missionindex="9" minefficiency="90"/>
            <condition missionindex="14" minefficiency="80"/></award>
            <award id="b"><condition missionindex="7" minefficiency="90"/></award>
            <award id="all"/></awards>"#,
        );
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].needs, [(9, 0.9), (14, 0.8)]);
        let mut best = BTreeMap::from([(9, 0.95), (14, 0.7)]);
        assert!(earned(&all, &best).is_empty());
        best.insert(14, 0.8);
        assert_eq!(earned(&all, &best).len(), 1);
        best.insert(7, 1.0);
        assert!(earned(&all, &best).contains("all"));
    }

    #[test]
    fn every_part_has_its_share() {
        let r = |least, most, share| Range { least, most, share };
        let s = Scoring {
            injured: r(2, 6, 60),
            time: r(5, 15, 40),
            ..Default::default()
        };
        let mut c = Costs {
            injured: 4.0,
            time: 3.0,
            ..Default::default()
        };
        let a = result(&s, &c);
        assert!((a.total - 0.7).abs() < 1e-4);
        assert_eq!((a.time, a.things, a.budget), (Some(1.0), None, None));
        c.time = 99.0;
        assert!((result(&s, &c).total - 0.3).abs() < 1e-4);
    }
}
