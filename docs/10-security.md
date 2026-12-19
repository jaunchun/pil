# 10. Security notes

pil and pilhub are built for **a home or office network you trust**. This page says exactly what is protected, what isn't, and how to use them more safely.

## What is *not* protected — read this first
- **No encryption.** The web UI is plain HTTP and the pil protocol is plain TCP. Anyone who can watch the network traffic can read file contents, **and can see passwords when someone logs in**, and can steal a web session or a CLI token.
- **No rate limiting beyond a 1-second delay** on wrong passwords (and 10 total failures for a LAN host's code).
- **Authors are self-reported.** A client can put any name in the author field of a commit it pushes; the hub does not rewrite or reject it. The contribution heatmap and `pil log` therefore show what committers *claim*. Commits made in the web UI are always authored by the logged-in account.
- **Block is not security** on a LAN host ([why](04-lan-host.md#managing-users-pil-um)).
- The session cookie has no `Secure` flag (it can't, over HTTP).
- There is no password-reset flow, no two-factor login, no audit log screen.

## How to use it more safely
- Keep the hub on a private network. Use `pil hub --local-only` if only you need it.
- For use across the internet, don't open the ports. Use a **VPN** (WireGuard, Tailscale) or an **SSH tunnel**, e.g. `ssh -L 8080:localhost:8080 -L 7878:localhost:7878 you@hubcomputer` and then use `localhost` addresses.
- For the **web UI only**, you can also put an HTTPS reverse proxy (Caddy, nginx) in front of `--web-port`. The command line (port 7878) would still need a VPN/tunnel.
- Use a **unique password** that you don't use anywhere else, especially while traffic is unencrypted.
- Back up `pilhub-data/`; keep it on a disk only you can read (it contains password *hashes*, token *hashes* and all repository contents).

## What *is* protected
| Area | Measures |
|---|---|
| Passwords | stored only as **Argon2id** hashes (per-password random salt, memory-hard); verification runs off the async threads; unknown usernames take as long as known ones |
| CLI logins | random 256-bit tokens, stored on the hub **only as SHA-256 hashes**; the client file `credentials.json` is `0600` on Unix; changing your password revokes all tokens |
| Web sessions | random 256-bit cookie, `HttpOnly`, `SameSite=Strict`, 7 days, kept in memory only |
| CSRF | state-changing requests with a foreign `Origin` are refused; `SameSite=Strict` on top |
| XSS | the page builds every element with text-only DOM calls (no `innerHTML` with data); a Content-Security-Policy is sent with the page; raw files are served with `X-Content-Type-Options: nosniff` and `Content-Security-Policy: sandbox`, and only well-known **image** types get an image content type — an uploaded `.html` or `.svg` is shown as text and can never run as a page |
| Private repositories | answer 404 for everyone without access, on both web and CLI |
| Network input | every path from a client is validated (no `..`, no absolute paths, nothing inside `.pil/`); hashes and IDs must be 64 hex characters before touching the disk; commit IDs are recomputed; objects are verified against their hash; branch names, usernames and repository names are whitelisted; request headers/bodies and frames are size- and time-limited |
| LAN host code | challenge–response (the code never crosses the wire), 1-second delay per failure, lock-out after 10 failures until restart |
| Crash safety | files are written to a temporary name and renamed, so a crash can't leave half-written data |

## Reporting problems
This is a learning/home project: no warranty. If you find a security bug, fix it and add a test (see the [developer guide](12-developer-guide.md)).
