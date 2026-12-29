//! Tree-walking interpreter.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use crate::ast::*;
use crate::{Host, ScriptError, Value};

/// A parsed script file with its globals.
pub struct Program {
    pub name: String,
    /// Engine functions it calls anywhere.
    pub engine_calls: std::collections::BTreeSet<crate::EngineCall>,
    functions: HashMap<String, Rc<Func>>,
    objects: HashMap<String, Rc<ObjectDef>>,
    object_order: Vec<String>,
    global_decls: Vec<Decl>,
    global_sets: Vec<Expr>,
    enums: Vec<(String, Option<Expr>)>,
    globals: RefCell<HashMap<String, Value>>,
    initialised: RefCell<bool>,
}

/// One instance of a script object (e.g. a command).
#[derive(Debug, Clone, Default)]
pub struct Instance {
    pub object: String,
    pub fields: HashMap<String, Value>,
    /// Calls to base-class functions the script made on itself, such as
    /// `SetIcon("extinguish")` in a command's constructor (last call wins).
    pub settings: BTreeMap<String, Vec<Value>>,
}

impl Instance {
    pub fn setting(&self, name: &str) -> Option<&[Value]> {
        self.settings.get(name).map(|v| v.as_slice())
    }
}

enum Flow {
    Normal,
    Break,
    Continue,
    Return(Value),
}

const STEP_LIMIT: u64 = 2_000_000;

struct Frame {
    scopes: Vec<HashMap<String, Value>>,
    /// Variables of blocks already left: the game's interpreter still knows
    /// them until the function ends, and scripts rely on it.
    left: HashMap<String, Value>,
}

impl Frame {
    /// `Vehicle car; switch (n) { case 1: Vehicle car = …; }`: to the game's
    /// interpreter that is one and the same variable. Only an object or place
    /// that has nothing in it yet is filled, so that nothing else changes.
    fn fill_outer(&mut self, name: &str, v: &Value) {
        let Some((_, outer)) = self.scopes.split_last_mut() else {
            return;
        };
        let known = outer.iter_mut().rev().find_map(|s| s.get_mut(name));
        match known {
            Some(old @ Value::Handle { id: ..0, .. }) if matches!(v, Value::Handle { .. }) => {
                *old = v.clone();
            }
            Some(old @ Value::Vec3(_)) if matches!(v, Value::Vec3(_)) => {
                if matches!(old, Value::Vec3(p) if *p == [0.0; 3]) {
                    *old = v.clone();
                }
            }
            _ => {}
        }
    }

    fn leave_block(&mut self) {
        if let Some(b) = self.scopes.pop() {
            self.left.extend(b);
        }
    }
}

struct Ctx<'a, H: Host + ?Sized> {
    prog: &'a Program,
    host: &'a mut H,
    inst: Option<&'a mut Instance>,
    steps: u64,
}

fn rt<T>(msg: impl Into<String>) -> Result<T, ScriptError> {
    Err(ScriptError::Runtime(msg.into()))
}

impl Program {
    pub fn parse(name: &str, src: &str) -> Result<Program, ScriptError> {
        let toks = crate::lexer::lex(src)?;
        let items = crate::parser::Parser::new(toks).parse_file()?;
        let mut p = Program {
            name: name.to_string(),
            engine_calls: crate::calls::collect(&items),
            functions: HashMap::new(),
            objects: HashMap::new(),
            object_order: Vec::new(),
            global_decls: Vec::new(),
            global_sets: Vec::new(),
            enums: Vec::new(),
            globals: RefCell::new(HashMap::new()),
            initialised: RefCell::new(false),
        };
        for item in items {
            match item {
                Item::Function(f) => {
                    p.functions.insert(f.name.clone(), Rc::new(f));
                }
                Item::Object(o) => {
                    p.object_order.push(o.name.clone());
                    p.enums.extend(o.enums.iter().cloned());
                    p.objects.insert(o.name.clone(), Rc::new(o));
                }
                Item::Global(d) => p.global_decls.push(d),
                Item::Set(e) => p.global_sets.push(e),
                Item::Enum(e) => p.enums.extend(e),
            }
        }
        Ok(p)
    }

    /// Objects defined in this file: (name, base class).
    pub fn objects(&self) -> Vec<(String, Option<String>)> {
        self.object_order
            .iter()
            .map(|n| (n.clone(), self.objects[n].base.clone()))
            .collect()
    }

    pub fn has_function(&self, name: &str) -> bool {
        self.functions.contains_key(name)
    }

    pub fn has_method(&self, object: &str, method: &str) -> bool {
        self.objects
            .get(object)
            .is_some_and(|o| o.methods.iter().any(|m| m.name == method))
    }

