//! pilhub's data: accounts, login tokens, web sessions and repository metadata.
//!
//! On disk (inside the hub's data folder):
//!   hub.json                      accounts (Argon2 hashes), CLI tokens (hashed), repo list
//!   repos/<owner>/<name>/.pil/    each repository: a *bare* pil repo (commits + objects)
//! Web sessions live only in memory, so restarting the hub logs browsers out.

use crate::protocol::random_token;
use crate::repo::{hash_bytes, now, Repo};
use anyhow::{anyhow, bail, Result};
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const SESSION_DAYS: u64 = 7;

#[derive(Serialize, Deserialize, Clone)]
pub struct Account {
    pub username: String,
    pub password_hash: String,
    pub is_admin: bool,
    pub created: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct TokenRec {
    token_hash: String,
    username: String,
    created: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct RepoMeta {
    pub owner: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub public: bool,
    #[serde(default)]
    pub collaborators: Vec<String>,
    pub created: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct Data {
    accounts: Vec<Account>,
    tokens: Vec<TokenRec>,
    repos: Vec<RepoMeta>,
}

/// What a person may do with a repository. Ordered: None < Read < Write < Owner.
#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Debug)]
pub enum Access {
    None,
    Read,
    Write,
    Owner,
}

struct Session {
    user: String,
    expires: Instant,
}

pub struct Hub {
    pub dir: PathBuf,
    pub signup_open: bool,
    pub tcp_port: u16,
    pub web_port: u16,
    /// Held while anything changes a repository (web commit or CLI push).
    pub write_lock: tokio::sync::Mutex<()>,
    data: Mutex<Data>,
    sessions: Mutex<HashMap<String, Session>>,
    /// Verified against when the username doesn't exist, so login timing doesn't reveal valid names.
    dummy_hash: String,
}

pub fn validate_username(s: &str) -> Result<String> {
    let u = s.trim().to_lowercase();
    if u.is_empty() || u.len() > 32 || !u.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        bail!("usernames are 1-32 characters: letters, digits, - and _");
    }
    Ok(u)
}

pub fn validate_repo_name(s: &str) -> Result<String> {
    let n = s.trim();
    if n.is_empty()
        || n.len() > 64
        || n.starts_with('.')
        || !n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        bail!("repository names are 1-64 characters: letters, digits, . _ - (not starting with a dot)");
    }
    Ok(n.to_string())
}

fn hash_password(pw: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(pw.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| anyhow!("hashing failed: {e}"))
}

fn check_password(pw: &str, phc: &str) -> bool {
    PasswordHash::new(phc).ok().map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok()).unwrap_or(false)
}

fn check_new_password(pw: &str) -> Result<()> {
    if pw.chars().count() < 8 {
        bail!("passwords need at least 8 characters");
    }
    if pw.len() > 200 {
        bail!("that password is too long");
    }
    Ok(())
}

