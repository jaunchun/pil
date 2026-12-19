# 9. HTTP API reference

The web UI is a client of this JSON API; you can script it too (for example with `curl`). All paths are on the hub's web port.

**Conventions.** Request and response bodies are JSON. Errors: `{"error": "message"}` with a status code — 400 bad input, 401 log in first, 403 not allowed,
404 not found *(also used for private repositories you can't see)*, 409 conflict, 413 too big, 500 internal. State-changing requests (anything but `GET`) must
come from the same site: a browser `Origin` header that doesn't match the hub's address is refused (403). Authentication is the `pilhub_session` cookie set by login/register.
`:o` = owner, `:n` = repository name.

## Accounts
| Request | Body → Response |
|---|---|
| `GET /api/me` | → `{user, is_admin, can_register, first_user, tcp_port}` (`user` is null when logged out) |
| `POST /api/register` | `{username, password}` → `{user}` and a session cookie. Usernames: 1–32 of `a-z 0-9 _ -` (lowercased); passwords 8–200 chars |
| `POST /api/login` | `{username, password}` → `{user}` + cookie (wrong credentials: 401 after a 1 s delay) |
| `POST /api/logout` | → `{ok}` |
| `POST /api/password` | `{old, new}` → `{ok}`; also signs out all CLI logins |
| `GET /api/users/:name` | → `{username, created, is_admin, repos[], contributions}` (contributions across repos the viewer may see) |

## Repositories
| Request | Body → Response |
|---|---|
| `GET /api/repos` | → `{repos:[{owner,name,description,public,branches,updated,created}]}` visible to you |
| `POST /api/repos` | `{name, description?, public?}` → the new repo summary. Names: 1–64 of `A-Za-z0-9._-`, not starting with `.` |
| `GET /api/repos/:o/:n` | → summary + `{default_branch, tips:{branch:id}, collaborators, access: read\|write\|owner, can_write, tcp_port}` |
| `PATCH /api/repos/:o/:n` *(owner)* | `{description?, public?, default_branch?}` → summary |
| `DELETE /api/repos/:o/:n?confirm=<name>` *(owner)* | → `{ok}` |
| `POST /api/repos/:o/:n/collaborators` *(owner)* | `{username}` → `{ok}` |
| `DELETE /api/repos/:o/:n/collaborators/:user` *(owner)* | → `{ok}` |

## Reading
| Request | Response |
|---|---|
| `GET …/tree?branch=&path=` | `{branch, path, entries:[{name, type: dir\|file, size?}], has_commits}` (`branch` defaults to the default branch) |
| `GET …/file?branch=&path=[&download=1]` | the file's bytes. Images are served as images; other text as `text/plain`, binary as a download. Sent with a restrictive `Content-Security-Policy` so uploaded files can never run as web pages |
| `GET …/commits?branch=&skip=&limit=` | `{branch, total, commits:[commit]}` newest first (limit ≤ 200) |
| `GET …/commit/:id` | `{commit, changes:[{path, kind: added\|modified\|deleted, diff, binary, too_large}], truncated, total_changes}` (`:id` may be a prefix; first 100 files) |
| `GET …/graph` | `{commits:[commit], rows:[{i, col, lanes[], parent}], tips, default_branch}` — `rows[k].i` indexes `commits`; lane states: 0 empty, 1 line passes, 2 line joins here |
| `GET …/contributions[?author=]` | `{days:{"YYYY-MM-DD": n}, total, today}` for the last 371 days |

`commit` = `{id, parent, merged, author, timestamp, date, message, files}`.

## Writing *(needs write access)*
| Request | Body → Response |
|---|---|
| `POST …/commit` | `{branch, message, changes:[{path, op, content_b64?}], base?, create_from?}` → `{commit}`. `op` = `put` (with base64 contents), `delete`, `delete_dir`. `base` = the branch tip you started from (409 if it moved); `create_from` = existing branch to fork when `branch` is new. The first commit in an empty repository sets the default branch. |
| `POST …/branches` | `{name, from?}` → `{ok}` |
| `DELETE …/branches/:name` | → `{ok}` (not the default branch) |
| `POST …/merge` | `{from, into, prefer?: "ours"\|"theirs"}` → `{status: "up-to-date"\|"fast-forward"\|"merged", commit?}`; 409 lists conflicting files |

## Example
```bash
curl -c jar -H 'Content-Type: application/json' -d '{"username":"alice","password":"…"}' http://localhost:8080/api/login
curl -b jar http://localhost:8080/api/repos/alice/notes/commits?limit=5
curl -b jar -H 'Content-Type: application/json' -X POST http://localhost:8080/api/repos/alice/notes/commit \
     -d "{\"branch\":\"main\",\"message\":\"add note\",\"changes\":[{\"path\":\"a.txt\",\"op\":\"put\",\"content_b64\":\"$(printf hello | base64)\"}]}"
```
