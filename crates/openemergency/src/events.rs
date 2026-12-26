//! Freeplay events as the game's `Specs/fp_params_*.xml` and
//! `campaign_params.xml` describe them: how often things happen, how much
//! they weigh and what solving them is worth.

use oe_formats::emitter::{xml_tags, Tag};
use oe_formats::modinfo::decode_text;
use oe_vfs::Vfs;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Somebody collapses or falls.
    Medical,
    Fire,
    /// A fire that starts at something smaller than a house.
    SmallFire,
    /// Somebody gets a shock at home, the house may burn.
    ShortCircuit,
    Lightning,
    /// A crashed car with somebody trapped inside.
    CarAccident,
    /// A car catches fire and explodes when nobody comes.
    CarDefect,
    CarTheft,
    /// Somebody in the water who can't get out.
    Drowning,
    /// Somebody on the rails, until a train comes.
    OnTheRails,
    /// Somebody at a window who may jump.
    AtTheWindow,
    /// A thief who runs from a shop.
    Shoplifter,
    Pickpocket,
    BankRobber,
    /// Somebody who beats people up.
    Rowdy,
    /// A dog that bites.
    RabidDog,
    Arsonist,
    Bomber,
    HostageTaker,
    Demonstration,
    /// Somebody who shoots at everybody.
    Amok,
    Murderer,
    /// Somebody was murdered: who did it shows from the body.
    Homicide,
    GasExplosion,
    Earthquake,
    TrafficLights,
    LevelCrossing,
    /// Somebody lost, to be found by a dog.
    Missing,
    /// People who touched something dangerous.
    Contamination,
    Hydrant,
    /// Somebody who wrecks the player's vehicles.
    Saboteur,
    /// Too many cars that stand still; not drawn by lot but noticed.
    TrafficJam,
    /// Only on their own day of the year.
    Zombies,
    Fireworks,
}

/// Month and day of the computer's clock.
fn today() -> (u32, u32) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    month_and_day(now.map_or(0, |d| d.as_secs() / 86_400))
}

