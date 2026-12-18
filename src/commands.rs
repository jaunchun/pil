//! One function per CLI command. These glue the storage engine (`repo`)
//! and the network layer (`net`) together and print results.

use crate::net::{discover, normalize_addr, Client};
use crate::protocol::{self, Identity};
use crate::users::{AccessMode, Registry, Status};
use crate::UmAction;
use crate::repo::{format_utc, short, Remote, Repo};
use anyhow::{anyhow, bail, Result};
use std::io::{self, IsTerminal, Write};

pub fn init() -> Result<()> {
    let cwd = std::env::current_dir()?;
    Repo::init(&cwd)?;
    println!("Initialized empty pil repository in {}", cwd.join(crate::repo::PIL_DIR).display());
    Ok(())
}

pub fn status() -> Result<()> {
    let repo = Repo::open()?;
    let ch = repo.changes()?;
    if ch.is_empty() {
        println!("Nothing changed since the last commit.");
        return Ok(());
    }
    for p in &ch.added {
        println!("  new:      {p}");
    }
    for p in &ch.modified {
        println!("  modified: {p}");
    }
    for p in &ch.deleted {
        println!("  deleted:  {p}");
    }
    Ok(())
}

/// Our stable identity: a random ID (made once, kept in .pil/config.json) plus our name.
fn identity(repo: &Repo) -> Result<Identity> {
    let mut cfg = repo.load_config()?;
    if cfg.client_id.is_none() {
        cfg.client_id = Some(protocol::random_nonce()); // 16 random bytes as hex
        repo.save_config(&cfg)?;
    }
    Ok(Identity { id: cfg.client_id.expect("just set"), name: cfg.name })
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
    println!("Your name is now {name}. It's saved in this repo; the host sees it the next time you join, push or pull.");
    Ok(())
}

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
        None => {
            print!("Code: ");
            io::stdout().flush()?;
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            line
        }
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

// ───────────────────────────── pil um (host side) ─────────────────────────────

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
        let (display, short) = {
            let reg = Registry::load(repo)?;
            let u = reg.users.iter().find(|u| u.id == id).ok_or_else(|| anyhow!("user vanished"))?;
            if u.status != Status::Pending {
                continue; // someone else already decided
            }
            (u.display().to_owned(), u.short_id().to_owned())
        };
        print!("{display} ({short}) wants in — [y]es / [n]o (block) / [s]kip: ");
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        match line.trim().to_lowercase().as_str() {
            "y" | "yes" => set_status(repo, &id, Status::Approved)?,
            "n" | "no" => set_status(repo, &id, Status::Blocked)?,
            _ => println!("Skipped."),
        }
    }
    Ok(())
}

pub async fn push(message: Option<String>) -> Result<()> {
    let repo = Repo::open()?;
    let me = identity(&repo)?; // before loading the config, so nothing overwrites a fresh ID
    let remote = repo.load_config()?.remote.ok_or_else(|| anyhow!("not joined to a host — run `pil join <IP>` first"))?;

    // 1. Turn local edits into a commit.
    if !repo.changes()?.is_empty() {
        let c = repo.create_commit(message.unwrap_or_else(|| "push".into()))?;
        println!("Committed {}", short(&c.id));
    }

    // 2. Work out which commits the host hasn't seen.
    let mut cfg = repo.load_config()?;
    if cfg.head == cfg.remote_head {
        println!("Everything is up to date.");
        return Ok(());
    }
    let commits = repo.chain(cfg.head.as_deref(), cfg.remote_head.as_deref())?;
    let count = commits.len();

    // 3. Send them.
    let mut client = Client::connect(&remote.addr, &remote.pin_hash, &me).await?;
    cfg.remote_head = client.push(&repo, commits).await?;
    repo.save_config(&cfg)?;
    println!("Pushed {count} commit(s) to {}", remote.addr);
    Ok(())
}

pub async fn pull(force: bool) -> Result<()> {
    let repo = Repo::open()?;
    let me = identity(&repo)?;
    let mut cfg = repo.load_config()?;
    let remote = cfg.remote.clone().ok_or_else(|| anyhow!("not joined to a host — run `pil join <IP>` first"))?;

    if !force {
        if !repo.changes()?.is_empty() {
            bail!("you have uncommitted changes — `pil push` them first (or use --force to discard them)");
        }
        if cfg.head != cfg.remote_head {
            bail!("you have commits the host doesn't — `pil push` first (or use --force to discard them)");
        }
    }

    let mut client = Client::connect(&remote.addr, &remote.pin_hash, &me).await?;
    let commits = client.pull(&repo, cfg.remote_head.clone()).await?;
    let Some(newest) = commits.last() else {
        println!("Already up to date.");
        return Ok(());
    };
    for c in &commits {
        repo.save_commit(c)?;
    }
    repo.checkout(newest)?; // uses the *old* HEAD to know what to delete
    cfg.head = Some(newest.id.clone());
    cfg.remote_head = cfg.head.clone();
    repo.save_config(&cfg)?;
    println!("Pulled {} commit(s); now at {}", commits.len(), short(&newest.id));
    Ok(())
}

pub fn log() -> Result<()> {
    let repo = Repo::open()?;
    let cfg = repo.load_config()?;
    let mut commits = repo.chain(cfg.head.as_deref(), None)?;
    commits.reverse(); // newest first
    if commits.is_empty() {
        println!("No commits yet.");
    }
    for c in commits {
        let mut tags = Vec::new();
        if cfg.head.as_deref() == Some(&c.id) {
            tags.push("HEAD");
        }
        if cfg.remote_head.as_deref() == Some(&c.id) {
            tags.push("host");
        }
        let tags = if tags.is_empty() { String::new() } else { format!(" ({})", tags.join(", ")) };
        println!("commit {}{tags}", &c.id[..12]);
        println!("date:  {}", format_utc(c.timestamp));
        println!("files: {}", c.files.len());
        println!("\n    {}\n", c.message);
    }
    Ok(())
}

pub fn rollback(id: String, force: bool) -> Result<()> {
    let repo = Repo::open()?;
    let target = repo.load_commit(&repo.resolve_id(&id)?)?;
    if !force && !repo.changes()?.is_empty() {
        bail!("you have uncommitted changes — commit them with `pil push`, or use --force to discard them");
    }
    let head_files = repo.head_commit()?.map(|c| c.files);

    repo.checkout(&target)?;
    if head_files.as_ref() == Some(&target.files) {
        println!("Working directory restored to {} (that's already HEAD).", short(&target.id));
        return Ok(());
    }
    // History is never rewritten: a rollback is just a new commit with old contents.
    let c = repo.commit_from_files(target.files.clone(), format!("rollback to {}", short(&target.id)))?;
    println!("Rolled back to {} (recorded as commit {}). `pil push` to share it.", short(&target.id), short(&c.id));
    Ok(())
}
