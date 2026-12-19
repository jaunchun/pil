# Changelog

Each entry says **what** changed and **how** it was built (which module, which technique), so you can follow the code.

## 0.3.0 — pilhub, branches, graph, heatmap

### pilhub (new): `pil hub`
- **Web UI + accounts + many repositories.** A single-page app (`src/hub/web/index.html`, plain JavaScript, no build step,
  embedded in the binary with `include_str!`) talks to a JSON API (`src/hub/api.rs`).
  Pages are built with a `h()` helper that only ever inserts *text* (never HTML), so uploaded content can't inject markup.
- **HTTP server written from scratch on Tokio** (`src/hub/http.rs`): parses one request, answers, closes. Size and time limits everywhere.
  Chosen over a web framework to keep dependencies small and the code readable for learning.
- **Accounts** (`src/hub/state.rs`): passwords hashed with **Argon2id** (`argon2` crate, run in `spawn_blocking` because it is slow on purpose);
  web sessions are random 256-bit cookies kept in memory (`HttpOnly`, `SameSite=Strict`); login tokens for the CLI are random and stored only as SHA-256 hashes.
  The first account becomes the admin.
- **Permissions**: Read / Write / Owner, per repository (public or private, collaborators). Private repositories answer 404 to outsiders.
- **Edit and upload in the browser**: the page sends a JSON "commit" (`put` / `delete` with base64 contents). The server writes objects into the
  repository's object store and builds a commit authored by the logged-in account (`commit_post` in `api.rs`). A `base` field detects edits made on a stale page (HTTP 409).
- **Hub repositories are *bare* pil repositories** (just `.pil/`): the same storage engine, no working folder.
- **CLI integration**: `pil login`, `logout`, `whoami`, `clone`, `link` (`src/commands.rs`, `src/creds.rs`). Login tokens live per user
  (`%APPDATA%\pil\credentials.json`, mode 0600 on Unix), not inside repositories. The hub's TCP side (`src/hub/tcp.rs`) reuses the LAN host's sync code (`src/sync.rs`).
- **Auto-discovery**: hubs answer the same UDP broadcast hosts do, with `pilhub! <port> <web-port>`; `pil login` finds them.

### Branches
- Branch tips are stored in `config.json` (`branches`, plus `remote_tips` for what the remote has). Old single-branch configs migrate on load (`Config::migrate` in `repo.rs`).
- `pil branch`, `pil switch [-c]`, `pil merge`. `switch` fetches a branch that only exists on the remote.
- The sync protocol gained a `branch` field in `Push` / `Pull` and `ListBranches` (`protocol.rs`, `sync.rs`).
  Pushes stay fast-forward-only per branch; a new branch starts at the fork point, so shared history isn't re-sent.
- **Merge** (`src/merge.rs`): a pure three-way merge over file maps (only-one-side-changed wins, both changed = conflict, `--prefer ours|theirs`).
  The result is a single ordinary commit whose `merged` field remembers the merged-in tip, which keeps history linear and sync simple.
  Ancestry (`Repo::ancestors`, `merge_base`) follows those merge links so a branch is recognised as "already merged" and merges after a merge use the right base.

### Diffs, ignore, authors
- **`pil diff`** and the browser's commit page use the `similar` crate for unified diffs (`src/diff.rs`); binary and huge files are detected and skipped.
- **`.pilignore`** (`src/ignore.rs`): a small gitignore-style matcher with its own glob engine (`*`, `**`, `?`, `/`, `!`), applied while walking the folder.
- **Authors**: commits now carry `author` (and `merged`). Commit IDs for commits *without* them keep the old hashing recipe, so existing repositories stay valid.
  `pil log` shows authors; LAN pushes use `pil name`, hub pushes use your account name.

### Commit graph and heatmap
- **One layout algorithm, two renderers** (`src/graph.rs`): children-before-parents ordering (a heap over timestamps), then lane assignment.
  `pil graph` draws ASCII in git's style; the web Graph tab draws SVG from the same rows (the server sends the layout).
- **Contribution heatmap** (`src/heatmap.rs` and the `heatmap()` function in the web page): counts commits per UTC day per author, five color levels relative to the busiest day,
  53 weeks × 7 days like GitHub. The terminal version uses truecolor squares through the `anstream` crate (also works on older Windows consoles), with `--plain` for ASCII.
  Shown on every web profile (all repositories you may see) and on each repository's Activity tab; streaks are shown in the terminal.

### Other
- **`pil pull` merges your work instead of refusing** (`pull_repo` in `commands.rs`): when you have uncommitted edits or unpushed commits and the remote moved, it runs the same
  per-file three-way merge (base = the commit you last synced from) and records one commit *on top of the remote's tip*, so the next push is a fast-forward. Conflicts abort before anything is written;
  `--prefer ours|theirs` picks a side; `--force` really discards local work, even when nothing new arrived. This removed a dead end where a rejected push left you with a commit `pull` refused to touch.
- New `pil commit` (commit without pushing).
- Hub and LAN host share one server-side sync implementation (`src/sync.rs`).
- 12 unit tests (ignore rules, diffs, merge, graph layout, heatmap levels/streaks, commit-ID compatibility, config migration, merge ancestry).
- Documentation (this folder).

## 0.2.0 — LAN host polish
- `pil join <code>` with **UDP auto-discovery** (hosts answer a broadcast; no IP needed) and `--ip` fallback.
- **`pil um`**: manual/auto approval of newcomers, rename, block; users have stable random IDs; names saved in the repo (`pil name`).
- Safer defaults after real-world feedback: pil only uses the `.pil` in the current folder; unreadable files are skipped with a warning.

## 0.1.0 — first version
- `init`, `host`, `join`, `status`, `push`, `pull`, `log`, `rollback`.
- Content-addressed object store (SHA-256), JSON commits, challenge–response code check, length-prefixed JSON+binary frames over Tokio TCP.
