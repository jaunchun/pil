//! The storage engine: the `.pil/` layout, hashing, the object store,
//! commits, snapshots and checkout. Nothing here touches the network.
//!
//! .pil/
//!   config.json        settings, PIN hash, remote info, HEAD pointers
//!   commits/<id>.json  commit metadata (parent, timestamp, path -> hash)
//!   objects/<sha256>   file contents, named by their own hash (deduplicated)

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

pub const PIL_DIR: &str = ".pil";

/// path (always '/'-separated, relative to the repo root) -> SHA-256 of contents
pub type Snapshot = BTreeMap<String, String>;

// ───────────────────────────── data types ─────────────────────────────

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Config {
    /// Set on the host: SHA-256 of the current PIN.
    pub pin_hash: Option<String>,
    /// Set on a client after `pil join`.
    pub remote: Option<Remote>,
    /// Latest local commit.
    pub head: Option<String>,
    /// Client side: random ID that identifies this repo to hosts (made on first connect).
    pub client_id: Option<String>,
    /// Client side: the name the host shows for you (`pil name`).
    pub name: Option<String>,
    /// Last commit we know the host has (what we synced to/from it).
    pub remote_head: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Remote {
    pub addr: String,
    /// We store the PIN's hash, never the PIN itself.
    pub pin_hash: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Commit {
    pub id: String,
    pub parent: Option<String>,
    pub timestamp: u64,
    pub message: String,
    pub files: Snapshot,
}

impl Commit {
    /// The ID is the hash of everything else, so a commit can't be altered
    /// (or corrupted in transit) without its ID changing.
    pub fn compute_id(&self) -> String {
        let bytes = serde_json::to_vec(&(&self.parent, self.timestamp, &self.message, &self.files))
            .expect("commit is always serializable");
        hash_bytes(&bytes)
    }

    /// Check a commit that came from *outside* (the network) before trusting it.
    pub fn validate(&self) -> Result<()> {
        if !is_hash(&self.id) || self.parent.as_deref().is_some_and(|p| !is_hash(p)) {
            bail!("malformed commit id");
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

/// Reject anything that could escape the repo (`..`, absolute paths) or
/// overwrite our own metadata (`.pil/...`). Paths from the network are untrusted!
pub fn validate_rel_path(p: &str) -> Result<()> {
    let path = Path::new(p);
    let mut comps = path.components().peekable();
    if comps.peek().is_none() {
        bail!("empty path in commit");
    }
    for (i, c) in comps.enumerate() {
        match c {
            Component::Normal(name) => {
                if i == 0 && name == PIL_DIR {
                    bail!("refusing path inside {PIL_DIR}: {p}");
                }
            }
            _ => bail!("unsafe path in commit: {p}"),
        }
    }
    Ok(())
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Unix seconds -> "YYYY-MM-DD HH:MM:SS UTC" (Howard Hinnant's civil-date
/// algorithm, so we don't need the chrono crate for one line of output).
pub fn format_utc(ts: u64) -> String {
    let days = (ts / 86_400) as i64;
    let secs = ts % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", secs / 3600, secs % 3600 / 60, secs % 60)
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
        Ok(serde_json::from_str(&text)?)
    }

    pub fn save_config(&self, cfg: &Config) -> Result<()> {
        fs::write(self.config_path(), serde_json::to_string_pretty(cfg)?)?;
        Ok(())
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
        let text = fs::read_to_string(self.commit_path(id)?)
            .with_context(|| format!("commit {} not found", short(id)))?;
        Ok(serde_json::from_str(&text)?)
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

    pub fn head_commit(&self) -> Result<Option<Commit>> {
        match self.load_config()?.head {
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

    // ── snapshots ──

    /// Walk the working directory (skipping `.pil/`) and hash every file.
    /// With `store = true`, also copy contents into the object store.
    pub fn snapshot(&self, store: bool) -> Result<Snapshot> {
        let mut map = Snapshot::new();
        let walker = WalkDir::new(&self.root).into_iter().filter_entry(|e| e.file_name() != PIL_DIR);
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
            let rel = entry.path().strip_prefix(&self.root)?;
            let key = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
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
            let h = hash_bytes(&bytes);
            self.write_object(&h, &bytes)?;
            Ok(h)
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

    /// Snapshot the working directory into a new commit on top of HEAD.
    pub fn create_commit(&self, message: String) -> Result<Commit> {
        let files = self.snapshot(true)?;
        self.commit_from_files(files, message)
    }

    /// Record a commit with the given file map and move HEAD to it.
    pub fn commit_from_files(&self, files: Snapshot, message: String) -> Result<Commit> {
        let mut cfg = self.load_config()?;
        let mut c = Commit { id: String::new(), parent: cfg.head.clone(), timestamp: now(), message, files };
        c.id = c.compute_id();
        self.save_commit(&c)?;
        cfg.head = Some(c.id.clone());
        self.save_config(&cfg)?;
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
