//! Unit definitions: `Units/<Vehicles|Personnel|Equipment>/<Department>/<NNNName>/unit.xml`.
//!
//! ```xml
//! <unit id="ITW">
//!   <campaign> <missions value="…"> <prototype name="mod:…e4p"/> <price value="6000"/> … </missions> </campaign>
//!   <freeplay> <missions value="…"> <prototype …/> <price …/> <speed value="80"/> <count value="0"/> … </missions> </freeplay>
//! </unit>
//! ```
//!
//! The folder name starts with a number that orders the units in the menu.

use crate::modinfo::decode_text;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct UnitParams {
    pub prototype: String,
    /// Prototypes by `level`: how somebody with that much training looks.
    pub levels: Vec<(i32, String)>,
    pub price: Option<i32>,
    /// Top speed as written in the file (km/h-like units).
    pub speed: Option<f32>,
    /// How many are available in free play (`None` = not limited/not given).
    pub count: Option<i32>,
    /// Room for persons (vehicles) or room a person takes (personnel).
    pub space: Option<i32>,
    /// Places for patients or prisoners.
    pub loadspace: Option<i32>,
    /// Crew types this vehicle can carry: (personnel unit id, how many come
    /// with the vehicle).
    pub personnel: Vec<(String, u32)>,
    /// The missions it can be ordered in, by number.
    pub missions: Vec<i32>,
    /// Not in the menu; something else brings it (a boat on its trailer).
    pub hidden: bool,
    /// `sendmode` 2: it is sent to a target, flies over it and is gone.
    pub flies_over: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct UnitDef {
    pub id: String,
    pub campaign: Option<UnitParams>,
    pub freeplay: Option<UnitParams>,
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(a) = rest.find("<!--") {
        out.push_str(&rest[..a]);
        rest = rest[a..].find("-->").map_or("", |b| &rest[a + b + 3..]);
    }
    out.push_str(rest);
    out
}

fn attr_in(text: &str, tag: &str, attr: &str) -> Option<String> {
    let tags = crate::emitter::xml_tags(text);
    let found = tags.iter().find(|t| t.name.eq_ignore_ascii_case(tag))?;
    found.attrs.get(&attr.to_ascii_lowercase()).cloned()
}

fn section(text: &str, name: &str) -> Option<UnitParams> {
    let start = text.find(&format!("<{name}>"))?;
    let end = text[start..]
        .find(&format!("</{name}>"))
        .map_or(text.len(), |e| e + start);
    let full = &text[start..end];
    // personnel lists contain nested <unit> tags; only look before them
    let block = full.split("<personnel").next().unwrap_or(full);
    let mut personnel = Vec::new();
    if let Some(p) = full.find("<personnel>") {
        let list = &full[p..];
        let list = &list[..list.find("</personnel>").unwrap_or(list.len())];
        for part in list.split("<unit ").skip(1) {
            let tag = format!("<unit {part}");
            let Some(id) = attr_in(&tag, "unit", "id") else {
                continue;
            };
            let count = attr_in(&tag, "defaultcount", "value")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            personnel.push((id, count));
        }
    }
    let prototype = attr_in(block, "prototype", "name")?;
    let tags = crate::emitter::xml_tags(block);
    let levels = tags
        .iter()
        .filter(|t| t.name.eq_ignore_ascii_case("prototype"))
        .filter_map(|t| {
            let level: i32 = t.attrs.get("level")?.trim().parse().ok()?;
            Some((level, t.attrs.get("name")?.clone()))
        })
        .collect();
    Some(UnitParams {
        prototype,
        levels,
        price: attr_in(block, "price", "value").and_then(|v| v.trim().parse().ok()),
        speed: attr_in(block, "speed", "value").and_then(|v| v.trim().parse().ok()),
        count: attr_in(block, "count", "value").and_then(|v| v.trim().parse().ok()),
        loadspace: attr_in(block, "loadspace", "value").and_then(|v| v.trim().parse().ok()),
        space: attr_in(block, "space", "value").and_then(|v| v.trim().parse().ok()),
        personnel,
        missions: attr_in(block, "missions", "value")
            .map(|v| {
                v.split_whitespace()
                    .filter_map(|n| n.parse().ok())
                    .collect()
            })
            .unwrap_or_default(),
        hidden: attr_in(block, "hidden", "value").is_some_and(|v| v.trim() == "1"),
        flies_over: attr_in(block, "sendmode", "value").is_some_and(|v| v.trim() == "2"),
    })
}

impl UnitDef {
    pub fn parse(data: &[u8]) -> Option<UnitDef> {
        let text = strip_comments(&decode_text(data));
        Some(UnitDef {
            id: attr_in(&text, "unit", "id").unwrap_or_default(),
            campaign: section(&text, "campaign"),
            freeplay: section(&text, "freeplay"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unit() {
        let xml = r#"<unit id="ITW">
	<campaign><missions value="1 2">
		<prototype name="mod:Prototypes/Vehicles/Ambulance/itw.e4p" />
		<price value="6000" /><speed value="80" />
	</missions></campaign>
	<freeplay><missions value="1">
		<prototype name="mod:Prototypes/Vehicles/Ambulance/itw2.e4p" />
		<price value="500" /><speed value="120" /><count value="6" />
		<personnel><unit id="DOCTOR"><defaultcount value="1" /></unit></personnel>
	</missions></freeplay>
</unit>"#;
        let mut data = vec![0xFF, 0xFE];
        for u in xml.encode_utf16() {
            data.extend_from_slice(&u.to_le_bytes());
        }
        let u = UnitDef::parse(&data).unwrap();
        assert_eq!(u.id, "ITW");
        assert_eq!(u.campaign.as_ref().unwrap().price, Some(6000));
        assert_eq!(u.campaign.as_ref().unwrap().missions, [1, 2]);
        let f = u.freeplay.unwrap();
        assert_eq!(f.prototype, "mod:Prototypes/Vehicles/Ambulance/itw2.e4p");
        assert_eq!(f.speed, Some(120.0));
        assert_eq!(f.count, Some(6));
    }

    #[test]
    fn knows_the_best_trained() {
        let xml = r#"<unit id="PROFILER"><freeplay><missions value="1"><prototypes>
            <prototype name="a.e4p" level="0" />
            <prototype name="c.e4p" level="2" />
            <prototype name="b.e4p" level="1" />
        </prototypes></missions></freeplay></unit>"#;
        let f = UnitDef::parse(xml.as_bytes()).unwrap().freeplay.unwrap();
        assert_eq!(
            (f.prototype.as_str(), f.levels.len(), f.levels[1].1.as_str()),
            ("a.e4p", 3, "c.e4p")
        );
    }

    #[test]
    fn parses_personnel() {
        let xml = r#"<unit id="RTW"><freeplay><missions value="1">
            <prototype name="mod:Prototypes/Vehicles/Ambulance/rtw.e4p" />
            <!-- <prototype name="old.e4p" /> -->
            <personnel>
                <unit id="DOCTOR"><defaultcount value   =   "1" /></unit>
                <unit id="PARAMEDICS">
                    <defaultcount value="2" />
                </unit>
                <unit id="DIVER" />
            </personnel>
        </missions></freeplay></unit>"#;
        let u = UnitDef::parse(xml.as_bytes()).unwrap();
        let f = u.freeplay.unwrap();
        assert_eq!(f.prototype, "mod:Prototypes/Vehicles/Ambulance/rtw.e4p");
        assert_eq!(
            f.personnel,
            vec![
                ("DOCTOR".to_string(), 1),
                ("PARAMEDICS".to_string(), 2),
                ("DIVER".to_string(), 0)
            ]
        );
    }
}
