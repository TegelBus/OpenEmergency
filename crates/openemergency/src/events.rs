//! Freeplay events as the game's `Specs/fp_params_*.xml` describe them: how
//! often things happen, how much they weigh and what solving them is worth.

use oe_formats::emitter::xml_tags;
use oe_formats::modinfo::decode_text;
use oe_vfs::Vfs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Somebody collapses or falls.
    Medical,
    Fire,
    /// A crashed car with somebody trapped inside.
    CarAccident,
    /// Somebody in the water who can't get out.
    Drowning,
    /// A thief or rowdy to arrest.
    Suspect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventDef {
    pub kind: Kind,
    /// Text for the player.
    pub title: &'static str,
    /// Average number per ten minutes.
    pub frequency: f32,
    /// How much it adds to the pressure on the player.
    pub worth: f32,
    /// Points for solving it.
    pub score: i64,
}

#[derive(Debug, Clone)]
pub struct Params {
    pub budget: i64,
    /// Minutes after midnight.
    pub start_time: f32,
    /// How fast the clock runs.
    pub time_speed: f32,
    pub first_wait: f32,
    pub min_gap: f32,
    /// Money for every patient brought to hospital.
    pub reward: i64,
    /// No new events while the pressure is above this.
    pub limit: f32,
    pub burning_house: f32,
    pub burning_object: f32,
    pub gangster: f32,
    pub injured: f32,
    pub events: Vec<EventDef>,
}

/// (tag, score tag, kind, text). Events that need more than the engine can
/// do yet are left out.
const KNOWN: [(&str, &str, Kind, &str); 14] = [
    (
        "EFPEventFall",
        "ScoreFall",
        Kind::Medical,
        "Somebody had a bad fall",
    ),
    (
        "EFPEventShock",
        "ScoreShock",
        Kind::Medical,
        "Somebody is in shock",
    ),
    (
        "EFPEventCirculatoryCollapse",
        "ScoreCirculatoryCollapse",
        Kind::Medical,
        "Somebody collapsed",
    ),
    (
        "EFPEventFoodPoisoning",
        "ScoreFoodPoisoning",
        Kind::Medical,
        "Food poisoning",
    ),
    (
        "EFPEventHeartAttack",
        "ScoreHeartAttack",
        Kind::Medical,
        "Heart attack",
    ),
    ("EFPEventStroke", "ScoreStroke", Kind::Medical, "Stroke"),
    ("EFPRandomFire", "ScoreRandomFire", Kind::Fire, "Fire"),
    (
        "EFPEventCigarette",
        "ScoreCigarette",
        Kind::Fire,
        "Fire after a dropped cigarette",
    ),
    (
        "EFPEventShortCircuit",
        "ScoreShortCircuit",
        Kind::Fire,
        "Fire after a short circuit",
    ),
    (
        "EFPEventCarAccident",
        "ScoreCarAccident",
        Kind::CarAccident,
        "Car accident, person trapped",
    ),
    (
        "EFPEventSuicideDrowning",
        "ScoreSuicideDrowning",
        Kind::Drowning,
        "Somebody is drowning",
    ),
    (
        "EFPEventShopLifting",
        "ScoreShopLifting",
        Kind::Suspect,
        "Shoplifter on the run",
    ),
    (
        "EFPPickpocketing",
        "ScorePickpocketing",
        Kind::Suspect,
        "Pickpocket on the run",
    ),
    (
        "EFPRowdy",
        "ScoreRowdy",
        Kind::Suspect,
        "Rowdy bothering people",
    ),
];

impl Default for Params {
    /// The base game's values, for when its files can't be read.
    fn default() -> Params {
        Params {
            budget: 75_000,
            start_time: 7.5 * 60.0,
            time_speed: 1.0,
            first_wait: 5.0,
            min_gap: 30.0,
            reward: 100,
            limit: 50.0,
            burning_house: 15.0,
            burning_object: 8.0,
            gangster: 10.0,
            injured: 8.0,
            events: [
                (Kind::Medical, "Somebody collapsed", 3.6, 4.0, 500),
                (Kind::Fire, "Fire", 8.0, 10.0, 1500),
                (Kind::Suspect, "Pickpocket on the run", 3.0, 5.0, 750),
            ]
            .map(|(kind, title, frequency, worth, score)| EventDef {
                kind,
                title,
                frequency,
                worth,
                score,
            })
            .to_vec(),
        }
    }
}

impl Params {
    pub fn load(vfs: &Vfs) -> Params {
        let read = |p: &str| vfs.read(p).map(|d| decode_text(&d)).unwrap_or_default();
        Params::parse(
            &read("Specs/freeplayparameters.xml"),
            &read("Specs/fp_params_endless.xml"),
        )
    }