/// The date so many days after 1 January 1970.
fn month_and_day(days: u64) -> (u32, u32) {
    let leap = |y: u64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let (mut left, mut year) = (days, 1970);
    while left >= 365 + leap(year) as u64 {
        left -= 365 + leap(year) as u64;
        year += 1;
    }
    let long = [
        31,
        28 + leap(year) as u64,
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 0;
    while left >= long[month] {
        left -= long[month];
        month += 1;
    }
    (month as u32 + 1, left as u32 + 1)
}

/// Is it the day for this event? The files can also ask for it all year.
fn right_day(e: &EventDef) -> bool {
    let day = match e.kind {
        Kind::Zombies => [(10, 31), (11, 1)],
        Kind::Fireworks => [(12, 31), (1, 1)],
        _ => return true,
    };
    e.number("ignoredate", 0.0) != 0.0 || day.contains(&today())
}

/// What the game calls an event: tag, tag of its points, kind, its name in
/// `Lang/*/events.xml` and what the supervisor says when it is solved.
type Known = (&'static str, &'static str, Kind, &'static str, &'static str);

#[rustfmt::skip]
const KNOWN: [Known; 47] = [
    ("EFPEventFall", "ScoreFall", Kind::Medical, "ID_FREEPLAY_EVENT_FALL", "02"),
    ("EFPEventShock", "ScoreShock", Kind::Medical, "ID_FREEPLAY_EVENT_SHOCK", "02"),
    ("EFPEventCirculatoryCollapse", "ScoreCirculatoryCollapse", Kind::Medical, "ID_FREEPLAY_EVENT_CIRCULATORY_COLLAPSE", "02"),
    ("EFPEventFoodPoisoning", "ScoreFoodPoisoning", Kind::Medical, "ID_FREEPLAY_EVENT_FOOD_POISONING", "02"),
    ("EFPEventHeartAttack", "ScoreHeartAttack", Kind::Medical, "ID_FREEPLAY_EVENT_HEARTATTACK", "02"),
    ("EFPEventStroke", "ScoreStroke", Kind::Medical, "ID_FREEPLAY_EVENT_STROKE", "02"),
    ("EFPRandomFire", "ScoreRandomFire", Kind::Fire, "ID_FREEPLAY_EVENT_RANDOMFIRE_UNKNOWN", "01"),
    ("EFPRandomFireNoHouses", "ScoreRandomFireNoHouses", Kind::SmallFire, "ID_FREEPLAY_EVENT_RANDOMFIRE_UNKNOWN", "01"),
    ("EFPEventCigarette", "ScoreCigarette", Kind::Fire, "ID_FREEPLAY_EVENT_CIGARETTE", "01"),
    ("EFPEventCigaretteNoHouses", "ScoreCigaretteNoHouses", Kind::SmallFire, "ID_FREEPLAY_EVENT_CIGARETTE", "01"),
    ("EFPEventShortCircuit", "ScoreShortCircuit", Kind::ShortCircuit, "ID_FREEPLAY_EVENT_SHORTCIRCUIT_HOUSE", "01"),
    ("EFPEventFlashStrike", "ScoreFlashStrike", Kind::Lightning, "ID_FREEPLAY_EVENT_FLASHSTRIKE", "01"),
    ("EFPEventCarAccident", "ScoreCarAccident", Kind::CarAccident, "ID_FREEPLAY_EVENT_CARACCIDENT", "02"),
    ("EFPCarAccidentNoWater", "ScoreCarAccidentNoWater", Kind::CarAccident, "ID_FREEPLAY_EVENT_CAR_ACCIDENT_NO_WATER", "02"),
    ("EFPEventCivilcarDefect", "ScoreCivilcarDefect", Kind::CarDefect, "ID_FREEPLAY_EVENT_CIVILCARDEFECT", "01"),
    ("EFPEventCarTheft", "ScoreCarTheft", Kind::CarTheft, "ID_FREEPLAY_EVENT_CARTHEFT", "16"),
    ("EFPAmokDrive", "ScoreAmokDrive", Kind::CarTheft, "ID_FREEPLAYDELUXE_EVENT_AMOKDRIVER", "16"),
    ("EFPEventSuicideDrowning", "ScoreSuicideDrowning", Kind::Drowning, "ID_FREEPLAY_EVENT_SUICIDE", "13"),
    ("EFPEventSuicideTrack", "ScoreSuicideTrack", Kind::OnTheRails, "ID_FREEPLAY_EVENT_SUICIDE_TRACK", "13"),
    ("EFPEventSuicideWindow", "ScoreSuicideWindow", Kind::AtTheWindow, "ID_FREEPLAY_EVENT_SUICIDE_WINDOW", "13"),
    ("EFPEventShopLifting", "ScoreShopLifting", Kind::Shoplifter, "ID_FREEPLAY_EVENT_SHOPLIFTING", "10"),
    ("EFPPickpocketing", "ScorePickpocketing", Kind::Pickpocket, "ID_FREEPLAY_EVENT_PICKPOCKETING", "11"),
    ("EFPBankRobbery", "ScoreBankRobbery", Kind::BankRobber, "ID_FREEPLAY_EVENT_BANKROBBERY", "12"),
    ("EFPRowdy", "ScoreRowdy", Kind::Rowdy, "ID_FREEPLAY_EVENT_ROWDY", "04"),
    ("EFPRabidDog", "ScoreRabidDog", Kind::RabidDog, "ID_FREEPLAY_EVENT_RABIDDOG", "09"),
    ("EFPArsonist", "ScoreArsonist", Kind::Arsonist, "ID_FREEPLAY_EVENT_ARSONIST", "06"),
    ("EFPBomber", "ScoreBomber", Kind::Bomber, "ID_FREEPLAY_EVENT_BOMBER", "08"),
    ("EFPHostageTaking", "ScoreHostageTaking", Kind::HostageTaker, "ID_FREEPLAY_EVENT_HOSTAGETAKING", "07"),
    ("EFPDemonstration", "ScoreDemonstration", Kind::Demonstration, "ID_FREEPLAY_EVENT_DEMONSTRATION", "05"),
    ("EFPRunningAmok", "ScoreRunningAmok", Kind::Amok, "ID_FREEPLAY_EVENT_RUNNINGAMOK", "17"),
    ("EFPSniper", "ScoreSniper", Kind::Amok, "ID_FREEPLAYDELUXE_EVENT_SNIPER", "17"),
    ("EFPBecomingMurderer", "ScoreBecomingMurderer", Kind::Murderer, "ID_FREEPLAY_EVENT_MURDER", "16"),
    ("EFPHomicide", "ScoreHomicide", Kind::Homicide, "ID_FREEPLAYDELUXE_EVENT_MURDER_VICTIM", "16"),
    ("EFPGasExplosion", "ScoreGasExplosion", Kind::GasExplosion, "ID_FREEPLAY_EVENT_EXPLOSION", "01"),
    ("EFPEarthquake", "ScoreEarthquake", Kind::Earthquake, "ID_FREEPLAY_EVENT_EARTHQUAKE", "02"),
    ("EFPHail", "ScoreHail", Kind::Earthquake, "ID_FREEPLAYDELUXE_EVENT_HAILSTORM", "02"),
    ("EFPEventTrafficLightFailure", "ScoreTrafficLightFailure", Kind::TrafficLights, "ID_FREEPLAY_EVENT_DEFECTIVETRAFFICLIGHT", "14"),
    ("EFPElectricShock", "ScoreElectricShock", Kind::TrafficLights, "ID_FREEPLAYDELUXE_EVENT_ELECTRICITY", "14"),
    ("EFPEventRailwayCrossingFailure", "ScoreRailwayCrossingFailure", Kind::LevelCrossing, "ID_FREEPLAY_EVENT_DEFECTIVERAILWAYGATE", "15"),
    ("EFPHydrantDamaged", "ScoreHydrantDamaged", Kind::Hydrant, "ID_FREEPLAYDELUXE_EVENT_HYDRANT", ""),
    ("EFPMissingPerson", "ScoreMissingPerson", Kind::Missing, "ID_FREEPLAYDELUXE_EVENT_MISSING_PERSON", "02"),
    ("EFPBirdFlu", "ScoreBirdFlu", Kind::Contamination, "ID_FREEPLAYDELUXE_EVENT_BIRDS", "02"),
    ("EFPRadioactiveCloud", "ScoreRadioactiveCloud", Kind::Contamination, "ID_FREEPLAYDELUXE_EVENT_RADIOACTIVE_CLOUD", "02"),
    ("EFPSaboteur", "ScoreSaboteur", Kind::Saboteur, "ID_FREEPLAYDELUXE_EVENT_SABOTEUR", ""),
    ("EFPTrafficJam", "ScoreTrafficJam", Kind::TrafficJam, "ID_FREEPLAYDELUXE_EVENT_TRAFFICJAM", ""),
    ("EFPZombie", "ScoreZombie", Kind::Zombies, "ID_FREEPLAYDELUXE_EVENT_HALLOWEEN", ""),
    ("EFPSylvester", "ScoreSylvester", Kind::Fireworks, "ID_FREEPLAY_EVENT_SYLVESTER", ""),
];

#[derive(Debug, Clone, PartialEq)]
pub struct EventDef {
    /// Does the game or mod want it to happen?
    pub on: bool,
    /// What the game's files call it.
    pub tag: &'static str,
    pub kind: Kind,
    /// Id of its name.
    pub title: String,
    /// What the supervisor says when it starts and when it is solved: ids.
    pub start: String,
    pub solved: String,
    /// Average number per ten minutes.
    pub frequency: f32,
    /// How much it adds to the pressure on the player.
    pub worth: f32,
    /// Points for solving it.
    pub score: i64,
    /// Money for solving it, in the rounds between missions.
    pub reward: i64,
    /// Its other numbers, by lower case name.
    numbers: HashMap<String, f32>,
}

impl EventDef {
    fn new(k: &Known, score: i64) -> EventDef {
        EventDef {
            on: true,
            tag: k.0,
            kind: k.2,
            title: k.3.to_string(),
            start: String::new(),
            solved: match k.4 {
                "" => String::new(),
                n => format!("ID_SUPERV_EVOBJ_{n}"),
            },
            frequency: 0.0,
            worth: 5.0,
            score,
            reward: 0,
            numbers: HashMap::new(),
        }
    }

    /// One of its own numbers, such as `maxdistance`.
    pub fn number(&self, name: &str, default: f32) -> f32 {
        self.numbers.get(name).copied().unwrap_or(default)
    }

    /// Distances are in metres in the files.
    pub fn distance(&self, name: &str, default: f32) -> f32 {
        self.number(name, default) * 100.0
    }

    /// Is something in the files that needs luck to happen at all? Those
    /// have frequencies far above the others.
    fn often(&self) -> f32 {
        match self.kind {
            Kind::CarTheft => self.frequency.min(1.5),
            Kind::Drowning => self.frequency.min(1.0),
            Kind::Lightning | Kind::TrafficJam => 0.0,
            _ => self.frequency,
        }
    }
}

/// How hard free play is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Difficulty {
    Easy,
    #[default]
    Medium,
    Hard,
}

