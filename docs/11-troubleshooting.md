# 11. Troubleshooting

## "no .pil folder here — run `pil init` in this folder first"
You're in a folder that isn't a pil repository. pil **never searches parent folders** (on purpose). `cd` into the project folder, or run `pil init` / `pil clone`.

## pil scanned my whole user folder / copied way too much
A stray `.pil` folder in a big folder (e.g. `C:\Users\you`) from an earlier test. Stop pil (Ctrl+C), delete that `.pil` folder
(it holds only pil's own data), and run pil only inside project folders. Newer versions don't look at parent folders, so this can't recur.

## Other computers can't connect to my host / hub
1. Is it running without `--local-only`? (The hub prints `on LAN: http://…`.)
2. **Windows Firewall**: allow pil on *Private networks* (the prompt appears the first time). You can also re-run it and accept, or add an inbound rule for ports 7878, 8080 (TCP) and 7879 (UDP).
3. Same network/subnet? Guest Wi-Fi and "client isolation" block computers from reaching each other.
4. Try the address directly in a browser: `http://<hub-ip>:8080`.

## "no pil host found" / "no pilhub found"
Discovery uses UDP broadcast on port 7879, which some networks block. Use the address instead:
`pil join q4r0 --ip 192.168.1.10` · `pil login --hub 192.168.1.10`. Also check that the host/hub is running and that it started its discovery
(it prints a note if the port was busy — only one host *or* hub per computer can answer discovery).

## "wrong code" / "the host said no" / waiting forever
- The LAN host picks a **new code each time it starts**. Ask for the current one.
- After 10 wrong attempts a host refuses everything until it's restarted.
- In manual mode the host must approve you: they run `pil um`. You wait up to 2 minutes.

## "your login has expired — run `pil login` again"
Your token was removed, typically because the password was changed. Log in again. `pil logout` then `pil login` also works.

## "repository not found (or you don't have access to it)"
The repository doesn't exist, is private and you're not a collaborator, or you mistyped `owner/name`. Ask the owner to add you under Settings → Collaborators.

## "rejected: 'main' has newer commits on the remote — run `pil pull` first"
Someone pushed before you. Run `pil pull`: it brings in their commits **and merges your own work into them** (one new commit on top of theirs), then `pil push` again.
If you and they changed the same file, the pull stops and lists it without touching your folder — re-run with `pil pull --prefer ours` (keep yours) or `--prefer theirs`.
`pil pull --force` is only for throwing your own work away.

## "you have uncommitted changes"
Shown by `switch`, `merge` and `rollback`. Commit them (`pil commit -m "…"`) or discard with `--force` where offered. Check what changed with `pil status` / `pil diff`.

## "merge cancelled" with a list of files
Both branches changed those files differently. Re-run `pil merge <branch> --prefer ours|theirs` to choose a side per merge, or edit the files on one branch first so they agree. See [merging](05-branches-and-merging.md).

## "warning: skipping …: access denied" or the like
pil skips files it can't read (system sockets, locked files, other programs' private folders) and continues. If it's *your* project, close the program that locks the file or add the path to `.pilignore`.

## The heatmap looks like random characters or all squares look the same
Use `pil heatmap --plain`, or a modern terminal (Windows Terminal, VS Code's terminal). `NO_COLOR=1` also switches colors off, and the squares are replaced by `. : + * #` automatically when output is not a terminal.
In a narrow window use `--weeks 26`.

## Port already in use
`pil hub --port 7979 --web-port 9090` / `pil host --port 7979`. Clients then use `--ip <address>:7979` / `--hub <address>:7979`. A second program on the same computer can't also answer discovery (UDP 7879); it will tell you and carry on.

## The web page says "Page not found" or shows an error card
The address after `#` is the page. Go to `http://<hub>:8080/` and navigate from there. If a repository was deleted, its old links give "repository not found".

## I forgot the admin password
There is no reset yet. Stop the hub, and either (a) register a new account with sign-up open and use that, or (b) remove the account's entry from `pilhub-data/hub.json` and sign up again with that name. (Repositories owned by the old name stay on disk under `repos/<name>/`.)

## Build problems
- `cargo` says a crate "requires a newer rustc": run `rustup update`.
- `pil: command not found` after `cargo install`: Cargo's default `~/.cargo/bin` may not be on `PATH`; use the Omarchy `--root "$HOME/.local"` command in the [installation guide](01-installation.md) or add `~/.cargo/bin` to `PATH`.
- Slow first build: the dependencies (Argon2 especially) compile once, later builds are fast.

## Still stuck?
Re-run the failing command and read the **whole** error line: pil's messages say what to do next. For hub problems the hub window prints a log line for each login, push and web edit.
