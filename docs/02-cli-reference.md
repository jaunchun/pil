# 2. CLI reference

All commands work in the **current folder**, which must contain a `.pil` folder (made by `pil init`, `pil join` or `pil clone`),
except `hub`, `login`, `logout`, `whoami`, `clone` (creates one) and `init` itself.
`pil --help` and `pil <command> --help` show the same information in the terminal.

Colors appear on a real terminal and are switched off when output is piped or `NO_COLOR` is set.

## Everyday

### `pil init`
Creates `.pil/` in the current folder.

### `pil status`
Shows the current branch, where this folder syncs to, and changes since the last commit:
`new`, `modified`, `deleted`. Files matching [`.pilignore`](06-pilignore.md) are not listed.

### `pil commit -m "<message>"`
Saves a snapshot of the folder as a commit on the current branch. No network. "Nothing to commit." if nothing changed.
The author is your pilhub account name if the folder is linked to a hub, otherwise the name from `pil name` (or "unknown").

### `pil push [-m "<message>"]`
1. If there are uncommitted changes, commits them (with `-m`, default message "push").
2. Sends the current branch's new commits and any file contents the remote doesn't have.

Pushes only **fast-forward**: if the remote branch has commits you don't, you get *"rejected … run `pil pull` first"*.
A branch that doesn't exist on the remote yet is created. Works against a [LAN host](04-lan-host.md) or a [pilhub](03-pilhub.md) repository
(whichever the folder is connected to). Read-only access is reported before anything is sent.

### `pil pull [--force] [--prefer ours|theirs]`
Fetches new commits on the current branch and updates your folder.

- **Nothing of your own to keep:** your files simply become the remote's.
- **You have your own work** (uncommitted edits and/or unpushed commits) **and the remote moved:** pil merges the two, file by file, against the
  commit you last synced from, and records the result as **one new commit on top of the remote's**. Your next `pil push` is then a plain fast-forward.
  If you and the remote changed the *same file* differently, pil lists the files and **changes nothing** — re-run with `--prefer ours` (keep your version) or
  `--prefer theirs` (take the remote's). Your earlier local commits stay reachable by id (`pil rollback <id>`).
- **`--force`:** discard your local changes and unpushed commits; the folder matches the remote exactly (files that were never committed are left alone).

### `pil log`
History of the current branch, newest first: id, author, date, number of files, message. Tags: `HEAD -> branch`, `remote` (the tip the remote is known to have).

### `pil rollback <id> [--force]`
Restores the folder to an earlier commit **and records that as a new commit** ("rollback to …"); history is never deleted.
`<id>` is any unique prefix (4+ characters) of a commit id. Refuses with uncommitted changes unless `--force`. Then `pil push` to share it.

## Branches, diffs, visuals

### `pil branch [name] [-d] [-r]`
- no arguments: list local branches (`*` = current; `(unpushed)` / `(up to date)` when a remote is configured)
- `pil branch <name>`: create a branch at the current commit (does not switch)
- `pil branch -d <name>`: delete a branch name (commits are kept)
- `pil branch -r`: list the **remote's** branches

Branch names: letters, digits, `.` `_` `-` `/`; up to 60 characters.

### `pil switch [-c] <name> [--force]`
Moves the folder to another branch. `-c` creates it first (uncommitted changes come along). Without `-c`, uncommitted changes block the
switch unless `--force`. If the branch exists only on the remote, it is fetched first.

### `pil merge <branch> [--prefer ours|theirs] [-m "<message>"]`
Merges `<branch>` into the **current** branch. See [Branches & merging](05-branches-and-merging.md).
Outcomes: *already up to date*, *fast-forward*, or a new merge commit. On conflicts nothing is changed and the files are listed;
re-run with `--prefer ours` (keep the current branch's version) or `--prefer theirs`.

### `pil diff`
- `pil diff` — your folder vs the last commit
- `pil diff <commit-or-branch>` — that commit vs its parent
- `pil diff <a> <b>` — between two commits/branches

Shows unified diffs (3 lines of context), colored; binary and files over 1 MB are reported but not printed.

### `pil graph [-l N]`
ASCII graph of **all** branches (default 100 commits). See [Graph & heatmap](07-graph-and-heatmap.md).

### `pil heatmap [--me] [--author NAME] [--weeks N] [--plain]`
GitHub-style contribution grid of commits per day from this repository, plus streaks.
`--me` = only your commits · `--author` = only that name · `--weeks` (4–104, default 52; use 26 on narrow windows) · `--plain` = ASCII instead of colored squares.

## pilhub

### `pil hub [--dir <folder>] [--port 7878] [--web-port 8080] [--no-signup] [--local-only]`
Runs the hub: web UI on `--web-port`, command-line access on `--port`, data in `--dir` (default `./pilhub-data`).
`--no-signup` closes registration (the very first account is always allowed). `--local-only` listens on this computer only (no LAN, no discovery).
See the [pilhub guide](03-pilhub.md).

### `pil login [--hub <address>] [--user <name>]`
Logs in from the command line. Without `--hub` the hub is found on the LAN. The password is typed hidden. Only a **token** is saved
(per user, outside any repository). Changing your password on the web signs every command-line login out.

### `pil logout [--hub <address>]` · `pil whoami`
Forget saved logins · show who you are logged in as and what this folder is connected to.

### `pil clone <owner/name> [folder] [--hub <address>]`
Downloads a hub repository into a new folder (default: the repository name) and connects it. `--hub` is only needed if you are logged in to several hubs.

### `pil link <owner/name> [--hub <address>] [--create] [--private]`
Connects the **current** folder to a hub repository. `--create` creates it first (public unless `--private`); you can pass just `name`.
A folder has one remote at a time: linking replaces a LAN host connection.

## LAN host

### `pil host [-p <port>]`
Serves the current folder to the LAN and prints a 4-character code. See [LAN host](04-lan-host.md).

### `pil join [<code>] [--ip <address>] [--name <your name>]`
Finds the host with that code (auto-discovery; `--ip` skips it) and connects this folder to it. Asks for the code if you leave it out.

### `pil name [<your name>]`
Shows or sets your name. Saved in this repo (`.pil/config.json`); it is the author of your commits and what a LAN host shows for you.

### `pil um [mode <auto|manual> | accept <who> | kick <who> | rename <who> <name…>]`
Host-side user management: [details](04-lan-host.md#managing-users-pil-um).

## Shell completions

Generate a completion script for the shell you use, then follow that shell's instructions for enabling it:

```bash
pil completions bash
pil completions zsh
pil completions fish
```

The Arch package installs bash, zsh, and fish completions automatically.

## Exit status and messages
Commands print `Error: …` and exit with status 1 on failure. Common ones are explained in [Troubleshooting](11-troubleshooting.md).
