//! pilhub's JSON API and web page. `route` maps (method, path) to a handler.
//!
//! Rules every handler follows:
//!  * a repository you may not see is reported as 404 (its existence is private)
//!  * anything that changes data requires a logged-in session (cookie) and a
//!    same-origin request (CSRF protection)
//!  * repository changes happen under `hub.write_lock`, shared with CLI pushes

use super::http::{url_decode, Request, Response};
use super::state::{Access, Hub, RepoMeta};
use crate::diff::{self, Rendered};
use crate::graph;
use crate::heatmap;
use crate::merge::{self, Plan, Prefer};
use crate::repo::{format_date, valid_branch_name, validate_rel_path, Commit, Repo, Snapshot};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

const INDEX: &str = include_str!("web/index.html");
const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_DIFF_FILES: usize = 100;

pub struct ApiError(pub u16, pub String);
type R = Result<Response, ApiError>;

fn err(code: u16, msg: &str) -> ApiError {
    ApiError(code, msg.to_string())
}
/// Internal failures: log the details, tell the browser as little as possible.
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> ApiError {
        eprintln!("[web] error: {e:#}");
        ApiError(500, "internal error".into())
    }
}
/// A user mistake (bad name, wrong password...): pass the message on.
fn user_err(e: anyhow::Error) -> ApiError {
    ApiError(400, e.to_string())
}
fn ok(v: Value) -> R {
    Ok(Response::json(200, &v))
}

pub async fn handle(hub: &Arc<Hub>, req: Request) -> Response {
    match route(hub, req).await {
        Ok(r) => r,
        Err(ApiError(code, msg)) => Response::json(code, &json!({ "error": msg })),
    }
}

