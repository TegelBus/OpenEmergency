//! Which engine functions a script asks for, found without running it.

use crate::ast::*;
use std::collections::BTreeSet;

/// A call into the engine.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum EngineCall {
    /// `Game::GetActor(…)`: scope and name.
    Static(String, String),
    /// `vehicle.IsReady()`.
    Method(String),
}

pub(crate) fn collect(items: &[Item]) -> BTreeSet<EngineCall> {
    let mut out = BTreeSet::new();
    let mut own = BTreeSet::new();
    for item in items {
        match item {
            Item::Global(d) => decl(d, &mut out),
            Item::Function(f) => {
                own.insert(f.name.clone());
                func(f, &mut out);
            }
            Item::Object(o) => {
                own.insert(o.name.clone());
                for m in &o.methods {
                    own.insert(m.name.clone());
                    func(m, &mut out);
                }
            }
            Item::Enum(_) | Item::Set(_) => {}
        }
    }
    // the script's own objects are not the engine's
    out.retain(|c| match c {
        // Set… without a scope configures the command itself
        EngineCall::Static(scope, name) if scope.is_empty() => {
            !own.contains(name) && !name.starts_with("Set")
        }
        EngineCall::Static(scope, _) => !own.contains(scope),
        EngineCall::Method(name) => !own.contains(name),
    });
    out
}

type Out = BTreeSet<EngineCall>;

fn func(f: &Func, out: &mut Out) {
    f.body.iter().for_each(|s| stmt(s, out));
}

fn decl(d: &Decl, out: &mut Out) {
    if let Some(Some(n)) = &d.array {
        expr(n, out);
    }
    match &d.init {
        Some(Init::Expr(e)) => expr(e, out),
        Some(Init::Ctor(l)) | Some(Init::List(l)) => l.iter().for_each(|e| expr(e, out)),
        None => {}
    }
}

fn stmt(s: &Stmt, out: &mut Out) {
    match s {
        Stmt::Block(l) => l.iter().for_each(|s| stmt(s, out)),
        Stmt::Decl(l) => l.iter().for_each(|d| decl(d, out)),
        Stmt::Expr(e) | Stmt::Return(Some(e)) => expr(e, out),
        Stmt::If(c, a, b) => {
            expr(c, out);
            stmt(a, out);
            if let Some(b) = b {
                stmt(b, out);
            }
        }
        Stmt::For(i, c, n, body) => {
            if let Some(i) = i {
                stmt(i, out);
            }
            c.iter().chain(n).for_each(|e| expr(e, out));
            stmt(body, out);
        }
        Stmt::While(c, body) | Stmt::DoWhile(body, c) => {
            expr(c, out);
            stmt(body, out);
        }
        Stmt::Switch(v, cases) => {
            expr(v, out);
            for (value, body) in cases {
                value.iter().for_each(|e| expr(e, out));
                body.iter().for_each(|s| stmt(s, out));
            }
        }
        Stmt::Return(None) | Stmt::Break | Stmt::Continue | Stmt::Empty => {}
    }
}

fn expr(e: &Expr, out: &mut Out) {
    match e {
        Expr::Call(f, args) => {
            match &**f {
                Expr::Scoped(scope, name) => {
                    out.insert(EngineCall::Static(scope.clone(), name.clone()));
                }
                Expr::Member(obj, name) => {
                    out.insert(EngineCall::Method(name.clone()));
                    expr(obj, out);
                }
                Expr::Ident(name) => {
                    out.insert(EngineCall::Static(String::new(), name.clone()));
                }
                other => expr(other, out),
            }
            args.iter().for_each(|a| expr(a, out));
        }
        Expr::Unary(_, a) | Expr::PostInc(a, _) | Expr::PreInc(a, _) => expr(a, out),
        Expr::Member(a, _) | Expr::Cast(_, a) => expr(a, out),
        Expr::Binary(_, a, b) | Expr::Assign(_, a, b) | Expr::Index(a, b) | Expr::Comma(a, b) => {
            expr(a, out);
            expr(b, out);
        }
        Expr::Ternary(a, b, c) => {
            expr(a, out);
            expr(b, out);
            expr(c, out);
        }
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Str(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Ident(_)
        | Expr::Scoped(..) => {}
    }
}
