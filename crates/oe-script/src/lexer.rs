//! Tokens of the script language (a small C++ dialect).

use crate::ScriptError;

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    Char(i64),
    Punct(&'static str),
    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

const PUNCT: [&str; 48] = [
    "<<=", ">>=", "...", "->", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "+=",
    "-=", "*=", "/=", "%=", "&=", "|=", "^=", "::", "{", "}", "(", ")", "[", "]", ";", ",", ".",
    "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "<", ">", "=", "?", ":", "#",
];

pub fn lex(src: &str) -> Result<Vec<Token>, ScriptError> {
    let b: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut line = 1u32;
    let mut out = Vec::new();
    let mut line_start = true;
    while i < b.len() {
        let c = b[i];
        if c == '\n' {
            line += 1;
            i += 1;
            line_start = true;
            continue;
        }
        // a letter that is none, slipped in by accident
        if c.is_whitespace() || !c.is_ascii() {
            i += 1;
            continue;
        }
        // preprocessor lines are ignored (the game's scripts don't rely on them)
        if c == '#' && line_start {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        }
        line_start = false;
        if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                if b[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            out.push(Token {
                tok: Tok::Ident(b[s..i].iter().collect()),
                line,
            });
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let s = i;
            if c == '0' && matches!(b.get(i + 1), Some('x') | Some('X')) {
                i += 2;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let text: String = b[s + 2..i].iter().collect();
                let v = i64::from_str_radix(&text, 16).unwrap_or(0);
                while i < b.len() && matches!(b[i], 'u' | 'U' | 'l' | 'L') {
                    i += 1;
                }
                out.push(Token {
                    tok: Tok::Int(v),
                    line,
                });
                continue;
            }
            let mut float = false;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                if b[i] == '.' {
                    float = true;
                }
                i += 1;
            }
            if i < b.len() && matches!(b[i], 'e' | 'E') {
                float = true;
                i += 1;
                if i < b.len() && matches!(b[i], '+' | '-') {
                    i += 1;
                }
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let text: String = b[s..i].iter().collect();
            if i < b.len() && matches!(b[i], 'f' | 'F') {
                float = true;
                i += 1;
            }
            while i < b.len() && matches!(b[i], 'u' | 'U' | 'l' | 'L') {
                i += 1;
            }
            let tok = if float {
                Tok::Float(text.trim_end_matches('.').parse().unwrap_or(0.0))
            } else {
                Tok::Int(text.parse().unwrap_or(0))
            };
            out.push(Token { tok, line });
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            let mut s = String::new();
            while i < b.len() && b[i] != quote {
                if b[i] == '\\' && i + 1 < b.len() {
                    i += 1;
                    s.push(match b[i] {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '0' => '\0',
                        other => other,
                    });
                } else {
                    if b[i] == '\n' {
                        line += 1;
                    }
                    s.push(b[i]);
                }
                i += 1;
            }
            i += 1;
            let tok = if quote == '"' {
                // adjacent string literals are joined
                if let Some(Token {
                    tok: Tok::Str(prev),
                    ..
                }) = out.last_mut()
                {
                    prev.push_str(&s);
                    continue;
                }
                Tok::Str(s)
            } else {
                Tok::Char(s.chars().next().map_or(0, |c| c as i64))
            };
            out.push(Token { tok, line });
            continue;
        }
        let rest: String = b[i..(i + 3).min(b.len())].iter().collect();
        match PUNCT.iter().find(|p| rest.starts_with(**p)) {
            Some(p) => {
                i += p.len();
                out.push(Token {
                    tok: Tok::Punct(p),
                    line,
                });
            }
            None => {
                return Err(ScriptError::Parse {
                    line,
                    message: format!("unexpected character {c:?}"),
                })
            }
        }
    }
    out.push(Token {
        tok: Tok::Eof,
        line,
    });
    Ok(out)
}
