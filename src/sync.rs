//! Server-side sync logic shared by `pil host` (LAN) and pilhub (TCP port).
//! Both receive the same `Msg`s; only *who may do what* differs, which the
//! caller expresses through `Ctx`.

use crate::protocol::{self, Msg};
use crate::repo::{short, valid_branch_name, verify_chain, Commit, Repo};
use anyhow::{anyhow, bail, Result};
use std::collections::BTreeSet;
use tokio::net::TcpStream;
use tokio::sync::Mutex;

pub struct Ctx<'a> {
    pub repo: &'a Repo,
    /// Name used in log lines.
    pub who: &'a str,
    /// May this connection push?
    pub can_write: bool,
    /// LAN host: the folder holds real files, kept in sync when its current branch is pushed.
    /// Hub: bare repository, nothing to check out.
    pub work_tree: bool,
    /// Held while a push modifies the repository.
    pub lock: &'a Mutex<()>,
}

/// Answer one request message.
pub async fn handle(stream: &mut TcpStream, ctx: &Ctx<'_>, msg: Msg) -> Result<()> {
    match msg {
        Msg::Pull { branch, have } => {
            let tip = ctx.repo.branch_tip(&branch)?.ok_or_else(|| anyhow!("the remote has no branch '{branch}'"))?;
            let commits = ctx.repo.chain(Some(&tip), have.as_deref())?;
            protocol::send(stream, &Msg::PullPlan { commits }, &[]).await
        }
        Msg::GetObject { hash } => {
            let bytes = ctx.repo.read_object(&hash)?;
            protocol::send(stream, &Msg::Object { hash }, &bytes).await
        }
        Msg::ListBranches => {
            let cfg = ctx.repo.load_config()?;
            protocol::send(stream, &Msg::Branches { default: cfg.current_branch(), tips: cfg.branches }, &[]).await
        }
        Msg::Push { branch, commits } => push(stream, ctx, branch, commits).await,
        other => Err(anyhow!("unexpected message: {other:?}")),
    }
}

async fn push(stream: &mut TcpStream, ctx: &Ctx<'_>, branch: String, commits: Vec<Commit>) -> Result<()> {
    if !ctx.can_write {
        bail!("you only have read access to this repository");
    }
    if !valid_branch_name(&branch) {
        bail!("invalid branch name '{branch}'");
    }
    let _guard = ctx.lock.lock().await; // released when this function returns
    let repo = ctx.repo;

    let first = commits.first().ok_or_else(|| anyhow!("nothing to push"))?;
    let tip = repo.branch_tip(&branch)?;
    match &tip {
        // Existing branch: only fast-forwards are allowed.
        Some(t) if first.parent.as_deref() != Some(t.as_str()) => {
            bail!("rejected: '{branch}' has newer commits on the remote — run `pil pull` first")
        }
        // New branch: it must start at nothing or at a commit we already have.
        None => {
            if let Some(p) = &first.parent {
                if !repo.commit_exists(p) {
                    bail!("rejected: unknown parent commit {}", short(p));
                }
            }
        }
        _ => {}
    }
    verify_chain(&commits, first.parent.as_deref())?;

    // Ask only for the objects we don't already have.
    let mut need = BTreeSet::new();
    for c in &commits {
        for h in c.files.values().filter(|h| !repo.has_object(h)) {
            need.insert(h.clone());
        }
    }
    protocol::send(stream, &Msg::NeedObjects { hashes: need.iter().cloned().collect() }, &[]).await?;
    for _ in 0..need.len() {
        match protocol::recv(stream).await? {
            (Msg::Object { hash }, bytes) if need.contains(&hash) => repo.write_object(&hash, &bytes)?, // verifies the hash
            _ => bail!("expected a requested object"),
        }
    }
    if need.iter().any(|h| !repo.has_object(h)) {
        bail!("client did not send every requested object");
    }

    // Everything checks out: save commits, update the files (LAN host), move the branch.
    for c in &commits {
        repo.save_commit(c)?;
    }
    let new_tip = commits.last().expect("checked non-empty");
    if ctx.work_tree && branch == repo.current_branch()? {
        repo.checkout(new_tip)?; // uses the *old* tip to know what to delete
    }
    repo.set_branch_tip(&branch, &new_tip.id)?;
    println!("[{}] push accepted: {} commit(s) to {branch}, tip is now {}", ctx.who, commits.len(), short(&new_tip.id));
    protocol::send(stream, &Msg::Accepted { head: Some(new_tip.id.clone()) }, &[]).await
}
