//! Interpreter for Emergency 4's scripts.
//!
//! EM4 runs its commands (`Scripts/Game/Command/*.script`) and missions
//! (`Scripts/Game/Mission/*.script`) from source code in a small C++
//! dialect: `object Name : CommandScript { ... }`, value-type wrappers
//! (`Vehicle v(Caller);`), pointers, `const char X[] = "..."`, enums,
//! `switch`, `for`, and calls into the engine (`Game::…`,
//! `Caller->PushActionMove(…)`). Mods ship their own scripts, so running
//! these is what makes mods work.
//!
//! The engine side is supplied through [`Host`].

pub mod ast;
mod calls;
mod interp;
mod lexer;
mod parser;
mod stored;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

pub use calls::EngineCall;
pub use interp::{Instance, Program};
pub use stored::Memory;

#[derive(Debug, thiserror::Error, Clone, PartialEq)]
pub enum ScriptError {
    #[error("line {line}: {message}")]
    Parse { line: u32, message: String },
    #[error("{0}")]
    Runtime(String),
}

#[derive(Debug, Clone)]
pub enum Value {
    Void,
    Null,
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Rc<str>),
    /// A game object seen through one of the API classes (`GameObject`,
    /// `Vehicle`, `Person`, `Actor`, …). `id` < 0 is an invalid object.
    Handle {
        class: Rc<str>,
        id: i64,
    },
    Vec3([f64; 3]),
    Array(Rc<RefCell<Vec<Value>>>),
    /// Engine structs with fields (`MoveResult`, …).
    Struct(Rc<str>, Rc<RefCell<BTreeMap<String, Value>>>),
    /// `PersonList`, `GameObjectList`, `VehicleList`, `ActorList`.
    List(Rc<str>, Rc<RefCell<Vec<Value>>>),
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(Rc::from(s))
    }

    pub fn handle(class: &str, id: i64) -> Value {
        Value::Handle {
            class: Rc::from(class),
            id,
        }
    }

    pub fn list(class: &str, items: Vec<Value>) -> Value {
        Value::List(Rc::from(class), Rc::new(RefCell::new(items)))
    }

    pub fn new_struct(class: &str, fields: Vec<(&str, Value)>) -> Value {
        Value::Struct(
            Rc::from(class),
            Rc::new(RefCell::new(
                fields
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect(),
            )),
        )
    }

    pub fn as_int(&self) -> i64 {
        match self {
            Value::Int(v) => *v,
            Value::Float(f) => *f as i64,
            Value::Bool(b) => *b as i64,
            Value::Handle { id, .. } => *id,
            Value::Str(s) => s.trim().parse().unwrap_or(0),
            _ => 0,
        }
    }

    pub fn as_float(&self) -> f64 {
        match self {
            Value::Float(f) => *f,
            Value::Str(s) => s.trim().parse().unwrap_or(0.0),
            other => other.as_int() as f64,
        }
    }

    pub fn as_str(&self) -> String {
        match self {
            Value::Str(s) => s.to_string(),
            Value::Int(v) => v.to_string(),
            Value::Float(v) => v.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => String::new(),
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::Void | Value::Null => false,
            Value::Int(v) => *v != 0,
            Value::Float(f) => *f != 0.0,
            Value::Bool(b) => *b,
            Value::Str(_) => true,
            Value::Handle { .. } => true,
            _ => true,
        }
    }

    /// Id of a game object, or -1.
    pub fn handle_id(&self) -> i64 {
        match self {
            Value::Handle { id, .. } => *id,
            _ => -1,
        }
    }

    pub fn equals(&self, other: &Value) -> bool {
        use Value::*;
        match (self, other) {
            (Handle { id: a, .. }, Handle { id: b, .. }) => a == b,
            (Null, Null) | (Void, Void) => true,
            (Null, Handle { .. }) | (Handle { .. }, Null) => false,
            (Str(a), Str(b)) => a == b,
            (Vec3(a), Vec3(b)) => a == b,
            (Float(_), _) | (_, Float(_)) => self.as_float() == other.as_float(),
            _ => self.as_int() == other.as_int(),
        }
    }
}

