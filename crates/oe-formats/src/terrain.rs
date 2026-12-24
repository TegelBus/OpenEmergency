//! `Specs/terrain.xml`: who may go where. Every terrain class (the areas of
//! a map have one) says for every kind of mover whether it can be there.
//!
//! ```xml
//! <terrains>
//!   <terrain name="Deep Water"> <car value="0.0"/> <boat value="1.0"/> … </terrain>
//! </terrains>
//! ```

use std::collections::HashMap;

use crate::emitter::xml_tags;

#[derive(Debug, Clone, PartialEq)]
pub struct Terrains {
    /// Class name, then mover ("boat", "diver", …); all lower case.
    classes: HashMap<String, HashMap<String, f32>>,
}

impl Default for Terrains {
    /// What the base game's file says about water.
    fn default() -> Terrains {
        Terrains::parse(
            r#"<terrain name="Shallow Water"><boat value="1"/></terrain>
               <terrain name="Deep Water"><boat value="1"/><ship value="1"/></terrain>
               <terrain name="Diver"><boat value="1"/><ship value="1"/><diver value="1"/></terrain>"#,
        )
    }
}

impl Terrains {
    pub fn parse(text: &str) -> Terrains {
        let mut classes: HashMap<String, HashMap<String, f32>> = HashMap::new();
        let mut current = None;
        for t in xml_tags(text) {
            if t.name.eq_ignore_ascii_case("terrain") {
                current = t.get("name").filter(|_| !t.closing).map(str::to_lowercase);
                if let Some(c) = &current {
                    classes.entry(c.clone()).or_default();
                }
            } else if let (Some(c), Some(v)) = (&current, t.get("value")) {
                if let (Some(m), Ok(v)) = (classes.get_mut(c), v.trim().parse()) {
                    m.insert(t.name.to_lowercase(), v);
                }
            }
        }
        Terrains { classes }
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// Can `mover` be in an area of this class? `None` when the file does
    /// not know the class.
    pub fn allows(&self, class: &str, mover: &str) -> Option<bool> {
        let c = self.classes.get(&class.to_lowercase())?;
        Some(c.get(mover).is_some_and(|v| *v > 0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_goes_where() {
        let t = Terrains::parse(
            r#"<?xml version="1.0"?><terrains>
            <terrain name="Road"><car value="1.0" /><boat value="0.0" /></terrain>
            <terrain name="Deep Water"><car value="0.0" /><boat value ="1.0" /></terrain>
            </terrains>"#,
        );
        assert_eq!(t.allows("deep water", "boat"), Some(true));
        assert_eq!(t.allows("Road", "boat"), Some(false));
        assert_eq!(t.allows("Road", "car"), Some(true));
        assert_eq!(t.allows("Lava", "car"), None);
    }

    #[test]
    fn divers_only_dive_in_diver_areas() {
        let t = Terrains::default();
        assert_eq!(t.allows("Diver", "diver"), Some(true));
        assert_eq!(t.allows("Deep Water", "diver"), Some(false));
    }
}