    /// `general` holds the scores, `mode` the numbers of the game mode.
    pub fn parse(general: &str, mode: &str) -> Params {
        let mut p = Params::default();
        let mut scores: Vec<(String, i64)> = Vec::new();
        let mut events: Vec<EventDef> = Vec::new();
        for text in [general, mode] {
            let mut current: Option<usize> = None;
            let mut enabled = true;
            events.clear();
            for t in xml_tags(text) {
                let known = KNOWN.iter().position(|k| t.name.eq_ignore_ascii_case(k.0));
                if t.name.len() > 3 && t.name[..3].eq_ignore_ascii_case("efp") {
                    if t.closing {
                        if !enabled && current.is_some() {
                            events.pop();
                        }
                        current = None;
                    } else if !t.empty {
                        enabled = true;
                        current = known;
                        if let Some(k) = known {
                            events.push(EventDef {
                                kind: KNOWN[k].2,
                                title: KNOWN[k].3,
                                frequency: 0.0,
                                worth: 5.0,
                                score: scores
                                    .iter()
                                    .find(|s| s.0.eq_ignore_ascii_case(KNOWN[k].1))
                                    .map_or(0, |s| s.1),
                            });
                        }
                    }
                    continue;
                }
                let value = t.get("value").unwrap_or("").trim().to_string();
                let number = value.parse::<f32>().ok();
                let name = t.name.to_lowercase();
                if let (Some(_), Some(e)) = (current, events.last_mut()) {
                    match (name.as_str(), number) {
                        ("enabled", Some(v)) => enabled = v != 0.0,
                        ("averagefrequency", Some(v)) => e.frequency = v,
                        ("worth", Some(v)) => e.worth = v,
                        _ => {}
                    }
                    continue;
                }
                if name == "starttime" {
                    if let Some((h, m)) = value.split_once(':') {
                        if let (Ok(h), Ok(m)) = (h.parse::<f32>(), m.parse::<f32>()) {
                            p.start_time = h * 60.0 + m;
                        }
                    }
                }
                let Some(v) = number else { continue };
                match name.as_str() {
                    "timespeedfactor" => p.time_speed = v,
                    "startbudget" => p.budget = v as i64,
                    "injuredsavedreward" => p.reward = v as i64,
                    "initialeventwaitduration" => p.first_wait = v,
                    "mindurationbetweenevents" => p.min_gap = v,
                    "upperlimitmedium" => p.limit = v,
                    "factor" => match t.get("name").unwrap_or("") {
                        "Burning Houses" => p.burning_house = v,
                        "Burning Objects" => p.burning_object = v,
                        "Gangsters" => p.gangster = v,
                        "Injured Persons" => p.injured = v,
                        _ => {}
                    },
                    _ if name.starts_with("score") => scores.push((name, v as i64)),
                    _ => {}
                }
            }
        }
        events.retain(|e| e.frequency > 0.0);
        if !events.is_empty() {
            p.events = events;
        }
        p
    }

    /// Seconds until the next event; `r` is random, 0..1.
    pub fn next_gap(&self, r: f32) -> f32 {
        let per_second: f32 = self.events.iter().map(|e| e.frequency).sum::<f32>() / 600.0;
        let wait = -(1.0 - r.clamp(0.0, 0.98)).ln() / per_second.max(1e-4);
        wait.max(self.min_gap)
    }

    /// An event by frequency; `r` is random, 0..1.
    pub fn choose(&self, r: f32) -> Option<&EventDef> {
        let total: f32 = self.events.iter().map(|e| e.frequency).sum();
        let mut left = r.clamp(0.0, 0.9999) * total;
        self.events.iter().find(|e| {
            left -= e.frequency;
            left < 0.0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENERAL: &str = r#"<freeplayparameters><StartBudget value="1"/>
        <ScoreStroke value="750"/><ScoreRowdy value="2000"/>
        <events><EFPRowdy><AverageFrequency value="9"/></EFPRowdy></events></freeplayparameters>"#;
    const MODE: &str = r#"<freeplayparameters><StartBudget value="75000"/><starttime value="7:30"/>
        <Rating><Factor name="Gangsters" value="12.0" /></Rating>
        <events><!-- x --><EFPEventStroke><Enabled value = "1" />
        <AverageFrequency value = "0.6" /><Worth value = "4.0" /></EFPEventStroke>
        <EFPRowdy><Enabled value="0"/><AverageFrequency value="2"/></EFPRowdy>
        <EFPUnknown><AverageFrequency value="5"/></EFPUnknown></events></freeplayparameters>"#;

    #[test]
    fn reads_mode_over_general() {
        let p = Params::parse(GENERAL, MODE);
        assert_eq!(p.budget, 75_000);
        assert_eq!(p.start_time, 450.0);
        assert_eq!(p.gangster, 12.0);
        assert_eq!(p.events.len(), 1, "disabled and unknown events are out");
        let e = &p.events[0];
        assert_eq!((e.kind, e.score, e.worth), (Kind::Medical, 750, 4.0));
        assert_eq!(p.choose(0.5), Some(e));
        assert!(p.next_gap(0.0) >= p.min_gap);
    }
}