/// The engine, as seen by scripts.
pub trait Host {
    /// Engine constants (`ACTOR_VEHICLE`, `ACTION_NEWLIST`, …).
    fn constant(&mut self, name: &str) -> Option<Value>;
    /// `Game::Something(…)`; `scope` is empty for free functions
    /// (`StrCompare`, …).
    fn call_static(&mut self, scope: &str, name: &str, args: &mut [Value])
        -> Result<Value, String>;
    /// `obj->Something(…)` on an engine object.
    fn call_method(
        &mut self,
        target: &Value,
        name: &str,
        args: &mut [Value],
    ) -> Result<Value, String>;
    /// A call a script object makes on itself that it doesn't define
    /// (base class functions). `Ok(None)` records it as a setting.
    fn call_self(
        &mut self,
        _object: &str,
        _name: &str,
        _args: &mut [Value],
    ) -> Result<Option<Value>, String> {
        Ok(None)
    }
    /// `Type name(args);` for engine types; `None` falls back to the
    /// interpreter's defaults (wrappers around the first argument).
    fn construct(&mut self, _ty: &str, _args: &[Value]) -> Option<Value> {
        None
    }
    /// `obj.field` on an engine value.
    fn get_member(&mut self, _target: &Value, _field: &str) -> Option<Value> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct TestHost {
        log: Vec<String>,
        passengers: Vec<i64>,
    }

    impl Host for TestHost {
        fn constant(&mut self, name: &str) -> Option<Value> {
            Some(Value::Int(match name {
                "ACTOR_VEHICLE" => 2,
                "ACTOR_PERSON" => 4,
                "ACTION_NEWLIST" => 0,
                "ACTION_APPEND" => 1,
                "RESTRICT_SELFEXECUTE" => 8,
                _ => return None,
            }))
        }
        fn call_static(
            &mut self,
            scope: &str,
            name: &str,
            args: &mut [Value],
        ) -> Result<Value, String> {
            self.log.push(format!("{scope}::{name}({})", args.len()));
            Ok(match name {
                "StrCompare" => Value::Int(if args[0].as_str() == args[1].as_str() {
                    0
                } else {
                    1
                }),
                _ => Value::Void,
            })
        }
        fn call_method(
            &mut self,
            target: &Value,
            name: &str,
            args: &mut [Value],
        ) -> Result<Value, String> {
            let id = target.handle_id();
            self.log.push(format!("{id}.{name}"));
            Ok(match name {
                "IsValid" => Value::Bool(id >= 0),
                "GetType" => Value::Int(if id == 1 { 2 } else { 4 }),
                "GetID" => Value::Int(id),
                "GetNumPassengers" => Value::Int(self.passengers.len() as i64),
                "GetPassengers" => Value::list(
                    "PersonList",
                    self.passengers
                        .iter()
                        .map(|p| Value::handle("Person", *p))
                        .collect(),
                ),
                "HasAnimation" => Value::Bool(false),
                "PushActionLeaveCar" => {
                    self.log
                        .push(format!("leave {id} -> {}", args[1].handle_id()));
                    Value::Void
                }
                _ => Value::Void,
            })
        }
    }

