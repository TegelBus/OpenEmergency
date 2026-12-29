//! Recursive-descent parser for the script dialect.

use crate::ast::*;
use crate::lexer::{Tok, Token};
use crate::ScriptError;

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
}

const BUILTIN_TYPES: [&str; 12] = [
    "int", "float", "bool", "char", "void", "double", "long", "short", "unsigned", "signed",
    "const", "static",
];

fn binary_prec(p: &str) -> Option<u8> {
    Some(match p {
        "||" => 1,
        "&&" => 2,
        "|" => 3,
        "^" => 4,
        "&" => 5,
        "==" | "!=" => 6,
        "<" | ">" | "<=" | ">=" => 7,
        "<<" | ">>" => 8,
        "+" | "-" => 9,
        "*" | "/" | "%" => 10,
        _ => return None,
    })
}

impl Parser {
    pub fn new(toks: Vec<Token>) -> Parser {
        Parser { toks, pos: 0 }
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.pos.min(self.toks.len() - 1)].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }
    fn line(&self) -> u32 {
        self.toks[self.pos.min(self.toks.len() - 1)].line
    }
    fn next(&mut self) -> Tok {
        let t = self.peek().clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn err<T>(&self, message: impl Into<String>) -> Result<T, ScriptError> {
        Err(ScriptError::Parse {
            line: self.line(),
            message: format!("{} (at {:?})", message.into(), self.peek()),
        })
    }
    fn is(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::Punct(q) if *q == p)
    }
    fn is_at(&self, n: usize, p: &str) -> bool {
        matches!(self.peek_at(n), Tok::Punct(q) if *q == p)
    }
    fn eat(&mut self, p: &str) -> bool {
        if self.is(p) {
            self.next();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, p: &str) -> Result<(), ScriptError> {
        if self.eat(p) {
            Ok(())
        } else {
            self.err(format!("expected '{p}'"))
        }
    }
    fn is_kw(&self, k: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if s == k)
    }
    fn is_kw_at(&self, n: usize, k: &str) -> bool {
        matches!(self.peek_at(n), Tok::Ident(s) if s == k)
    }
    fn ident(&mut self) -> Result<String, ScriptError> {
        match self.next() {
            Tok::Ident(s) => Ok(s),
            _ => {
                self.pos -= 1;
                self.err("expected a name")
            }
        }
    }

    pub fn parse_file(&mut self) -> Result<Vec<Item>, ScriptError> {
        let mut items = Vec::new();
        while *self.peek() != Tok::Eof {
            if self.eat(";") {
                continue;
            }
            let capital = self.is_kw("Object") && self.is_at(2, ":");
            if self.is_kw("object") || self.is_kw("class") || self.is_kw("struct") || capital {
                items.push(Item::Object(self.object()?));
            } else if self.is_kw("enum") {
                items.push(Item::Enum(self.enum_def()?));
            } else if matches!(self.peek(), Tok::Ident(_))
                && (self.is_at(1, "[") || self.is_at(1, "="))
            {
                items.push(Item::Set(self.expr()?));
                self.expect(";")?;
            } else {
                items.extend(self.declaration_or_function()?);
            }
        }
        Ok(items)
    }

    fn enum_def(&mut self) -> Result<Vec<(String, Option<Expr>)>, ScriptError> {
        self.next(); // enum
        if matches!(self.peek(), Tok::Ident(_)) {
            self.next();
        }
        self.expect("{")?;
        let mut values = Vec::new();
        while !self.eat("}") {
            let name = self.ident()?;
            let value = if self.eat("=") {
                Some(self.expr_no_comma()?)
            } else {
                None
            };
            values.push((name, value));
            self.eat(",");
        }
        self.eat(";");
        Ok(values)
    }

    fn object(&mut self) -> Result<ObjectDef, ScriptError> {
        self.next(); // object
        let name = self.ident()?;
        let mut base = None;
        if self.eat(":") {
            if self.is_kw("public") || self.is_kw("private") {
                self.next();
            }
            base = Some(self.ident()?);
        }
        self.expect("{")?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        let mut enums = Vec::new();
        while !self.eat("}") {
            if self.eat(";") {
                continue;
            }
            if (self.is_kw("public") || self.is_kw("private") || self.is_kw("protected"))
                && self.is_at(1, ":")
            {
                self.next();
                self.next();
                continue;
            }
            // constructor / destructor
            let destructor = self.is("~");
            if destructor {
                self.next();
            }
            let untyped = matches!(self.peek(), Tok::Ident(s) if !BUILTIN_TYPES.contains(&s.as_str()))
                && self.is_at(1, "(")
                && self.looks_like_untyped_method();
            if (matches!(self.peek(), Tok::Ident(s) if *s == name) && self.is_at(1, "(")) || untyped
            {
                let method_name = self.ident()?;
                self.pos -= 1;
                self.next();
                let params = self.params()?;
                // initializer list
                if self.eat(":") {
                    while !self.is("{") {
                        self.next();
                    }
                }
                let body = self.block()?;
                methods.push(Func {
                    ret: TypeRef {
                        name: "void".into(),
                        pointer: 0,
                        is_const: false,
                    },
                    name: if destructor {
                        format!("~{name}")
                    } else {
                        method_name
                    },
                    params,
                    body,
                });
                continue;
            }
            if self.is_kw("enum") {
                enums.extend(self.enum_def()?);
                continue;
            }
            for item in self.declaration_or_function()? {
                match item {
                    Item::Function(f) => methods.push(f),
                    Item::Global(d) => fields.push(d),
                    _ => {}
                }
            }
        }
        self.eat(";");
        Ok(ObjectDef {
            name,
            base,
            fields,
            methods: methods.into_iter().map(std::rc::Rc::new).collect(),
            enums,
        })
    }

    fn type_ref(&mut self) -> Result<TypeRef, ScriptError> {
        let mut is_const = false;
        loop {
            if self.is_kw("const") {
                is_const = true;
                self.next();
            } else if self.is_kw("static") || self.is_kw("unsigned") || self.is_kw("signed") {
                self.next();
                if !matches!(self.peek(), Tok::Ident(_)) || self.is_at(1, "=") || self.is_at(1, ";")
                {
                    // "unsigned x" means unsigned int
                    if !self.is_kw("int")
                        && !self.is_kw("char")
                        && !self.is_kw("long")
                        && !self.is_kw("short")
                    {
                        return Ok(TypeRef {
                            name: "int".into(),
                            pointer: 0,
                            is_const,
                        });
                    }
                }
            } else {
                break;
            }
        }
        let mut name = self.ident()?;
        while self.is("::") {
            self.next();
            name = format!("{name}::{}", self.ident()?);
        }
        if (name == "long" || name == "short") && self.is_kw("int") {
            self.next();
        }
        if self.is_kw("const") {
            self.next();
            is_const = true;
        }
        let mut pointer = 0;
        while self.is("*") || self.is("&") {
            if self.is("*") {
                pointer += 1;
            }
            self.next();
            if self.is_kw("const") {
                self.next();
            }
        }
        Ok(TypeRef {
            name,
            pointer,
            is_const,
        })
    }

    fn params(&mut self) -> Result<Vec<Param>, ScriptError> {
        self.expect("(")?;
        let mut params = Vec::new();
        if self.is_kw("void") && self.is_at(1, ")") {
            self.next();
        }
        while !self.eat(")") {
            let ty = self.type_ref()?;
            let name = if let Tok::Ident(_) = self.peek() {
                self.ident()?
            } else {
                String::new()
            };
            if self.eat("[") {
                while !self.eat("]") {
                    self.next();
                }
            }
            let default = if self.eat("=") {
                Some(self.expr_no_comma()?)
            } else {
                None
            };
            params.push(Param { ty, name, default });
            self.eat(",");
        }
        Ok(params)
    }

    /// `Type name ...;` (one or more), or `Type name(params) { body }`
    fn declaration_or_function(&mut self) -> Result<Vec<Item>, ScriptError> {
        let ty = self.type_ref()?;
        let name = self.ident()?;
        if self.is("(") {
            // function definition or prototype? look for a type after '('
            let save = self.pos;
            if self.looks_like_params() {
                let params = self.params()?;
                if self.is_kw("const") {
                    self.next();
                }
                if self.eat(";") {
                    return Ok(vec![]); // prototype
                }
                let body = self.block()?;
                return Ok(vec![Item::Function(Func {
                    ret: ty,
                    name,
                    params,
                    body,
                })]);
            }
            self.pos = save;
        }
        let decls = self.rest_of_declaration(ty, name)?;
        Ok(decls.into_iter().map(Item::Global).collect())
    }

    /// `Name(...) {` — a method written without a return type.
    fn looks_like_untyped_method(&self) -> bool {
        let mut depth = 0;
        let mut n = 1;
        loop {
            match self.peek_at(n) {
                Tok::Punct("(") => depth += 1,
                Tok::Punct(")") => {
                    depth -= 1;
                    if depth == 0 {
                        return self.is_at(n + 1, "{") || self.is_at(n + 1, ":");
                    }
                }
                Tok::Eof => return false,
                _ => {}
            }
            n += 1;
        }
    }

    fn looks_like_params(&self) -> bool {
        // "(" ")"  or "(" Type ...
        if self.is_at(1, ")") {
            // `T x()` is a function; constructors with no arguments are
            // never written that way in the scripts
            return true;
        }
        match self.peek_at(1) {
            Tok::Ident(s) => {
                BUILTIN_TYPES.contains(&s.as_str())
                    // Mission::MissionScoring *scoring
                    || (self.is_at(2, "::")
                        && matches!(self.peek_at(4), Tok::Punct("*") | Tok::Punct("&"))
                        && matches!(self.peek_at(5), Tok::Ident(_))
                        && matches!(self.peek_at(6), Tok::Punct(")") | Tok::Punct(",")))
                    || matches!(self.peek_at(2), Tok::Ident(_))
                    || (matches!(self.peek_at(2), Tok::Punct("*") | Tok::Punct("&"))
                        && matches!(
                            self.peek_at(3),
                            Tok::Ident(_) | Tok::Punct(")") | Tok::Punct(",")
                        ))
            }
            _ => false,
        }
    }

    fn rest_of_declaration(
        &mut self,
        ty: TypeRef,
        first: String,
    ) -> Result<Vec<Decl>, ScriptError> {
        let mut decls = Vec::new();
        let mut name = first;
        let mut this_ty = ty.clone();
        loop {
            let mut array = None;
            let mut inner = Vec::new();
            if self.eat("[") {
                let size = if self.is("]") {
                    None
                } else {
                    Some(self.expr()?)
                };
                self.expect("]")?;
                array = Some(size);
                while self.eat("[") {
                    inner.push(self.expr()?);
                    self.expect("]")?;
                }
            }
            let init = if self.eat("=") {
                if self.is("{") {
                    Some(Init::List(self.init_list()?))
                } else {
                    Some(Init::Expr(self.expr_no_comma()?))
                }
            } else if self.is("(") {
                self.next();
                let mut args = Vec::new();
                while !self.eat(")") {
                    args.push(self.expr_no_comma()?);
                    self.eat(",");
                }
                if self.is_kw("const") {
                    // a function declaration inside a function body
                    self.next();
                }
                Some(Init::Ctor(args))
            } else if self.is("{") {
                Some(Init::List(self.init_list()?))
            } else {
                None
            };
            decls.push(Decl {
                ty: this_ty.clone(),
                name,
                array,
                inner,
                init,
            });
            if self.eat(",") {
                let mut pointer = 0;
                while self.eat("*") || self.eat("&") {
                    pointer += 1;
                }
                this_ty = TypeRef {
                    pointer,
                    ..ty.clone()
                };
                name = self.ident()?;
                continue;
            }
            self.expect(";")?;
            break;
        }
        Ok(decls)
    }

    fn init_list(&mut self) -> Result<Vec<Expr>, ScriptError> {
        self.expect("{")?;
        let mut v = Vec::new();
        while !self.eat("}") {
            if self.is("{") {
                // nested lists are flattened
                v.extend(self.init_list()?);
            } else {
                v.push(self.expr_no_comma()?);
            }
            self.eat(",");
        }
        Ok(v)
    }

    fn block(&mut self) -> Result<Vec<Stmt>, ScriptError> {
        self.expect("{")?;
        let mut stmts = Vec::new();
        while !self.eat("}") {
            if *self.peek() == Tok::Eof {
                return self.err("unexpected end of file");
            }
            stmts.push(self.stmt()?);
        }
        Ok(stmts)
    }

    /// Does a declaration start here?
    fn at_declaration(&self) -> bool {
        let Tok::Ident(first) = self.peek() else {
            return false;
        };
        let keywords = [
            "return", "if", "else", "for", "while", "do", "switch", "case", "default", "break",
            "continue", "true", "false", "NULL", "this", "sizeof", "delete", "new",
        ];
        if keywords.contains(&first.as_str()) {
            return false;
        }
        if BUILTIN_TYPES.contains(&first.as_str()) {
            return true;
        }
        let mut n = 1;
        // Scoped type names: A::B x
        while self.is_at(n, "::") {
            if !matches!(self.peek_at(n + 1), Tok::Ident(_)) {
                return false;
            }
            n += 2;
        }
        match self.peek_at(n) {
            Tok::Ident(s) if s == "const" => true,
            Tok::Ident(_) => true,
            Tok::Punct("*") | Tok::Punct("&") => {
                let mut k = n;
                while matches!(self.peek_at(k), Tok::Punct("*") | Tok::Punct("&")) {
                    k += 1;
                }
                matches!(self.peek_at(k), Tok::Ident(_))
                    && matches!(
                        self.peek_at(k + 1),
                        Tok::Punct("=")
                            | Tok::Punct(";")
                            | Tok::Punct(",")
                            | Tok::Punct("[")
                            | Tok::Punct("(")
                    )
            }
            _ => false,
        }
    }

    fn stmt(&mut self) -> Result<Stmt, ScriptError> {
        if self.eat(";") {
            return Ok(Stmt::Empty);
        }
        if self.is("{") {
            return Ok(Stmt::Block(self.block()?));
        }
        if let Tok::Ident(k) = self.peek().clone() {
            match k.as_str() {
                "if" => {
                    self.next();
                    let c = self.condition()?;
                    let then = Box::new(self.stmt()?);
                    let els = if self.is_kw("else") {
                        self.next();
                        Some(Box::new(self.stmt()?))
                    } else {
                        None
                    };
                    return Ok(Stmt::If(c, then, els));
                }
                "for" => {
                    self.next();
                    self.expect("(")?;
                    let init = if self.eat(";") {
                        None
                    } else if self.at_declaration() {
                        let ty = self.type_ref()?;
                        let name = self.ident()?;
                        Some(Box::new(Stmt::Decl(self.rest_of_declaration(ty, name)?)))
                    } else {
                        let e = self.expr()?;
                        self.expect(";")?;
                        Some(Box::new(Stmt::Expr(e)))
                    };
                    let cond = if self.is(";") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect(";")?;
                    let step = if self.is(")") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect(")")?;
                    let body = Box::new(self.stmt()?);
                    return Ok(Stmt::For(init, cond, step, body));
                }
                "while" => {
                    self.next();
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    return Ok(Stmt::While(c, Box::new(self.stmt()?)));
                }
                "do" => {
                    self.next();
                    let body = Box::new(self.stmt()?);
                    if !self.is_kw("while") {
                        return self.err("expected 'while'");
                    }
                    self.next();
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    self.eat(";");
                    return Ok(Stmt::DoWhile(body, c));
                }
                "switch" => {
                    self.next();
                    self.expect("(")?;
                    let v = self.expr()?;
                    self.expect(")")?;
                    self.expect("{")?;
                    let mut cases: Vec<(Option<Expr>, Vec<Stmt>)> = Vec::new();
                    while !self.eat("}") {
                        if self.is_kw("case") {
                            self.next();
                            let e = self.ternary()?;
                            self.expect(":")?;
                            cases.push((Some(e), Vec::new()));
                        } else if self.is_kw("default") {
                            self.next();
                            self.expect(":")?;
                            cases.push((None, Vec::new()));
                        } else if self.is_kw("const")
                            && self.is_kw_at(1, "char")
                            && self.is_at(3, ":")
                        {
                            // "const char NAME:" where "case NAME:" was meant
                            self.next();
                            self.next();
                            let e = self.ternary()?;
                            self.expect(":")?;
                            cases.push((Some(e), Vec::new()));
                        } else {
                            let s = self.stmt()?;
                            // what stands before the first case never runs
                            if let Some(c) = cases.last_mut() {
                                c.1.push(s);
                            }
                        }
                    }
                    return Ok(Stmt::Switch(v, cases));
                }
                "return" => {
                    self.next();
                    if self.eat(";") {
                        return Ok(Stmt::Return(None));
                    }
                    let e = self.expr()?;
                    self.expect(";")?;
                    return Ok(Stmt::Return(Some(e)));
                }
                "delete" => {
                    // nothing to free here, but whatever it names is looked at
                    self.next();
                    let e = self.expr()?;
                    self.expect(";")?;
                    return Ok(Stmt::Expr(e));
                }
                "break" => {
                    self.next();
                    self.expect(";")?;
                    return Ok(Stmt::Break);
                }
                "continue" => {
                    self.next();
                    self.expect(";")?;
                    return Ok(Stmt::Continue);
                }
                _ => {}
            }
        }
        // a stray word at the end of a line
        if matches!(self.peek(), Tok::Ident(_))
            && matches!(self.peek_at(1), Tok::Ident(_))
            && self.is_at(2, "::")
        {
            self.next();
            return self.stmt();
        }
        if self.at_declaration() {
            let ty = self.type_ref()?;
            let name = self.ident()?;
            return Ok(Stmt::Decl(self.rest_of_declaration(ty, name)?));
        }
        let e = self.expr()?;
        // the game's compiler overlooks a bracket too many, and a missing
        // semicolon at the end of a block or line
        while self.is(")") && self.is_at(1, ";") {
            self.next();
        }
        if !self.eat(";") && !self.is("}") && self.line() == self.last_line() {
            return self.err("expected ';'");
        }
        Ok(Stmt::Expr(e))
    }

    /// Line of what was read last.
    fn last_line(&self) -> u32 {
        self.toks[self.pos.saturating_sub(1)].line
    }

    /// `if (a)) && b)`: brackets that close too early.
    fn condition(&mut self) -> Result<Expr, ScriptError> {
        self.expect("(")?;
        let mut c = self.expr()?;
        self.expect(")")?;
        while self.eat(")") {}
        while matches!(self.peek(), Tok::Punct("&&" | "||")) {
            let and = self.is("&&");
            self.next();
            let r = self.expr()?;
            self.expect(")")?;
            let op = if and { "&&" } else { "||" };
            c = Expr::Binary(op, Box::new(c), Box::new(r));
        }
        Ok(c)
    }

    pub fn expr(&mut self) -> Result<Expr, ScriptError> {
        let mut e = self.expr_no_comma()?;
        while self.eat(",") {
            let r = self.expr_no_comma()?;
            e = Expr::Comma(Box::new(e), Box::new(r));
        }
        Ok(e)
    }

    fn expr_no_comma(&mut self) -> Result<Expr, ScriptError> {
        let lhs = self.ternary()?;
        let op = match self.peek() {
            Tok::Punct(p)
                if matches!(
                    *p,
                    "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
                ) =>
            {
                *p
            }
            _ => return Ok(lhs),
        };
        self.next();
        let rhs = self.expr_no_comma()?;
        Ok(Expr::Assign(op, Box::new(lhs), Box::new(rhs)))
    }

    fn ternary(&mut self) -> Result<Expr, ScriptError> {
        let c = self.binary(1)?;
        if self.eat("?") {
            let a = self.expr_no_comma()?;
            self.expect(":")?;
            let b = self.expr_no_comma()?;
            return Ok(Expr::Ternary(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn binary(&mut self, min: u8) -> Result<Expr, ScriptError> {
        let mut lhs = self.unary()?;
        while let Tok::Punct(p) = self.peek() {
            let op = *p;
            // the game's compiler accepts "< =" with a space
            let joined = match (op, self.peek_at(1)) {
                ("<", Tok::Punct("=")) => Some("<="),
                (">", Tok::Punct("=")) => Some(">="),
                ("!", Tok::Punct("=")) => Some("!="),
                _ => None,
            };
            let op = joined.unwrap_or(op);
            let Some(prec) = binary_prec(op) else { break };
            if prec < min {
                break;
            }
            self.next();
            if joined.is_some() {
                self.next();
            }
            let rhs = self.binary(prec + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Expr, ScriptError> {
        if let Tok::Punct(p) = self.peek().clone() {
            match p {
                "!" | "-" | "~" | "+" | "*" | "&" => {
                    self.next();
                    let e = self.unary()?;
                    return Ok(Expr::Unary(p, Box::new(e)));
                }
                "++" | "--" => {
                    self.next();
                    let e = self.unary()?;
                    return Ok(Expr::PreInc(Box::new(e), p == "++"));
                }
                "(" => {
                    // C-style cast: (float)x, (Vehicle*)y
                    if let Tok::Ident(t) = self.peek_at(1).clone() {
                        let simple_close = self.is_at(2, ")");
                        let ptr_close = matches!(self.peek_at(2), Tok::Punct("*"))
                            && (self.is_at(3, ")") || self.is_at(4, ")"));
                        let castable = BUILTIN_TYPES.contains(&t.as_str())
                            || t.chars().next().is_some_and(|c| c.is_ascii_uppercase());
                        if castable && (simple_close || ptr_close) {
                            let after = if simple_close {
                                3
                            } else if self.is_at(3, ")") {
                                4
                            } else {
                                5
                            };
                            let follows = match self.peek_at(after) {
                                Tok::Ident(_)
                                | Tok::Int(_)
                                | Tok::Float(_)
                                | Tok::Str(_)
                                | Tok::Char(_) => true,
                                Tok::Punct(q) => matches!(*q, "(" | "!" | "-" | "&" | "*" | "~"),
                                _ => false,
                            };
                            if follows
                                && (BUILTIN_TYPES.contains(&t.as_str())
                                    || ptr_close
                                    || matches!(
                                        self.peek_at(after),
                                        Tok::Ident(_) | Tok::Punct("(")
                                    ))
                            {
                                self.next();
                                let ty = self.type_ref()?;
                                self.expect(")")?;
                                let e = self.unary()?;
                                return Ok(Expr::Cast(ty, Box::new(e)));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if self.is_kw("sizeof") {
            self.next();
            self.expect("(")?;
            let mut depth = 1;
            while depth > 0 {
                match self.next() {
                    Tok::Punct("(") => depth += 1,
                    Tok::Punct(")") => depth -= 1,
                    Tok::Eof => break,
                    _ => {}
                }
            }
            return Ok(Expr::Int(4));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, ScriptError> {
        let mut e = self.primary()?;
        // "v.!IsCivilCar()" is taken as "!v.IsCivilCar()"
        let mut not = false;
        loop {
            if self.eat("(") {
                let mut args = Vec::new();
                while !self.eat(")") {
                    args.push(self.expr_no_comma()?);
                    if !self.eat(",") && !self.is(")") {
                        return self.err("expected ',' or ')'");
                    }
                }
                e = Expr::Call(Box::new(e), args);
            } else if self.eat(".") || self.eat("->") {
                not ^= self.eat("!");
                let mut name = self.ident()?;
                // a space within a name: "v.EnableTraffic Light(x)"
                if self.is_at(1, "(") && self.line() == self.last_line() {
                    if let Tok::Ident(rest) = self.peek().clone() {
                        self.next();
                        name += &rest;
                    }
                }
                e = Expr::Member(Box::new(e), name);
            } else if self.eat("[") {
                let i = self.expr()?;
                self.expect("]")?;
                e = Expr::Index(Box::new(e), Box::new(i));
            } else if self.eat("++") {
                e = Expr::PostInc(Box::new(e), true);
            } else if self.eat("--") {
                e = Expr::PostInc(Box::new(e), false);
            } else {
                break;
            }
        }
        Ok(if not {
            Expr::Unary("!", Box::new(e))
        } else {
            e
        })
    }

    fn primary(&mut self) -> Result<Expr, ScriptError> {
        match self.next() {
            Tok::Int(v) => Ok(Expr::Int(v)),
            Tok::Char(v) => Ok(Expr::Int(v)),
            Tok::Float(v) => Ok(Expr::Float(v)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Punct("(") => {
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Punct("::") => {
                let n = self.ident()?;
                Ok(Expr::Ident(n))
            }
            Tok::Ident(name) => {
                match name.as_str() {
                    "true" => return Ok(Expr::Bool(true)),
                    "false" => return Ok(Expr::Bool(false)),
                    "NULL" | "nullptr" => return Ok(Expr::Null),
                    "reinterpret_cast" | "static_cast" | "const_cast" | "dynamic_cast"
                        if self.is("<") =>
                    {
                        self.next();
                        let ty = self.type_ref()?;
                        self.expect(">")?;
                        self.expect("(")?;
                        let e = self.expr()?;
                        self.expect(")")?;
                        return Ok(Expr::Cast(ty, Box::new(e)));
                    }
                    "new" => {
                        // `new T(args)` behaves like constructing a value
                        let ty = self.ident()?;
                        return Ok(Expr::Ident(ty));
                    }
                    _ => {}
                }
                let mut e = Expr::Ident(name);
                while self.is("::") {
                    self.next();
                    let member = self.ident()?;
                    e = match e {
                        Expr::Ident(a) => Expr::Scoped(a, member),
                        Expr::Scoped(a, b) => Expr::Scoped(format!("{a}::{b}"), member),
                        other => other,
                    };
                }
                Ok(e)
            }
            _ => {
                self.pos -= 1;
                self.err("expected an expression")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;

    fn parse(src: &str) -> Vec<Item> {
        Parser::new(lex(src).unwrap()).parse_file().unwrap()
    }

    #[test]
    fn parses_command_object() {
        let items = parse(
            r#"
const char CMD[] = "VCmdSiren";
int DummyGroup = 22;
object EmptyCar : CommandScript
{
    bool flag;
    EmptyCar() { SetValidTargets(ACTOR_VEHICLE); SetPriority(100); }
    bool CheckPossible(GameObject *Caller)
    {
        if (!Caller->IsValid() || Caller->GetType() != ACTOR_VEHICLE) return false;
        Vehicle v(Caller);
        return v.GetNumPassengers() > 0;
    }
    void PushActions(GameObject *Caller, Actor *Target, int childID)
    {
        PersonList l = v.GetPassengers();
        for(int i=0; i<l.GetNumPersons(); i++)
            if (!l.GetPerson(i)->HasAnimation("bark"))
                l.GetPerson(i)->PushActionLeaveCar(ACTION_NEWLIST, Target);
        switch(childID) { case 1: x = 2; break; default: break; }
        float f = (float)childID * 2.5f;
        char * parken[1];
        int id = int(parken[0][11]) - 32;
        Caller->PushActionBasketDown(ACTION_INSERT, Vector(0.f, 0.f, 0.f));
        mr.Mode == MOVE_ABORT ? a() : b();
        Game::ExecuteCommand(CMD, Caller, Caller);
    }
};
"#,
        );
        assert_eq!(items.len(), 3);
        match &items[2] {
            Item::Object(o) => {
                assert_eq!(o.name, "EmptyCar");
                assert_eq!(o.base.as_deref(), Some("CommandScript"));
                assert_eq!(o.fields.len(), 1);
                assert_eq!(o.methods.len(), 3);
            }
            _ => panic!(),
        }
    }

    /// Slips in the game's own missions that its parser lets pass.
    #[test]
    fn forgives_what_the_game_forgives() {
        let items = parse(
            r#"
const char HALF[] = "halfway";
int list[2];
list[0] = 5;¨
object M : MissionScript
{
    enum State { ONE, TWO };
    int s;
    const char *Comment(Mission::MissionScoring *scoring) { return "a"; }
    void OnTrigger(const char *T, Actor *A)
    {
        switch (T)
        {
            System::Log("before");
            case "a": s = 1; break;
            const char HALF: { s = 2; } break;
        }
        if (v.IsValid() && v.!IsCivilCar()) s = 3;
        if (v.IsValid()) && s == 1) s = 4;
        v.Enable Light(1);
        if (f(1) == 2 || s == 3)) s = 5;
        s
        Game::Do(1);
        s = f(1)
    }
};
"#,
        );
        let Item::Object(o) = &items[3] else { panic!() };
        assert_eq!(o.enums.len(), 2);
        let Stmt::Switch(_, cases) = &o.methods[1].body[0] else {
            panic!()
        };
        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0].1.len(), 2);
    }

    #[test]
    fn parses_enum_and_functions() {
        let items = parse(
            "enum E { A = 1, B = 2, }; void F() { int x = A | B; x |= 4; } bool OnLoad() { F(); return true; }",
        );
        assert_eq!(items.len(), 3);
    }
}
