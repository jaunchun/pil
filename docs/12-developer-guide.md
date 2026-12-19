# 12. Developer guide

## Build, run, test
```bash
cargo build                    # debug build → target/debug/pil
cargo run -- <args>            # e.g. cargo run -- hub --local-only     (run it from a scratch folder to use the repo commands)
cargo test                     # 12 unit tests
cargo fmt && cargo clippy --all-targets    # please run both before sending changes (rustfmt.toml is included)
bash scripts/smoke-test.sh     # 32 end-to-end checks: hub, accounts, CLI, web API, merges, permissions
```
Dependencies (all in `Cargo.toml`): `tokio` (async runtime, TCP/UDP), `clap` (CLI), `serde`/`serde_json`, `sha2`+`hex`, `walkdir`, `anyhow`, `rand`,
`argon2` (password hashing), `base64` (web uploads), `similar` (diffs), `anstream` (colors, also on old Windows consoles), `rpassword` (hidden password prompt).
`[profile.dev.package."*"] opt-level = 3` keeps Argon2 fast even in debug builds.

*Older toolchains:* the newest versions of a few crates need a very recent Rust. If `cargo build` complains that a package "requires the Cargo feature `edition2024`",
either `rustup update`, or pin: `cargo update -p base64ct --precise 1.6.0` and `rpassword = "=7.3.1"`.

## Code map
```text
src/
  main.rs         CLI definition (clap derive) and dispatch only
  commands.rs     one function per command; glue between repo, net and the printers
  repo.rs         THE storage engine: Config, Commit, Repo (objects, commits, branches, snapshot, checkout)
  ignore.rs       .pilignore parser + glob matcher
  diff.rs         compare two snapshots; unified line diffs (via `similar`)
  merge.rs        pure per-file three-way merge + the plan (up-to-date / fast-forward / merge)
  graph.rs        commit-graph layout (lanes) + terminal renderer
  heatmap.rs      commits-per-day counting, levels, streaks + terminal renderer
  protocol.rs     frame format, Msg enum, code/token helpers
  sync.rs         server side of push/pull, shared by LAN host and hub
  net.rs          LAN host, UDP discovery, the client used by every command
  users.rs        LAN host user registry (pil um)
  creds.rs        saved pilhub logins (outside repositories)
  hub/
    mod.rs        starts web + pil port + discovery
    state.rs      accounts, tokens, sessions, repository metadata, permissions (hub.json)
    http.rs       minimal HTTP/1.1: parse one request, write one response
    api.rs        every route and handler
    tcp.rs        pil-protocol side: login, create repo, sync
    web/index.html  the entire web UI (plain JS, no build step; embedded with include_str!)
docs/  scripts/smoke-test.sh  rustfmt.toml  CHANGELOG.md
```
**Layering rule:** `repo.rs` knows nothing about the network or the web; `sync.rs`/`net.rs` know nothing about HTTP; `hub/api.rs` and `commands.rs` are thin users of the layers below.
That is what lets the same engine run a LAN host, a bare hub repository and your working folder.

## How a request flows
```text
pil push ──commands::push_repo──▶ repo.create_commit → net::Client::push ──TCP frames──▶ net::handle_connection (LAN host)  ┐
                                                                                         hub::tcp::handle (hub)             ├▶ sync::handle → repo.save_commit / write_object / set_branch_tip
browser ──HTTP──▶ hub::http::read_request → hub::api::route → handler ────────────────────────────────────────────────────┘ (web edits call repo.* directly under hub.write_lock)
```