    const EMPTYCAR: &str = r#"
const char NAME[] = "EmptyCar";
int Counter = 0;
object EmptyCar : CommandScript
{
	EmptyCar()
	{
		SetValidTargets(ACTOR_VEHICLE);
		SetRestrictions(RESTRICT_SELFEXECUTE);
		SetPriority(100);
		SetIcon("emptycar");
	}
	bool CheckPossible(GameObject *Caller)
	{
		if (!Caller->IsValid() || Caller->GetType() != ACTOR_VEHICLE)
			return false;
		Vehicle v(Caller);
		return v.GetNumPassengers() > 0;
	}
	void PushActions(GameObject *Caller, Actor *Target, int childID)
	{
		Vehicle v(Caller);
		PersonList l = v.GetPassengers();
		for(int i=0; i<l.GetNumPersons(); i++)
			if (!l.GetPerson(i)->HasAnimation("bark"))
				l.GetPerson(i)->PushActionLeaveCar(ACTION_NEWLIST, Target);
		Counter += 1;
	}
};
"#;

    #[test]
    fn runs_a_command() {
        let p = Program::parse("emptycar", EMPTYCAR).unwrap();
        assert_eq!(
            p.objects(),
            vec![("EmptyCar".into(), Some("CommandScript".into()))]
        );
        let mut host = TestHost::default();
        let mut cmd = p.instantiate("EmptyCar", &mut host).unwrap();
        assert_eq!(cmd.setting("SetIcon").unwrap()[0].as_str(), "emptycar");
        assert_eq!(cmd.setting("SetPriority").unwrap()[0].as_int(), 100);
        let car = Value::handle("GameObject", 1);
        let r = p
            .call_method(&mut cmd, "CheckPossible", vec![car.clone()], &mut host)
            .unwrap();
        assert!(!r.truthy());
        host.passengers = vec![7, 8];
        let r = p
            .call_method(&mut cmd, "CheckPossible", vec![car.clone()], &mut host)
            .unwrap();
        assert!(r.truthy());
        p.call_method(
            &mut cmd,
            "PushActions",
            vec![car.clone(), car.clone(), Value::Int(0)],
            &mut host,
        )
        .unwrap();
        assert!(host.log.contains(&"leave 7 -> 1".to_string()));
        assert!(host.log.contains(&"leave 8 -> 1".to_string()));
        assert_eq!(p.global("Counter").unwrap().as_int(), 1);
    }

    #[test]
    fn expressions() {
        let src = r#"
enum E { A, B = 5, C };
int F(int x) { return x * 2 + C; }
float G() { float f = 1.5f; f *= 2; return f; }
int H() {
    char * names[2];
    names[0] = "ParkAtBase";
    int c = int(names[0][4]) - 32;
    int s = 0;
    for (int i = 0; i < 10; i++) { if (i == 3) continue; if (i > 6) break; s += i; }
    switch (s) { case 18: s = 100; case 99: s += 1; break; default: s = -1; }
    Vector v(1.f, 2.f, 3.f);
    v.x = 10;
    return c + s + int(v.x) + (s > 50 ? 1 : 0) + (A | B);
}
bool S() { return StrCompare("a", "a") == 0; }
"#;
        let p = Program::parse("t", src).unwrap();
        let mut host = TestHost::default();
        assert_eq!(
            p.call_function("F", vec![Value::Int(3)], &mut host)
                .unwrap()
                .as_int(),
            12
        );
        assert_eq!(
            p.call_function("G", vec![], &mut host).unwrap().as_float(),
            3.0
        );
        // 'A' (65) - 32 = 33; s: 0+1+2+4+5+6 = 18 -> 100 -> 101; +10 +1 +5
        assert_eq!(
            p.call_function("H", vec![], &mut host).unwrap().as_int(),
            33 + 101 + 10 + 1 + 5
        );
        assert!(p.call_function("S", vec![], &mut host).unwrap().truthy());
    }

    #[test]
    fn endless_loops_are_stopped() {
        let p = Program::parse("t", "void F() { int i = 0; while (true) { i++; } }").unwrap();
        let mut host = TestHost::default();
        assert!(p.call_function("F", vec![], &mut host).is_err());
    }
}

