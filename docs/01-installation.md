# 1. Installation

## Requirements
- A recent **stable Rust** toolchain (install from <https://rustup.rs>; run `rustup update` if you already have it).
- Nothing else: no database, no Node.js, no web server. The web UI is built into the program.

## Build and install
From the project folder (the one with `Cargo.toml`):

```powershell
cargo install --path . --force      # installs `pil` into ~/.cargo/bin (on Windows: %USERPROFILE%\.cargo\bin)
pil --version                       # pil 0.3.0
```
Open a **new** terminal after the first install so your `PATH` is refreshed. For a faster binary use `cargo build --release`
(the program is then `target/release/pil` or `pil.exe`).

Do **not** use `cargo run -- init` to try things: that would run inside the source folder.

## Updating
Run the same `cargo install --path . --force` on **every machine** that uses pil (hosts, hubs and clients must match).
Repositories made by 0.1/0.2 are upgraded automatically the first time they are opened ([details](08-concepts-and-formats.md#upgrading-from-01--02)).

## Firewall and network
| Port | Protocol | Used by |
|---|---|---|
| 7878 | TCP | `pil host` and the pil side of `pil hub` (login, push, pull, clone) — change with `--port` |
| 8080 | TCP | pilhub's web UI — change with `--web-port` |
| 7879 | UDP | auto-discovery (`pil join`, `pil login`) |

- **Windows** asks for permission the first time `pil host` or `pil hub` listens. Tick **Private networks**, otherwise other computers can't connect.
- Auto-discovery uses UDP broadcast. Guest Wi-Fi, some office networks and VLANs block it: use `pil join <code> --ip <address>` or `pil login --hub <address>`.
- Only one of `pil host` / `pil hub` can use the discovery port (7879) per computer; the second one prints a note and keeps working without discovery.

## First run checklist
1. `pil --help` lists the commands.
2. In an empty test folder: `pil init`, create a file, `pil status`, `pil commit -m "hello"`, `pil log`.
3. Try [pilhub](03-pilhub.md) or the [LAN host](04-lan-host.md).

## Where pil keeps things
| What | Where |
|---|---|
| A repository's data | the `.pil/` folder inside it |
| Your pilhub logins (tokens, not passwords) | Windows `%APPDATA%\pil\credentials.json` · Linux/macOS `~/.config/pil/credentials.json` |
| A hub's accounts and repositories | the folder given to `pil hub --dir` (default `./pilhub-data`) |
