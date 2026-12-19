# 5. Branches & merging

A **branch** is a named line of work. Every repository starts on `main`. Branching lets you try something without touching `main`,
then bring it back with `pil merge`.

## Everyday flow
```powershell
pil switch -c login-page        # new branch from where you are; you're now on it
# ...edit files...
pil commit -m "login form"      # or just: pil push -m "login form"
pil push                        # creates login-page on the remote the first time
pil switch main                 # your folder changes back to main's files
pil merge login-page            # bring the work into main
pil push
```
`pil branch` lists branches, `pil branch -r` lists the remote's, `pil switch <name>` moves between them
(a branch that exists only on the remote is fetched automatically), `pil branch -d <name>` forgets a branch name.
See the picture of it all with [`pil graph`](07-graph-and-heatmap.md) or the web **Graph** tab.

## How merging works

`pil merge <branch>` merges `<branch>` **into the branch you are on**. pil finds the **merge base** — the newest commit both branches share — and compares, **file by file**:

| In the base | On your branch | On the other branch | Result |
|---|---|---|---|
| same | same | changed / added / deleted | the other branch's version |
| same | changed | same | your version |
| – | same as other | same as other | that version |
| same | changed | changed differently | **conflict** |

- **Fast-forward**: if your branch hasn't moved since the other branched off, pil just moves your branch forward (no new commit).
- **Already up to date**: if everything on the other branch is already in yours. Merging twice is harmless.
- **Conflicts**: pil lists the files and changes **nothing**. Either decide beforehand, or re-run with
  `--prefer ours` (keep your branch's version of the conflicting files) or `--prefer theirs` (take the other branch's).
  There is no line-level merging and no conflict markers inside files — a file is taken whole from one side.
- The result is **one ordinary commit** on your branch with the message "Merge branch 'x' into 'y'" (change it with `-m`).
  It remembers which commit was merged in (`merged` in the commit file), which is why graphs show a hollow dot / `[merged …]`
  and why merging the same branch again later only brings in what's new.

Uncommitted changes block a merge (commit or `--force`-switch away first) so nothing of yours is lost.

## Branches and remotes
- Each branch syncs on its own: `pil push` / `pil pull` act on the **current** branch.
- `pil pull` brings in the remote's new commits for the current branch. If you also have work of your own, it is merged in per file (the same rules as above) into one commit on top of the remote's, so your next push fast-forwards. Conflicts cancel the pull untouched; choose a side with `--prefer ours|theirs`, or discard your side with `pil pull --force`.
- On a **LAN host**, the host's folder shows its current branch; other branches are stored without touching the folder.
- On **pilhub**, branches are all bare; the repository's *default branch* (shown first, set in Settings) is what `pil clone` checks out.
- The web UI can create branches, delete them, merge them, and commit straight to a new branch (type a branch name when editing/uploading).

## Good to know
- Deleting a branch only removes the name; its commits stay in the repository.
- Branch names: letters, digits and `. _ - /`, up to 60 characters, no spaces, no `..`.
- Merge commits keep a straight `parent` chain (they don't have two parents). That keeps syncing simple; the trade-off is that "who merged what" lives in the `merged` link, not in the parent chain.
