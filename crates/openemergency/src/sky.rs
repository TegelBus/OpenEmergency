//! The clock and the weather of the running game.

use oe_formats::emitter::xml_tags;
use oe_formats::modinfo::decode_text;

use super::*;
use crate::daylight::Sky;
use crate::mission::{Level, MissionState, Weather};

/// Missions whose scripts need another time than `campaign_params.xml` has
/// (that is the time of the free play before the mission): where the maps
/// keep theirs is not known yet. Mission 9 counts the hours until six in the
/// morning after.
const STARTS: [(i32, f32); 1] = [(9, 22.0)];

/// `StartTime` of each mission in `campaign_params.xml`, in hours.
fn start_times(text: &str) -> HashMap<i32, f32> {
    let mut found = HashMap::new();
    let mut mission = None;
    for t in xml_tags(text) {
        let number = |a: &str| t.get(a).and_then(|v| v.trim().parse::<f32>().ok());
        if t.name.eq_ignore_ascii_case("mission") {
            mission = number("index").map(|i| i as i32).filter(|_| !t.closing);
        } else if t.name.eq_ignore_ascii_case("starttime") {
            if let (Some(m), Some(h)) = (mission, number("hour")) {
                found.insert(m, h + number("minute").unwrap_or(0.0) / 60.0);
            }
        }
    }
    found
}

/// "22:30" in seconds since midnight.
pub(super) fn time_of_day(text: &str) -> Option<f32> {
    let (h, m) = text.split_once(':')?;
    let (h, m) = (h.trim().parse::<f32>().ok()?, m.trim().parse::<f32>().ok()?);
    Some((h * 3600.0 + m * 60.0).rem_euclid(86400.0))
}

impl App {
    /// The clock and the weather the map starts with.
    pub(super) fn set_sky(&mut self, state: &mut MissionState) {
        let level = |amount: f32| Level {
            amount,
            visible: true,
        };
        let map = self.world.as_ref().map(|w| &w.map);
        if let Some(a) = map.and_then(|m| m.atmosphere.as_ref()) {
            state.weather = Weather {
                rain: level(a.rain),
                snow: level(a.snow),
                fog: level(a.fog),
                flash: level(a.flash),
                storm: level(a.storm),
                fog_color: Some(a.fog_color.map(|c| c as f32)),
            };
        }
        if state.running {
            let index = self.mission_of(&self.map_path).map(|m| m.index);
            let file = self.vfs.as_ref();
            let file = file.and_then(|v| v.read("Specs/campaign_params.xml").ok());
            let times = start_times(&file.map(|d| decode_text(&d)).unwrap_or_default());
            let known = STARTS.iter().find(|s| Some(s.0) == index).map(|s| s.1);
            let hour = known.or_else(|| times.get(&index?).copied());
            state.clock = hour.unwrap_or(12.0) * 3600.0;
        } else {
            let p = &self.street.params;
            state.clock = p.start_time * 60.0;
            // a factor of one is a minute every second
            state.clock_speed = Some(p.time_speed * 60.0);
        }
        if let Some(t) = self.test_time {
            state.clock = t;
        }
        self.lightning = Default::default();
        self.lamps = Default::default();
    }

    /// Time goes by for the clock, the lamps and the lightning.
    pub(super) fn sky_step(&mut self, dt: f32) {
        if self.run.is_none() {
            self.state.pass_time(dt);
        }
        let amount = self.state.weather.flash.shown();
        if std::mem::take(&mut self.state.strike) {
            self.lightning.strike();
        }
        if self.lightning.update(dt, amount) {
            if let Some(vfs) = self.vfs.clone() {
                let file = ["thunder01.wav", "thunder02.wav"][self.sim_time as usize % 2];
                self.audio.play(&vfs, file, 0.8);
            }
        }
    }

    /// Light and weather now; also lights the lamps when it gets dark.
    pub(super) fn sky(&mut self) -> Sky {
        let picture = self.world.as_ref().and_then(|w| w.gradient.clone());
        let mut sky = Sky::at(
            picture.as_deref(),
            self.state.clock,
            &self.state.weather,
            self.lightning.brightness(),
        );
        sky.time = self.sim_time;
        if let Some(world) = self.world.clone() {
            self.lamps.update(
                &world,
                sky.lamps_on,
                self.state.clock,
                self.things.gone(),
                &self.open_houses,
                &self.things.lit,
            );
        }
        sky
    }

    /// What the weather sounds like (files in `Audio/Ambient`).
    pub(super) fn weather_sounds(&self) -> Vec<String> {
        let w = &self.state.weather;
        let pick = |amount: f32, files: [&str; 3]| {
            let i = ((amount * 3.0) as usize).min(2);
            (amount > 0.0).then(|| files[i].to_string())
        };
        let rain = ["rain01.wav", "rain02.wav", "rain03.wav"];
        let storm = ["wind01.wav", "wind02.wav", "storm01.wav"];
        let all = [
            pick(w.rain.shown(), rain),
            pick(w.storm.shown().max(w.snow.shown() * 0.3), storm),
        ];
        all.into_iter().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_when_missions_start() {
        let t = start_times(
            r#"<Missions><Mission index = "2"><StartTime hour = "16" minute = "30"/></Mission>
            <Mission index="6"><StartTime hour="6" minute="00"/></Mission></Missions>"#,
        );
        assert_eq!((t[&2], t[&6]), (16.5, 6.0));
        assert_eq!(time_of_day("22:30"), Some(81000.0));
        assert_eq!(time_of_day("x"), None);
    }
}
