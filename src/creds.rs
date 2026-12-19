//! Saved pilhub logins (`pil login`), kept per user — NOT inside any repository.
//!   Windows: %APPDATA%\pil\credentials.json
//!   Linux/macOS: $XDG_CONFIG_HOME/pil/credentials.json or ~/.config/pil/credentials.json
//! The file holds a login *token* (not your password) per hub address.

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
pub struct Cred {
    pub username: String,
    pub token: String,
}

type Store = BTreeMap<String, Cred>;

fn path() -> Result<PathBuf> {
    let dir = if let Some(appdata) = std::env::var_os("APPDATA") {
        PathBuf::from(appdata).join("pil")
    } else if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        PathBuf::from(xdg).join("pil")
    } else if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        PathBuf::from(home).join(".config").join("pil")
    } else {
        return Err(anyhow!("cannot find a place to store logins (no APPDATA/HOME)"));
    };
    Ok(dir.join("credentials.json"))
}

fn read() -> Result<Store> {
    match fs::read_to_string(path()?) {
        Ok(text) => Ok(serde_json::from_str(&text).context("reading credentials.json")?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::new()),
        Err(e) => Err(e.into()),
    }
}

fn write(store: &Store) -> Result<()> {
    let p = path()?;
    fs::create_dir_all(p.parent().expect("has a parent"))?;
    fs::write(&p, serde_json::to_string_pretty(store)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600))?; // only you can read the tokens
    }
    Ok(())
}

pub fn load(hub: &str) -> Result<Option<Cred>> {
    Ok(read()?.get(hub).cloned())
}

pub fn all() -> Result<Store> {
    read()
}

pub fn save(hub: &str, cred: Cred) -> Result<()> {
    let mut s = read()?;
    s.insert(hub.to_string(), cred);
    write(&s)
}

/// Remove one hub's login (or all of them with `None`). Returns how many were removed.
pub fn remove(hub: Option<&str>) -> Result<usize> {
    let mut s = read()?;
    let before = s.len();
    match hub {
        Some(h) => {
            s.remove(h);
        }
        None => s.clear(),
    }
    write(&s)?;
    Ok(before - s.len())
}
