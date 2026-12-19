//! Merging one branch into another.
//!
//! The merge works per *file*: if only one side changed a file, that change wins;
//! if both sides changed the same file differently it is a conflict. There is no
//! line-level merging. The result is recorded as one ordinary commit on the target
//! branch (its `merged` field remembers which branch tip was merged in), so
//! history never forks into a diamond and push/pull stay simple.

use crate::repo::{Repo, Snapshot};
use anyhow::Result;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Prefer {
    /// On conflicts keep the version from the branch you are merging INTO
    Ours,
    /// On conflicts take the version from the branch being merged in
    Theirs,
}

pub enum Plan {
    /// `theirs` is already part of `ours`
    UpToDate,
    /// `ours` is part of `theirs`: just move the branch forward
    FastForward(String),
    /// A real merge: the combined files plus any unresolved conflicts
    Merge { files: Snapshot, conflicts: Vec<String> },
}

/// Pure three-way merge of file maps.
pub fn merge_snapshots(base: &Snapshot, ours: &Snapshot, theirs: &Snapshot, prefer: Option<Prefer>) -> (Snapshot, Vec<String>) {
    let paths: BTreeSet<&String> = base.keys().chain(ours.keys()).chain(theirs.keys()).collect();
    let mut out = Snapshot::new();
    let mut conflicts = Vec::new();
    for p in paths {
        let (b, o, t) = (base.get(p), ours.get(p), theirs.get(p));
        let pick = if o == t || t == b {
            o
        } else if o == b {
            t
        } else {
            match prefer {
                Some(Prefer::Ours) => o,
                Some(Prefer::Theirs) => t,
                None => {
                    conflicts.push(p.clone());
                    o
                }
            }
        };
        if let Some(h) = pick {
            out.insert(p.clone(), h.clone());
        }
    }
    (out, conflicts)
}

/// Decide what merging commit `theirs_tip` into commit `ours_tip` means.
pub fn plan(repo: &Repo, ours_tip: &str, theirs_tip: &str, prefer: Option<Prefer>) -> Result<Plan> {
    if repo.ancestors(ours_tip)?.contains(theirs_tip) {
        return Ok(Plan::UpToDate);
    }
    if repo.ancestors(theirs_tip)?.contains(ours_tip) {
        return Ok(Plan::FastForward(theirs_tip.to_string()));
    }
    let base = match repo.merge_base(ours_tip, theirs_tip)? {
        Some(id) => repo.load_commit(&id)?.files,
        None => Snapshot::new(),
    };
    let ours = repo.load_commit(ours_tip)?.files;
    let theirs = repo.load_commit(theirs_tip)?.files;
    let (files, conflicts) = merge_snapshots(&base, &ours, &theirs, prefer);
    Ok(Plan::Merge { files, conflicts })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(items: &[(&str, &str)]) -> Snapshot {
        items.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn three_way() {
        let base = snap(&[("a", "1"), ("b", "1"), ("c", "1")]);
        let ours = snap(&[("a", "2"), ("b", "1"), ("c", "1"), ("n", "x")]); // changed a, added n
        let theirs = snap(&[("a", "1"), ("b", "3")]); // changed b, deleted c
        let (m, conflicts) = merge_snapshots(&base, &ours, &theirs, None);
        assert!(conflicts.is_empty());
        assert_eq!(m, snap(&[("a", "2"), ("b", "3"), ("n", "x")]));
    }

    #[test]
    fn conflicts() {
        let base = snap(&[("a", "1")]);
        let ours = snap(&[("a", "2")]);
        let theirs = snap(&[("a", "3")]);
        assert_eq!(merge_snapshots(&base, &ours, &theirs, None).1, vec!["a".to_string()]);
        assert_eq!(merge_snapshots(&base, &ours, &theirs, Some(Prefer::Theirs)).0, snap(&[("a", "3")]));
        assert_eq!(merge_snapshots(&base, &ours, &theirs, Some(Prefer::Ours)).0, snap(&[("a", "2")]));
    }
}
