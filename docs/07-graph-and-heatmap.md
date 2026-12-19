# 7. Commit graph & contribution heatmap

## Commit graph

**Terminal:** `pil graph` (use `-l 30` for fewer commits)
```text
*   54fc1115 (HEAD -> main) Merge branch 'bobs-idea' into 'main' [merged df8e43e3]  — alice, 2026-12-19
*   91332ee2 alice on main  — alice, 2026-12-19
| * df8e43e3 (bobs-idea) bob tries  — bob, 2026-12-19
|/
*   4eaf8c6b first notes  — alice, 2026-12-18
```
Every commit of every branch appears once, newest first. `*` is a commit, vertical lines are branches running in parallel,
`|/` is the point where a branch forked off. Branch names show in parentheses; `HEAD ->` marks the branch you're on.
A merge commit shows `[merged <id>]`. Colors only on a real terminal.

**Web:** the repository's **Graph** tab draws the same layout as SVG: colored lanes, a dot per commit (hollow for merges),
branch-name labels (the default branch in green), message, author and date. Click an id to open the commit and see its diff.

**How it's laid out** (`src/graph.rs`): commits are ordered so a commit is always listed before its parent (a priority queue
on timestamps); each commit goes in a *lane*; a lane is a vertical line waiting for the parent it leads to; when several lanes wait for the
same commit, a branch forked there and they join. The server sends these rows and the browser only draws them, so the terminal and the web show the same picture.

## Contribution heatmap

A square for every day of the last year (53 weeks, Sunday to Saturday), colored by how many commits you made that day —
like GitHub's contribution graph.

**Terminal:** `pil heatmap`
```text
127 contributions in the last year  by alice

     Jan     Feb     Mar     ...
     ■ ■ ■ ■ ■ ■ ■ ■ ■ ■ ...      (colored squares)
Mon  ...
Wed  ...
Fri  ...

     Less ■ ■ ■ ■ ■ More

Longest streak: 9 day(s)   Current streak: 2 day(s)   (days are UTC)
```
Options: `--me` (only your commits), `--author <name>`, `--weeks 26` (narrower), `--plain` (ASCII `. : + * #` instead of colors — use it if your terminal shows odd characters).
The default 52 weeks needs about 110 columns; use `--weeks 26` in a narrow window. Windows Terminal and recent consoles show the colors; older consoles are converted automatically.

**Web:** your **profile** page (`#/u/<name>`) shows the heatmap of everything *you* committed across every repository the *viewer* is allowed to see
(so private repositories only count for people who can open them). A repository's **Activity** tab shows that repository's heatmap for all authors.
Hover a square for the exact date and count.

### How it's counted
- One contribution = one commit, attributed by its **author** name (case-insensitive). Pushes from a hub-linked folder use your account name; web edits too.
  Commits without an author count as "unknown". Merge commits count.
- Days are **UTC** (not your local time), so a commit just after local midnight may land on the neighbouring day.
- Colors: level 0 = no commits; levels 1–4 are `ceil(count × 4 / busiest day)`, so the busiest day is always the brightest and a quiet repository still shows contrast.
- Each commit is counted once even if it is on several branches.
- Streak = consecutive days with at least one commit; the *current* streak still counts if your last commit was yesterday.
