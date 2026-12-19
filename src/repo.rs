//! The storage engine: the `.pil/` layout, hashing, the object store, commits,
//! branches, snapshots and checkout. Nothing here touches the network.
//!
//! .pil/
//!   config.json        settings; branch tips; remote info (see `Config`)
//!   commits/<id>.json  commit metadata (parent, author, timestamp, path -> hash)
//!   objects/<sha256>   file contents, named by their own hash (deduplicated)
//!
//! A *bare* repository (what pilhub stores on the server) is exactly the same
//! thing without a working directory: only the `.pil/` folder exists.

use crate::ignore::Ignore;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

pub const PIL_DIR: &str = ".pil";
pub const DEFAULT_BRANCH: &str = "main";

/// path (always '/'-separated, relative to the repo root) -> SHA-256 of contents
pub type Snapshot = BTreeMap<String, String>;

// ───────────────────────────── data types ─────────────────────────────

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Config {
    /// Set on a LAN host: SHA-256 of the current PIN.
    pub pin_hash: Option<String>,
    /// Set after `pil join`: a LAN host reached with a code.
    pub remote: Option<Remote>,
    /// Set after `pil clone` / `pil link`: a repository on a pilhub server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<HubRemote>,
    /// The branch the working directory is on (None means "main").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Branch name -> tip commit ID.
    #[serde(default)]
    pub branches: BTreeMap<String, String>,
    /// Branch name -> the tip the remote is known to have (what we last synced).
    #[serde(default)]
    pub remote_tips: BTreeMap<String, String>,
    /// Client side: random ID that identifies this repo to LAN hosts.
    pub client_id: Option<String>,
    /// Client side: the name shown to a LAN host (`pil name`) and used as commit author.
    pub name: Option<String>,
    // Single-branch fields from pil 0.1/0.2. Migrated into the maps above on load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_head: Option<String>,
}

