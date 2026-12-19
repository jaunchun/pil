<p align="center">
  <img src=".github/assets/pil-banner-v2.jpg" alt="PIL: local-first version control over your LAN" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/rust-stable-orange?logo=rust&style=flat-square" alt="Rust">
  <img src="https://img.shields.io/badge/license-GPLv3-blue?style=flat-square" alt="License">
  <img src="https://img.shields.io/badge/network-LAN-5aa9e6?style=flat-square" alt="LAN">
  <img src="https://img.shields.io/badge/encryption-none-lightgrey?style=flat-square" alt="No encryption">
</p>

<p align="center">
  <b>Local-first version control over your LAN.</b><br>
  Host a folder, join with a 4-character code, then pull, push and roll back.
</p>

> ⚠️ Wire traffic is **not encrypted**. Use pil only on networks you trust.

## Contents
- [Features](#features)
- [Installation](#installation)
- [Quick start](#quick-start)
- [Command reference](#command-reference)
- [Managing who can join](#managing-who-can-join)
- [Security model](#security-model)
- [How it works](#how-it-works)
- [Project layout](#project-layout)
- [Contributing](#contributing)
- [License](#license)

## Features
- Zero setup: peers find the host on your LAN by code (UDP discovery).
- Simple history: commits, log and rollback. A rollback is recorded as a new commit, so nothing is lost.
- Deduplicated storage: files are stored by SHA-256, so identical content is kept once.
- Host-side access control: auto or manual approval, plus kick and rename.
- The PIN is never sent over the network (challenge–response auth).

## Installation

Requires a recent stable Rust (`rustup update`).

```bash
git clone https://github.com/jaunchun/pil
cd pil
cargo build --release
# binary: target/release/pil  (optionally: cargo install --path .)
```

## Quick start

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

## Command reference

| Command | Description |
|---|---|
| `pil init` | Create a repo in the current folder |
| `pil host` | Start hosting; prints the join code |
| `pil join <code> [--ip <addr>] [--name <name>]` | Connect to a host |
| `pil name <name>` | Set your display name |
| `pil pull [--force]` | Fetch host files (`--force` discards local work) |
| `pil status` | Show local changes |
| `pil push -m "<msg>"` | Commit and push (fast-forward only) |
| `pil log` | Show commit history |
| `pil rollback <id>` | Restore an older commit as a new commit |
| `pil um ...` | Manage users (host only, see below) |

## Managing who can join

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

Users choose a name with `pil name Alice` or `pil join <code> --name Alice`. It is saved in `.pil/config.json`, so the host sees it every time they connect. A name the host sets with `rename` takes priority.

## Security model

- **The code is the real lock.** Restart `pil host` to get a new one.
- Each repo generates a random ID on first connect, which the host uses to recognise it. IDs are self-reported, so blocking is access management, not security: a blocked user could create a new ID.
- The host locks out logins after 10 failed attempts (restart for a new PIN).
- Traffic is unencrypted.

## How it works

**Storage (`.pil/`)**
- `config.json`: settings, PIN hash (host) or remote (client), HEAD pointers
- `commits/`: one JSON file per commit (id, parent, timestamp, message, path → hash)
- `objects/`: file contents named by SHA-256

**Networking**
- Discovery: `pil join` broadcasts a UDP `pil?` on port 7879. Hosts reply with their port, and the code decides which host accepts the handshake. Hosts never reveal the code.
- Auth: challenge–response; the PIN never crosses the wire.
- Sync: pushes are fast-forward only. If the host has moved on, run `pil pull` first.

## Project layout

| File | Role |
|---|---|
| `main.rs` | clap CLI definition and dispatch |
| `commands.rs` | one function per command |
| `repo.rs` | `.pil` layout, hashing, object store, commits, snapshot, checkout |
| `protocol.rs` | frame format, messages, PIN helpers |
| `net.rs` | tokio host (server) and client |

## Contributing

Issues and PRs are welcome. Please run `cargo fmt` and `cargo clippy` before submitting.

## License

MIT, see [LICENSE](LICENSE).