#[cfg(test)]
mod compare_tests {
    use super::*;
    struct H;
    impl Host for H {
        fn constant(&mut self, _n: &str) -> Option<Value> {
            None
        }
        fn call_static(&mut self, s: &str, n: &str, a: &mut [Value]) -> Result<Value, String> {
            assert_eq!((s, n), ("", "StrCompare"));
            Ok(Value::Int((a[0].as_str() != a[1].as_str()) as i64))
        }
        fn call_method(&mut self, _t: &Value, n: &str, _a: &mut [Value]) -> Result<Value, String> {
            Ok(Value::str(if n == "GetPrototypeFileName" {
                "x.e4p"
            } else {
                ""
            }))
        }
    }

    #[test]
    fn only_the_matching_branch_runs() {
        let src = r#"
const char PROTO_HW[] = "a.e4p";
const char PROTO_X[] = "x.e4p";
object T : CommandScript {
  int Test() {
    Vehicle v;
    int id = 0;
    if (StrCompare(v.GetPrototypeFileName(), PROTO_HW) == 0)
        id = id + 100;

    if (StrCompare(v.GetPrototypeFileName(), PROTO_X) == 0)
        id = id + 1;
    return id;
  }
};
"#;
        let p = Program::parse("t", src).unwrap();
        let mut t = p.instantiate("T", &mut H).unwrap();
        let v = p.call_method(&mut t, "Test", vec![], &mut H).unwrap();
        assert_eq!(v.as_int(), 1);
    }
}

#[cfg(test)]
mod pointer_tests {
    use super::*;
    struct Nobody;
    impl Host for Nobody {
        fn constant(&mut self, _n: &str) -> Option<Value> {
            None
        }
        fn call_static(&mut self, _s: &str, n: &str, _a: &mut [Value]) -> Result<Value, String> {
            Err(n.into())
        }
        fn call_method(&mut self, _t: &Value, n: &str, _a: &mut [Value]) -> Result<Value, String> {
            Err(n.into())
        }
    }

    #[test]
    fn a_helper_class_of_the_script_is_called_by_its_name() {
        let src = r#"
class Helper : CommandScript { int Twice(int a) { return Add(a, a); } int Add(int a, int b) { return a + b; } };
object T : MissionScript { int Test() { return Helper::Twice(21); } };"#;
        let p = Program::parse("t", src).unwrap();
        let mut i = p.instantiate("T", &mut Nobody).unwrap();
        let r = p.call_method(&mut i, "Test", vec![], &mut Nobody);
        assert_eq!(r.unwrap().as_int(), 42);
    }

    #[test]
    fn a_script_writes_through_a_pointer_of_the_engine() {
        let src = r#"
object T : MissionScript {
  float Test(ActionCallback* Data) {
    float *time = reinterpret_cast<float*>(Data->Parameters[0].pValue);
    *time = (float) 8.f;
    return *time;
  }
};"#;
        let place = Rc::new(RefCell::new(vec![Value::Float(1.5)]));
        let one = Value::new_struct("P", vec![("pValue", Value::Array(place.clone()))]);
        let all = Value::Array(Rc::new(RefCell::new(vec![one])));
        let data = Value::new_struct("ActionCallback", vec![("Parameters", all)]);
        let p = Program::parse("t", src).unwrap();
        let mut i = p.instantiate("T", &mut Nobody).unwrap();
        let r = p.call_method(&mut i, "Test", vec![data], &mut Nobody);
        assert_eq!(r.unwrap().as_float(), 8.0);
        assert_eq!(place.borrow()[0].as_float(), 8.0);
    }

    #[test]
    fn a_variable_declared_again_in_a_block_is_the_same() {
        let src = "object T { float Test() { Vector pos; \
            if (true) { Vector pos = Vector(3, 4, 0); } return pos.y; } };";
        let p = Program::parse("t", src).unwrap();
        let mut i = p.instantiate("T", &mut Nobody).unwrap();
        let r = p.call_method(&mut i, "Test", vec![], &mut Nobody);
        assert_eq!(r.unwrap().as_float(), 4.0);
    }
}