    fn ensure_init<H: Host + ?Sized>(&self, host: &mut H) -> Result<(), ScriptError> {
        if *self.initialised.borrow() {
            return Ok(());
        }
        *self.initialised.borrow_mut() = true;
        let mut ctx = Ctx {
            prog: self,
            host,
            inst: None,
            steps: 0,
        };
        let mut frame = Frame {
            scopes: vec![HashMap::new()],
            left: HashMap::new(),
        };
        let mut next = 0i64;
        for (name, value) in &self.enums {
            let v = match value {
                Some(e) => ctx.eval(&mut frame, e)?.as_int(),
                None => next,
            };
            next = v + 1;
            self.globals
                .borrow_mut()
                .insert(name.clone(), Value::Int(v));
        }
        for d in &self.global_decls {
            let v = ctx.init_decl(&mut frame, d)?;
            self.globals.borrow_mut().insert(d.name.clone(), v);
        }
        for e in &self.global_sets {
            ctx.eval(&mut frame, e)?;
        }
        Ok(())
    }

    /// Create an object and run its constructor.
    pub fn instantiate<H: Host + ?Sized>(
        &self,
        object: &str,
        host: &mut H,
    ) -> Result<Instance, ScriptError> {
        self.ensure_init(host)?;
        let def = self
            .objects
            .get(object)
            .cloned()
            .ok_or_else(|| ScriptError::Runtime(format!("no object {object}")))?;
        let mut inst = Instance {
            object: object.to_string(),
            ..Default::default()
        };
        {
            let mut ctx = Ctx {
                prog: self,
                host,
                inst: None,
                steps: 0,
            };
            let mut frame = Frame {
                scopes: vec![HashMap::new()],
                left: HashMap::new(),
            };
            for f in &def.fields {
                let v = ctx.init_decl(&mut frame, f)?;
                inst.fields.insert(f.name.clone(), v);
            }
        }
        if def.methods.iter().any(|m| m.name == object) {
            self.call_method(&mut inst, object, vec![], host)?;
        }
        Ok(inst)
    }

    pub fn call_method<H: Host + ?Sized>(
        &self,
        inst: &mut Instance,
        method: &str,
        args: Vec<Value>,
        host: &mut H,
    ) -> Result<Value, ScriptError> {
        self.ensure_init(host)?;
        let def = self
            .objects
            .get(&inst.object)
            .cloned()
            .ok_or_else(|| ScriptError::Runtime(format!("no object {}", inst.object)))?;
        let Some(f) = def.methods.iter().find(|m| m.name == method).cloned() else {
            return rt(format!("{} has no {method}", inst.object));
        };
        let mut ctx = Ctx {
            prog: self,
            host,
            inst: Some(inst),
            steps: 0,
        };
        ctx.call_func(&f, args)
    }

    pub fn call_function<H: Host + ?Sized>(
        &self,
        name: &str,
        args: Vec<Value>,
        host: &mut H,
    ) -> Result<Value, ScriptError> {
        self.ensure_init(host)?;
        let f = self
            .functions
            .get(name)
            .cloned()
            .ok_or_else(|| ScriptError::Runtime(format!("no function {name}")))?;
        let mut ctx = Ctx {
            prog: self,
            host,
            inst: None,
            steps: 0,
        };
        ctx.call_func(&f, args)
    }

    pub fn global(&self, name: &str) -> Option<Value> {
        self.globals.borrow().get(name).cloned()
    }

    pub(crate) fn all_globals(&self) -> std::cell::Ref<'_, HashMap<String, Value>> {
        self.globals.borrow()
    }

    pub(crate) fn set_global(&self, name: &str, value: Value) {
        if let Some(v) = self.globals.borrow_mut().get_mut(name) {
            *v = value;
        }
    }
}

fn default_for(ty: &TypeRef) -> Option<Value> {
    if ty.pointer > 0 {
        return Some(if ty.name == "char" {
            Value::Str(Rc::from(""))
        } else {
            Value::Null
        });
    }
    Some(match ty.name.as_str() {
        "int" | "long" | "short" | "unsigned" | "signed" => Value::Int(0),
        "float" | "double" => Value::Float(0.0),
        "bool" => Value::Bool(false),
        "char" => Value::Int(0),
        "Vector" => Value::Vec3([0.0; 3]),
        _ => return None,
    })
}

fn convert(ty: &TypeRef, v: Value) -> Value {
    if ty.pointer > 0 {
        return v;
    }
    match ty.name.as_str() {
        "int" | "long" | "short" | "unsigned" | "signed" | "char" => Value::Int(v.as_int()),
        "float" | "double" => Value::Float(v.as_float()),
        "bool" => Value::Bool(v.truthy()),
        _ => v,
    }
}

