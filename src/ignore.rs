//! `.pilignore`: files and folders pil should leave alone.
//!
//! A small, gitignore-style language (see docs/06-pilignore.md):
//!   # comment            blank lines and comments are skipped
//!   *.log                `*` = any characters except `/`, `?` = one character
//!   build/               trailing `/` = only match folders
//!   /secret.txt          leading `/` = only match at the top of the repo
//!   docs/*.tmp           a `/` in the middle = match the whole path
//!   **/cache             `**` = any characters including `/`
//!   !keep.log            `!` = un-ignore something an earlier line ignored
//! The last matching line wins. Patterns with no `/` match a name at any depth.

use std::fs;
use std::path::Path;

struct Rule {
    glob: Vec<char>,
    dir_only: bool,
    /// true = match against the whole relative path, false = against the name only
    whole_path: bool,
    negate: bool,
}

#[derive(Default)]
pub struct Ignore {
    rules: Vec<Rule>,
}

impl Ignore {
    /// Read `<root>/.pilignore` (no file = ignore nothing).
    pub fn load(root: &Path) -> Ignore {
        match fs::read_to_string(root.join(".pilignore")) {
            Ok(text) => Ignore::parse(&text),
            Err(_) => Ignore::default(),
        }
    }

    pub fn parse(text: &str) -> Ignore {
        let mut rules = Vec::new();
        for line in text.lines() {
            let mut p = line.trim();
            if p.is_empty() || p.starts_with('#') {
                continue;
            }
            let negate = p.starts_with('!');
            if negate {
                p = &p[1..];
            }
            let dir_only = p.ends_with('/');
            p = p.trim_end_matches('/');
            let anchored = p.starts_with('/');
            p = p.trim_start_matches('/');
            if p.is_empty() {
                continue;
            }
            rules.push(Rule { glob: p.chars().collect(), dir_only, whole_path: anchored || p.contains('/'), negate });
        }
        Ignore { rules }
    }

    /// `rel` is the path relative to the repo root, '/'-separated.
    pub fn is_ignored(&self, rel: &str, is_dir: bool) -> bool {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let subject: Vec<char> = if self.rules.iter().any(|r| r.whole_path) { rel.chars().collect() } else { Vec::new() };
        let name_chars: Vec<char> = name.chars().collect();
        let mut ignored = false;
        for rule in &self.rules {
            if rule.dir_only && !is_dir {
                continue;
            }
            let hit = if rule.whole_path { glob(&rule.glob, &subject) } else { glob(&rule.glob, &name_chars) };
            if hit {
                ignored = !rule.negate;
            }
        }
        ignored
    }
}

/// Glob match: `*` (no `/`), `**` (anything), `?` (one non-`/` char).
fn glob(p: &[char], t: &[char]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some('*') if p.get(1) == Some(&'*') => {
            // "**/" may also match nothing, so "a/**/b" matches "a/b".
            let rest = if p.get(2) == Some(&'/') { &p[3..] } else { &p[2..] };
            (0..=t.len()).any(|i| glob(rest, &t[i..]))
        }
        Some('*') => {
            for i in 0..=t.len() {
                if glob(&p[1..], &t[i..]) {
                    return true;
                }
                if i < t.len() && t[i] == '/' {
                    break; // a single `*` never crosses a folder boundary
                }
            }
            false
        }
        Some('?') => !t.is_empty() && t[0] != '/' && glob(&p[1..], &t[1..]),
        Some(c) => !t.is_empty() && t[0] == *c && glob(&p[1..], &t[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics() {
        let ig = Ignore::parse("*.log\nbuild/\n/secret.txt\ndocs/*.tmp\n!keep.log\n# note\n");
        assert!(ig.is_ignored("a.log", false));
        assert!(ig.is_ignored("deep/er/a.log", false));
        assert!(!ig.is_ignored("keep.log", false));
        assert!(ig.is_ignored("build", true));
        assert!(!ig.is_ignored("build", false)); // a *file* called build is fine
        assert!(ig.is_ignored("secret.txt", false));
        assert!(ig.is_ignored("docs/x.tmp", false));
        assert!(!ig.is_ignored("docs/sub/x.tmp", false)); // `*` doesn't cross `/`
        assert!(!ig.is_ignored("src/secret.txt", false)); // anchored
    }

    #[test]
    fn double_star() {
        let ig = Ignore::parse("**/cache\na/**/z\n");
        assert!(ig.is_ignored("cache", true));
        assert!(ig.is_ignored("x/y/cache", true));
        assert!(ig.is_ignored("a/z", false));
        assert!(ig.is_ignored("a/b/c/z", false));
    }
}
