//! The commit graph: one layout algorithm, two renderers (terminal here, SVG in pilhub).
//!
//! Commits are listed newest first, with children always above their parents.
//! Each commit sits in a *lane* (column). A lane is a vertical line waiting for
//! the commit it leads to. Where several lanes lead to the same commit, a branch
//! forked there, so the lanes join.

use crate::repo::{format_utc, short, Commit};
use std::collections::{BTreeMap, BinaryHeap, HashMap};

/// Lane state in a row, as seen from above the commit:
pub const LANE_EMPTY: u8 = 0;
pub const LANE_PASS: u8 = 1; // a line that continues past this commit
pub const LANE_JOIN: u8 = 2; // a line that ends at this commit (a branch forked here)

pub struct Row {
    /// Index into the `commits` slice that was laid out.
    pub idx: usize,
    /// The lane (column) holding this commit's dot.
    pub col: usize,
    /// One state per lane, see `LANE_*`.
    pub lanes: Vec<u8>,
    /// Does a line continue below the dot towards the parent?
    pub has_parent: bool,
}

pub fn layout(commits: &[Commit]) -> Vec<Row> {
    let n = commits.len();
    let index: HashMap<&str, usize> = commits.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    // A commit may only be placed once all of its children have been.
    let mut children_left = vec![0usize; n];
    for c in commits {
        if let Some(&p) = c.parent.as_deref().and_then(|p| index.get(p)) {
            children_left[p] += 1;
        }
    }
    let mut ready: BinaryHeap<(u64, usize)> =
        (0..n).filter(|&i| children_left[i] == 0).map(|i| (commits[i].timestamp, i)).collect();

    let mut lanes: Vec<Option<usize>> = Vec::new(); // lane -> the commit it is waiting for
    let mut rows = Vec::with_capacity(n);
    while let Some((_, i)) = ready.pop() {
        let waiting: Vec<usize> = lanes.iter().enumerate().filter(|(_, l)| **l == Some(i)).map(|(k, _)| k).collect();
        let col = match waiting.first() {
            Some(&k) => k,
            None => match lanes.iter().position(|l| l.is_none()) {
                Some(k) => k, // a branch tip: reuse a free lane
                None => {
                    lanes.push(None);
                    lanes.len() - 1
                }
            },
        };
        let mut state = vec![LANE_EMPTY; lanes.len()];
        for (k, l) in lanes.iter().enumerate() {
            if l.is_some() {
                state[k] = LANE_PASS;
            }
        }
        for &k in &waiting {
            state[k] = LANE_JOIN;
        }
        let parent = commits[i].parent.as_deref().and_then(|p| index.get(p).copied());
        for &k in &waiting {
            lanes[k] = None;
        }
        if let Some(p) = parent {
            lanes[col] = Some(p);
        }
        while lanes.last() == Some(&None) {
            lanes.pop();
        }
        rows.push(Row { idx: i, col, lanes: state, has_parent: parent.is_some() });
        if let Some(p) = parent {
            children_left[p] -= 1;
            if children_left[p] == 0 {
                ready.push((commits[p].timestamp, p));
            }
        }
    }
    rows
}

/// Draw the graph for the terminal.
/// `tips` are the branch names, `current` is the checked-out branch.
pub fn render_cli(commits: &[Commit], tips: &BTreeMap<String, String>, current: &str, color: bool, limit: usize) -> String {
    let rows = layout(commits);
    let width = rows.iter().map(|r| r.lanes.len().max(r.col + 1)).max().unwrap_or(1);
    let paint = |code: &str, s: &str| if color { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() };
    let mut out = String::new();
    for row in rows.iter().take(limit) {
        let c = &commits[row.idx];
        let lane = |i: usize| row.lanes.get(i).copied().unwrap_or(LANE_EMPTY);

        // Where branches join, git-style: the join line comes ABOVE the commit they join.
        if (0..width).any(|i| lane(i) == LANE_JOIN && i != row.col) {
            // Each lane is 2 characters wide; a `/` goes just left of its lane so it
            // touches the line beside it, like git's `|/`.
            let mut link = vec![' '; width * 2];
            for i in 0..width {
                if i == row.col || lane(i) == LANE_PASS {
                    link[i * 2] = '|';
                } else if lane(i) == LANE_JOIN {
                    link[i * 2 - 1] = '/';
                }
            }
            let link: String = link.into_iter().collect();
            out.push_str(link.trim_end());
            out.push('\n');
        }

        let mut prefix = String::new();
        for i in 0..width {
            prefix.push_str(&if i == row.col {
                paint("33", "*")
            } else if lane(i) == LANE_PASS {
                "|".to_string()
            } else {
                " ".to_string() // empty, or a lane that just ended in the join line above
            });
            prefix.push(' ');
        }
        let refs: Vec<String> = tips
            .iter()
            .filter(|(_, id)| **id == c.id)
            .map(|(name, _)| if name == current { paint("1;36", &format!("HEAD -> {name}")) } else { paint("32", name) })
            .collect();
        let refs = if refs.is_empty() { String::new() } else { format!(" ({})", refs.join(", ")) };
        let merged = c.merged.as_deref().map(|m| format!(" [merged {}]", short(m))).unwrap_or_default();
        out.push_str(&format!(
            "{prefix}{}{refs} {}{merged}  — {}, {}\n",
            paint("33", short(&c.id)),
            c.first_line(),
            c.author.as_deref().unwrap_or("unknown"),
            &format_utc(c.timestamp)[..10],
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn commit(id: &str, parent: Option<&str>, ts: u64) -> Commit {
        Commit {
            id: id.into(),
            parent: parent.map(String::from),
            timestamp: ts,
            message: id.into(),
            files: BTreeMap::new(),
            author: None,
            merged: None,
        }
    }

    #[test]
    fn fork_joins_lanes() {
        // a <- b <- c (main) and a <- d (feature)
        let cs = vec![commit("a", None, 1), commit("b", Some("a"), 2), commit("c", Some("b"), 4), commit("d", Some("a"), 3)];
        let rows = layout(&cs);
        let order: Vec<&str> = rows.iter().map(|r| cs[r.idx].id.as_str()).collect();
        assert_eq!(order, vec!["c", "d", "b", "a"]);
        let a = rows.last().unwrap();
        assert_eq!(a.lanes.iter().filter(|&&s| s == LANE_JOIN).count(), 2); // both lanes end at the fork point
    }
}