impl Difficulty {
    pub const ALL: [(Difficulty, &'static str); 3] = [
        (Difficulty::Easy, "Easy"),
        (Difficulty::Medium, "Normal"),
        (Difficulty::Hard, "Hard"),
    ];
}

/// One kind of weather in free play, and what may come after it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Climate {
    pub name: String,
    pub change: f32,
    pub min: f32,
    pub max: f32,
    pub fog: f32,
    pub fog_color: [f32; 3],
    pub rain: f32,
    pub storm: f32,
    pub flash: f32,
    pub next: Vec<(String, f32)>,
}

#[derive(Debug, Clone)]
pub struct Params {
    pub budget: i64,
    /// No more money than this.
    pub max_budget: i64,
    /// Minutes after midnight.
    pub start_time: f32,
    /// How fast the clock runs.
    pub time_speed: f32,
    pub first_wait: f32,
    pub min_gap: f32,
    /// When nothing at all happens, not longer than this.
    pub max_idle: f32,
    /// Everything happens this many times as often.
    pub often: f32,
    /// Money for every patient brought to hospital.
    pub reward: i64,
    /// Vehicles cost this many times what one trip costs in a mission, and
    /// bring in this part when sold.
    pub buy_factor: f32,
    pub sell_factor: f32,
    /// Every day.
    pub earnings: i64,
    /// Parking spaces at the base.
    pub parking: u32,
    /// No new events while the pressure is above this: easy, medium, hard.
    pub limits: [f32; 3],
    /// The limit grows this much every second.
    pub growth: f32,
    /// A challenge is lost this far above the limit.
    pub abort: f32,
    pub score_per_minute: f32,
    pub burning_house: f32,
    pub burning_object: f32,
    pub gangster: f32,
    pub injured: f32,
    pub dead: f32,
    pub contaminated: f32,
    /// Seconds between two trains.
    pub train: f32,
    /// At most so many events at the same time (0: the limit decides).
    pub together: usize,
    /// How long the dead lie there, at least and at most, and how far off
    /// (in metres) the player's units have to be before they are taken away.
    pub bodies: (f32, f32, f32),
    pub events: Vec<EventDef>,
    /// The player wants everything there is, whatever the files say.
    pub all: bool,
    pub climate: Vec<Climate>,
    pub first_weather: String,
}

