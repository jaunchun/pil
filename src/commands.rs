//! One function per CLI command. These glue the storage engine (`repo`),
//! the network layer (`net`) and the renderers together and print results.

use crate::creds::{self, Cred};
use crate::diff::{self, Kind, Rendered};
use crate::graph;
use crate::heatmap;
use crate::merge::{self, Plan, Prefer};
use crate::net::{discover, discover_hubs, normalize_addr, Client};
use crate::protocol::{self, Identity};
use crate::repo::{format_utc, short, valid_branch_name, Config, HubRemote, Remote, Repo, Snapshot, PIL_DIR};
use crate::users::{AccessMode, Registry, Status};
use crate::UmAction;
use anstream::{print, println};
use anyhow::{anyhow, bail, Result};
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

// ───────────────────────────── small helpers ─────────────────────────────

/// Colored output only on a real terminal, and never when NO_COLOR is set.
fn use_color() -> bool {
    std::env::var_os("NO_COLOR").is_none() && io::stdout().is_terminal()
}

fn paint(code: &str, text: &str) -> String {
    if use_color() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

fn prompt(label: &str) -> Result<String> {
    print!("{label}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

fn read_password(label: &str) -> Result<String> {
    if io::stdin().is_terminal() {
        Ok(rpassword::prompt_password(label)?) // typed characters stay hidden
    } else {
        prompt(label) // piped input (scripts)
    }
}

/// Our stable identity for LAN hosts: a random ID (made once, kept in .pil/config.json) plus our name.
fn identity(repo: &Repo) -> Result<Identity> {
    let mut cfg = repo.load_config()?;
    if cfg.client_id.is_none() {
        cfg.client_id = Some(protocol::random_nonce()); // 16 random bytes as hex
        repo.save_config(&cfg)?;
    }
    Ok(Identity { id: cfg.client_id.expect("just set"), name: cfg.name })
}

/// Who commits are attributed to: your pilhub account when linked to a hub, otherwise `pil name`.
fn author_of(cfg: &Config) -> Option<String> {
    if let Some(h) = &cfg.hub {
        if let Ok(Some(c)) = creds::load(&h.addr) {
            return Some(c.username);
        }
    }
    cfg.name.clone()
}

fn remote_label(cfg: &Config) -> String {
    match (&cfg.hub, &cfg.remote) {
        (Some(h), _) => format!("{} on {}", h.repo, h.addr),
        (_, Some(r)) => r.addr.clone(),
        _ => "(nowhere)".into(),
    }
}

/// Open a connection to whatever this folder is connected to (LAN host or pilhub).
async fn connect(repo: &Repo, cfg: &Config) -> Result<Client> {
    if let Some(h) = &cfg.hub {
        let cred = creds::load(&h.addr)?.ok_or_else(|| anyhow!("you're not logged in to {} — run `pil login`", h.addr))?;
        return Client::connect_hub(&h.addr, &cred.token, &h.repo).await;
    }
    if let Some(r) = &cfg.remote {
        let me = identity(repo)?;
        return Client::connect(&r.addr, &r.pin_hash, &me).await;
    }
    bail!("this folder isn't connected to anything — use `pil join <code>`, `pil clone <owner/repo>` or `pil link <owner/repo>`")
}

fn require_clean(repo: &Repo, what: &str) -> Result<()> {
    if !repo.changes()?.is_empty() {
        bail!("you have uncommitted changes — `pil push` them first, or use --force to discard them ({what})");
    }
    Ok(())
}

/// The one hub we should talk to: the address given, or the only saved login.
fn pick_hub(explicit: Option<String>) -> Result<String> {
    if let Some(h) = explicit {
        return Ok(normalize_addr(&h));
    }
    let all = creds::all()?;
    match all.len() {
        0 => bail!("you're not logged in anywhere — run `pil login` first"),
        1 => Ok(all.keys().next().expect("one entry").clone()),
        _ => bail!(
            "you're logged in to several hubs ({}); choose one with --hub <address>",
            all.keys().cloned().collect::<Vec<_>>().join(", ")
        ),
    }
}

// ───────────────────────────── basic commands ─────────────────────────────

pub fn init() -> Result<()> {
    let cwd = std::env::current_dir()?;
    Repo::init(&cwd)?;
    println!("Initialized empty pil repository in {}", cwd.join(PIL_DIR).display());
    Ok(())
}

pub fn status() -> Result<()> {
    let repo = Repo::open()?;
    let cfg = repo.load_config()?;
    println!("On branch {}  (remote: {})", paint("1;36", &cfg.current_branch()), remote_label(&cfg));
    let ch = repo.changes()?;
    if ch.is_empty() {
        println!("Nothing changed since the last commit.");
        return Ok(());
    }
    for p in &ch.added {
        println!("  {} {p}", paint("32", "new:     "));
    }
    for p in &ch.modified {
        println!("  {} {p}", paint("33", "modified:"));
    }
    for p in &ch.deleted {
        println!("  {} {p}", paint("31", "deleted: "));
    }
    Ok(())
}

pub fn name(parts: Vec<String>) -> Result<()> {
    let repo = Repo::open()?;
    let mut cfg = repo.load_config()?;
    if parts.is_empty() {
        match &cfg.name {
            Some(n) => println!("Your name is {n}."),
            None => println!("You have no name yet. Set one with: pil name <NAME>"),
        }
        return Ok(());
    }
    let name = protocol::clean_name(&parts.join(" "))?;
    cfg.name = Some(name.clone());
    repo.save_config(&cfg)?;
    println!("Your name is now {name}. It's saved in this repo and used as the author of your commits.");
    if cfg.hub.is_some() {
        println!("(Linked to a pilhub: commits are attributed to your hub account instead.)");
    }
    Ok(())
}

// ───────────────────────────── LAN host: join ─────────────────────────────

pub async fn join(code: Option<String>, ip: Option<String>, name: Option<String>) -> Result<()> {
    // Only look in *this* folder: reusing a .pil from a parent folder would
    // make pil scan far more than you meant to.
    let cwd = std::env::current_dir()?;
    let repo = Repo::open_exact(&cwd).or_else(|_| Repo::init(&cwd))?;

    if let Some(n) = name {
        let mut cfg = repo.load_config()?;
        cfg.name = Some(protocol::clean_name(&n)?);
        repo.save_config(&cfg)?;
    }
    let me = identity(&repo)?;

    let code = match code {
        Some(c) => c,
        None => prompt("Code: ")?,
    };
    let pin_hash = protocol::pin_hash(&protocol::normalize_pin(&code)?);

    // Either the address was given, or we shout on the LAN and see who answers.
    let candidates = match ip {
        Some(ip) => vec![normalize_addr(&ip)],
        None => {
            println!("Looking for hosts on your network...");
            let found = discover().await?;
            if found.is_empty() {
                bail!("no pil host found — is `pil host` running? If your network blocks broadcasts, use: pil join <CODE> --ip <HOST-IP>");
            }
            found
        }
    };

    // The code decides which host is ours: only the right one accepts the handshake.
    let mut last_err = None;
    for addr in &candidates {
        match Client::connect(addr, &pin_hash, &me).await {
            Ok(_) => {
                let mut cfg = repo.load_config()?;
                cfg.remote = Some(Remote { addr: addr.clone(), pin_hash });
                cfg.hub = None; // one remote at a time
                cfg.remote_tips.clear();
                repo.save_config(&cfg)?;
                println!("Repository: {}", repo.root().display());
                println!("Joined {addr}. Run `pil pull` to fetch its files, or `pil push` to send yours.");
                match &me.name {
                    Some(n) => println!("The host knows you as {n}."),
                    None => println!("Tip: tell the host who you are with `pil name <YOUR NAME>`."),
                }
                return Ok(());
            }
            Err(e) => last_err = Some(e),
        }
    }
    let e = last_err.expect("candidates is never empty");
    Err(e.context(format!("none of the {} host(s) found accepted you", candidates.len())))
}

// ───────────────────────────── pil um (LAN host side) ─────────────────────────────

pub fn um(action: Option<UmAction>) -> Result<()> {
    let repo = Repo::open()?;
    match action {
        None => um_overview(&repo),
        Some(UmAction::Mode { mode }) => {
            let approved = Registry::update(&repo, |reg| {
                reg.mode = mode;
                let mut n = 0;
                if mode == AccessMode::Auto {
                    // Switching to auto lets everyone who is waiting in.
                    for u in reg.users.iter_mut().filter(|u| u.status == Status::Pending) {
                        u.status = Status::Approved;
                        n += 1;
                    }
                }
                Ok(n)
            })?;
            println!("Access mode: {}", mode.describe());
            if approved > 0 {
                println!("Approved {approved} user(s) who were waiting.");
            }
            println!("(Takes effect immediately, even while `pil host` is running.)");
            Ok(())
        }
        Some(UmAction::Accept { who }) => set_status(&repo, &who, Status::Approved),
        Some(UmAction::Kick { who }) => set_status(&repo, &who, Status::Blocked),
        Some(UmAction::Rename { who, name }) => {
            let text = name.join(" ");
            let shown = Registry::update(&repo, |reg| {
                let i = reg.find(&who)?;
                reg.users[i].alias = if text == "-" { None } else { Some(protocol::clean_name(&text)?) };
                Ok(reg.users[i].display().to_owned())
            })?;
            println!("That user is now shown as {shown}.");
            Ok(())
        }
    }
}

fn set_status(repo: &Repo, who: &str, status: Status) -> Result<()> {
    let (display, id) = Registry::update(repo, |reg| {
        let i = reg.find(who)?;
        reg.users[i].status = status;
        Ok((reg.users[i].display().to_owned(), reg.users[i].short_id().to_owned()))
    })?;
    match status {
        Status::Approved => println!("{display} ({id}) is allowed in."),
        Status::Blocked => println!("{display} ({id}) is blocked."),
        Status::Pending => {}
    }
    Ok(())
}

/// `pil um` with no arguments: show everyone, then walk through anyone waiting.
fn um_overview(repo: &Repo) -> Result<()> {
    let reg = Registry::load(repo)?;
    println!("Access mode: {}\n", reg.mode.describe());
    if reg.users.is_empty() {
        println!("No users yet — they show up here once they join.");
        return Ok(());
    }
    println!("  {:<16} {:<9} {:<7} {}", "NAME", "STATUS", "ID", "LAST SEEN");
    for u in &reg.users {
        println!("  {:<16} {:<9} {:<7} {}", u.display(), u.status.label(), u.short_id(), format_utc(u.last_seen));
    }

    let waiting: Vec<String> = reg.users.iter().filter(|u| u.status == Status::Pending).map(|u| u.id.clone()).collect();
    if waiting.is_empty() {
        return Ok(());
    }
    println!();
    if !io::stdin().is_terminal() {
        println!("{} waiting for approval: `pil um accept <name>` or `pil um kick <name>`.", waiting.len());
        return Ok(());
    }
    for id in waiting {
        let (display, short_id) = {
            let reg = Registry::load(repo)?;
            let u = reg.users.iter().find(|u| u.id == id).ok_or_else(|| anyhow!("user vanished"))?;
            if u.status != Status::Pending {
                continue; // someone else already decided
            }
            (u.display().to_owned(), u.short_id().to_owned())
        };
        let answer = prompt(&format!("{display} ({short_id}) wants in — [y]es / [n]o (block) / [s]kip: "))?;
        match answer.to_lowercase().as_str() {
            "y" | "yes" => set_status(repo, &id, Status::Approved)?,
            "n" | "no" => set_status(repo, &id, Status::Blocked)?,
            _ => println!("Skipped."),
        }
    }
    Ok(())
}

// ───────────────────────────── push / pull / history ─────────────────────────────

pub fn commit(message: String) -> Result<()> {
    let repo = Repo::open()?;
    let cfg = repo.load_config()?;
    if repo.changes()?.is_empty() {
        println!("Nothing to commit.");
        return Ok(());
    }
    let c = repo.create_commit(message.clone(), author_of(&cfg))?;
    println!("[{} {}] {message}", cfg.current_branch(), short(&c.id));
    Ok(())
}

pub async fn push(message: Option<String>) -> Result<()> {
    push_repo(&Repo::open()?, message).await
}

/// Newest commit on `head`'s history that the remote is known to have (via any of its branches).
fn fork_point(repo: &Repo, cfg: &Config, head: Option<&str>) -> Option<String> {
    let mut known = std::collections::HashSet::new();
    for tip in cfg.remote_tips.values() {
        for c in repo.chain(Some(tip), None).unwrap_or_default() {
            known.insert(c.id);
        }
    }
    let mut cur = head.map(String::from);
    while let Some(id) = cur {
        if known.contains(&id) {
            return Some(id);
        }
        cur = repo.load_commit(&id).ok()?.parent;
    }
    None
}

async fn push_repo(repo: &Repo, message: Option<String>) -> Result<()> {
    identity(repo)?; // before loading the config, so nothing overwrites a fresh ID
    let cfg = repo.load_config()?;
    if cfg.remote.is_none() && cfg.hub.is_none() {
        bail!("this folder isn't connected to anything — use `pil join <code>`, `pil link <owner/repo>` or `pil clone`");
    }
    let branch = cfg.current_branch();

    // 1. Turn local edits into a commit.
    if !repo.changes()?.is_empty() {
        let c = repo.create_commit(message.unwrap_or_else(|| "push".into()), author_of(&cfg))?;
        println!("Committed {} on {branch}", short(&c.id));
    }

    // 2. Work out which commits the remote hasn't seen.
    let mut cfg = repo.load_config()?;
    let (head, remote_tip) = (cfg.head(), cfg.remote_tip());
    if head == remote_tip {
        println!("Everything is up to date.");
        return Ok(());
    }
    // A branch the remote has never seen starts at the newest commit it already knows
    // (from its other branches), so we don't re-send shared history.
    let stop = match remote_tip {
        Some(t) => Some(t),
        None => fork_point(repo, &cfg, head.as_deref()),
    };
    let mut commits = repo.chain(head.as_deref(), stop.as_deref())?;
    if commits.is_empty() {
        // A new branch pointing at a commit the remote already has: send that one commit
        // so the remote learns where the branch is.
        let parent = repo.load_commit(head.as_deref().expect("head differs from remote tip"))?.parent;
        commits = repo.chain(head.as_deref(), parent.as_deref())?;
    }
    let count = commits.len();

    // 3. Send them.
    let mut client = connect(repo, &cfg).await?;
    if !client.can_write {
        bail!("you only have read access to this repository");
    }
    if let Some(tip) = client.push(repo, &branch, commits).await? {
        cfg.remote_tips.insert(branch.clone(), tip);
    }
    repo.save_config(&cfg)?;
    println!("Pushed {count} commit(s) on {branch} to {}", remote_label(&cfg));
    Ok(())
}

pub async fn pull(force: bool, prefer: Option<Prefer>) -> Result<()> {
    pull_repo(&Repo::open()?, force, prefer).await
}

/// Bring the remote's new commits for the current branch into this folder.
///
/// Three cases:
///  * you have no local work        -> plain fast-forward of your files
///  * you have local work, remote moved -> your files are merged with the remote's, file by file,
///    into ONE new commit on top of the remote's tip (so the next push is a plain fast-forward).
///    Conflicts cancel the pull before anything in your folder is touched.
///  * `--force`                     -> your local work is discarded
async fn pull_repo(repo: &Repo, force: bool, prefer: Option<Prefer>) -> Result<()> {
    identity(repo)?;
    let cfg = repo.load_config()?;
    let branch = cfg.current_branch();
    if cfg.remote.is_none() && cfg.hub.is_none() {
        bail!("this folder isn't connected to anything — use `pil join <code>` or `pil clone <owner/repo>`");
    }
    let local_work = !repo.changes()?.is_empty() || cfg.head() != cfg.remote_tip();

    let mut client = connect(repo, &cfg).await?;
    let commits = client.pull(repo, &branch, cfg.remote_tip()).await?;
    if commits.is_empty() && force {
        if let Some(t) = cfg.remote_tip() {
            // Nothing new, but --force still means "make my folder match the remote".
            repo.checkout(&repo.load_commit(&t)?)?;
            set_synced(repo, &branch, &t, &t)?;
            println!("Local changes discarded; your folder matches the remote ({}).", short(&t));
            return Ok(());
        }
    }
    let Some(newest) = commits.last() else {
        if local_work && !force {
            println!("The remote has nothing new. You have local work — `pil push` shares it.");
        } else {
            println!("Already up to date.");
        }
        return Ok(());
    };
    for c in &commits {
        repo.save_commit(c)?;
    }

    // Simple case (or --force): your folder just becomes the remote's state.
    if !local_work || force {
        repo.checkout(newest)?; // uses the *old* tip to know what to delete
        set_synced(repo, &branch, &newest.id, &newest.id)?;
        println!("Pulled {} commit(s) on {branch}; now at {}", commits.len(), short(&newest.id));
        return Ok(());
    }

    // You have work of your own: merge it with what arrived.
    let base = match cfg.remote_tip() {
        Some(t) => repo.load_commit(&t)?.files, // what both sides started from
        None => Snapshot::new(),
    };
    let ours = repo.snapshot(true)?; // your folder as it is now (also stores any new contents)
    let (files, conflicts) = merge::merge_snapshots(&base, &ours, &newest.files, prefer);
    if !conflicts.is_empty() {
        println!("You and the remote both changed these files differently:");
        for p in &conflicts {
            println!("  {p}");
        }
        bail!("pull cancelled — nothing in your folder was changed. Re-run with --prefer ours (keep yours) or --prefer theirs (take the remote's)");
    }
    if files == newest.files {
        // Everything you had is already in the remote.
        repo.checkout(newest)?;
        set_synced(repo, &branch, &newest.id, &newest.id)?;
        println!("Pulled {} commit(s); your local changes were already included.", commits.len());
        return Ok(());
    }
    let msg = format!("Merge local changes with {} new remote commit(s)", commits.len());
    let merged = repo.build_commit(Some(newest.id.clone()), files, msg, author_of(&cfg), None);
    repo.checkout(&merged)?; // every object is already local
    repo.record_commit(&merged, &branch)?;
    let mut cfg = repo.load_config()?;
    cfg.remote_tips.insert(branch.clone(), newest.id.clone());
    repo.save_config(&cfg)?;
    println!("Pulled {} commit(s) and merged your local work into them (commit {}).", commits.len(), short(&merged.id));
    println!("Run `pil push` to share the result.");
    Ok(())
}

/// Record that this branch's tip and the remote's tip are the same commit.
fn set_synced(repo: &Repo, branch: &str, local: &str, remote: &str) -> Result<()> {
    let mut cfg = repo.load_config()?;
    cfg.branches.insert(branch.to_string(), local.to_string());
    cfg.remote_tips.insert(branch.to_string(), remote.to_string());
    repo.save_config(&cfg)
}

pub fn log() -> Result<()> {
    let repo = Repo::open()?;
    let cfg = repo.load_config()?;
    let mut commits = repo.chain(cfg.head().as_deref(), None)?;
    commits.reverse(); // newest first
    if commits.is_empty() {
        println!("No commits yet on {}.", cfg.current_branch());
    }
    for c in commits {
        let mut tags = Vec::new();
        if cfg.head().as_deref() == Some(&c.id) {
            tags.push(format!("HEAD -> {}", cfg.current_branch()));
        }
        if cfg.remote_tip().as_deref() == Some(&c.id) {
            tags.push("remote".to_string());
        }
        let tags = if tags.is_empty() { String::new() } else { format!(" ({})", tags.join(", ")) };
        println!("{} {}{tags}", paint("33", "commit"), paint("33", &c.id[..12]));
        println!("author: {}", c.author.as_deref().unwrap_or("unknown"));
        println!("date:   {}", format_utc(c.timestamp));
        println!("files:  {}", c.files.len());
        if let Some(m) = &c.merged {
            println!("merged: {}", short(m));
        }
        println!("\n    {}\n", c.message);
    }
    Ok(())
}

pub fn rollback(id: String, force: bool) -> Result<()> {
    let repo = Repo::open()?;
    let cfg = repo.load_config()?;
    let target = repo.load_commit(&repo.resolve_id(&id)?)?;
    if !force {
        require_clean(&repo, "rollback")?;
    }
    let head_files = repo.head_commit()?.map(|c| c.files);

    repo.checkout(&target)?;
    if head_files.as_ref() == Some(&target.files) {
        println!("Working directory restored to {} (that's already HEAD).", short(&target.id));
        return Ok(());
    }
    // History is never rewritten: a rollback is just a new commit with old contents.
    let c = repo.commit_from_files(target.files.clone(), format!("rollback to {}", short(&target.id)), author_of(&cfg), None)?;
    println!("Rolled back to {} (recorded as commit {}). `pil push` to share it.", short(&target.id), short(&c.id));
    Ok(())
}

// ───────────────────────────── branches ─────────────────────────────

pub async fn branch(name: Option<String>, delete: bool, remote: bool) -> Result<()> {
    let repo = Repo::open()?;
    let mut cfg = repo.load_config()?;
    let current = cfg.current_branch();

    if remote {
        let mut client = connect(&repo, &cfg).await?;
        let (tips, default) = client.branches().await?;
        if tips.is_empty() {
            println!("The remote has no branches yet.");
        }
        for (b, tip) in tips {
            let star = if b == default { "  (default)" } else { "" };
            println!("  {b:<24} {}{star}", short(&tip));
        }
        return Ok(());
    }

    match (name, delete) {
        (None, _) => {
            let mut names: Vec<&String> = cfg.branches.keys().collect();
            if !cfg.branches.contains_key(&current) {
                names.push(&current);
                names.sort();
            }
            for b in names {
                let mark = if *b == current { paint("1;36", "*") } else { " ".to_string() };
                match cfg.branches.get(b) {
                    Some(tip) => {
                        let sync = match (cfg.remote.is_some() || cfg.hub.is_some(), cfg.remote_tips.get(b)) {
                            (false, _) => "",
                            (true, Some(r)) if r == tip => "  (up to date)",
                            _ => "  (unpushed)",
                        };
                        println!("{mark} {b:<24} {}{sync}", short(tip));
                    }
                    None => println!("{mark} {b:<24} (no commits yet)"),
                }
            }
            Ok(())
        }
        (Some(n), true) => {
            if n == current {
                bail!("you're on '{n}' — switch to another branch first");
            }
            if !cfg.branches.contains_key(&n) {
                bail!("no branch called '{n}'");
            }
            repo.delete_branch(&n)?;
            println!("Deleted branch {n} (its commits are kept; they're just not reachable by name).");
            Ok(())
        }
        (Some(n), false) => {
            if !valid_branch_name(&n) {
                bail!("branch names use letters, digits and . _ - / (no spaces)");
            }
            if cfg.branches.contains_key(&n) {
                bail!("branch '{n}' already exists");
            }
            let head = cfg.head().ok_or_else(|| anyhow!("make a commit first — a branch needs something to start from"))?;
            cfg.branches.insert(n.clone(), head);
            repo.save_config(&cfg)?;
            println!("Created branch {n}. Switch to it with: pil switch {n}");
            Ok(())
        }
    }
}

pub async fn switch(name: String, create: bool, force: bool) -> Result<()> {
    let repo = Repo::open()?;
    let mut cfg = repo.load_config()?;
    if !valid_branch_name(&name) {
        bail!("branch names use letters, digits and . _ - / (no spaces)");
    }
    if name == cfg.current_branch() {
        bail!("you're already on '{name}'");
    }

    if create {
        if cfg.branches.contains_key(&name) {
            bail!("branch '{name}' already exists — use `pil switch {name}`");
        }
        if let Some(h) = cfg.head() {
            cfg.branches.insert(name.clone(), h); // uncommitted changes come along
        }
        cfg.branch = Some(name.clone());
        repo.save_config(&cfg)?;
        println!("Switched to a new branch '{name}'");
        return Ok(());
    }

    if !force {
        require_clean(&repo, "switch")?;
    }
    if !cfg.branches.contains_key(&name) {
        // Not local — does the remote have it?
        if cfg.remote.is_none() && cfg.hub.is_none() {
            bail!("no branch called '{name}' (create it with `pil switch -c {name}`)");
        }
        let mut client = connect(&repo, &cfg).await?;
        let commits = client.pull(&repo, &name, None).await?;
        let tip = commits.last().ok_or_else(|| anyhow!("the remote branch is empty"))?.id.clone();
        for c in &commits {
            repo.save_commit(c)?;
        }
        cfg.branches.insert(name.clone(), tip.clone());
        cfg.remote_tips.insert(name.clone(), tip);
        println!("Fetched branch '{name}' from the remote.");
    }
    let target = repo.load_commit(&cfg.branches[&name])?;
    repo.checkout(&target)?; // uses the current branch's tip to know what to delete
    cfg.branch = Some(name.clone());
    repo.save_config(&cfg)?;
    println!("Switched to branch '{name}'");
    Ok(())
}

pub fn merge(branch: String, prefer: Option<Prefer>, message: Option<String>) -> Result<()> {
    let repo = Repo::open()?;
    let mut cfg = repo.load_config()?;
    let current = cfg.current_branch();
    if branch == current {
        bail!("you can't merge a branch into itself");
    }
    require_clean(&repo, "merge")?;
    let ours = cfg.head().ok_or_else(|| anyhow!("nothing to merge into yet — make a commit first"))?;
    let theirs = cfg.branches.get(&branch).cloned().ok_or_else(|| anyhow!("no branch called '{branch}'"))?;

    match merge::plan(&repo, &ours, &theirs, prefer)? {
        Plan::UpToDate => println!("Already up to date: '{current}' already contains '{branch}'."),
        Plan::FastForward(id) => {
            repo.checkout(&repo.load_commit(&id)?)?;
            cfg.branches.insert(current.clone(), id.clone());
            repo.save_config(&cfg)?;
            println!("Fast-forwarded '{current}' to {} (no new commit needed).", short(&id));
        }
        Plan::Merge { files, conflicts } => {
            if !conflicts.is_empty() {
                println!("Both branches changed these files differently:");
                for p in &conflicts {
                    println!("  {p}");
                }
                bail!("merge cancelled, nothing was changed. Re-run with --prefer ours or --prefer theirs to pick a side");
            }
            let msg = message.unwrap_or_else(|| format!("Merge branch '{branch}' into '{current}'"));
            let c = repo.build_commit(Some(ours), files, msg, author_of(&cfg), Some(theirs));
            repo.checkout(&c)?; // every object already exists locally
            repo.record_commit(&c, &current)?;
            println!("Merged '{branch}' into '{current}' as commit {}.", short(&c.id));
        }
    }
    Ok(())
}

// ───────────────────────────── diff ─────────────────────────────

fn print_diff(path: &str, kind: Kind, rendered: Rendered) {
    println!("{}", paint("1", &format!("── {path} ({})", kind.label())));
    match rendered {
        Rendered::Binary => println!("   binary file differs"),
        Rendered::TooLarge => println!("   file too large to diff"),
        Rendered::Text(t) => {
            for line in t.lines() {
                let code = if line.starts_with("+++") || line.starts_with("---") {
                    "1"
                } else if line.starts_with('+') {
                    "32"
                } else if line.starts_with('-') {
                    "31"
                } else if line.starts_with("@@") {
                    "36"
                } else {
                    ""
                };
                println!("{}", if code.is_empty() { line.to_string() } else { paint(code, line) });
            }
        }
    }
}

fn files_of(repo: &Repo, name: &str) -> Result<Snapshot> {
    Ok(repo.load_commit(&repo.resolve_ref(name)?)?.files)
}

/// `pil diff` (working folder vs HEAD) · `pil diff <commit>` (that commit vs its parent) · `pil diff <a> <b>`.
/// `<commit>` can be a commit ID prefix or a branch name.
pub fn diff(a: Option<String>, b: Option<String>) -> Result<()> {
    let repo = Repo::open()?;
    let mut shown = 0;
    match (a, b) {
        (None, _) => {
            let head = repo.head_commit()?.map(|c| c.files).unwrap_or_default();
            for ch in diff::compare(&head, &repo.snapshot(false)?) {
                let old = ch.old.as_deref().map(|h| repo.read_object(h)).transpose()?;
                let new = if ch.kind == Kind::Deleted { None } else { Some(fs::read(repo.root().join(&ch.path))?) };
                print_diff(&ch.path, ch.kind, diff::render(&ch.path, old.as_deref(), new.as_deref()));
                shown += 1;
            }
        }
        (Some(a), b) => {
            let (before, after) = match b {
                Some(b) => (files_of(&repo, &a)?, files_of(&repo, &b)?),
                None => {
                    let c = repo.load_commit(&repo.resolve_ref(&a)?)?;
                    let before = match &c.parent {
                        Some(p) => repo.load_commit(p)?.files,
                        None => Snapshot::new(),
                    };
                    (before, c.files)
                }
            };
            for ch in diff::compare(&before, &after) {
                print_diff(&ch.path, ch.kind, diff::render_change(&repo, &ch)?);
                shown += 1;
            }
        }
    }
    if shown == 0 {
        println!("No differences.");
    } else {
        println!("\n{shown} file(s) changed.");
    }
    Ok(())
}

// ───────────────────────────── graph & heatmap ─────────────────────────────

pub fn graph(limit: usize) -> Result<()> {
    let repo = Repo::open()?;
    let cfg = repo.load_config()?;
    let commits = repo.all_commits()?;
    if commits.is_empty() {
        println!("No commits yet.");
        return Ok(());
    }
    print!("{}", graph::render_cli(&commits, &cfg.branches, &cfg.current_branch(), use_color(), limit));
    Ok(())
}

pub fn heatmap(me: bool, author: Option<String>, weeks: usize, plain: bool) -> Result<()> {
    let repo = Repo::open()?;
    let cfg = repo.load_config()?;
    let who = if me {
        Some(author_of(&cfg).ok_or_else(|| anyhow!("you have no name yet — set one with `pil name <NAME>`"))?)
    } else {
        author
    };
    let counts = heatmap::count_by_day(&repo.all_commits()?, who.as_deref());
    let title = who.as_ref().map(|w| format!("  by {w}")).unwrap_or_default();
    let today = heatmap::today();
    println!();
    print!("{}", heatmap::render(&counts, today, weeks.clamp(4, 104), use_color() && !plain, &title));
    let (longest, current) = heatmap::streaks(&counts, today);
    println!("\nLongest streak: {longest} day(s)   Current streak: {current} day(s)   (days are UTC)");
    Ok(())
}

// ───────────────────────────── pilhub: accounts and linking ─────────────────────────────

pub async fn hub(opts: crate::hub::Options) -> Result<()> {
    crate::hub::run(opts).await
}

pub async fn login(hub: Option<String>, user: Option<String>) -> Result<()> {
    let addr = match hub {
        Some(h) => normalize_addr(&h),
        None => {
            println!("Looking for a pilhub on your network...");
            let hubs = discover_hubs().await?;
            match hubs.len() {
                0 => bail!("no pilhub found — is `pil hub` running? Use: pil login --hub <ip>[:port]"),
                1 => hubs[0].addr.clone(),
                _ => bail!(
                    "several hubs answered ({}); choose one with --hub",
                    hubs.iter().map(|h| h.addr.clone()).collect::<Vec<_>>().join(", ")
                ),
            }
        }
    };
    let username = match user {
        Some(u) => u,
        None => prompt("Username: ")?,
    };
    let password = read_password("Password: ")?;
    let token = Client::login(&addr, &username, &password).await?;
    let username = username.trim().to_lowercase();
    creds::save(&addr, Cred { username: username.clone(), token })?;
    println!("Logged in to {addr} as {username}.");
    println!("Next: `pil clone {username}/<repo>` or, in an existing folder, `pil link {username}/<repo> --create`.");
    Ok(())
}

pub fn logout(hub: Option<String>) -> Result<()> {
    let n = creds::remove(hub.map(|h| normalize_addr(&h)).as_deref())?;
    println!("Removed {n} saved login(s).");
    Ok(())
}

pub fn whoami() -> Result<()> {
    let all = creds::all()?;
    if all.is_empty() {
        println!("Not logged in to any pilhub. Run `pil login`.");
    }
    for (addr, c) in &all {
        println!("{} on {addr}", c.username);
    }
    if let Ok(repo) = Repo::open() {
        let cfg = repo.load_config()?;
        println!("This folder: branch {}, remote {}", cfg.current_branch(), remote_label(&cfg));
        if let Some(n) = &cfg.name {
            println!("LAN name: {n}");
        }
    }
    Ok(())
}

pub async fn clone(target: String, dir: Option<String>, hub: Option<String>) -> Result<()> {
    let (_, name) = target.split_once('/').ok_or_else(|| anyhow!("use owner/name, for example: pil clone alice/notes"))?;
    let addr = pick_hub(hub)?;
    let cred = creds::load(&addr)?.ok_or_else(|| anyhow!("you're not logged in to {addr} — run `pil login`"))?;
    let dest = PathBuf::from(dir.unwrap_or_else(|| name.to_string()));
    if dest.exists() && fs::read_dir(&dest)?.next().is_some() {
        bail!("{} already exists and isn't empty", dest.display());
    }

    let mut client = Client::connect_hub(&addr, &cred.token, &target).await?;
    let (tips, default) = client.branches().await?;
    fs::create_dir_all(&dest)?;
    let repo = Repo::init(&dest)?;
    let mut cfg = repo.load_config()?;
    cfg.hub = Some(HubRemote { addr: addr.clone(), repo: target.clone() });
    cfg.branch = Some(default.clone());
    repo.save_config(&cfg)?;

    if tips.is_empty() {
        println!("Cloned an empty repository into {}. Add files and run `pil push`.", dest.display());
        return Ok(());
    }
    let commits = client.pull(&repo, &default, None).await?;
    let newest = commits.last().ok_or_else(|| anyhow!("the default branch is empty"))?;
    for c in &commits {
        repo.save_commit(c)?;
    }
    repo.checkout(newest)?;
    cfg.branches.insert(default.clone(), newest.id.clone());
    cfg.remote_tips.insert(default.clone(), newest.id.clone());
    repo.save_config(&cfg)?;
    println!("Cloned {target} into {} (branch {default}, {} commit(s)).", dest.display(), commits.len());
    if !client.can_write {
        println!("You have read-only access: you can pull, but not push.");
    }
    Ok(())
}

pub async fn link(target: String, hub: Option<String>, create: bool, private: bool) -> Result<()> {
    let repo = Repo::open()?;
    let addr = pick_hub(hub)?;
    let cred = creds::load(&addr)?.ok_or_else(|| anyhow!("you're not logged in to {addr} — run `pil login`"))?;
    let target = if create {
        let name = target.rsplit('/').next().unwrap_or(&target);
        let made = Client::create_repo(&addr, &cred.token, name, !private).await?;
        println!("Created {made} on {addr}.");
        made
    } else {
        target
    };
    Client::connect_hub(&addr, &cred.token, &target).await?; // checks the repo exists and we may use it
    let mut cfg = repo.load_config()?;
    cfg.hub = Some(HubRemote { addr, repo: target.clone() });
    cfg.remote = None; // one remote at a time
    cfg.remote_tips.clear();
    repo.save_config(&cfg)?;
    println!("Linked this folder to {target}. Run `pil push` to send your commits.");
    Ok(())
}
