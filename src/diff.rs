//! Comparing two snapshots and rendering line diffs (used by `pil diff` and pilhub).

use crate::repo::{Repo, Snapshot};
use anyhow::Result;
use similar::TextDiff;

/// Files bigger than this are not diffed line by line.
const MAX_DIFF_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Added,
    Modified,
    Deleted,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Added => "added",
            Kind::Modified => "modified",
            Kind::Deleted => "deleted",
        }
    }
}

pub struct FileChange {
    pub path: String,
    pub kind: Kind,
    /// Object hash before / after (None = the file didn't exist on that side).
    pub old: Option<String>,
    pub new: Option<String>,
}

/// What changed going from `old` to `new`, sorted by path.
pub fn compare(old: &Snapshot, new: &Snapshot) -> Vec<FileChange> {
    let mut out = Vec::new();
    for (path, h) in new {
        match old.get(path) {
            None => out.push(FileChange { path: path.clone(), kind: Kind::Added, old: None, new: Some(h.clone()) }),
            Some(o) if o != h => {
                out.push(FileChange { path: path.clone(), kind: Kind::Modified, old: Some(o.clone()), new: Some(h.clone()) })
            }
            _ => {}
        }
    }
    for (path, h) in old {
        if !new.contains_key(path) {
            out.push(FileChange { path: path.clone(), kind: Kind::Deleted, old: Some(h.clone()), new: None });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

pub enum Rendered {
    Text(String),
    Binary,
    TooLarge,
}

fn as_text(bytes: Option<&[u8]>) -> std::result::Result<&str, Rendered> {
    match bytes {
        None => Ok(""),
        Some(b) if b.len() > MAX_DIFF_BYTES => Err(Rendered::TooLarge),
        Some(b) if b.contains(&0) => Err(Rendered::Binary),
        Some(b) => std::str::from_utf8(b).map_err(|_| Rendered::Binary),
    }
}

/// A unified diff (3 lines of context) between two versions of one file.
pub fn render(path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> Rendered {
    let (o, n) = match (as_text(old), as_text(new)) {
        (Ok(o), Ok(n)) => (o, n),
        (Err(e), _) | (_, Err(e)) => return e,
    };
    let from = if old.is_some() { format!("a/{path}") } else { "/dev/null".to_string() };
    let to = if new.is_some() { format!("b/{path}") } else { "/dev/null".to_string() };
    Rendered::Text(TextDiff::from_lines(o, n).unified_diff().context_radius(3).header(&from, &to).to_string())
}

/// Render a change using file contents from `repo`'s object store.
pub fn render_change(repo: &Repo, c: &FileChange) -> Result<Rendered> {
    let old = c.old.as_deref().map(|h| repo.read_object(h)).transpose()?;
    let new = c.new.as_deref().map(|h| repo.read_object(h)).transpose()?;
    Ok(render(&c.path, old.as_deref(), new.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_text() {
        match render("a.txt", Some(b"one\ntwo\n"), Some(b"one\n2\n")) {
            Rendered::Text(t) => {
                assert!(t.contains("-two"));
                assert!(t.contains("+2"));
                assert!(t.starts_with("--- a/a.txt"));
            }
            _ => panic!("expected text"),
        }
        assert!(matches!(render("b", Some(&[0, 1, 2]), Some(&[3])), Rendered::Binary));
    }
}
