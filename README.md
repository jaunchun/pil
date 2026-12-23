<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/pil-banner-dark.webp">
    <source media="(prefers-color-scheme: light)" srcset=".github/assets/pil-banner-light.webp">
    <img src=".github/assets/pil-banner-light.webp" alt="PIL: local-first version control over your LAN" width="100%">
  </picture>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-0.3.0-3fb950?style=flat-square" alt="Version 0.3.0">
  <img src="https://img.shields.io/badge/rust-stable-orange?logo=rust&style=flat-square" alt="Rust">
  <img src="https://img.shields.io/badge/license-GPLv3-blue?style=flat-square" alt="License">
  <img src="https://img.shields.io/badge/network-LAN-5aa9e6?style=flat-square" alt="LAN">
  <img src="https://img.shields.io/badge/web%20UI-pilhub-8957e5?style=flat-square" alt="pilhub web UI">
  <img src="https://img.shields.io/badge/encryption-none-lightgrey?style=flat-square" alt="No encryption">
</p>

<p align="center">
  <b>Local-first version control over your LAN, and your own GitHub on your own computer.</b><br>
  Share a folder with a 4-character code, or run <b>pilhub</b>: accounts, many repositories, a web UI with
  editing, a commit graph and a contribution heatmap.
</p>

> ⚠️ Wire traffic is **not encrypted** (plain HTTP / TCP). Use pil only on networks you trust, or behind a VPN. See [Security model](#security-model).

## Contents
- [Features](#features)
- [Installation](#installation)
- [Quick start](#quick-start)
- [pilhub: your own GitHub](#pilhub-your-own-github)
- [Command reference](#command-reference)
- [Branches and merging](#branches-and-merging)
- [Commit graph and contribution heatmap](#commit-graph-and-contribution-heatmap)
- [.pilignore](#pilignore)
- [Managing who can join a LAN host](#managing-who-can-join-a-lan-host)
- [Security model](#security-model)
- [How it works](#how-it-works)
- [Project layout](#project-layout)
- [Documentation](#documentation)
- [Testing](#testing)
- [Contributing](#contributing)
- [License](#license)

## Features
- **pilhub**: a self-hosted web hub with accounts, many repositories (public or private, collaborators), a file browser, in-browser editing, uploads, diffs, commit graph and heatmap.
- **Two ways to share**: a LAN host with a 4-character code (no accounts), or pilhub with accounts and `pil login`.
- **Zero setup**: `pil join` and `pil login` find the host or hub on your LAN by UDP discovery.
- **Branches**: `branch`, `switch`, `merge` (per file, conflicts never half-applied), with branches syncing to the remote.
- **Diffs**: `pil diff` in the terminal, colored diffs in the browser.
- **Commit graph**: `pil graph` in the terminal, an SVG graph in the browser.
- **Contribution heatmap**: GitHub-style, in `pil heatmap` and on every pilhub profile and repository.
- **`.pilignore`** and **author names** on every commit.
- **Safe pulls**: `pil pull` merges your own work with what arrived instead of overwriting it.
- Simple history: commits, log and rollback. A rollback is recorded as a new commit, so nothing is lost.
- Deduplicated storage: files are stored by SHA-256, so identical content is kept once.
- Host-side access control for LAN hosts: auto or manual approval, plus kick and rename.
- The code and passwords are never stored in the clear; the LAN code is never sent over the network (challenge-response auth).

## Installation

Requires a recent stable Rust (`rustup update`).

```bash
git clone https://github.com/jaunchun/pil
cd pil
# Omarchy: install for the current user without sudo; ~/.local/bin is on PATH
cargo install --path . --locked --force --root "$HOME/.local"
# installed: ~/.local/bin/pil
```

For a local build instead, run `cargo build --release` to create `target/release/pil`. On other systems, `cargo install --path . --locked --force`
installs to `~/.cargo/bin`; make sure that directory is on `PATH`.
Arch users can instead build and install the native package with `cd packaging/arch && makepkg -si`.
Windows, firewall and update notes: [docs/01-installation.md](docs/01-installation.md).

## Quick start

### A. pilhub (accounts, web UI)

**1. On the computer that will be the hub:**

```bash
pil hub                 # web UI on http://localhost:8080, prints the LAN address too
```

Open the page and **Sign up**. The first account becomes the admin. Create a repository, for example `notes`.

**2. On any computer on your network:**

```bash
pil login               # finds the hub by itself; asks for username and password
pil clone alice/notes   # or, in an existing folder: pil link alice/notes --create
cd notes
# ...edit files...
pil push -m "first notes"
```

The files, commit, graph and heatmap show up in the browser straight away. If broadcasts are blocked: `pil login --hub 192.168.1.10`.

### B. A LAN host (one shared folder, no accounts)

**1. On the host machine** (the "main folder"; nobody edits here directly):

```bash
cd main-folder
pil init
pil host            # prints a 4-character code, e.g. q4r0
```

**2. On any machine** (the host too, but in a *different* folder):

```bash
mkdir work && cd work
pil join q4r0       # finds the host by code; creates .pil if needed
pil pull            # get the host's files
```

If broadcasts are blocked, connect directly: `pil join q4r0 --ip 192.168.1.23`

**3. Work and share:**

```bash
# ...edit files...
pil status
pil push -m "what I changed"
pil log
pil rollback a1b2   # restore an older commit (as a NEW commit)
```

## pilhub: your own GitHub

`pil hub` runs a web server with accounts and any number of repositories. Everything is stored in one folder (`pilhub-data/`), no database.

```bash
pil hub [--dir pilhub-data] [--port 7878] [--web-port 8080] [--no-signup] [--local-only]
```

**Web interface**

| Page | What you can do |
|---|---|
| Home | your repositories, shared and public ones, create a repository |
| Profile | contribution heatmap across everything you may see, plus the person's repositories |
| Code | browse folders, view text and images, README preview, **edit**, **create**, **upload** and **delete** files, switch branch |
| Commits | history with a **diff** for every commit |
| Graph | all branches as an SVG commit graph |
| Branches | create, delete and **merge** branches |
| Activity | the repository's contribution heatmap |
| Settings | description, public or private, default branch, collaborators, delete (owner) |

Every browser edit is a real commit authored by your account. If someone changed the branch while your page was open, the save is refused instead of overwriting their work.

**Permissions**

| Role | Read | Push and edit | Settings and delete |
|---|---|---|---|
| Not logged in | public repos | no | no |
| Collaborator | yes | yes | no |
| Owner | yes | yes | yes |
| Admin (first account) | everything | everything | everything |

Private repositories answer "not found" to everyone without access. The same rules apply on the command line.

Full guide: [docs/03-pilhub.md](docs/03-pilhub.md) · JSON API: [docs/09-http-api.md](docs/09-http-api.md)

## Command reference

**Everyday**

| Command | Description |
|---|---|
| `pil init` | Create a repo in the current folder |
| `pil status` | Show the current branch and local changes |
| `pil commit -m "<msg>"` | Save a snapshot as a commit (no network) |
| `pil push [-m "<msg>"]` | Commit any changes, then push the current branch (fast-forward only) |
| `pil pull [--force] [--prefer ours\|theirs]` | Fetch the remote's changes and merge your own work in; `--force` discards local work |
| `pil log` | Show commit history with authors |
| `pil rollback <id> [--force]` | Restore an older commit as a new commit |
| `pil name <name>` | Set your display name (commit author for LAN use) |

**Branches, diffs and visuals**

| Command | Description |
|---|---|
| `pil branch [name] [-d] [-r]` | List, create, delete branches; `-r` lists the remote's |
| `pil switch [-c] <name> [--force]` | Move to a branch (`-c` creates it; remote-only branches are fetched) |
| `pil merge <branch> [--prefer ours\|theirs] [-m <msg>]` | Merge a branch into the current one |
| `pil diff [<a>] [<b>]` | Line diffs: folder vs HEAD, a commit vs its parent, or two commits/branches |
| `pil graph [-l N]` | ASCII commit graph of all branches |
| `pil heatmap [--me] [--author <name>] [--weeks N] [--plain]` | Contribution heatmap with streaks |

**pilhub**

| Command | Description |
|---|---|
| `pil hub [options]` | Run the hub (web UI and command-line access) |
| `pil login [--hub <addr>] [--user <name>]` | Log in from the command line (the hub is found automatically) |
| `pil logout [--hub <addr>]` · `pil whoami` | Forget saved logins · show who you are and what this folder is connected to |
| `pil clone <owner/name> [folder]` | Download a hub repository |
| `pil link <owner/name> [--create] [--private]` | Connect the current folder to a hub repository |

**LAN host**

| Command | Description |
|---|---|
| `pil host` | Start hosting; prints the join code |
| `pil join <code> [--ip <addr>] [--name <name>]` | Connect to a host |
| `pil um ...` | Manage users (host only, see below) |

Every command and flag with examples: [docs/02-cli-reference.md](docs/02-cli-reference.md).

## Branches and merging

```bash
pil switch -c login-page      # new branch, you're on it
# ...edit...
pil push -m "login form"      # creates the branch on the remote
pil switch main
pil merge login-page          # bring it into main
```

Merging works **per file** against the newest commit both branches share. Files changed on only one side are combined automatically. If both sides changed the same file, pil lists it and changes nothing; re-run with `--prefer ours` or `--prefer theirs`. The result is one ordinary commit that remembers what it merged, so merging the same branch twice is harmless. Details: [docs/05-branches-and-merging.md](docs/05-branches-and-merging.md).

## Commit graph and contribution heatmap

```text
$ pil graph
*   54fc1115 (HEAD -> main) Merge branch 'bobs-idea' into 'main' [merged df8e43e3]  — alice, 2026-12-19
*   91332ee2 alice on main  — alice, 2026-12-19
| * df8e43e3 (bobs-idea) bob tries  — bob, 2026-12-19
|/
*   4eaf8c6b first notes  — alice, 2026-12-18
```

```text
$ pil heatmap --me
127 contributions in the last year  by alice

     Jan     Feb     Mar     Apr     May ...
     ■ ■ ■ ■ ■ ■ ■ ■ ■ ■ ■ ■ ■ ■ ■ ...     (colored squares, like GitHub)
Mon  ...
Wed  ...
Fri  ...

     Less ■ ■ ■ ■ ■ More

Longest streak: 9 day(s)   Current streak: 2 day(s)   (days are UTC)
```

The same two visuals are in pilhub: **Graph** and **Activity** tabs per repository, and a heatmap on every profile. One contribution is one commit by that author, counted per UTC day. Use `--plain` for ASCII, `--weeks 26` for narrow windows. Details: [docs/07-graph-and-heatmap.md](docs/07-graph-and-heatmap.md).

## .pilignore

A `.pilignore` file in the top folder lists what pil should skip (gitignore-style: `*`, `**`, `?`, trailing `/` for folders, leading `/` to anchor, `!` to un-ignore).

```text
*.log
build/
node_modules/
!keep.log
```

Details: [docs/06-pilignore.md](docs/06-pilignore.md).

## Managing who can join a LAN host

Run these in the **host's** folder while `pil host` is running.

| Command | Effect |
|---|---|
| `pil um` | List everyone (name, status, ID, last seen) and review waiting users |
| `pil um mode manual` | Newcomers wait for approval (default is `auto`) |
| `pil um mode auto` | Anyone with the code gets in, including waiting users |
| `pil um accept <who>` | Let someone in / unblock them |
| `pil um kick <who>` | Block someone |
| `pil um rename <who> <name>` | Set a name (`-` removes it) |

`<who>` is a name, the start of a name, or the start of the ID shown by `pil um`.

Users choose a name with `pil name Alice` or `pil join <code> --name Alice`. It is saved in `.pil/config.json`, so the host sees it every time they connect. A name the host sets with `rename` takes priority. (pilhub has real accounts instead; see above.)

## Security model

- **Nothing is encrypted.** Anyone who can watch the network can read file contents and see passwords at login. Use a trusted network, a VPN (WireGuard, Tailscale) or an SSH tunnel; for the web UI only, an HTTPS reverse proxy also works.
- **LAN host:** the code is the real lock. Restart `pil host` to get a new one. The code never crosses the wire, and the host locks out logins after 10 failed attempts (restart for a new code). Each repo generates a random ID on first connect, which the host uses to recognise it. IDs are self-reported, so blocking is access management, not security: a blocked user could create a new ID.
- **pilhub accounts:** passwords are stored only as Argon2id hashes; command-line logins are random tokens stored only as SHA-256 hashes (changing your password revokes them); web sessions are `HttpOnly`, `SameSite=Strict` cookies; state-changing requests from other sites are refused; uploaded files are never served as web pages.
- Private repositories answer "not found" to outsiders. Every path, hash and name received from the network is validated before it touches the disk.
- **Authors are self-reported** for commits pushed from the command line (web edits always use the logged-in account), so the heatmap shows what committers claim.

Full list of protections and limitations: [docs/10-security.md](docs/10-security.md).

## How it works

**Storage (`.pil/`)**
- `config.json`: settings, current branch, branch tips, what the remote is known to have, PIN hash (host) or remote (client)
- `commits/`: one JSON file per commit (id, parent, timestamp, message, author, path → hash)
- `objects/`: file contents named by SHA-256
- pilhub stores each repository as the same layout without a working folder, plus `hub.json` for accounts

**Networking**
- Discovery: `pil join` and `pil login` broadcast a UDP `pil?` on port 7879. Hosts and hubs reply with their port; the code (or your login) decides who gets in.
- LAN auth: challenge-response; the code never crosses the wire. pilhub auth: login once with a password, then a token.
- Sync: per branch, fast-forward only. If the remote moved on, `pil pull` merges your work with the new commits (into one commit on top of the remote's), so the next push is a plain fast-forward.
- Messages are length-prefixed frames: a JSON header plus raw bytes for file contents.

**Compatibility:** repositories from 0.1 and 0.2 upgrade automatically. Keep every machine on the same version.

More: [docs/08-concepts-and-formats.md](docs/08-concepts-and-formats.md)

## Project layout

| File | Role |
|---|---|
| `main.rs` | clap CLI definition and dispatch |
| `commands.rs` | one function per command |
| `repo.rs` | `.pil` layout, hashing, object store, commits, branches, snapshot, checkout |
| `ignore.rs` | `.pilignore` matcher |
| `diff.rs` | file comparison and unified diffs |
| `merge.rs` | per-file three-way merge |
| `graph.rs` | commit graph layout and terminal renderer |
| `heatmap.rs` | contribution counting and terminal renderer |
| `protocol.rs` | frame format, messages, PIN helpers |
| `sync.rs` | server-side push/pull shared by hosts and the hub |
| `net.rs` | tokio LAN host, discovery and the client |
| `users.rs` | LAN host user registry (`pil um`) |
| `creds.rs` | saved pilhub logins |
| `hub/state.rs` | accounts, tokens, sessions, repository metadata |
| `hub/http.rs` | the small HTTP/1.1 layer |
| `hub/api.rs` | JSON API and web page routes |
| `hub/tcp.rs` | the hub's command-line port |
| `hub/web/index.html` | the whole web UI (plain JavaScript, no build step) |

## Documentation

| | |
|---|---|
| [Installation](docs/01-installation.md) | Windows, Linux, macOS, firewall, first run |
| [CLI reference](docs/02-cli-reference.md) | every command and flag |
| [pilhub guide](docs/03-pilhub.md) | running the hub, accounts, web UI tour, backups |
| [LAN host](docs/04-lan-host.md) | `pil host`, `pil join`, `pil um` |
| [Branches and merging](docs/05-branches-and-merging.md) | how merges work and what conflicts mean |
| [.pilignore](docs/06-pilignore.md) | pattern rules |
| [Graph and heatmap](docs/07-graph-and-heatmap.md) | how they are laid out and counted |
| [Concepts and formats](docs/08-concepts-and-formats.md) | storage, commit IDs, protocol, upgrading |
| [HTTP API](docs/09-http-api.md) | every endpoint |
| [Security notes](docs/10-security.md) | protections and limits |
| [Troubleshooting](docs/11-troubleshooting.md) | common errors and fixes |
| [Developer guide](docs/12-developer-guide.md) | code map, building, tests, extending |
| [CHANGELOG](CHANGELOG.md) | what changed and how it was built |

## Testing

```bash
cargo test                   # unit tests: ignore rules, diffs, merge, graph, heatmap, commit IDs, config upgrade
bash scripts/smoke-test.sh   # end to end on Linux/macOS/Git Bash: builds, starts a hub, logs in, pushes, merges, checks the web API
```

## Contributing

Issues and PRs are welcome. Please run `cargo fmt` and `cargo clippy` before submitting (`rustfmt.toml` is included).

## License

MIT, see [LICENSE](LICENSE).