impl Hub {
    pub fn open(dir: PathBuf, signup_open: bool, tcp_port: u16, web_port: u16) -> Result<Arc<Hub>> {
        fs::create_dir_all(dir.join("repos"))?;
        let data = match fs::read_to_string(dir.join("hub.json")) {
            Ok(t) => serde_json::from_str(&t)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(e.into()),
        };
        Ok(Arc::new(Hub {
            dir,
            signup_open,
            tcp_port,
            web_port,
            write_lock: tokio::sync::Mutex::new(()),
            data: Mutex::new(data),
            sessions: Mutex::new(HashMap::new()),
            dummy_hash: hash_password("not-a-real-password")?,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, d: &Data) -> Result<()> {
        let path = self.dir.join("hub.json");
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_string_pretty(d)?)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    // ── accounts ──

    pub fn account_count(&self) -> usize {
        self.lock().accounts.len()
    }

    /// New accounts are allowed while sign-up is open — and always for the very first one.
    pub fn can_register(&self) -> bool {
        self.signup_open || self.account_count() == 0
    }

    pub fn account(&self, username: &str) -> Option<Account> {
        let u = username.trim().to_lowercase();
        self.lock().accounts.iter().find(|a| a.username == u).cloned()
    }

    pub fn is_admin(&self, username: &str) -> bool {
        self.account(username).map(|a| a.is_admin).unwrap_or(false)
    }

    /// Create an account. The first one becomes the admin.
    pub async fn register(&self, username: &str, password: &str) -> Result<Account> {
        let username = validate_username(username)?;
        check_new_password(password)?;
        if !self.can_register() {
            bail!("sign-ups are closed on this hub");
        }
        if self.account(&username).is_some() {
            bail!("that username is taken");
        }
        let pw = password.to_string();
        let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await??; // Argon2 is slow on purpose
        let mut d = self.lock();
        if d.accounts.iter().any(|a| a.username == username) {
            bail!("that username is taken");
        }
        let acc = Account { username, password_hash: hash, is_admin: d.accounts.is_empty(), created: now() };
        d.accounts.push(acc.clone());
        self.save(&d)?;
        Ok(acc)
    }

    pub async fn verify(&self, username: &str, password: &str) -> bool {
        let phc = self.account(username).map(|a| a.password_hash);
        let known = phc.is_some();
        let phc = phc.unwrap_or_else(|| self.dummy_hash.clone());
        let pw = password.to_string();
        let ok = tokio::task::spawn_blocking(move || check_password(&pw, &phc)).await.unwrap_or(false);
        ok && known
    }

    pub async fn change_password(&self, username: &str, old: &str, new: &str) -> Result<()> {
        check_new_password(new)?;
        if !self.verify(username, old).await {
            bail!("the current password is wrong");
        }
        let pw = new.to_string();
        let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await??;
        let mut d = self.lock();
        let u = username.trim().to_lowercase();
        if let Some(a) = d.accounts.iter_mut().find(|a| a.username == u) {
            a.password_hash = hash;
        }
        // A changed password signs out every CLI login.
        d.tokens.retain(|t| t.username != u);
        self.save(&d)?;
        Ok(())
    }

    // ── CLI tokens (`pil login`) ──

    pub fn create_token(&self, username: &str) -> Result<String> {
        let token = random_token();
        let mut d = self.lock();
        d.tokens.push(TokenRec {
            token_hash: hash_bytes(token.as_bytes()),
            username: username.trim().to_lowercase(),
            created: now(),
        });
        self.save(&d)?;
        Ok(token)
    }

    pub fn user_for_token(&self, token: &str) -> Option<String> {
        let h = hash_bytes(token.as_bytes());
        let d = self.lock();
        let rec = d.tokens.iter().find(|t| t.token_hash == h)?;
        d.accounts.iter().find(|a| a.username == rec.username).map(|a| a.username.clone())
    }

    // ── web sessions ──

    pub fn create_session(&self, username: &str) -> String {
        let token = random_token();
        let mut s = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let nowi = Instant::now();
        s.retain(|_, v| v.expires > nowi); // forget expired sessions
        s.insert(
            token.clone(),
            Session { user: username.to_string(), expires: nowi + Duration::from_secs(SESSION_DAYS * 86_400) },
        );
        token
    }

    pub fn session_user(&self, token: &str) -> Option<String> {
        let s = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        s.get(token).filter(|v| v.expires > Instant::now()).map(|v| v.user.clone())
    }

    pub fn end_session(&self, token: &str) {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(token);
    }

    // ── repositories ──

    pub fn repo_dir(&self, owner: &str, name: &str) -> PathBuf {
        self.dir.join("repos").join(owner).join(name)
    }

    pub fn open_repo(&self, meta: &RepoMeta) -> Result<Repo> {
        Repo::open_exact(&self.repo_dir(&meta.owner, &meta.name))
    }

    pub fn find_repo(&self, owner: &str, name: &str) -> Option<RepoMeta> {
        let (o, n) = (owner.to_lowercase(), name.to_lowercase());
        self.lock().repos.iter().find(|r| r.owner == o && r.name.to_lowercase() == n).cloned()
    }

    pub fn access(&self, meta: &RepoMeta, user: Option<&str>) -> Access {
        match user {
            Some(u) if meta.owner == u || self.is_admin(u) => Access::Owner,
            Some(u) if meta.collaborators.iter().any(|c| c == u) => Access::Write,
            _ if meta.public => Access::Read,
            _ => Access::None,
        }
    }

    /// Repositories `viewer` is allowed to see, newest first.
    pub fn list_repos(&self, viewer: Option<&str>) -> Vec<RepoMeta> {
        let all: Vec<RepoMeta> = self.lock().repos.clone();
        let mut v: Vec<RepoMeta> = all.into_iter().filter(|r| self.access(r, viewer) != Access::None).collect();
        v.sort_by(|a, b| b.created.cmp(&a.created));
        v
    }

    pub fn create_repo(&self, owner: &str, name: &str, description: &str, public: bool) -> Result<RepoMeta> {
        let name = validate_repo_name(name)?;
        let mut d = self.lock();
        if d.repos.iter().any(|r| r.owner == owner && r.name.to_lowercase() == name.to_lowercase()) {
            bail!("you already have a repository called {name}");
        }
        let dir = self.repo_dir(owner, &name);
        fs::create_dir_all(&dir)?;
        Repo::init(&dir)?;
        let meta = RepoMeta {
            owner: owner.to_string(),
            name,
            description: description.chars().take(500).collect(),
            public,
            collaborators: vec![],
            created: now(),
        };
        d.repos.push(meta.clone());
        self.save(&d)?;
        Ok(meta)
    }

    pub fn update_repo(&self, owner: &str, name: &str, f: impl FnOnce(&mut RepoMeta) -> Result<()>) -> Result<RepoMeta> {
        let mut d = self.lock();
        let r = d.repos.iter_mut().find(|r| r.owner == owner && r.name == name).ok_or_else(|| anyhow!("repository not found"))?;
        f(r)?;
        let out = r.clone();
        self.save(&d)?;
        Ok(out)
    }

    pub fn delete_repo(&self, owner: &str, name: &str) -> Result<()> {
        let mut d = self.lock();
        d.repos.retain(|r| !(r.owner == owner && r.name == name));
        self.save(&d)?;
        let dir = self.repo_dir(owner, name);
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }
}