async fn route(hub: &Arc<Hub>, req: Request) -> R {
    let method = req.method.as_str();
    let segs: Vec<String> = req.path.split('/').filter(|s| !s.is_empty()).map(url_decode).collect();
    let s: Vec<&str> = segs.iter().map(|x| x.as_str()).collect();
    if method != "GET" {
        csrf_check(&req)?;
    }
    let user = req.cookie("pilhub_session").and_then(|t| hub.session_user(&t));

    match (method, s.as_slice()) {
        ("GET", []) => Ok(Response::bytes(200, "text/html; charset=utf-8", INDEX.as_bytes().to_vec())
            .header("Content-Security-Policy", "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; frame-ancestors 'none'")
            .header("Cache-Control", "no-store")),

        // ── accounts ──
        ("GET", ["api", "me"]) => ok(json!({
            "user": user,
            "is_admin": user.as_deref().map(|u| hub.is_admin(u)).unwrap_or(false),
            "can_register": hub.can_register(),
            "first_user": hub.account_count() == 0,
            "tcp_port": hub.tcp_port,
        })),
        ("POST", ["api", "register"]) => register(hub, &req).await,
        ("POST", ["api", "login"]) => login(hub, &req).await,
        ("POST", ["api", "logout"]) => {
            if let Some(t) = req.cookie("pilhub_session") {
                hub.end_session(&t);
            }
            Ok(Response::json(200, &json!({ "ok": true })).header("Set-Cookie", "pilhub_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"))
        }
        ("POST", ["api", "password"]) => {
            let u = need_user(&user)?;
            let b = json_body(&req)?;
            hub.change_password(u, str_of(&b, "old"), str_of(&b, "new")).await.map_err(user_err)?;
            ok(json!({ "ok": true }))
        }

        // ── users and repository lists ──
        ("GET", ["api", "users", name]) => user_profile(hub, user.as_deref(), name),
        ("GET", ["api", "repos"]) => ok(json!({ "repos": hub.list_repos(user.as_deref()).iter().map(|m| repo_summary(hub, m)).collect::<Vec<_>>() })),
        ("POST", ["api", "repos"]) => {
            let u = need_user(&user)?;
            let b = json_body(&req)?;
            let meta = hub
                .create_repo(u, str_of(&b, "name"), str_of(&b, "description"), b["public"].as_bool().unwrap_or(true))
                .map_err(user_err)?;
            ok(repo_summary(hub, &meta))
        }

        // ── one repository ──
        ("GET", ["api", "repos", o, n]) => {
            let c = ctx(hub, &user, o, n, Access::Read)?;
            repo_info(hub, &c)
        }
        ("PATCH", ["api", "repos", o, n]) => {
            let c = ctx(hub, &user, o, n, Access::Owner)?;
            settings(hub, &c, &json_body(&req)?).await
        }
        ("DELETE", ["api", "repos", o, n]) => {
            let c = ctx(hub, &user, o, n, Access::Owner)?;
            if req.q("confirm") != Some(c.meta.name.as_str()) {
                return Err(err(400, "type the repository name to confirm"));
            }
            let _g = hub.write_lock.lock().await;
            hub.delete_repo(&c.meta.owner, &c.meta.name)?;
            ok(json!({ "ok": true }))
        }
        ("GET", ["api", "repos", o, n, "tree"]) => tree(&ctx(hub, &user, o, n, Access::Read)?, &req),
        ("GET", ["api", "repos", o, n, "file"]) => file(&ctx(hub, &user, o, n, Access::Read)?, &req),
        ("GET", ["api", "repos", o, n, "commits"]) => commits(&ctx(hub, &user, o, n, Access::Read)?, &req),
        ("GET", ["api", "repos", o, n, "commit", id]) => commit_detail(&ctx(hub, &user, o, n, Access::Read)?, id),
        ("GET", ["api", "repos", o, n, "graph"]) => graph_json(&ctx(hub, &user, o, n, Access::Read)?),
        ("GET", ["api", "repos", o, n, "contributions"]) => {
            let c = ctx(hub, &user, o, n, Access::Read)?;
            let counts = heatmap::count_by_day(&c.repo.all_commits()?, req.q("author"));
            ok(contrib_json(&counts))
        }

        // ── changing a repository ──
        ("POST", ["api", "repos", o, n, "commit"]) => {
            let c = ctx(hub, &user, o, n, Access::Write)?;
            commit_post(hub, &c, need_user(&user)?, &json_body(&req)?).await
        }
        ("POST", ["api", "repos", o, n, "branches"]) => {
            let c = ctx(hub, &user, o, n, Access::Write)?;
            branch_create(hub, &c, &json_body(&req)?).await
        }
        ("DELETE", ["api", "repos", o, n, "branches", name]) => {
            let c = ctx(hub, &user, o, n, Access::Write)?;
            let _g = hub.write_lock.lock().await;
            if c.repo.current_branch()? == *name {
                return Err(err(400, "you can't delete the default branch"));
            }
            c.repo.delete_branch(name)?;
            ok(json!({ "ok": true }))
        }
        ("POST", ["api", "repos", o, n, "merge"]) => {
            let c = ctx(hub, &user, o, n, Access::Write)?;
            merge_post(hub, &c, need_user(&user)?, &json_body(&req)?).await
        }
        ("POST", ["api", "repos", o, n, "collaborators"]) => {
            let c = ctx(hub, &user, o, n, Access::Owner)?;
            let who = str_of(&json_body(&req)?, "username").trim().to_lowercase();
            if hub.account(&who).is_none() {
                return Err(err(404, "no such user"));
            }
            if who == c.meta.owner {
                return Err(err(400, "the owner already has full access"));
            }
            hub.update_repo(&c.meta.owner, &c.meta.name, |m| {
                if !m.collaborators.contains(&who) {
                    m.collaborators.push(who.clone());
                }
                Ok(())
            })?;
            ok(json!({ "ok": true }))
        }
        ("DELETE", ["api", "repos", o, n, "collaborators", who]) => {
            let c = ctx(hub, &user, o, n, Access::Owner)?;
            hub.update_repo(&c.meta.owner, &c.meta.name, |m| {
                m.collaborators.retain(|x| x != who);
                Ok(())
            })?;
            ok(json!({ "ok": true }))
        }
        ("GET", _) => Err(err(404, "not found")),
        _ => Err(err(405, "method not allowed")),
    }
}

// ───────────────────────────── helpers ─────────────────────────────

