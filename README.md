# pil — local-first version control over your LAN

Needs a recent stable Rust (`rustup update`). Build: `cargo build --release`

## Quick start

```text
# Machine A — the host. This is the "main folder"; nobody edits here directly.
cd main-folder
pil init
pil host                 # prints a 4-character code (like q4r0)

# Any machine (the host too, in a *different* folder)
mkdir work && cd work
pil join q4r0            # finds the host on your LAN by its code; creates .pil here if needed
                         # (blocked broadcasts? pil join q4r0 --ip 192.168.1.23)
pil pull                 # get the host's files
# ...edit files...
pil status
pil push -m "what I changed"
pil log
pil rollback a1b2        # restore an older commit (recorded as a NEW commit)
```

## Who can join: `pil um` (user manage)

Run these in the **host's** folder. They work while `pil host` is running.

```text
pil um                       # list everyone (name, status, ID, last seen) and review anyone waiting
pil um mode manual           # newcomers wait until you approve them  (default: auto)
pil um mode auto             # everyone with the code gets in (also lets waiting users in)
pil um accept <who>          # let someone in / un-block them
pil um kick <who>            # block someone
pil um rename <who> <name>   # give someone a name (use - to remove it)
```

`<who>` is a name, the start of a name, or the start of the ID shown by `pil um`.

Users set their own name with `pil name Alice` (or `pil join <code> --name Alice`).
It is saved in `.pil/config.json`, so the host sees it every time they connect.
A name you give with `rename` wins over the one they chose.

Each repo makes a random ID the first time it connects; that is how the host
recognises you. IDs are self-reported, so "block" is access management, not
security: a blocked person could make a new ID. The code is the real lock —
restart `pil host` for a new one.

## How it works

- `.pil/config.json`   settings, PIN hash (host) / remote (client), HEAD pointers
- `.pil/commits/`      one JSON file per commit: id, parent, timestamp, message, path -> hash
- `.pil/objects/`      file contents named by SHA-256 (identical content stored once)
- Discovery: `pil join` broadcasts a UDP "pil?" (port 7879); hosts answer with their port, then the
  code decides which host accepts the handshake. Hosts never reveal the code.
- Auth: challenge–response. The PIN never goes over the wire; the host locks out
  logins after 10 failed attempts (restart it for a new PIN).
- Pushes are fast-forward only: if the host moved on, `pil pull` first.
  `pil pull --force` throws away local work and syncs to the host.
- The wire traffic is NOT encrypted — use on networks you trust.

## Source map

- `main.rs`      clap CLI definition + dispatch
- `commands.rs`  one function per command
- `repo.rs`      .pil layout, hashing, object store, commits, snapshot, checkout
- `protocol.rs`  frame format, messages, PIN helpers
- `net.rs`       tokio host (server) and client
