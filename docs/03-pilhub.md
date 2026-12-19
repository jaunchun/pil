# 3. pilhub

pilhub is a small server that gives you a GitHub-like experience on your own computer:
**accounts**, **many repositories**, a **web interface**, and the same `pil push` / `pull` / `clone` workflow on the command line.

## Running it

```powershell
pil hub                                   # web UI :8080, pil port :7878, data in ./pilhub-data
pil hub --dir D:\pilhub --web-port 9000   # choose where data lives and which web port to use
pil hub --no-signup                       # nobody new can register (see below)
pil hub --local-only                      # only this computer can reach it
```
On start it prints the addresses, for example `http://192.168.1.10:8080` for other computers on your network.
Leave it running; stop it with Ctrl+C. Everything is saved immediately, so a restart loses nothing except web login sessions (people just log in again).

### First account
Open the web UI and **Sign up**. The **first account becomes the admin**: it can see and manage every repository.
Later accounts are normal users. With `--no-signup`, registration is refused (except for that first account); there is no
admin screen yet for adding users, so leave sign-up open while people register, then restart with `--no-signup` if you want to close it.

## The web interface

| Page | What you can do |
|---|---|
| **Home** | your repositories, repositories shared with you, create a new one (public/private) |
| **Profile** (`#/u/<name>`) | the contribution heatmap for that person across all repositories *you* may see, plus their repositories |
| **Code** | browse folders, view files (text with line numbers, images, README shown under the folder), switch branch, **edit** a file, **create** a file, **upload** files, **delete** a file |
| **Commits** | history of a branch; click a commit to see its **diff** (added/removed lines, binary files noted) |
| **Graph** | all branches as a commit graph (SVG), branch names as labels, merge commits drawn hollow |
| **Branches** | list, create from another branch, delete, **merge** one branch into another |
| **Activity** | the repository's contribution heatmap |
| **Settings** (owner) | description, public/private, default branch, collaborators, delete the repository |
| **Account** | change your password |

Every web edit is a real commit authored by your account. Editing, uploading and deleting need a **commit message**; you can also type a
**new branch name** to put the change on a new branch instead of the current one. If someone else changed the branch while you had the page open,
the save is refused ("this branch changed since you opened the file") instead of overwriting their work.

Limits: 64 MB per web request, 32 MB per uploaded file, 500 changes per commit, diffs for the first 100 files of a commit.

## Permissions

| Role | Read | Push / web edits | Settings, collaborators, delete |
|---|---|---|---|
| Anyone (not logged in) | public repositories | – | – |
| Logged-in user | public repositories | – | – |
| Collaborator | the repository | yes | – |
| Owner | yes | yes | yes |
| Admin (first account) | everything | everything | everything |

A **private** repository does not exist as far as outsiders are concerned: it answers "not found", both on the web and on the command line.
The same rules apply to `pil push`/`pull`/`clone` as to the browser.

## Using the hub from the command line

```powershell
pil login                         # once per computer; finds the hub, asks username + password (typed hidden)
pil clone alice/notes             # download a repository into .\notes
cd notes
pil push -m "update"              # commits changes and uploads them; the web UI shows them immediately

# an existing folder you want to publish:
cd C:\projects\game
pil init                          # if it isn't a pil folder yet
pil link alice/game --create      # creates the repository on the hub (add --private for private)
pil push -m "first import"
```
- `pil login --hub 192.168.1.10` when discovery is blocked. `pil whoami` shows your logins. `pil logout` forgets them.
- Commits you push are attributed to your **account name**, so they count in your profile heatmap.
- A folder has **one remote**: `pil link` replaces a LAN-host connection (`pil join`) and vice versa.
- Branches work as described in [Branches & merging](05-branches-and-merging.md): pushing a new local branch creates it on the hub; `pil switch <name>` fetches a hub-only branch.

## What is stored

```text
pilhub-data/
  hub.json                       accounts (Argon2 password hashes), login tokens (hashed), repository list
  repos/
    alice/notes/.pil/            a bare repository: config.json, commits/, objects/
```
**Backup** = copy the folder while the hub is stopped (or at any time; each file is written atomically, but a copy taken mid-push might lack the newest commit).
**Moving** the hub = copy the folder and run `pil hub --dir <it>` elsewhere; users log in again on the command line (`pil login`) if the address changed.
Each repository is a normal pil repository, so you can also inspect it with the usual `.pil` file layout ([formats](08-concepts-and-formats.md)).

## Network and ports
- Web UI: TCP `--web-port` (8080) · command line: TCP `--port` (7878) · discovery: UDP 7879. See [Installation → firewall](01-installation.md#firewall-and-network).
- Traffic is **not encrypted**. See [Security notes](10-security.md) for safe ways to use it (private network, VPN, reverse proxy with HTTPS).

## Current limitations
- No password reset or user list screen (an admin can edit `hub.json` by hand while the hub is stopped).
- Merging is per file ([why](05-branches-and-merging.md)); there is no pull-request page.
- Rename/transfer of repositories is not available yet (create a new one and push).
- Commit authors from the command line are what the client reports; see [Security notes](10-security.md).