/// A browser sends `Origin` on cross-site requests; it must match our own host.
fn csrf_check(req: &Request) -> Result<(), ApiError> {
    if let Some(origin) = req.header("origin") {
        let host = req.header("host").unwrap_or("");
        if origin.split("://").nth(1).unwrap_or(origin) != host {
            return Err(err(403, "cross-site request refused"));
        }
    }
    Ok(())
}

fn need_user(user: &Option<String>) -> Result<&str, ApiError> {
    user.as_deref().ok_or_else(|| err(401, "log in first"))
}

fn json_body(req: &Request) -> Result<Value, ApiError> {
    serde_json::from_slice(&req.body).map_err(|_| err(400, "expected a JSON body"))
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn session_cookie(token: &str) -> String {
    format!("pilhub_session={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age=604800")
}

struct RepoCtx {
    meta: RepoMeta,
    repo: Repo,
    access: Access,
}

/// Look up a repository and check that `user` has at least `need` access.
fn ctx(hub: &Hub, user: &Option<String>, owner: &str, name: &str, need: Access) -> Result<RepoCtx, ApiError> {
    let meta = hub.find_repo(owner, name).ok_or_else(|| err(404, "repository not found"))?;
    let access = hub.access(&meta, user.as_deref());
    if access == Access::None {
        return Err(err(404, "repository not found")); // don't reveal that a private repo exists
    }
    if access < need {
        return Err(if user.is_none() { err(401, "log in first") } else { err(403, "you don't have permission to do that") });
    }
    let repo = hub.open_repo(&meta)?;
    Ok(RepoCtx { meta, repo, access })
}

fn branch_of(c: &RepoCtx, req: &Request) -> Result<String, ApiError> {
    match req.q("branch") {
        Some(b) if valid_branch_name(b) => Ok(b.to_string()),
        Some(_) => Err(err(400, "invalid branch name")),
        None => Ok(c.repo.current_branch()?),
    }
}

fn tip_files(c: &RepoCtx, branch: &str) -> Result<Snapshot, ApiError> {
    Ok(match c.repo.branch_tip(branch)? {
        Some(t) => c.repo.load_commit(&t)?.files,
        None => Snapshot::new(),
    })
}

fn commit_json(c: &Commit) -> Value {
    json!({
        "id": c.id, "parent": c.parent, "merged": c.merged,
        "author": c.author, "timestamp": c.timestamp,
        "date": format_date((c.timestamp / 86_400) as i64),
        "message": c.message, "files": c.files.len(),
    })
}

fn repo_summary(hub: &Hub, m: &RepoMeta) -> Value {
    let (branches, updated) = match hub.open_repo(m) {
        Ok(r) => {
            let tips = r.branches().unwrap_or_default();
            let updated = tips.values().filter_map(|id| r.load_commit(id).ok()).map(|c| c.timestamp).max().unwrap_or(0);
            (tips.len(), updated)
        }
        Err(_) => (0, 0),
    };
    json!({ "owner": m.owner, "name": m.name, "description": m.description, "public": m.public,
            "branches": branches, "updated": updated, "created": m.created })
}

/// Commit counts for the heatmap: the last 371 days, keyed by "YYYY-MM-DD".
fn contrib_json(counts: &BTreeMap<i64, u32>) -> Value {
    let today = heatmap::today();
    let mut days = serde_json::Map::new();
    let mut total = 0u32;
    for (d, c) in counts.range(today - 371..=today) {
        days.insert(format_date(*d), json!(c));
        total += c;
    }
    json!({ "days": days, "total": total, "today": format_date(today) })
}

// ───────────────────────────── accounts ─────────────────────────────

async fn register(hub: &Arc<Hub>, req: &Request) -> R {
    let b = json_body(req)?;
    let acc = hub.register(str_of(&b, "username"), str_of(&b, "password")).await.map_err(user_err)?;
    println!("[web] new account: {}{}", acc.username, if acc.is_admin { " (admin)" } else { "" });
    let token = hub.create_session(&acc.username);
    Ok(Response::json(200, &json!({ "user": acc.username })).header("Set-Cookie", session_cookie(&token)))
}

async fn login(hub: &Arc<Hub>, req: &Request) -> R {
    let b = json_body(req)?;
    let name = str_of(&b, "username").trim().to_lowercase();
    if hub.verify(&name, str_of(&b, "password")).await {
        let token = hub.create_session(&name);
        Ok(Response::json(200, &json!({ "user": name })).header("Set-Cookie", session_cookie(&token)))
    } else {
        tokio::time::sleep(Duration::from_secs(1)).await; // slow down guessing
        Err(err(401, "wrong username or password"))
    }
}

fn user_profile(hub: &Hub, viewer: Option<&str>, name: &str) -> R {
    let acc = hub.account(name).ok_or_else(|| err(404, "no such user"))?;
    let visible = hub.list_repos(viewer);
    let mut all = Vec::new();
    for m in &visible {
        if let Ok(r) = hub.open_repo(m) {
            all.extend(r.all_commits().unwrap_or_default());
        }
    }
    let counts = heatmap::count_by_day(&all, Some(&acc.username));
    let owned: Vec<Value> = visible.iter().filter(|m| m.owner == acc.username).map(|m| repo_summary(hub, m)).collect();
    ok(json!({ "username": acc.username, "created": acc.created, "is_admin": acc.is_admin,
               "repos": owned, "contributions": contrib_json(&counts) }))
}

// ───────────────────────────── reading a repository ─────────────────────────────

fn repo_info(hub: &Hub, c: &RepoCtx) -> R {
    let cfg = c.repo.load_config()?;
    let mut v = repo_summary(hub, &c.meta);
    v["default_branch"] = json!(cfg.current_branch());
    v["tips"] = json!(cfg.branches);
    v["collaborators"] = json!(c.meta.collaborators);
    v["tcp_port"] = json!(hub.tcp_port);
    v["access"] = json!(match c.access {
        Access::Owner => "owner",
        Access::Write => "write",
        _ => "read",
    });
    v["can_write"] = json!(c.access >= Access::Write);
    ok(v)
}

fn tree(c: &RepoCtx, req: &Request) -> R {
    let branch = branch_of(c, req)?;
    let dir = req.q("path").unwrap_or("").trim_matches('/');
    let files = tip_files(c, &branch)?;
    let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    let mut dirs = BTreeSet::new();
    let mut leaves = BTreeMap::new();
    for (path, hash) in files.iter().filter(|(p, _)| p.starts_with(&prefix)) {
        let rest = &path[prefix.len()..];
        match rest.split_once('/') {
            Some((d, _)) => {
                dirs.insert(d.to_string());
            }
            None => {
                leaves.insert(rest.to_string(), c.repo.object_size(hash));
            }
        }
    }
    if !dir.is_empty() && dirs.is_empty() && leaves.is_empty() {
        return Err(err(404, "no such folder"));
    }
    let mut entries: Vec<Value> = dirs.into_iter().map(|d| json!({ "name": d, "type": "dir" })).collect();
    entries.extend(leaves.into_iter().map(|(n, size)| json!({ "name": n, "type": "file", "size": size })));
    ok(json!({ "branch": branch, "path": dir, "entries": entries, "has_commits": c.repo.branch_tip(&branch)?.is_some() }))
}

fn file(c: &RepoCtx, req: &Request) -> R {
    let branch = branch_of(c, req)?;
    let path = req.q("path").unwrap_or("");
    let hash = tip_files(c, &branch)?.get(path).cloned().ok_or_else(|| err(404, "no such file"))?;
    let bytes = c.repo.read_object(&hash)?;
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    // Only well-known image types are served as images; everything else is plain
    // text or a download, so an uploaded .html/.svg can never run as a web page.
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        _ if !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok() => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    let name = path.rsplit('/').next().unwrap_or("file").replace('"', "");
    let disposition = if req.q("download").is_some() { "attachment" } else { "inline" };
    Ok(Response::bytes(200, mime, bytes)
        .header("Content-Security-Policy", "sandbox; default-src 'none'; img-src data:")
        .header("Content-Disposition", format!("{disposition}; filename=\"{name}\"")))
}

fn commits(c: &RepoCtx, req: &Request) -> R {
    let branch = branch_of(c, req)?;
    let Some(tip) = c.repo.branch_tip(&branch)? else {
        return ok(json!({ "branch": branch, "total": 0, "commits": [] }));
    };
    let mut list = c.repo.chain(Some(&tip), None)?;
    list.reverse(); // newest first
    let skip: usize = req.q("skip").and_then(|s| s.parse().ok()).unwrap_or(0);
    let limit: usize = req.q("limit").and_then(|s| s.parse().ok()).unwrap_or(50).min(200);
    let page: Vec<Value> = list.iter().skip(skip).take(limit).map(commit_json).collect();
    ok(json!({ "branch": branch, "total": list.len(), "commits": page }))
}

fn commit_detail(c: &RepoCtx, id: &str) -> R {
    let id = c.repo.resolve_id(id).map_err(|_| err(404, "no such commit"))?;
    let commit = c.repo.load_commit(&id)?;
    let before = match &commit.parent {
        Some(p) => c.repo.load_commit(p)?.files,
        None => Snapshot::new(),
    };
    let all = diff::compare(&before, &commit.files);
    let mut changes = Vec::new();
    for ch in all.iter().take(MAX_DIFF_FILES) {
        let (text, binary, too_large) = match diff::render_change(&c.repo, ch)? {
            Rendered::Text(t) => (Some(t), false, false),
            Rendered::Binary => (None, true, false),
            Rendered::TooLarge => (None, false, true),
        };
        changes.push(json!({ "path": ch.path, "kind": ch.kind.label(), "diff": text, "binary": binary, "too_large": too_large }));
    }
    ok(
        json!({ "commit": commit_json(&commit), "changes": changes, "truncated": all.len() > MAX_DIFF_FILES, "total_changes": all.len() }),
    )
}

fn graph_json(c: &RepoCtx) -> R {
    let list = c.repo.all_commits()?;
    let mut rows = graph::layout(&list);
    rows.truncate(300);
    let cfg = c.repo.load_config()?;
    ok(json!({
        "commits": list.iter().map(commit_json).collect::<Vec<_>>(),
        "rows": rows.iter().map(|r| json!({ "i": r.idx, "col": r.col, "lanes": r.lanes, "parent": r.has_parent })).collect::<Vec<_>>(),
        "tips": cfg.branches, "default_branch": cfg.current_branch(),
    }))
}

// ───────────────────────────── changing a repository ─────────────────────────────

/// Create a commit from the browser: edits, uploads, deletions.
/// Body: { branch, message, changes: [{path, op: "put"|"delete"|"delete_dir", content_b64}],
///         base?: commit the editor started from, create_from?: branch to fork a new branch from }
async fn commit_post(hub: &Arc<Hub>, c: &RepoCtx, user: &str, body: &Value) -> R {
    let branch = body["branch"].as_str().filter(|b| valid_branch_name(b)).ok_or_else(|| err(400, "invalid branch name"))?;
    let message = str_of(body, "message").trim();
    if message.is_empty() || message.len() > 2000 {
        return Err(err(400, "write a commit message (up to 2000 characters)"));
    }
    let changes = body["changes"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 500)
        .ok_or_else(|| err(400, "no changes (or too many)"))?;

    let _g = hub.write_lock.lock().await;
    let repo = &c.repo;
    let had_branches = !repo.branches()?.is_empty();
    let mut tip = repo.branch_tip(branch)?;
    if tip.is_none() && had_branches {
        let from = body["create_from"].as_str().ok_or_else(|| err(400, "that branch doesn't exist"))?;
        tip = Some(repo.branch_tip(from)?.ok_or_else(|| err(404, "the branch to fork from doesn't exist"))?);
    }
    if let Some(base) = body["base"].as_str() {
        if tip.as_deref() != Some(base) && repo.branch_tip(branch)?.is_some() {
            return Err(err(409, "this branch changed since you opened the file — reload and try again"));
        }
    }
    let before = match &tip {
        Some(t) => repo.load_commit(t)?.files,
        None => Snapshot::new(),
    };
    let mut files = before.clone();
    for ch in changes {
        let path = ch["path"].as_str().unwrap_or("").trim_matches('/');
        validate_rel_path(path).map_err(user_err)?;
        match ch["op"].as_str() {
            Some("put") => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(str_of(ch, "content_b64"))
                    .map_err(|_| err(400, "file content is not valid base64"))?;
                if bytes.len() > MAX_FILE_BYTES {
                    return Err(err(400, "files can be at most 32 MB"));
                }
                files.insert(path.to_string(), repo.store_bytes(&bytes)?);
            }
            Some("delete") => {
                files.remove(path);
            }
            Some("delete_dir") => {
                let prefix = format!("{path}/");
                files.retain(|p, _| !p.starts_with(&prefix));
            }
            _ => return Err(err(400, "unknown change type")),
        }
    }
    if files == before {
        return Err(err(400, "nothing changed"));
    }
    let commit = repo.build_commit(tip, files, message.to_string(), Some(user.to_string()), None);
    repo.record_commit(&commit, branch)?;
    if !had_branches {
        // The first commit in an empty repository decides its default branch.
        let mut cfg = repo.load_config()?;
        cfg.branch = Some(branch.to_string());
        repo.save_config(&cfg)?;
    }
    println!("[web] {user} committed to {}/{} ({branch})", c.meta.owner, c.meta.name);
    ok(json!({ "commit": commit_json(&commit) }))
}

