//! Find out which parts of the game's script API a set of scripts uses.
//!
//! Emergency 4 scripts are written in a C++-like language. To run mods, the
//! OpenEmergency script engine must offer every function they call. This
//! module lists those calls so we can track how much of the API is done.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

static STATIC_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([A-Za-z_]\w*)::([A-Za-z_]\w*)\s*\(").unwrap());
static METHOD_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\.|->)\s*([A-Za-z_]\w*)\s*\(").unwrap());
static BASE_CLASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bobject\s+\w+\s*:\s*(\w+)").unwrap());

#[derive(Debug, Default)]
pub struct ApiUsage {
    /// `Class::Function` -> number of uses
    pub static_calls: BTreeMap<String, usize>,
    /// `.Method(` / `->Method(` -> number of uses
    pub methods: BTreeMap<String, usize>,
    /// Script base classes such as `CommandScript`
    pub base_classes: BTreeMap<String, usize>,
    pub files: usize,
}

impl ApiUsage {
    pub fn add_script(&mut self, source: &str) {
        let code = strip_comments_and_strings(source);
        self.files += 1;
        for c in STATIC_CALL.captures_iter(&code) {
            *self
                .static_calls
                .entry(format!("{}::{}", &c[1], &c[2]))
                .or_default() += 1;
        }
        for c in METHOD_CALL.captures_iter(&code) {
            *self.methods.entry(c[1].to_string()).or_default() += 1;
        }
        for c in BASE_CLASS.captures_iter(&code) {
            *self.base_classes.entry(c[1].to_string()).or_default() += 1;
        }
    }

    pub fn to_markdown(&self, title: &str) -> String {
        let mut s = format!(
            "# Script API usage: {title}\n\n{} scripts, {} static functions, {} methods, {} base classes.\n",
            self.files,
            self.static_calls.len(),
            self.methods.len(),
            self.base_classes.len()
        );
        for (heading, map) in [
            ("Base classes", &self.base_classes),
            ("Static functions", &self.static_calls),
            ("Methods", &self.methods),
        ] {
            s.push_str(&format!("\n## {heading}\n\n| name | uses |\n|---|---|\n"));
            let mut items: Vec<_> = map.iter().collect();
            items.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            for (name, n) in items {
                s.push_str(&format!("| `{name}` | {n} |\n"));
            }
        }
        s
    }
}

/// Replace comments and string/char literals with spaces so the patterns
/// above don't match inside them.
pub fn strip_comments_and_strings(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    if b[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
                i += 2;
            }
            q @ (b'"' | b'\'') => {
                out.push(' ');
                i += 1;
                while i < b.len() && b[i] != q {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            _ => {
                // copy one UTF-8 character
                let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&src[i..i + ch_len]);
                i += ch_len;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_calls() {
        let src = r#"
object Arrest : CommandScript
{
    bool CheckPossible(GameObject *Caller)
    {
        // Game::Ignored();
        Person p(Caller);
        System::Log("Mission::NotACall()");
        return p.IsValid() && !Caller->IsLinkedWithPerson();
    }
};"#;
        let mut u = ApiUsage::default();
        u.add_script(src);
        assert_eq!(u.base_classes.get("CommandScript"), Some(&1));
        assert_eq!(u.static_calls.get("System::Log"), Some(&1));
        assert!(!u.static_calls.contains_key("Game::Ignored"));
        assert!(!u.static_calls.contains_key("Mission::NotACall"));
        assert_eq!(u.methods.get("IsValid"), Some(&1));
        assert_eq!(u.methods.get("IsLinkedWithPerson"), Some(&1));
    }
}