fn list_method(
    class: &str,
    items: &Rc<RefCell<Vec<Value>>>,
    name: &str,
    args: &[Value],
) -> Option<Value> {
    let n = name;
    // how many of them burn only the game knows
    if n.starts_with("GetNum") && n != "GetNumBurningObjects" || n == "GetSize" || n == "Size" {
        return Some(Value::Int(items.borrow().len() as i64));
    }
    if n.starts_with("Get") && args.len() == 1 && !n.starts_with("GetNum") {
        let i = args[0].as_int();
        return Some(
            items
                .borrow()
                .get(i.max(0) as usize)
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    match n {
        "Clear" => {
            items.borrow_mut().clear();
            Some(Value::Void)
        }
        "Add" | "AddPerson" | "AddObject" | "AddVehicle" => {
            if let Some(v) = args.first() {
                items.borrow_mut().push(v.clone());
            }
            Some(Value::Void)
        }
        "Remove" | "RemoveObject" | "RemovePerson" => {
            if let Some(v) = args.first() {
                let id = v.handle_id();
                items.borrow_mut().retain(|x| x.handle_id() != id);
            }
            Some(Value::Void)
        }
        "IsEmpty" => Some(Value::Bool(items.borrow().is_empty())),
        _ => {
            let _ = class;
            None
        }
    }
}

impl<H: Host + ?Sized> Ctx<'_, H> {
    fn step(&mut self) -> Result<(), ScriptError> {
        self.steps += 1;
        if self.steps > STEP_LIMIT {
            return rt("script runs too long (endless loop?)");
        }
        Ok(())
    }

    fn call_func(&mut self, f: &Func, args: Vec<Value>) -> Result<Value, ScriptError> {
        let mut scope = HashMap::new();
        let mut args = args.into_iter();
        for p in &f.params {
            let v = match args.next() {
                Some(v) => convert(&p.ty, v),
                None => match &p.default {
                    Some(e) => {
                        let mut tmp = Frame {
                            scopes: vec![HashMap::new()],
                            left: HashMap::new(),
                        };
                        self.eval(&mut tmp, e)?
                    }
                    None => default_for(&p.ty).unwrap_or(Value::Null),
                },
            };
            scope.insert(p.name.clone(), v);
        }
        let mut frame = Frame {
            scopes: vec![scope],
            left: HashMap::new(),
        };
        for s in &f.body {
            match self.exec(&mut frame, s)? {
                Flow::Return(v) => return Ok(convert(&f.ret, v)),
                Flow::Normal => {}
                _ => break,
            }
        }
        Ok(default_for(&f.ret).unwrap_or(Value::Void))
    }

    fn init_decl(&mut self, frame: &mut Frame, d: &Decl) -> Result<Value, ScriptError> {
        if let Some(size) = &d.array {
            // char arrays initialised from a string are strings
            if let Some(Init::Expr(e)) = &d.init {
                let v = self.eval(frame, e)?;
                if matches!(v, Value::Str(_)) {
                    return Ok(v);
                }
            }
            let mut items = Vec::new();
            if let Some(Init::List(list)) = &d.init {
                for e in list {
                    items.push(convert(&d.ty, self.eval(frame, e)?));
                }
            }
            if let Some(n) = size {
                let n = self.eval(frame, n)?.as_int().clamp(0, 100_000) as usize;
                let mut inner = Vec::new();
                for e in &d.inner {
                    inner.push(self.eval(frame, e)?.as_int().clamp(0, 10_000) as usize);
                }
                if d.ty.name == "char" && d.ty.pointer == 0 {
                    // char buffer[N] holds a string
                    match inner.pop() {
                        None => return Ok(Value::Str(Rc::from(""))),
                        Some(_) => inner.push(0),
                    }
                }
                while items.len() < n {
                    items.push(self.element(&d.ty, &inner)?);
                }
            }
            return Ok(Value::Array(Rc::new(RefCell::new(items))));
        }
        match &d.init {
            Some(Init::Expr(e)) => {
                let v = self.eval(frame, e)?;
                Ok(convert(&d.ty, v))
            }
            Some(Init::Ctor(args)) => {
                let args: Vec<Value> = args
                    .iter()
                    .map(|a| self.eval(frame, a))
                    .collect::<Result<_, _>>()?;
                self.construct(&d.ty, &args)
            }
            Some(Init::List(list)) => {
                let items: Vec<Value> = list
                    .iter()
                    .map(|a| self.eval(frame, a))
                    .collect::<Result<_, _>>()?;
                if d.ty.name == "Vector" && items.len() == 3 {
                    return Ok(Value::Vec3([
                        items[0].as_float(),
                        items[1].as_float(),
                        items[2].as_float(),
                    ]));
                }
                Ok(Value::Array(Rc::new(RefCell::new(items))))
            }
            None => match default_for(&d.ty) {
                Some(v) => Ok(v),
                None => self.construct(&d.ty, &[]),
            },
        }
    }

    /// An empty element of an array, itself an array for each further size.
    fn element(&mut self, ty: &TypeRef, inner: &[usize]) -> Result<Value, ScriptError> {
        if ty.name == "char" && ty.pointer == 0 && inner == [0] {
            return Ok(Value::Str(Rc::from("")));
        }
        if let Some((n, rest)) = inner.split_first() {
            let mut items = Vec::new();
            for _ in 0..*n {
                items.push(self.element(ty, rest)?);
            }
            return Ok(Value::Array(Rc::new(RefCell::new(items))));
        }
        match default_for(ty) {
            Some(v) => Ok(v),
            None => self.construct(ty, &[]),
        }
    }

    fn construct(&mut self, ty: &TypeRef, args: &[Value]) -> Result<Value, ScriptError> {
        if ty.pointer > 0 {
            return Ok(args.first().cloned().unwrap_or(Value::Null));
        }
        if ty.name == "Vector" {
            let f = |i: usize| args.get(i).map_or(0.0, |v| v.as_float());
            if let Some(Value::Vec3(v)) = args.first() {
                return Ok(Value::Vec3(*v));
            }
            return Ok(Value::Vec3([f(0), f(1), f(2)]));
        }
        if let Some(d) = default_for(ty) {
            return Ok(args.first().map_or(d, |a| convert(ty, a.clone())));
        }
        if let Some(v) = self.host.construct(&ty.name, args) {
            return Ok(v);
        }
        // a struct of the script itself
        if self.prog.objects.contains_key(&ty.name) {
            if let Some(v @ Value::Struct(..)) = args.first() {
                return Ok(v.clone());
            }
            let inst = self.prog.instantiate(&ty.name, &mut *self.host)?;
            return Ok(Value::Struct(
                Rc::from(ty.name.as_str()),
                Rc::new(RefCell::new(inst.fields.into_iter().collect())),
            ));
        }
        // wrapper classes: `Vehicle v(Caller)` looks at the same object
        match args.first() {
            Some(Value::Handle { id, .. }) => Ok(Value::Handle {
                class: Rc::from(ty.name.as_str()),
                id: *id,
            }),
            Some(Value::Null) | None if ty.name.ends_with("List") => Ok(Value::List(
                Rc::from(ty.name.as_str()),
                Rc::new(RefCell::new(Vec::new())),
            )),
            Some(Value::List(_, items)) => {
                Ok(Value::List(Rc::from(ty.name.as_str()), items.clone()))
            }
            Some(v) => Ok(v.clone()),
            None => Ok(Value::Handle {
                class: Rc::from(ty.name.as_str()),
                id: -1,
            }),
        }
    }

    fn exec(&mut self, frame: &mut Frame, s: &Stmt) -> Result<Flow, ScriptError> {
        self.step()?;
        match s {
            Stmt::Empty => Ok(Flow::Normal),
            Stmt::Expr(e) => {
                self.eval(frame, e)?;
                Ok(Flow::Normal)
            }
            Stmt::Decl(decls) => {
                for d in decls {
                    let v = self.init_decl(frame, d)?;
                    if d.init.is_some() {
                        frame.fill_outer(&d.name, &v);
                    }
                    frame.scopes.last_mut().unwrap().insert(d.name.clone(), v);
                }
                Ok(Flow::Normal)
            }
            Stmt::Block(stmts) => {
                frame.scopes.push(HashMap::new());
                let mut flow = Flow::Normal;
                for s in stmts {
                    flow = self.exec(frame, s)?;
                    if !matches!(flow, Flow::Normal) {
                        break;
                    }
                }
                frame.leave_block();
                Ok(flow)
            }
            Stmt::If(c, a, b) => {
                if self.eval(frame, c)?.truthy() {
                    self.scoped(frame, a)
                } else if let Some(b) = b {
                    self.scoped(frame, b)
                } else {
                    Ok(Flow::Normal)
                }
            }
            Stmt::While(c, body) => {
                while self.eval(frame, c)?.truthy() {
                    match self.scoped(frame, body)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                }
                Ok(Flow::Normal)
            }
            Stmt::DoWhile(body, c) => {
                loop {
                    match self.scoped(frame, body)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                    if !self.eval(frame, c)?.truthy() {
                        break;
                    }
                }
                Ok(Flow::Normal)
            }
            Stmt::For(init, cond, step, body) => {
                frame.scopes.push(HashMap::new());
                if let Some(i) = init {
                    self.exec(frame, i)?;
                }
                let mut result = Flow::Normal;
                loop {
                    if let Some(c) = cond {
                        if !self.eval(frame, c)?.truthy() {
                            break;
                        }
                    }
                    match self.scoped(frame, body)? {
                        Flow::Break => break,
                        Flow::Return(v) => {
                            result = Flow::Return(v);
                            break;
                        }
                        _ => {}
                    }
                    if let Some(s) = step {
                        self.eval(frame, s)?;
                    }
                    self.step()?;
                }
                frame.leave_block();
                Ok(result)
            }
            Stmt::Switch(v, cases) => {
                let v = self.eval(frame, v)?;
                let mut start = None;
                for (i, (c, _)) in cases.iter().enumerate() {
                    if let Some(c) = c {
                        if self.eval(frame, c)?.equals(&v) {
                            start = Some(i);
                            break;
                        }
                    }
                }
                if start.is_none() {
                    start = cases.iter().position(|(c, _)| c.is_none());
                }
                let Some(start) = start else {
                    return Ok(Flow::Normal);
                };
                frame.scopes.push(HashMap::new());
                let mut result = Flow::Normal;
                'outer: for (_, stmts) in &cases[start..] {
                    for s in stmts {
                        match self.exec(frame, s)? {
                            Flow::Normal => {}
                            Flow::Break => break 'outer,
                            other => {
                                result = other;
                                break 'outer;
                            }
                        }
                    }
                }
                frame.leave_block();
                Ok(result)
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(frame, e)?,
                    None => Value::Void,
                };
                Ok(Flow::Return(v))
            }
            Stmt::Break => Ok(Flow::Break),
            Stmt::Continue => Ok(Flow::Continue),
        }
    }

    fn scoped(&mut self, frame: &mut Frame, s: &Stmt) -> Result<Flow, ScriptError> {
        frame.scopes.push(HashMap::new());
        let r = self.exec(frame, s);
        frame.leave_block();
        r
    }

    fn lookup(&mut self, frame: &Frame, name: &str) -> Result<Value, ScriptError> {
        for s in frame.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Ok(v.clone());
            }
        }
        if let Some(inst) = &self.inst {
            if let Some(v) = inst.fields.get(name) {
                return Ok(v.clone());
            }
        }
        if let Some(v) = self.prog.globals.borrow().get(name) {
            return Ok(v.clone());
        }
        if let Some(v) = frame.left.get(name) {
            return Ok(v.clone());
        }
        if let Some(v) = self.host.constant(name) {
            return Ok(v);
        }
        rt(format!("unknown name {name}"))
    }

    /// The engine gives results through by-reference arguments
    /// (`GetRotation(r[0], …)`): put what it changed back.
    fn store_changed(
        &mut self,
        frame: &mut Frame,
        args: &[Expr],
        before: &[Value],
        after: Vec<Value>,
    ) {
        for ((expr, old), new) in args.iter().zip(before).zip(after) {
            let same = match (old, &new) {
                (Value::Int(a), Value::Int(b)) => a == b,
                (Value::Float(a), Value::Float(b)) => a == b,
                (Value::Vec3(a), Value::Vec3(b)) => a == b,
                (Value::Str(a), Value::Str(b)) => a == b,
                // everything else is shared or never changed by the engine
                (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
            };
            if !same {
                // a literal can't take the result: nothing lost
                let _ = self.store(frame, expr, new);
            }
        }
    }

    fn store(&mut self, frame: &mut Frame, target: &Expr, value: Value) -> Result<(), ScriptError> {
        match target {
            Expr::Ident(name) => {
                for s in frame.scopes.iter_mut().rev() {
                    if let Some(v) = s.get_mut(name) {
                        *v = coerce_like(v, value);
                        return Ok(());
                    }
                }
                if let Some(inst) = self.inst.as_deref_mut() {
                    if let Some(v) = inst.fields.get_mut(name) {
                        *v = coerce_like(v, value);
                        return Ok(());
                    }
                }
                let mut g = self.prog.globals.borrow_mut();
                if let Some(v) = g.get_mut(name).or_else(|| frame.left.get_mut(name)) {
                    *v = coerce_like(v, value);
                    return Ok(());
                }
                rt(format!("can't assign to unknown {name}"))
            }
            Expr::Unary("*", inner) => {
                if let Value::Array(items) = self.eval(frame, inner)? {
                    // a pointer to something of the engine's
                    if let Some(first) = items.borrow_mut().first_mut() {
                        *first = coerce_like(first, value);
                    }
                    return Ok(());
                }
                self.store(frame, inner, value)
            }
            Expr::Member(obj, field) => {
                let o = self.eval(frame, obj)?;
                match o {
                    Value::Vec3(mut v) => {
                        let i = match field.as_str() {
                            "x" | "X" => 0,
                            "y" | "Y" => 1,
                            _ => 2,
                        };
                        v[i] = value.as_float();
                        self.store(frame, obj, Value::Vec3(v))
                    }
                    Value::Struct(_, map) => {
                        map.borrow_mut().insert(field.clone(), value);
                        Ok(())
                    }
                    other => {
                        self.host
                            .call_method(&other, &format!("Set{field}"), &mut [value])
                            .map_err(ScriptError::Runtime)?;
                        Ok(())
                    }
                }
            }
            Expr::Index(arr, idx) => {
                let a = self.eval(frame, arr)?;
                let i = self.eval(frame, idx)?.as_int();
                match a {
                    Value::Array(items) => {
                        let mut items = items.borrow_mut();
                        if i < 0 {
                            return rt("negative array index");
                        }
                        let i = i as usize;
                        if i >= items.len() {
                            items.resize(i + 1, Value::Null);
                        }
                        items[i] = value;
                        Ok(())
                    }
                    Value::Str(s) => {
                        // writing one character of a string buffer
                        let mut chars: Vec<char> = s.chars().collect();
                        let i = i.max(0) as usize;
                        let c = char::from_u32(value.as_int() as u32).unwrap_or('\0');
                        if c == '\0' {
                            chars.truncate(i);
                        } else {
                            if i >= chars.len() {
                                chars.resize(i + 1, ' ');
                            }
                            chars[i] = c;
                        }
                        let s: String = chars.into_iter().collect();
                        self.store(frame, arr, Value::Str(Rc::from(s.as_str())))
                    }
                    _ => rt("indexing something that is not an array"),
                }
            }
            _ => rt("can't assign to this expression"),
        }
    }

    fn eval_args(&mut self, frame: &mut Frame, args: &[Expr]) -> Result<Vec<Value>, ScriptError> {
        args.iter().map(|a| self.eval(frame, a)).collect()
    }

    fn eval(&mut self, frame: &mut Frame, e: &Expr) -> Result<Value, ScriptError> {
        Ok(match e {
            Expr::Int(v) => Value::Int(*v),
            Expr::Float(v) => Value::Float(*v),
            Expr::Str(s) => Value::Str(Rc::from(s.as_str())),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Null => Value::Null,
            Expr::Ident(n) => {
                if n == "this" {
                    return Ok(Value::Null);
                }
                self.lookup(frame, n)?
            }
            Expr::Scoped(scope, name) => match self.host.constant(&format!("{scope}::{name}")) {
                Some(v) => v,
                None => self
                    .host
                    .constant(name)
                    .ok_or_else(|| ScriptError::Runtime(format!("unknown name {scope}::{name}")))?,
            },
            Expr::Unary(op, inner) => {
                let v = self.eval(frame, inner)?;
                match *op {
                    "!" => Value::Bool(!v.truthy()),
                    "-" => match v {
                        Value::Float(f) => Value::Float(-f),
                        Value::Vec3(a) => Value::Vec3([-a[0], -a[1], -a[2]]),
                        other => Value::Int(-other.as_int()),
                    },
                    "~" => Value::Int(!v.as_int()),
                    "*" => match v {
                        Value::Array(items) => {
                            items.borrow().first().cloned().unwrap_or(Value::Null)
                        }
                        other => other,
                    },
                    // pointers and references are the values themselves
                    _ => v,
                }
            }
            Expr::PreInc(t, up) | Expr::PostInc(t, up) => {
                let old = self.eval(frame, t)?;
                let new = match old {
                    Value::Float(f) => Value::Float(if *up { f + 1.0 } else { f - 1.0 }),
                    ref o => Value::Int(o.as_int() + if *up { 1 } else { -1 }),
                };
                self.store(frame, t, new.clone())?;
                if matches!(e, Expr::PreInc(..)) {
                    new
                } else {
                    old
                }
            }
            Expr::Binary(op, a, b) => {
                if *op == "&&" {
                    return Ok(Value::Bool(
                        self.eval(frame, a)?.truthy() && self.eval(frame, b)?.truthy(),
                    ));
                }
                if *op == "||" {
                    return Ok(Value::Bool(
                        self.eval(frame, a)?.truthy() || self.eval(frame, b)?.truthy(),
                    ));
                }
                let x = self.eval(frame, a)?;
                let y = self.eval(frame, b)?;
                binary(op, &x, &y)?
            }
            Expr::Assign(op, t, v) => {
                let mut value = self.eval(frame, v)?;
                if *op != "=" {
                    let cur = self.eval(frame, t)?;
                    value = binary(&op[..op.len() - 1], &cur, &value)?;
                }
                self.store(frame, t, value.clone())?;
                value
            }
            Expr::Ternary(c, a, b) => {
                if self.eval(frame, c)?.truthy() {
                    self.eval(frame, a)?
                } else {
                    self.eval(frame, b)?
                }
            }
            Expr::Comma(a, b) => {
                self.eval(frame, a)?;
                self.eval(frame, b)?
            }
            Expr::Cast(ty, inner) => {
                let v = self.eval(frame, inner)?;
                if default_for(ty).is_some() {
                    convert(ty, v)
                } else {
                    match v {
                        Value::Handle { id, .. } => Value::Handle {
                            class: Rc::from(ty.name.as_str()),
                            id,
                        },
                        other => other,
                    }
                }
            }
            Expr::Index(arr, idx) => {
                let a = self.eval(frame, arr)?;
                let i = self.eval(frame, idx)?.as_int();
                match a {
                    Value::Array(items) => items
                        .borrow()
                        .get(i.max(0) as usize)
                        .cloned()
                        .unwrap_or(Value::Null),
                    Value::Str(s) => {
                        Value::Int(s.chars().nth(i.max(0) as usize).map_or(0, |c| c as i64))
                    }
                    _ => return rt("indexing something that is not an array"),
                }
            }
            Expr::Member(obj, field) => {
                let o = self.eval(frame, obj)?;
                match o {
                    Value::Vec3(v) => Value::Float(match field.as_str() {
                        "x" | "X" => v[0],
                        "y" | "Y" => v[1],
                        _ => v[2],
                    }),
                    Value::Struct(_, map) => {
                        map.borrow().get(field).cloned().unwrap_or(Value::Null)
                    }
                    // one past the end of an array: whatever is there in C++
                    Value::Null => Value::Null,
                    other => self
                        .host
                        .get_member(&other, field)
                        .ok_or_else(|| ScriptError::Runtime(format!("no field {field}")))?,
                }
            }
            Expr::Call(callee, args) => self.call(frame, callee, args)?,
        })
    }

    fn call(
        &mut self,
        frame: &mut Frame,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Value, ScriptError> {
        match callee {
            Expr::Ident(name) => {
                let mut argv = self.eval_args(frame, args)?;
                // casts written as calls: int(x), float(y)
                let as_type = TypeRef {
                    name: name.clone(),
                    pointer: 0,
                    is_const: false,
                };
                if default_for(&as_type).is_some() || name == "Vector" {
                    return self.construct(&as_type, &argv);
                }
                if let Some(f) = self.prog.functions.get(name).cloned() {
                    let mut ctx = Ctx {
                        prog: self.prog,
                        host: &mut *self.host,
                        inst: self.inst.as_deref_mut(),
                        steps: self.steps,
                    };
                    let r = ctx.call_func(&f, argv);
                    self.steps = ctx.steps;
                    return r;
                }
                if let Some(inst) = self.inst.as_deref_mut() {
                    if let Some(def) = self.prog.objects.get(&inst.object).cloned() {
                        if let Some(m) = def.methods.iter().find(|m| m.name == *name).cloned() {
                            let mut ctx = Ctx {
                                prog: self.prog,
                                host: &mut *self.host,
                                inst: Some(inst),
                                steps: self.steps,
                            };
                            let r = ctx.call_func(&m, argv);
                            self.steps = ctx.steps;
                            return r;
                        }
                    }
                    // a base-class call (SetIcon, SetPriority, ...)
                    if let Some(v) = self
                        .host
                        .call_self(&inst.object, name, &mut argv)
                        .map_err(ScriptError::Runtime)?
                    {
                        return Ok(v);
                    }
                    if name.starts_with("Set") {
                        inst.settings.insert(name.clone(), argv);
                        return Ok(Value::Void);
                    }
                    // anything else is a free function (StrCompare, …)
                }
                // the same for the game's classes: Person(list.GetActor(i))
                if is_engine_class(name) {
                    return self.construct(&as_type, &argv);
                }
                if self.prog.objects.contains_key(name) {
                    return self.construct(&as_type, &argv);
                }
                let before = argv.clone();
                let r = self
                    .host
                    .call_static("", name, &mut argv)
                    .map_err(ScriptError::Runtime)?;
                self.store_changed(frame, args, &before, argv);
                Ok(r)
            }
            Expr::Scoped(scope, name) => {
                let mut argv = self.eval_args(frame, args)?;
                // a helper class of the script itself: `Xmlutil::init(v, v.GetName())`
                if let Some(def) = self.prog.objects.get(scope).cloned() {
                    if let Some(m) = def.methods.iter().find(|m| m.name == *name).cloned() {
                        let mut inst = Instance {
                            object: scope.clone(),
                            ..Default::default()
                        };
                        let mut ctx = Ctx {
                            prog: self.prog,
                            host: &mut *self.host,
                            inst: Some(&mut inst),
                            steps: self.steps,
                        };
                        let r = ctx.call_func(&m, argv);
                        self.steps = ctx.steps;
                        return r;
                    }
                }
                let before = argv.clone();
                let r = self
                    .host
                    .call_static(scope, name, &mut argv)
                    .map_err(ScriptError::Runtime)?;
                self.store_changed(frame, args, &before, argv);
                Ok(r)
            }
            Expr::Member(obj, name) => {
                let target = self.eval(frame, obj)?;
                let mut argv = self.eval_args(frame, args)?;
                match &target {
                    Value::List(class, items) => {
                        if let Some(v) = list_method(class, items, name, &argv) {
                            return Ok(v);
                        }
                    }
                    Value::Vec3(v) => {
                        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                        match name.as_str() {
                            "Length" | "length" | "GetLen" | "GetLength" => {
                                return Ok(Value::Float(len))
                            }
                            "Normalize" | "normalize" => {
                                let n = if len > 0.0 {
                                    [v[0] / len, v[1] / len, v[2] / len]
                                } else {
                                    *v
                                };
                                self.store(frame, obj, Value::Vec3(n))?;
                                return Ok(Value::Vec3(n));
                            }
                            "GetNormal" => {
                                let l = if len > 0.0 { len } else { 1.0 };
                                return Ok(Value::Vec3([v[0] / l, v[1] / l, v[2] / l]));
                            }
                            "Set" => {
                                let n = match argv.first() {
                                    Some(Value::Vec3(n)) => *n,
                                    _ => std::array::from_fn(|i| {
                                        argv.get(i).map_or(0.0, |a| a.as_float())
                                    }),
                                };
                                self.store(frame, obj, Value::Vec3(n))?;
                                return Ok(Value::Void);
                            }
                            "GetDistance" | "Distance" | "DistanceXY" | "GetDistanceXY" => {
                                if let Some(Value::Vec3(o)) = argv.first() {
                                    let flat = name.ends_with("XY");
                                    let z = if flat { 0.0 } else { v[2] - o[2] };
                                    let (x, y) = (v[0] - o[0], v[1] - o[1]);
                                    return Ok(Value::Float((x * x + y * y + z * z).sqrt()));
                                }
                            }
                            _ => {}
                        }
                    }
                    Value::Null => {
                        return rt(format!("calling {name} on a null object"));
                    }
                    _ => {}
                }
                let before = argv.clone();
                let r = self
                    .host
                    .call_method(&target, name, &mut argv)
                    .map_err(ScriptError::Runtime)?;
                self.store_changed(frame, args, &before, argv);
                Ok(r)
            }
            other => {
                let _ = other;
                rt("calling something that is not a function")
            }
        }
    }
}

/// The classes of the game a script can wrap an actor in.
fn is_engine_class(name: &str) -> bool {
    name.ends_with("List")
        || matches!(
            name,
            "Actor"
                | "GameObject"
                | "Person"
                | "Vehicle"
                | "House"
                | "OpenHouse"
                | "FireObject"
                | "VirtualObject"
                | "Path"
        )
}

fn coerce_like(old: &Value, new: Value) -> Value {
    match old {
        Value::Int(_) => Value::Int(new.as_int()),
        Value::Float(_) => Value::Float(new.as_float()),
        Value::Bool(_) => Value::Bool(new.truthy()),
        _ => new,
    }
}

fn binary(op: &str, x: &Value, y: &Value) -> Result<Value, ScriptError> {
    use Value::*;
    // vectors
    if let (Vec3(a), Vec3(b)) = (x, y) {
        return Ok(match op {
            "+" => Vec3([a[0] + b[0], a[1] + b[1], a[2] + b[2]]),
            "-" => Vec3([a[0] - b[0], a[1] - b[1], a[2] - b[2]]),
            "==" => Bool(a == b),
            "!=" => Bool(a != b),
            "*" => Float(a[0] * b[0] + a[1] * b[1] + a[2] * b[2]),
            _ => return rt(format!("can't use {op} on vectors")),
        });
    }
    if let Vec3(a) = x {
        let s = y.as_float();
        return Ok(match op {
            "*" => Vec3([a[0] * s, a[1] * s, a[2] * s]),
            "/" => Vec3([a[0] / s, a[1] / s, a[2] / s]),
            _ => return rt(format!("can't use {op} on a vector")),
        });
    }
    if let (Str(a), Str(b)) = (x, y) {
        return Ok(match op {
            "==" => Bool(a == b),
            "!=" => Bool(a != b),
            "+" => Str(Rc::from(format!("{a}{b}").as_str())),
            _ => return rt(format!("can't use {op} on text")),
        });
    }
    if matches!(op, "==" | "!=") {
        let eq = x.equals(y);
        return Ok(Bool(if op == "==" { eq } else { !eq }));
    }
    let float = matches!(x, Float(_)) || matches!(y, Float(_));
    if float && !matches!(op, "%" | "&" | "|" | "^" | "<<" | ">>") {
        let (a, b) = (x.as_float(), y.as_float());
        return Ok(match op {
            "+" => Float(a + b),
            "-" => Float(a - b),
            "*" => Float(a * b),
            "/" => Float(a / b),
            "<" => Bool(a < b),
            ">" => Bool(a > b),
            "<=" => Bool(a <= b),
            ">=" => Bool(a >= b),
            _ => return rt(format!("unknown operator {op}")),
        });
    }
    let (a, b) = (x.as_int(), y.as_int());
    Ok(match op {
        "+" => Int(a.wrapping_add(b)),
        "-" => Int(a.wrapping_sub(b)),
        "*" => Int(a.wrapping_mul(b)),
        "/" => {
            if b == 0 {
                return rt("division by zero");
            }
            Int(a / b)
        }
        "%" => {
            if b == 0 {
                return rt("division by zero");
            }
            Int(a % b)
        }
        "&" => Int(a & b),
        "|" => Int(a | b),
        "^" => Int(a ^ b),
        "<<" => Int(a << (b & 63)),
        ">>" => Int(a >> (b & 63)),
        "<" => Bool(a < b),
        ">" => Bool(a > b),
        "<=" => Bool(a <= b),
        ">=" => Bool(a >= b),
        _ => return rt(format!("unknown operator {op}")),
    })
}