async fn branch_create(hub: &Arc<Hub>, c: &RepoCtx, body: &Value) -> R {
    let name = str_of(body, "name");
    if !valid_branch_name(name) {
        return Err(err(400, "invalid branch name (letters, digits, . _ - /)"));
    }
    let _g = hub.write_lock.lock().await;
    if c.repo.branch_tip(name)?.is_some() {
        return Err(err(400, "that branch already exists"));
    }
    let from = body["from"].as_str().map(String::from).unwrap_or(c.repo.current_branch()?);
    let tip = c.repo.branch_tip(&from)?.ok_or_else(|| err(404, "the branch to fork from doesn't exist"))?;
    c.repo.set_branch_tip(name, &tip)?;
    ok(json!({ "ok": true }))
}

async fn merge_post(hub: &Arc<Hub>, c: &RepoCtx, user: &str, body: &Value) -> R {
    let (from, into) = (str_of(body, "from"), str_of(body, "into"));
    let prefer = match body["prefer"].as_str() {
        Some("ours") => Some(Prefer::Ours),
        Some("theirs") => Some(Prefer::Theirs),
        _ => None,
    };
    let _g = hub.write_lock.lock().await;
    let repo = &c.repo;
    let ours = repo.branch_tip(into)?.ok_or_else(|| err(404, "the target branch doesn't exist"))?;
    let theirs = repo.branch_tip(from)?.ok_or_else(|| err(404, "the branch to merge doesn't exist"))?;
    match merge::plan(repo, &ours, &theirs, prefer)? {
        Plan::UpToDate => ok(json!({ "status": "up-to-date" })),
        Plan::FastForward(id) => {
            repo.set_branch_tip(into, &id)?;
            ok(json!({ "status": "fast-forward" }))
        }
        Plan::Merge { files, conflicts } => {
            if !conflicts.is_empty() {
                return Err(ApiError(409, format!("conflicts in: {} — choose which side wins", conflicts.join(", "))));
            }
            let msg = format!("Merge branch '{from}' into '{into}'");
            let commit = repo.build_commit(Some(ours), files, msg, Some(user.to_string()), Some(theirs));
            repo.record_commit(&commit, into)?;
            ok(json!({ "status": "merged", "commit": commit_json(&commit) }))
        }
    }
}

async fn settings(hub: &Arc<Hub>, c: &RepoCtx, body: &Value) -> R {
    let _g = hub.write_lock.lock().await;
    if let Some(b) = body["default_branch"].as_str() {
        if c.repo.branch_tip(b)?.is_none() {
            return Err(err(400, "that branch doesn't exist"));
        }
        let mut cfg = c.repo.load_config()?;
        cfg.branch = Some(b.to_string());
        c.repo.save_config(&cfg)?;
    }
    let meta = hub.update_repo(&c.meta.owner, &c.meta.name, |m| {
        if let Some(d) = body["description"].as_str() {
            m.description = d.chars().take(500).collect();
        }
        if let Some(p) = body["public"].as_bool() {
            m.public = p;
        }
        Ok(())
    })?;
    ok(repo_summary(hub, &meta))
}