## Design decisions worth knowing
- **Linear commits, "squash" merges.** A commit has one `parent`. A merge commit stores the merged-in tip in `merged` (informational + ancestry). Sync walks only `parent`, so push/pull stay a simple "send the chain after X". `Repo::ancestors`/`merge_base` do follow `merged`.
- **Commit IDs keep the old recipe** when there is no author/merged (see `Commit::compute_id`) so 0.1/0.2 repositories remain valid. If you add a field, extend the recipe *only when the field is set*.
- **Untrusted input everywhere on the network side.** Anything that becomes a path or file name goes through `is_hash`, `validate_rel_path`, `valid_branch_name`, `validate_username`/`validate_repo_name` first. Add the same checks to any new input.
- **One write lock per hub** (`Hub::write_lock`) is held by web commits and CLI pushes; per-repo locking would be a good upgrade.
- **Hand-written HTTP** keeps dependencies small and shows how HTTP works; it is deliberately limited (no keep-alive, no chunked uploads, 64 MB bodies). Swapping in `axum` later only touches `hub/http.rs` and the signature of `api::handle`.
- **The UI never builds HTML from strings** (`h()` inserts text nodes). Keep it that way.
- **Atomic writes** (temp file + rename) for every small state file.

## Extending
**A new CLI command**
1. Add a variant to `Command` in `main.rs` (doc comments become `--help` text) and a match arm.
2. Write `pub fn`/`pub async fn` in `commands.rs`. Open the repo with `Repo::open()`; use `connect(&repo, &cfg)` for network access.
3. Document it in `docs/02-cli-reference.md` and the README table.

**A new wire message** — add a variant to `Msg` (`protocol.rs`), handle it in `sync::handle` (or the hub's `tcp::handle`), add a client method in `net.rs`. Give new fields `#[serde(default)]` so older peers still parse.

**A new API route** — add an arm in `api::route`, load the repo with `ctx(hub, &user, owner, name, Access::Read|Write|Owner)?` (this enforces permissions and the "private = 404" rule), validate input, write under `hub.write_lock`, document it in `docs/09-http-api.md`.

**A new web page** — add a `view…` function in `index.html` returning a DOM node, route it in `render()`, link it from somewhere.

## Testing approach
- **Unit tests** sit next to the code they test (`#[cfg(test)]`): pure functions first — ignore patterns, merge, graph layout, heatmap levels/streaks, commit-ID compatibility, config migration, merge ancestry.
- **`scripts/smoke-test.sh`** is the end-to-end net. When you fix a bug, add a line there.
- **The web UI** has no build step or framework, so it was exercised by loading `index.html` in a simulated browser (Node + `jsdom`) against a running hub: log in, visit every page, edit/create/upload a file, create a repository, and assert that no error card appears. That is easy to recreate if you change the page.

## Rust concepts, and where to see them
| Concept | Look at |
|---|---|
| Ownership and borrowing, `&str` vs `String` | `repo.rs` (`Repo::resolve_id`, `Snapshot` helpers) |
| Enums with data, `match` | `protocol::Msg`, `sync::handle`, `merge::Plan` |
| Error handling with `?` and `anyhow::Context` | every `Result<T>`; `commands.rs` shows `bail!`/`ok_or_else` |
| Traits and `From` for error conversion | `impl From<anyhow::Error> for ApiError` in `api.rs` |
| `serde` derive, `#[serde(default)]`, tagged enums | `Config`, `Commit`, `Msg` |
| Closures passed to functions | `users::Registry::update`, `Hub::update_repo` |
| Iterators | `heatmap::count_by_day`, `graph::layout`, `diff::compare` |
| `async`/`await`, `tokio::spawn`, `Arc`, `Mutex` | `net::host`, `hub::run`, `sync::push` (the lock) |
| Blocking work inside async | `Hub::register` (`spawn_blocking` for Argon2) |
| Unit tests | `ignore.rs`, `merge.rs`, `repo.rs` |

## Ideas for what to build next
- **Line-level merge** with conflict markers (`similar` already gives you a diff to build on).
- **HTTPS / TLS** (`rustls`) for the web port and an encrypted pil port.
- **Real merge commits** with two parents, then a "pull request" page.
- **Admin screen**: list users, reset passwords, close sign-up without restarting.
- **Per-repository locks**, repository **rename/transfer**, **tags/releases**, **issues**.
- **Search** across files and commits; **blame** (who last changed each line).
- `pil gc` to delete objects no commit uses; **partial clones** for huge repositories.
- Contribution heatmap **in your local time zone**, or per-repository filters on the profile page.
