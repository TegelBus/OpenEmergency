//! Names of animations. They live as long as the game; there are only so many.

use serde::{Deserialize, Deserializer, Serializer};
use std::cell::RefCell;
use std::collections::HashSet;

pub type Name = &'static str;

pub fn intern(s: &str) -> &'static str {
    thread_local! {
        static NAMES: RefCell<HashSet<&'static str>> = Default::default();
    }
    let s = s.to_lowercase();
    NAMES.with_borrow_mut(|n| match n.get(s.as_str()) {
        Some(x) => *x,
        None => {
            let x: &'static str = Box::leak(s.into_boxed_str());
            n.insert(x);
            x
        }
    })
}

pub fn serialize<S: Serializer>(name: &str, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(name)
}

pub fn deserialize<'d, D: Deserializer<'d>>(from: D) -> Result<Name, D::Error> {
    Ok(intern(&String::deserialize(from)?))
}
