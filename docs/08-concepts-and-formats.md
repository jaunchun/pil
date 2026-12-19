# 8. Concepts & file formats

## The model in one page
- A **repository** is a folder with a `.pil/` subfolder.
- A **commit** is a snapshot: *which files exist and what is in each*, plus parent, author, time, message.
- File contents live in the **object store**, named by the SHA-256 of their bytes, so identical content is stored once and can be verified.
- A **branch** is a name pointing at a commit. The **current branch** is the one your folder shows.
- A **remote** is a LAN host or a pilhub repository. pil remembers, per branch, which commit the remote is known to have (`remote_tips`) — that is how `push` knows what to send.
- **Syncing** only ever *adds* commits and objects, and only fast-forwards a branch. Nothing is deleted by pushing or pulling.

## Layout of `.pil/`
```text
.pil/
  config.json            settings and branch pointers (below)
  commits/<id>.json      one file per commit
  objects/<sha256>       file contents
  users.json             LAN host only: who connected and their status
```
A **bare** repository (the kind pilhub stores) is just this folder with no working files next to it.

### `config.json`
| Field | Meaning |
|---|---|
| `branch` | current branch (missing = `main`) |
| `branches` | `{ "main": "<commit id>", ... }` — local branch tips |
| `remote_tips` | `{ "main": "<commit id>", ... }` — what the remote is known to have |
| `remote` | LAN host: `{ addr, pin_hash }` (the code's hash, never the code) |
| `hub` | pilhub: `{ addr, repo: "owner/name" }` |
| `pin_hash` | on a LAN host: hash of the current code |
| `client_id` | random ID this repo uses with LAN hosts |
| `name` | your name (`pil name`), commit author for LAN use |

Only one of `remote` / `hub` is set. On a hub-side repository `branch` is the **default branch**.

### Commit file
```json
{
  "id": "4eaf8c6b51e2…",                 // SHA-256 of the fields below (see recipe)
  "parent": "b0baff74…" ,                // null for the first commit
  "timestamp": 1797632533,               // Unix seconds
  "message": "first notes",
  "files": { "README.md": "9f86d0…", "docs/one.txt": "ab12…" },   // path ('/'-separated) -> object hash
  "author": "alice",                     // optional
  "merged": "df8e43e3…"                  // optional: tip merged in by a merge commit
}
```
**ID recipe.** `id = SHA-256( JSON of [parent, timestamp, message, files] )` for commits with neither `author` nor `merged`
(the 0.1/0.2 format), and `SHA-256( JSON of [parent, timestamp, message, files, author, merged] )` otherwise. `files` is sorted by path. Anyone receiving a commit
recomputes the ID, so a commit cannot be altered or corrupted without being noticed. Paths and hashes are also validated: no `..`, no absolute paths, nothing under `.pil/`, hashes are 64 lowercase hex characters.

## Upgrading from 0.1 / 0.2
Open the repository with the new `pil` and it just works. The old single-branch fields `head` / `remote_head` in `config.json` are read as
`branches.main` / `remote_tips.main` and dropped the next time the file is saved. Old commits (no author) keep valid IDs. **All machines must run the same version**:
a 0.2 client can't use branches, and a 0.2 host doesn't understand them.

## How a push works
```text
client                                             server (LAN host or pilhub)
  Push { branch, commits[oldest…newest] }  ───────▶  checks: write access; branch name; fast-forward (first commit's parent == branch tip,
                                                     or branch is new and the parent exists); every commit's ID and paths; chain is unbroken
  ◀────────────────────────────  NeedObjects { hashes }   (only contents the server lacks)
  Object { hash } + bytes  (one frame each) ───────▶  hash of the bytes must match
  ◀──────────────────────────────  Accepted { head }       commits saved, branch moved (LAN host also updates its folder if it's the current branch)
```
A push is rejected as a whole or applied as a whole, under a lock, so two people pushing at once can't interleave.
**Pull** is the mirror image: `Pull { branch, have }` → the commits after `have` → `GetObject` for each missing content.

## The wire format
Every message is a *frame*: `[u32 header length][u32 payload length][header][payload]` (big-endian).
The header is JSON (`{"type":"Push", …}`), the payload raw bytes (used for file contents, so binaries aren't re-encoded).
Before a peer is authenticated frames are capped at a few KB; afterwards at 64 MB header / 1 GB payload.

Message types: LAN handshake `Challenge Auth AuthOk AuthFail Pending Denied` · hub handshake `HubLogin HubToken HubAuth HubOk HubCreateRepo HubCreated` ·
sync `Push NeedObjects Object Accepted Pull PullPlan GetObject ListBranches Branches` · `Error`.

**LAN host login:** the host sends a random `nonce`; the client answers `sha256(nonce ":" sha256(code))` plus its `client_id` and name. The code itself never travels.
**pilhub login:** `HubLogin { username, password }` once → a random token; later connections send `HubAuth { token, repo }`.

## Discovery
`pil join` / `pil login` send the UDP datagram `pil?` to the broadcast address (and to localhost) on port 7879.
A host answers `pil! <tcp-port>`, a hub `pilhub! <tcp-port> <web-port>`; the sender's address is the host's address. Nothing secret is exchanged.

## Other files
| File | Written by | Content |
|---|---|---|
| `pilhub-data/hub.json` | hub | accounts `{username, password_hash (Argon2id PHC string), is_admin, created}`, tokens `{sha256(token), username}`, repositories `{owner, name, description, public, collaborators, created}` |
| `.pil/users.json` | LAN host / `pil um` | `{ mode, users:[{id, name, alias, status, first_seen, last_seen}] }` |
| `credentials.json` | `pil login` | `{ "<hub address>": { username, token } }` |
| `.pilignore` | you | [ignore rules](06-pilignore.md) |

Writes to `config.json`, `hub.json`, `users.json` and objects are done by writing a temporary file and renaming it, so a crash never leaves half a file.