impl Default for Params {
    /// The base game's values, for when its files can't be read.
    fn default() -> Params {
        let known = |tag: &str| KNOWN.iter().find(|k| k.0 == tag);
        Params {
            budget: 75_000,
            max_budget: i64::MAX,
            start_time: 7.5 * 60.0,
            time_speed: 1.0,
            first_wait: 5.0,
            min_gap: 30.0,
            max_idle: f32::MAX,
            often: 1.0,
            reward: 100,
            buy_factor: 10.0,
            sell_factor: 0.5,
            earnings: 0,
            parking: 35,
            limits: [35.0, 50.0, 75.0],
            growth: 0.0,
            abort: 100.0,
            score_per_minute: 500.0,
            burning_house: 15.0,
            burning_object: 8.0,
            gangster: 10.0,
            injured: 8.0,
            dead: 0.0,
            contaminated: 0.0,
            train: 240.0,
            together: 0,
            bodies: (300.0, 600.0, 20.0),
            events: [
                ("EFPEventCirculatoryCollapse", 3.6, 4.0, 500),
                ("EFPRandomFire", 8.0, 10.0, 1500),
                ("EFPPickpocketing", 3.0, 5.0, 750),
            ]
            .iter()
            .filter_map(|&(tag, frequency, worth, score)| {
                Some(EventDef {
                    frequency,
                    worth,
                    ..EventDef::new(known(tag)?, score)
                })
            })
            .collect(),
            all: false,
            climate: Vec::new(),
            first_weather: String::new(),
        }
    }
}