impl Config {
    pub fn current_branch(&self) -> String {
        self.branch.clone().unwrap_or_else(|| DEFAULT_BRANCH.to_string())
    }
    /// Tip of the current branch.
    pub fn head(&self) -> Option<String> {
        self.branches.get(&self.current_branch()).cloned()
    }
    /// What the remote is known to have for the current branch.
    pub fn remote_tip(&self) -> Option<String> {
        self.remote_tips.get(&self.current_branch()).cloned()
    }
    fn migrate(&mut self) {
        if let Some(h) = self.head.take() {
            self.branches.entry(DEFAULT_BRANCH.to_string()).or_insert(h);
        }
        if let Some(r) = self.remote_head.take() {
            self.remote_tips.entry(DEFAULT_BRANCH.to_string()).or_insert(r);
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Remote {
    pub addr: String,
    /// We store the PIN's hash, never the PIN itself.
    pub pin_hash: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct HubRemote {
    /// Address of the hub's pil port, e.g. 192.168.1.5:7878
    pub addr: String,
    /// "owner/name"
    pub repo: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Commit {
    pub id: String,
    pub parent: Option<String>,
    pub timestamp: u64,
    pub message: String,
    pub files: Snapshot,
    /// Who made it (self-reported by the client; pilhub web edits use the account name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Set on merge commits: the tip of the branch that was merged in. Informational
    /// only (history stays a straight line through `parent`), shown in graphs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<String>,
}

impl Commit {
    /// The ID is the hash of everything else, so a commit can't be altered
    /// (or corrupted in transit) without its ID changing.
    /// Commits made before authors/merges existed keep their old hash recipe,
    /// so repositories from pil 0.1/0.2 stay valid.
    pub fn compute_id(&self) -> String {
        let bytes = if self.author.is_none() && self.merged.is_none() {
            serde_json::to_vec(&(&self.parent, self.timestamp, &self.message, &self.files))
        } else {
            serde_json::to_vec(&(&self.parent, self.timestamp, &self.message, &self.files, &self.author, &self.merged))
        }
        .expect("commit is always serializable");
        hash_bytes(&bytes)
    }

    /// Check a commit that came from *outside* (the network) before trusting it.
    pub fn validate(&self) -> Result<()> {
        let bad_hash = |h: &Option<String>| h.as_deref().is_some_and(|p| !is_hash(p));
        if !is_hash(&self.id) || bad_hash(&self.parent) || bad_hash(&self.merged) {
            bail!("malformed commit id");
        }
        if let Some(a) = &self.author {
            if a.chars().count() > 64 || a.chars().any(|c| c.is_control()) {
                bail!("malformed author name");
            }
        }
        if self.id != self.compute_id() {
            bail!("commit {} failed its integrity check", short(&self.id));
        }
        for (path, hash) in &self.files {
            validate_rel_path(path)?;
            if !is_hash(hash) {
                bail!("malformed object hash for {path}");
            }
        }
        Ok(())
    }

    pub fn first_line(&self) -> &str {
        self.message.lines().next().unwrap_or("")
    }
}

/// Check that `commits` (oldest first) form an unbroken chain starting at `base`.
pub fn verify_chain(commits: &[Commit], base: Option<&str>) -> Result<()> {
    let mut prev = base.map(str::to_owned);
    for c in commits {
        c.validate()?;
        if c.parent != prev {
            bail!("commit {} does not follow the expected parent", short(&c.id));
        }
        prev = Some(c.id.clone());
    }
    Ok(())
}

#[derive(Default)]
pub struct Changes {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.modified.is_empty() && self.deleted.is_empty()
    }
}

// ───────────────────────────── helpers ─────────────────────────────

pub fn hash_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Hash a file by streaming it, so huge files don't have to fit in memory.
pub fn hash_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

/// A valid hash/ID is exactly 64 lowercase hex characters. We check this
/// before using any externally supplied string in a file path.
pub fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// Branch names: 1-60 characters of letters, digits, `.` `_` `-` `/`, no `..`,
/// no leading `-`/`.`/`/` and no trailing `/`/`.`.
pub fn valid_branch_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 60
        && !matches!(s.chars().next(), Some('-' | '.' | '/'))
        && !matches!(s.chars().last(), Some('/' | '.'))
        && !s.contains("..")
        && !s.contains("//")
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'))
}

/// Reject anything that could escape the repo (`..`, absolute paths) or
/// overwrite our own metadata (`.pil/...`). Paths from the network are untrusted!
pub fn validate_rel_path(p: &str) -> Result<()> {
    let path = Path::new(p);
    let mut comps = path.components().peekable();
    if comps.peek().is_none() {
        bail!("empty path");
    }
    for (i, c) in comps.enumerate() {
        match c {
            Component::Normal(name) => {
                if i == 0 && name == PIL_DIR {
                    bail!("refusing path inside {PIL_DIR}: {p}");
                }
            }
            _ => bail!("unsafe path: {p}"),
        }
    }
    if p.contains('\\') {
        bail!("use '/' as the path separator: {p}");
    }
    Ok(())
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Days since 1970-01-01 -> (year, month, day). Howard Hinnant's civil-date
/// algorithm, so we don't need the chrono crate.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

/// Day number -> "YYYY-MM-DD".
pub fn format_date(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Unix seconds -> "YYYY-MM-DD HH:MM:SS UTC".
pub fn format_utc(ts: u64) -> String {
    let secs = ts % 86_400;
    format!("{} {:02}:{:02}:{:02} UTC", format_date((ts / 86_400) as i64), secs / 3600, secs % 3600 / 60, secs % 60)
}

fn slashed(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

// ───────────────────────────── the repo ─────────────────────────────

#[derive(Clone)]
pub struct Repo {
    root: PathBuf,
}

impl Repo {
    /// `pil init`: create the `.pil/` skeleton.
    pub fn init(dir: &Path) -> Result<Repo> {
        let pil = dir.join(PIL_DIR);
        if pil.exists() {
            bail!("already a pil repository ({})", pil.display());
        }
        fs::create_dir_all(pil.join("commits"))?;
        fs::create_dir_all(pil.join("objects"))?;
        let repo = Repo { root: dir.to_path_buf() };
        repo.save_config(&Config::default())?;
        Ok(repo)
    }

    /// Open the repo in the current folder. We deliberately do NOT search parent
    /// folders (unlike git): a stray .pil higher up would make pil scan, copy and
    /// serve far more than you meant to.
    pub fn open() -> Result<Repo> {
        Repo::open_exact(&std::env::current_dir()?)
            .map_err(|_| anyhow!("no .pil folder here — run `pil init` in this folder first"))
    }

    /// Open the repo in exactly this folder (never searches parent folders).
    pub fn open_exact(dir: &Path) -> Result<Repo> {
        if dir.join(PIL_DIR).is_dir() {
            Ok(Repo { root: dir.to_path_buf() })
        } else {
            bail!("no {PIL_DIR} folder in {}", dir.display())
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    // ── config ──

    fn config_path(&self) -> PathBuf {
        self.root.join(PIL_DIR).join("config.json")
    }

    pub fn load_config(&self) -> Result<Config> {
        let text = fs::read_to_string(self.config_path()).context("reading .pil/config.json")?;
        let mut cfg: Config = serde_json::from_str(&text)?;
        cfg.migrate();
        Ok(cfg)
    }

    pub fn save_config(&self, cfg: &Config) -> Result<()> {
        let tmp = self.config_path().with_extension("tmp");
        fs::write(&tmp, serde_json::to_string_pretty(cfg)?)?;
        fs::rename(&tmp, self.config_path())?;
        Ok(())
    }

    // ── branches ──

    pub fn current_branch(&self) -> Result<String> {
        Ok(self.load_config()?.current_branch())
    }

    pub fn branch_tip(&self, name: &str) -> Result<Option<String>> {
        Ok(self.load_config()?.branches.get(name).cloned())
    }

    pub fn branches(&self) -> Result<BTreeMap<String, String>> {
        Ok(self.load_config()?.branches)
    }

    pub fn delete_branch(&self, name: &str) -> Result<()> {
        let mut cfg = self.load_config()?;
        cfg.branches.remove(name);
        cfg.remote_tips.remove(name);
        self.save_config(&cfg)
    }

    pub fn set_branch_tip(&self, name: &str, id: &str) -> Result<()> {
        let mut cfg = self.load_config()?;
        cfg.branches.insert(name.to_string(), id.to_string());
        self.save_config(&cfg)
    }

    // ── object store (content-addressable) ──

    fn object_path(&self, hash: &str) -> Result<PathBuf> {
        if !is_hash(hash) {
            bail!("invalid object hash");
        }
        Ok(self.root.join(PIL_DIR).join("objects").join(hash))
    }

    pub fn has_object(&self, hash: &str) -> bool {
        self.object_path(hash).map(|p| p.exists()).unwrap_or(false)
    }

    pub fn read_object(&self, hash: &str) -> Result<Vec<u8>> {
        fs::read(self.object_path(hash)?).with_context(|| format!("object {} is missing", short(hash)))
    }

    pub fn object_size(&self, hash: &str) -> u64 {
        self.object_path(hash).ok().and_then(|p| fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0)
    }

    /// Store bytes under their hash, verifying that the hash really matches.
    /// Identical content is only ever stored once.
    pub fn write_object(&self, hash: &str, bytes: &[u8]) -> Result<()> {
        if hash_bytes(bytes) != hash {
            bail!("object {} does not match its hash", short(hash));
        }
        let dest = self.object_path(hash)?;
        if dest.exists() {
            return Ok(()); // dedup!
        }
        // Write to a temp name, then rename: a crash never leaves a half-written object.
        let tmp = dest.with_extension("tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &dest)?;
        Ok(())
    }

    /// Hash + store in one go; returns the hash.
    pub fn store_bytes(&self, bytes: &[u8]) -> Result<String> {
        let h = hash_bytes(bytes);
        self.write_object(&h, bytes)?;
        Ok(h)
    }

    // ── commits ──

    fn commit_path(&self, id: &str) -> Result<PathBuf> {
        if !is_hash(id) {
            bail!("invalid commit id");
        }
        Ok(self.root.join(PIL_DIR).join("commits").join(format!("{id}.json")))
    }

    pub fn save_commit(&self, c: &Commit) -> Result<()> {
        fs::write(self.commit_path(&c.id)?, serde_json::to_string_pretty(c)?)?;
        Ok(())
    }

    pub fn load_commit(&self, id: &str) -> Result<Commit> {
        let text = fs::read_to_string(self.commit_path(id)?).with_context(|| format!("commit {} not found", short(id)))?;
        Ok(serde_json::from_str(&text)?)
    }

    pub fn commit_exists(&self, id: &str) -> bool {
        self.commit_path(id).map(|p| p.exists()).unwrap_or(false)
    }

    /// Every commit in the repository (all branches), in no particular order.
    pub fn all_commits(&self) -> Result<Vec<Commit>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.root.join(PIL_DIR).join("commits"))? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path) {
                if let Ok(c) = serde_json::from_str::<Commit>(&text) {
                    out.push(c);
                }
            }
        }
        Ok(out)
    }

    /// Expand a user-typed prefix like "a1b2" into a full commit ID.
    pub fn resolve_id(&self, prefix: &str) -> Result<String> {
        let prefix = prefix.to_lowercase();
        if prefix.len() < 4 {
            bail!("give at least 4 characters of the commit ID");
        }
        let mut found = Vec::new();
        for entry in fs::read_dir(self.root.join(PIL_DIR).join("commits"))? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if let Some(id) = name.strip_suffix(".json") {
                if id.starts_with(&prefix) {
                    found.push(id.to_owned());
                }
            }
        }
        match found.len() {
            0 => Err(anyhow!("no commit starts with '{prefix}'")),
            1 => Ok(found.remove(0)),
            _ => Err(anyhow!("'{prefix}' is ambiguous — type more characters")),
        }
    }

    /// A branch name or a commit-ID prefix -> a full commit ID.
    pub fn resolve_ref(&self, name: &str) -> Result<String> {
        if let Some(tip) = self.branch_tip(name)? {
            return Ok(tip);
        }
        self.resolve_id(name)
    }

    pub fn head_commit(&self) -> Result<Option<Commit>> {
        match self.load_config()?.head() {
            Some(id) => Ok(Some(self.load_commit(&id)?)),
            None => Ok(None),
        }
    }

    /// Walk parent links from `from` back to (but not including) `stop`.
    /// Returns commits oldest-first. Errors if `stop` isn't on the path,
    /// which means the two histories have diverged.
    pub fn chain(&self, from: Option<&str>, stop: Option<&str>) -> Result<Vec<Commit>> {
        let mut out = Vec::new();
        let mut cur = from.map(str::to_owned);
        while let Some(id) = cur {
            if Some(id.as_str()) == stop {
                out.reverse();
                return Ok(out);
            }
            let c = self.load_commit(&id)?;
            cur = c.parent.clone();
            out.push(c);
        }
        if stop.is_some() {
            bail!("histories have diverged (the other side is not an ancestor)");
        }
        out.reverse();
        Ok(out)
    }

    /// `id` and everything it includes: its parents, plus (for merge commits)
    /// the branch tip that was merged in and *its* history. Following the merge
    /// link is what lets us recognise "already merged" and pick a good merge base.
    pub fn ancestors(&self, id: &str) -> Result<HashSet<String>> {
        let mut set = HashSet::new();
        let mut stack = vec![id.to_string()];
        while let Some(c) = stack.pop() {
            if !set.insert(c.clone()) {
                continue;
            }
            let commit = self.load_commit(&c)?;
            stack.extend(commit.parent);
            if let Some(m) = commit.merged {
                if self.commit_exists(&m) {
                    stack.push(m);
                }
            }
        }
        Ok(set)
    }

    /// The best commit that both `a` and `b` include: a common ancestor that is
    /// not itself an ancestor of another common ancestor (newest wins a tie).
    pub fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>> {
        let of_b = self.ancestors(b)?;
        let common: HashSet<String> = self.ancestors(a)?.into_iter().filter(|c| of_b.contains(c)).collect();
        let mut shadowed: HashSet<String> = HashSet::new();
        for c in &common {
            for anc in self.ancestors(c)? {
                if anc != *c {
                    shadowed.insert(anc);
                }
            }
        }
        let mut best: Option<Commit> = None;
        for c in common.iter().filter(|c| !shadowed.contains(*c)) {
            let commit = self.load_commit(c)?;
            if best.as_ref().map_or(true, |b| commit.timestamp > b.timestamp) {
                best = Some(commit);
            }
        }
        Ok(best.map(|c| c.id))
    }

    /// Build a commit object (no I/O, nothing is saved yet).
    pub fn build_commit(
        &self,
        parent: Option<String>,
        files: Snapshot,
        message: String,
        author: Option<String>,
        merged: Option<String>,
    ) -> Commit {
        let mut c = Commit { id: String::new(), parent, timestamp: now(), message, files, author, merged };
        c.id = c.compute_id();
        c
    }

    /// Save a commit and point `branch` at it.
    pub fn record_commit(&self, c: &Commit, branch: &str) -> Result<()> {
        self.save_commit(c)?;
        self.set_branch_tip(branch, &c.id)
    }

    // ── snapshots ──

    /// Walk the working directory (skipping `.pil/` and anything in `.pilignore`)
    /// and hash every file. With `store = true`, also copy contents into the object store.
    pub fn snapshot(&self, store: bool) -> Result<Snapshot> {
        let mut map = Snapshot::new();
        let ignore = Ignore::load(&self.root);
        let walker = WalkDir::new(&self.root).into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_name() == PIL_DIR {
                return false;
            }
            match e.path().strip_prefix(&self.root) {
                Ok(rel) => !ignore.is_ignored(&slashed(rel), e.file_type().is_dir()),
                Err(_) => true,
            }
        });
        for entry in walker {
            // Locked or permission-denied things shouldn't kill the whole scan.
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("warning: skipping unreadable entry: {e}");
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue; // directories are implied by file paths; symlinks are skipped
            }
            let key = slashed(entry.path().strip_prefix(&self.root)?);
            match self.hash_for_snapshot(entry.path(), store) {
                Ok(hash) => {
                    map.insert(key, hash);
                }
                Err(e) => eprintln!("warning: skipping {}: {e:#}", entry.path().display()),
            }
        }
        Ok(map)
    }

    fn hash_for_snapshot(&self, path: &Path, store: bool) -> Result<String> {
        if store {
            let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            self.store_bytes(&bytes)
        } else {
            hash_file(path)
        }
    }

    /// `pil status`: compare the working directory against HEAD.
    pub fn changes(&self) -> Result<Changes> {
        let old = self.head_commit()?.map(|c| c.files).unwrap_or_default();
        let new = self.snapshot(false)?;
        let mut ch = Changes::default();
        for (path, hash) in &new {
            match old.get(path) {
                None => ch.added.push(path.clone()),
                Some(h) if h != hash => ch.modified.push(path.clone()),
                _ => {}
            }
        }
        for path in old.keys() {
            if !new.contains_key(path) {
                ch.deleted.push(path.clone());
            }
        }
        Ok(ch)
    }

    /// Snapshot the working directory into a new commit on top of the current branch.
    pub fn create_commit(&self, message: String, author: Option<String>) -> Result<Commit> {
        let files = self.snapshot(true)?;
        self.commit_from_files(files, message, author, None)
    }

    /// Record a commit with the given file map on the current branch.
    pub fn commit_from_files(
        &self,
        files: Snapshot,
        message: String,
        author: Option<String>,
        merged: Option<String>,
    ) -> Result<Commit> {
        let cfg = self.load_config()?;
        let c = self.build_commit(cfg.head(), files, message, author, merged);
        self.record_commit(&c, &cfg.current_branch())?;
        Ok(c)
    }

    /// Make the working directory match `target`.
    /// Only files tracked by the *current* HEAD are ever deleted, so untracked
    /// files are left alone. Call this *before* moving HEAD.
    pub fn checkout(&self, target: &Commit) -> Result<()> {
        // Validate everything first so we never half-apply a bad commit.
        for path in target.files.keys() {
            validate_rel_path(path)?;
        }
        for hash in target.files.values() {
            if !self.has_object(hash) {
                bail!("missing object {} — cannot check out", short(hash));
            }
        }
        if let Some(cur) = self.head_commit()? {
            for path in cur.files.keys().filter(|p| !target.files.contains_key(*p)) {
                let p = self.root.join(path);
                if p.is_file() {
                    fs::remove_file(&p)?;
                    prune_empty_dirs(p.parent(), &self.root);
                }
            }
        }
        for (path, hash) in &target.files {
            let dest = self.root.join(path);
            if dest.is_file() && hash_file(&dest)? == *hash {
                continue; // already correct, skip the write
            }
            if let Some(dir) = dest.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(&dest, self.read_object(hash)?)?;
        }
        Ok(())
    }
}

/// After deleting a file, remove its now-empty parent folders (stopping at the root).
fn prune_empty_dirs(mut dir: Option<&Path>, root: &Path) {
    while let Some(d) = dir {
        if d == root || fs::remove_dir(d).is_err() {
            break; // not empty (or the root) — stop
        }
        dir = d.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway repository in the system temp folder, removed when dropped.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new() -> (Tmp, Repo) {
            let dir = std::env::temp_dir().join(format!(
                "pil-unit-{}-{}",
                std::process::id(),
                now() % 1_000_000 + rand::random::<u32>() as u64
            ));
            fs::create_dir_all(&dir).unwrap();
            let repo = Repo::init(&dir).unwrap();
            (Tmp(dir), repo)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn commit(repo: &Repo, branch: &str, parent: Option<&str>, file: &str, ts: u64, merged: Option<&str>) -> Commit {
        let h = repo.store_bytes(file.as_bytes()).unwrap();
        let mut c = repo.build_commit(
            parent.map(String::from),
            [(format!("{file}.txt"), h)].into(),
            file.into(),
            Some("t".into()),
            merged.map(String::from),
        );
        c.timestamp = ts; // control time so the test is deterministic
        c.id = c.compute_id();
        repo.record_commit(&c, branch).unwrap();
        c
    }

    #[test]
    fn old_commits_keep_their_ids_and_new_ones_validate() {
        let c = Commit {
            id: String::new(),
            parent: None,
            timestamp: 5,
            message: "m".into(),
            files: Snapshot::new(),
            author: None,
            merged: None,
        };
        // The legacy recipe: sha256 of [parent, timestamp, message, files] as JSON.
        assert_eq!(c.compute_id(), hash_bytes(br#"[null,5,"m",{}]"#));
        let mut c = c;
        c.author = Some("alice".into());
        c.id = c.compute_id();
        assert!(c.validate().is_ok());
        c.message = "tampered".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn config_migrates_single_branch_format() {
        let (_t, repo) = Tmp::new();
        let id = "a".repeat(64);
        fs::write(repo.config_path(), format!(r#"{{"pin_hash":null,"remote":null,"head":"{id}","remote_head":"{id}"}}"#))
            .unwrap();
        let cfg = repo.load_config().unwrap();
        assert_eq!(cfg.head(), Some(id.clone()));
        assert_eq!(cfg.remote_tip(), Some(id));
        assert!(cfg.head.is_none());
    }

    #[test]
    fn merge_links_count_as_history() {
        let (_t, repo) = Tmp::new();
        let a = commit(&repo, "main", None, "a", 1, None);
        let f1 = commit(&repo, "feature", Some(&a.id), "f1", 2, None);
        let m1 = commit(&repo, "main", Some(&a.id), "m1", 3, None);
        let merge = commit(&repo, "main", Some(&m1.id), "merge", 4, Some(&f1.id));
        let f2 = commit(&repo, "feature", Some(&f1.id), "f2", 5, None);
        // f1 is part of main now (through the merge link)...
        assert!(repo.ancestors(&merge.id).unwrap().contains(&f1.id));
        // ...so the base between main and feature's new tip is f1, not the old fork point `a`.
        assert_eq!(repo.merge_base(&merge.id, &f2.id).unwrap(), Some(f1.id.clone()));
        // The linear `chain` used for syncing ignores merge links.
        assert_eq!(repo.chain(Some(&merge.id), None).unwrap().len(), 3);
    }

    #[test]
    fn branch_names_and_paths() {
        assert!(valid_branch_name("feature/login-2"));
        for bad in ["", "-x", ".x", "a..b", "a//b", "a b", "x/", "x."] {
            assert!(!valid_branch_name(bad), "{bad:?}");
        }
        assert!(validate_rel_path("a/b.txt").is_ok());
        for bad in ["", "../x", "/abs", ".pil/config.json", "a\\b"] {
            assert!(validate_rel_path(bad).is_err(), "{bad:?}");
        }
    }
}
