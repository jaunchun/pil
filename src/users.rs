//! The host's user registry (`.pil/users.json`): who has connected, whether they
//! are allowed in, and what to call them. The running host and `pil um` are
//! separate processes, so they share state through this file.

use crate::repo::{now, Repo, PIL_DIR};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum AccessMode {
    /// Everyone who knows the code is let in
    #[default]
    Auto,
    /// Newcomers wait until the host approves them
    Manual,
}

impl AccessMode {
    pub fn describe(self) -> &'static str {
        match self {
            AccessMode::Auto => "auto (anyone with the code gets in)",
            AccessMode::Manual => "manual (you approve newcomers with `pil um`)",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    Approved,
    Blocked,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Approved => "approved",
            Status::Blocked => "blocked",
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct User {
    /// Random ID the client generated once (stored in its config.json).
    pub id: String,
    /// The name the user chose for themselves (`pil name`).
    pub name: Option<String>,
    /// A name the host gave them (`pil um rename`); wins over `name`.
    pub alias: Option<String>,
    pub status: Status,
    pub first_seen: u64,
    pub last_seen: u64,
}

impl User {
    pub fn display(&self) -> &str {
        self.alias.as_deref().or(self.name.as_deref()).unwrap_or("(unnamed)")
    }
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(6)]
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct Registry {
    #[serde(default)]
    pub mode: AccessMode,
    #[serde(default)]
    pub users: Vec<User>,
}

/// Several connections (tasks) may write the registry at once.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

fn path(repo: &Repo) -> PathBuf {
    repo.root().join(PIL_DIR).join("users.json")
}

impl Registry {
    pub fn load(repo: &Repo) -> Result<Registry> {
        match fs::read_to_string(path(repo)) {
            Ok(text) => Ok(serde_json::from_str(&text).context("reading .pil/users.json")?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Registry::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, repo: &Repo) -> Result<()> {
        let dest = path(repo);
        let tmp = dest.with_extension("tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        fs::rename(&tmp, &dest)?; // atomic swap: readers never see half a file
        Ok(())
    }

    /// Load the *latest* file, apply a change, save. If `f` fails, nothing is saved.
    pub fn update<T>(repo: &Repo, f: impl FnOnce(&mut Registry) -> Result<T>) -> Result<T> {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut reg = Registry::load(repo)?;
        let out = f(&mut reg)?;
        reg.save(repo)?;
        Ok(out)
    }

    /// Find a user by name/alias (any case) or by the start of their ID.
    pub fn find(&self, who: &str) -> Result<usize> {
        let w = who.trim().to_lowercase();
        let by_name: Vec<usize> = (0..self.users.len())
            .filter(|&i| {
                let u = &self.users[i];
                [u.alias.as_deref(), u.name.as_deref()].into_iter().flatten().any(|n| n.to_lowercase() == w)
            })
            .collect();
        match by_name.len() {
            1 => return Ok(by_name[0]),
            0 => {}
            _ => bail!("more than one user is called '{who}' — use their ID instead (see `pil um`)"),
        }
        // A unique start of a name also works: "ali" finds "Alice Cooper".
        let by_prefix: Vec<usize> = (0..self.users.len())
            .filter(|&i| {
                let u = &self.users[i];
                [u.alias.as_deref(), u.name.as_deref()].into_iter().flatten().any(|n| n.to_lowercase().starts_with(&w))
            })
            .collect();
        if by_prefix.len() == 1 {
            return Ok(by_prefix[0]);
        }
        if w.len() < 3 {
            bail!("no single user matches '{who}'");
        }
        let by_id: Vec<usize> = (0..self.users.len()).filter(|&i| self.users[i].id.starts_with(&w)).collect();
        match by_id.len() {
            1 => Ok(by_id[0]),
            0 => Err(anyhow!("no user matches '{who}'")),
            _ => Err(anyhow!("'{who}' matches several IDs — type more characters")),
        }
    }
}

/// What the host decided when someone with the right code connected.
pub struct Admission {
    pub status: Status,
    pub display: String,
    pub is_new: bool,
}

/// Look the user up (registering them on first contact) and refresh their name / last-seen.
pub fn admit(repo: &Repo, id: &str, reported_name: Option<String>) -> Result<Admission> {
    Registry::update(repo, |reg| {
        let now = now();
        if let Some(u) = reg.users.iter_mut().find(|u| u.id == id) {
            u.last_seen = now;
            if reported_name.is_some() {
                u.name = reported_name.clone();
            }
            return Ok(Admission { status: u.status, display: u.display().to_owned(), is_new: false });
        }
        let status = if reg.mode == AccessMode::Auto { Status::Approved } else { Status::Pending };
        let user = User { id: id.to_owned(), name: reported_name.clone(), alias: None, status, first_seen: now, last_seen: now };
        let display = user.display().to_owned();
        reg.users.push(user);
        Ok(Admission { status, display, is_new: true })
    })
}

/// Current status of a user (used while they wait for approval).
pub fn status_of(repo: &Repo, id: &str) -> Option<Status> {
    Registry::load(repo).ok()?.users.iter().find(|u| u.id == id).map(|u| u.status)
}