fn number(t: &Tag, name: &str) -> Option<f32> {
    t.get(name)?.trim().parse().ok()
}

/// "7F7F7F"
fn color(text: &str) -> Option<[f32; 3]> {
    let v = u32::from_str_radix(text.trim(), 16).ok()?;
    Some([16, 8, 0].map(|s| (v >> s & 0xff) as f32))
}

/// Which of the game's files describe the way of playing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mode {
    pub challenge: bool,
    /// The second map, of the later edition of the game.
    pub deluxe: bool,
}

impl Mode {
    fn file(&self) -> String {
        format!(
            "Specs/fp_params_{}{}.xml",
            if self.challenge {
                "challenge"
            } else {
                "endless"
            },
            if self.deluxe { "_d" } else { "" }
        )
    }
}

impl Params {
    pub fn load(vfs: &Vfs, mode: Mode) -> Params {
        let read = |p: &str| vfs.read(p).map(|d| decode_text(&d)).ok();
        let general = read("Specs/freeplayparameters.xml").unwrap_or_default();
        let own = read(&mode.file()).or_else(|| {
            read(
                &Mode {
                    deluxe: false,
                    ..mode
                }
                .file(),
            )
        });
        Params::parse(&general, &own.unwrap_or_default())
    }

    /// `general` holds the scores, `mode` the numbers of the game mode.
    pub fn parse(general: &str, mode: &str) -> Params {
        let mut p = Params::default();
        let mut scores = HashMap::new();
        p.read(general, &mut scores);
        p.read(mode, &mut scores);
        p
    }

