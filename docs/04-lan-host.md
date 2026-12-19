# 4. LAN host: `pil host`, `pil join`, `pil um`

The simplest way to share one folder between a few computers, with no accounts. (For accounts, many repositories and a web UI use [pilhub](03-pilhub.md).)

## The idea
One computer is the **host**. Its folder is the "main folder". Nobody edits there directly: people work in their own folders and **push** changes to it.

```powershell
# Host
mkdir C:\main; cd C:\main
pil init
pil host                     # prints:  PIN : q4r0   and   join : pil join q4r0

# Anyone else (a new, empty folder is fine)
mkdir work; cd work
pil join q4r0                # finds the host automatically
pil pull                     # get the host's files
# ...edit...
pil push -m "my change"      # the host's folder is updated
```
You can also work on the **host computer itself** in a *different* folder: `pil join q4r0` finds the host on the same machine.

- The host picks a **new code every time it starts**; the others run `pil join <new code>` again.
- If the host folder already has files when `pil host` first starts, they become the first commit.
- Pushes only fast-forward; if someone else pushed first you'll be told to `pil pull`, which merges your work with theirs. Branches are supported: the host's folder always shows its current branch (`main`); pushes to other branches are stored but not checked out.
- `--ip <address>` instead of discovery: `pil join q4r0 --ip 192.168.1.10`. Use it when your network blocks broadcasts. The host prints this command on startup.
- A wrong code is rejected; after **10 wrong tries** in total the host refuses all logins until restarted.

## Names
`pil name Alice` (or `pil join q4r0 --name Alice`) saves your name in the repo (`.pil/config.json`). The host shows it in `pil um`, in its log, and your commits carry it as author.

## Managing users: `pil um`
Run in the **host's folder**, any time, even while `pil host` is running.

```powershell
pil um                       # list everyone (name, status, ID, last seen); asks yes/no/skip for anyone waiting
pil um mode manual           # newcomers wait until you approve them   (default is auto)
pil um mode auto             # everyone with the code gets in (also lets waiting users in)
pil um accept <who>          # let someone in / un-block them
pil um kick <who>            # block someone
pil um rename <who> <name>   # give someone a name (use - to remove it)
```
`<who>` is a name, the start of a name, or the start of the ID shown by `pil um`.

In **manual** mode a newcomer who has the right code sees *"Waiting for the host to approve you…"* (up to 2 minutes); the host console prints
`[pending] Bob (a1b2c3) wants to join`. Accepting makes their command finish; blocking while they wait gives them an error at once.

How people are recognised: each repo creates a random ID the first time it connects. IDs are self-reported, so **block is access management, not security** —
someone blocked could create a fresh ID. The real lock is the code: restart `pil host` to change it.

## Files
The host keeps its user list in `.pil/users.json` (mode, users, status). It is never sent to clients.
