//! What a script remembers, in a form that can be written to a file.

use crate::{Instance, Program, Value};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Stored {
    Void,
    Null,
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Handle(String, i64),
    Vec3([f64; 3]),
    Array(Vec<Stored>),
    Struct(String, BTreeMap<String, Stored>),
    List(String, Vec<Stored>),
}

impl From<&Value> for Stored {
    fn from(v: &Value) -> Stored {
        let all =
            |l: &std::cell::RefCell<Vec<Value>>| l.borrow().iter().map(Stored::from).collect();
        match v {
            Value::Void => Stored::Void,
            Value::Null => Stored::Null,
            Value::Int(i) => Stored::Int(*i),
            Value::Float(f) => Stored::Float(*f),
            Value::Bool(b) => Stored::Bool(*b),
            Value::Str(s) => Stored::Str(s.to_string()),
            Value::Handle { class, id } => Stored::Handle(class.to_string(), *id),
            Value::Vec3(p) => Stored::Vec3(*p),
            Value::Array(a) => Stored::Array(all(a)),
            Value::Struct(class, fields) => {
                let fields = fields.borrow();
                let fields = fields.iter().map(|(k, v)| (k.clone(), Stored::from(v)));
                Stored::Struct(class.to_string(), fields.collect())
            }
            Value::List(class, items) => Stored::List(class.to_string(), all(items)),
        }
    }
}

impl From<&Stored> for Value {
    fn from(s: &Stored) -> Value {
        let all = |l: &[Stored]| -> Vec<Value> { l.iter().map(Value::from).collect() };
        match s {
            Stored::Void => Value::Void,
            Stored::Null => Value::Null,
            Stored::Int(i) => Value::Int(*i),
            Stored::Float(f) => Value::Float(*f),
            Stored::Bool(b) => Value::Bool(*b),
            Stored::Str(s) => Value::str(s),
            Stored::Handle(class, id) => Value::handle(class, *id),
            Stored::Vec3(p) => Value::Vec3(*p),
            Stored::Array(a) => Value::Array(std::rc::Rc::new(std::cell::RefCell::new(all(a)))),
            Stored::Struct(class, fields) => {
                let fields = fields.iter();
                let fields = fields.map(|(k, v)| (k.as_str(), Value::from(v)));
                Value::new_struct(class, fields.collect())
            }
            Stored::List(class, items) => Value::list(class, all(items)),
        }
    }
}

/// The variables of a script and of one of its objects.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Memory {
    globals: BTreeMap<String, Stored>,
    fields: BTreeMap<String, Stored>,
}

impl Memory {
    pub fn of(program: &Program, instance: &Instance) -> Memory {
        let fields = instance.fields.iter();
        Memory {
            globals: program
                .all_globals()
                .iter()
                .map(|(k, v)| (k.clone(), Stored::from(v)))
                .collect(),
            fields: fields.map(|(k, v)| (k.clone(), Stored::from(v))).collect(),
        }
    }

    /// Only what the script still has is put back.
    pub fn recall(&self, program: &Program, instance: &mut Instance) {
        for (name, v) in &self.globals {
            program.set_global(name, Value::from(v));
        }
        for (name, v) in &self.fields {
            if let Some(f) = instance.fields.get_mut(name) {
                *f = Value::from(v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let v = Value::list(
            "PersonList",
            vec![
                Value::handle("Person", 7),
                Value::str("a"),
                Value::Vec3([1.0, 2.0, 3.0]),
                Value::new_struct("MoveResult", vec![("x", Value::Float(0.5))]),
            ],
        );
        let s = Stored::from(&v);
        assert_eq!(Stored::from(&Value::from(&s)), s);
    }
}