    /// Change what `text` mentions; its events take the place of the others.
    pub fn read(&mut self, text: &str, scores: &mut HashMap<String, i64>) {
        let mut events: Vec<EventDef> = Vec::new();
        // the event being read, and whether we know it
        let mut inside: Option<bool> = None;
        let mut enabled = true;
        let mut weather = false;
        for t in xml_tags(text) {
            let name = t.name.to_lowercase();
            if name.starts_with("efp") {
                if t.closing {
                    if let Some(e) = events.last_mut().filter(|_| inside == Some(true)) {
                        e.on = enabled;
                    }
                    inside = None;
                } else if !t.empty {
                    enabled = true;
                    let known = KNOWN.iter().find(|k| k.0.eq_ignore_ascii_case(&name));
                    inside = Some(known.is_some());
                    if let Some(k) = known {
                        let score = scores.get(&k.1.to_lowercase()).copied().unwrap_or(0);
                        events.push(EventDef::new(k, score));
                    }
                }
                continue;
            }
            if t.closing {
                weather &= name != "weather";
                continue;
            }
            let value = t.get("value").unwrap_or("").trim().to_string();
            let v = value.parse::<f32>().ok();
            if let Some(known) = inside {
                let Some(e) = events.last_mut().filter(|_| known) else {
                    continue;
                };
                match (name.as_str(), v) {
                    ("enabled", Some(v)) => enabled = v != 0.0,
                    ("averagefrequency", Some(v)) => e.frequency = v,
                    ("worth", Some(v)) => e.worth = v,
                    ("resolvevalue", Some(v)) => e.reward = v as i64,
                    ("supervisorstart", _) => e.start = value,
                    ("supervisorfinish", _) if !value.is_empty() => e.solved = value,
                    (_, Some(v)) => {
                        e.numbers.insert(name, v);
                    }
                    _ => {}
                }
                continue;
            }
            if name == "climate" {
                self.climate.clear();
                self.first_weather = t.get("initial").unwrap_or("").to_lowercase();
            } else if name == "weather" {
                weather = !t.empty;
                self.climate.push(Climate {
                    name: t.get("name").unwrap_or("").to_lowercase(),
                    change: number(&t, "changeduration").unwrap_or(15.0),
                    min: number(&t, "minduration").unwrap_or(60.0),
                    max: number(&t, "maxduration").unwrap_or(180.0),
                    fog_color: [255.0; 3],
                    ..Default::default()
                });
            }
            if weather {
                let Some(w) = self.climate.last_mut() else {
                    continue;
                };
                let much = number(&t, "intensity").unwrap_or(0.0);
                match name.as_str() {
                    "fog" => {
                        w.fog = much;
                        w.fog_color = t.get("color").and_then(color).unwrap_or(w.fog_color);
                    }
                    "rain" => w.rain = much,
                    "storm" => w.storm = much,
                    "flash" => w.flash = number(&t, "frequencyfactor").unwrap_or(0.0),
                    "transition" => {
                        if let Some(to) = t.get("state") {
                            let weight = number(&t, "weight").unwrap_or(1.0);
                            w.next.push((to.to_lowercase(), weight));
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if name == "starttime" {
                if let Some((h, m)) = value.split_once(':') {
                    if let (Ok(h), Ok(m)) = (h.parse::<f32>(), m.parse::<f32>()) {
                        self.start_time = h * 60.0 + m;
                    }
                } else if let Some(h) = number(&t, "hour") {
                    self.start_time = h * 60.0 + number(&t, "minute").unwrap_or(0.0);
                }
            }
            if name == "wait" {
                self.bodies.0 = number(&t, "min").unwrap_or(self.bodies.0);
                self.bodies.1 = number(&t, "max").unwrap_or(self.bodies.1);
            } else if name == "killedperson" {
                self.bodies.2 = number(&t, "safetyradius").unwrap_or(self.bodies.2);
            }
            let Some(v) = v else { continue };
            match name.as_str() {
                "timespeedfactor" => self.time_speed = v,
                "startbudget" => self.budget = v as i64,
                "maxbudget" => self.max_budget = v as i64,
                "buyfactor" => self.buy_factor = v,
                "sellfactor" => self.sell_factor = v,
                "earnings" => self.earnings = v as i64,
                "maxparkingspace" => self.parking = v.max(0.0) as u32,
                "injuredsavedreward" => self.reward = v as i64,
                "initialeventwaitduration" => self.first_wait = v,
                "mindurationbetweenevents" => self.min_gap = v,
                "maxidleduration" => self.max_idle = v,
                "maxconcurrentlyevents" => self.together = v as usize,
                "globaleventfrequencyfactor" => self.often = v,
                "upperlimiteasy" => self.limits[0] = v,
                "upperlimitmedium" => self.limits[1] = v,
                "upperlimithard" => self.limits[2] = v,
                "timefactor" => self.growth = v,
                "challengeabortratingdifference" => self.abort = v,
                "initialscoreperminute" => self.score_per_minute = v,
                "traincycle" => self.train = v,
                "factor" => match t.get("name").unwrap_or("") {
                    "Burning Houses" => self.burning_house = v,
                    "Burning Objects" => self.burning_object = v,
                    "Gangsters" => self.gangster = v,
                    "Injured Persons" => self.injured = v,
                    "Dead Persons" => self.dead = v,
                    "Contaminated Persons" => self.contaminated = v,
                    _ => {}
                },
                _ if name.starts_with("score") => {
                    scores.insert(name, v as i64);
                }
                _ => {}
            }
        }
        events.retain(|e| e.frequency > 0.0);
        if !events.is_empty() {
            self.events = events;
        }
    }

    pub fn limit(&self, d: Difficulty) -> f32 {
        self.limits[d as usize]
    }

    /// Seconds until the next event; `r` is random, 0..1.
    pub fn next_gap(&self, r: f32) -> f32 {
        let sum: f32 = self.possible().map(|e| e.often()).sum();
        let per_second = sum * self.often.max(0.1) / 600.0;
        let wait = -(1.0 - r.clamp(0.0, 0.98)).ln() / per_second.max(1e-4);
        wait.max(self.min_gap)
    }

    /// An event by frequency; `r` is random, 0..1.
    pub fn choose(&self, r: f32) -> Option<&EventDef> {
        let total: f32 = self.possible().map(|e| e.often()).sum();
        let mut left = r.clamp(0.0, 0.9999) * total;
        self.possible().filter(|e| e.often() > 0.0).find(|e| {
            left -= e.often();
            left < 0.0
        })
    }

    /// Everything that may happen today.
    fn possible(&self) -> impl Iterator<Item = &EventDef> {
        let all = self.events.iter();
        all.filter(|e| self.all || e.on && right_day(e))
    }

    /// May this happen, going by the files and the player?
    pub fn wants(&self, kind: Kind) -> Option<&EventDef> {
        self.possible().find(|e| e.kind == kind)
    }

    /// The player's wish for everything there is; what the files do not
    /// even mention comes with ordinary numbers.
    pub fn want_all(&mut self, all: bool) {
        self.all = all;
        if !all {
            return;
        }
        for k in &KNOWN {
            // the same again with a restriction
            let again = ["NoHouses", "NoWater"].iter().any(|n| k.0.ends_with(n));
            if !again && self.event(k.0).is_none() {
                self.events.push(EventDef {
                    on: false,
                    frequency: 1.0,
                    ..EventDef::new(k, 500)
                });
            }
        }
    }

    pub fn event(&self, tag: &str) -> Option<&EventDef> {
        self.events.iter().find(|e| e.tag.eq_ignore_ascii_case(tag))
    }

    /// Everything that can happen, in the order of the game.
    pub fn all_events(&self) -> Vec<EventDef> {
        KNOWN.iter().filter_map(|k| self.any_event(k.0)).collect()
    }

    /// Any event of the game, with the numbers of this mode if it has it.
    pub fn any_event(&self, tag: &str) -> Option<EventDef> {
        let known = KNOWN.iter().find(|k| k.0.eq_ignore_ascii_case(tag))?;
        let own = self.event(tag).cloned();
        Some(own.unwrap_or_else(|| EventDef::new(known, 500)))
    }
}

/// `EFPEventCarAccident`: Car accident.
pub fn plain_name(tag: &str) -> String {
    let tag = tag.trim_start_matches("EFP").trim_start_matches("Event");
    let mut name = String::new();
    for c in tag.chars() {
        if c.is_uppercase() && !name.is_empty() {
            name.push(' ');
            name.push(c.to_ascii_lowercase());
        } else {
            name.push(c);
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_events() {
        assert_eq!(plain_name("EFPEventCarAccident"), "Car accident");
        assert_eq!(plain_name("EFPHostageTaking"), "Hostage taking");
    }

    const GENERAL: &str = r#"<freeplayparameters><StartBudget value="1"/>
        <ScoreStroke value="750"/><ScoreRowdy value="2000"/>
        <events><EFPRowdy><AverageFrequency value="9"/></EFPRowdy></events></freeplayparameters>"#;
    const MODE: &str = r#"<freeplayparameters><StartBudget value="75000"/><starttime value="7:30"/>
        <Rating><UpperLimitHard value = "75.0" /><Factor name="Gangsters" value="12.0" /></Rating>
        <events><!-- x --><EFPEventStroke><Enabled value = "1" />
        <AverageFrequency value = "0.6" /><Worth value = "4.0" />
        <SupervisorStart value = "ID_SUPERV_EVENT22" /><MaxDistance value="50"/></EFPEventStroke>
        <EFPRowdy><Enabled value="0"/><AverageFrequency value="2"/></EFPRowdy>
        <EFPUnknown><AverageFrequency value="5"/></EFPUnknown></events>
        <cleanup><wait min="300.0" max="1200.0"/><killedperson safetyradius="25.0"/></cleanup>
        <climate initial="fair"><weather name="fair" minduration="60" maxduration="180">
        <fog intensity="0.3" color="7F7F7F"/><flash frequencyfactor="1"/>
        <transition state="cloudy" weight="1.5"/></weather></climate></freeplayparameters>"#;

    #[test]
    fn reads_mode_over_general() {
        let p = Params::parse(GENERAL, MODE);
        assert_eq!(p.budget, 75_000);
        assert_eq!(p.start_time, 450.0);
        assert_eq!(p.gangster, 12.0);
        assert_eq!(p.bodies, (300.0, 1200.0, 25.0));
        assert_eq!(p.limit(Difficulty::Hard), 75.0);
        let on = p.events.iter().filter(|e| e.on).count();
        assert_eq!((p.events.len(), on), (2, 1), "unknown events are out");
        let e = &p.events[0];
        assert_eq!((e.kind, e.score, e.worth), (Kind::Medical, 750, 4.0));
        assert_eq!(e.start, "ID_SUPERV_EVENT22");
        assert_eq!(e.distance("maxdistance", 1.0), 5000.0);
        assert_eq!(p.choose(0.5), Some(e));
        assert!(p.next_gap(0.0) >= p.min_gap);
        assert!(p.wants(Kind::Rowdy).is_none(), "the mode turns it off");
        let mut p = p;
        p.want_all(true);
        assert!(p.wants(Kind::Rowdy).is_some_and(|e| e.score == 2000));
        assert!(p.wants(Kind::Zombies).is_some());
        p.want_all(false);
        assert!(p.wants(Kind::Rowdy).is_none());
    }

    #[test]
    fn dates() {
        assert_eq!(month_and_day(0), (1, 1));
        assert_eq!(month_and_day(59), (3, 1));
        // 29 February and 31 December 2024
        assert_eq!(month_and_day(19_782), (2, 29));
        assert_eq!(month_and_day(20_088), (12, 31));
    }

    #[test]
    fn reads_the_weather() {
        let p = Params::parse(GENERAL, MODE);
        assert_eq!(p.first_weather, "fair");
        let w = &p.climate[0];
        assert_eq!((w.fog, w.fog_color, w.flash), (0.3, [127.0; 3], 1.0));
        assert_eq!(w.next, [("cloudy".to_string(), 1.5)]);
    }

    #[test]
    fn tames_luck_based_frequencies() {
        let mode = r#"<freeplayparameters><events>
            <EFPEventSuicideDrowning><Enabled value="1"/><AverageFrequency value="50.0"/></EFPEventSuicideDrowning>
            <EFPEventCarTheft><Enabled value="1"/><AverageFrequency value="30.0"/></EFPEventCarTheft>
        </events></freeplayparameters>"#;
        let p = Params::parse("", mode);
        assert_eq!(p.event("EFPEventSuicideDrowning").unwrap().often(), 1.0);
        assert_eq!(p.event("EFPEventCarTheft").unwrap().often(), 1.5);
    }
}
