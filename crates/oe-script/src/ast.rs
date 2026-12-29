//! Syntax tree of a script file.

#[derive(Debug, Clone, PartialEq)]
pub struct TypeRef {
    pub name: String,
    /// number of `*`
    pub pointer: u8,
    pub is_const: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Init {
    Expr(Expr),
    /// `Vehicle v(Caller);`
    Ctor(Vec<Expr>),
    /// `int a[] = {1, 2};`
    List(Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decl {
    pub ty: TypeRef,
    pub name: String,
    /// `Some(size)` for arrays; size `None` for `[]`
    pub array: Option<Option<Expr>>,
    /// The sizes behind the first one: `Path p[4][6]`.
    pub inner: Vec<Expr>,
    pub init: Option<Init>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub ty: TypeRef,
    pub name: String,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Func {
    pub ret: TypeRef,
    pub name: String,
    pub params: Vec<Param>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObjectDef {
    pub name: String,
    pub base: Option<String>,
    pub fields: Vec<Decl>,
    pub methods: Vec<std::rc::Rc<Func>>,
    pub enums: Vec<(String, Option<Expr>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Global(Decl),
    /// `list[0] = 5;` outside of everything: fills a global.
    Set(Expr),
    Function(Func),
    Object(ObjectDef),
    Enum(Vec<(String, Option<Expr>)>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Block(Vec<Stmt>),
    Decl(Vec<Decl>),
    Expr(Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Expr>, Box<Stmt>),
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    /// cases: (value or default, statements)
    Switch(Expr, Vec<(Option<Expr>, Vec<Stmt>)>),
    Return(Option<Expr>),
    Break,
    Continue,
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Null,
    Ident(String),
    /// `Game::GetActor`
    Scoped(String, String),
    Unary(&'static str, Box<Expr>),
    PostInc(Box<Expr>, bool),
    PreInc(Box<Expr>, bool),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Assign(&'static str, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Cast(TypeRef, Box<Expr>),
    Comma(Box<Expr>, Box<Expr>),
}
