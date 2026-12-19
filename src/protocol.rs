//! The wire format and authentication.
//!
//! Every message is one *frame*:
//!   [u32 header_len][u32 payload_len][header: JSON `Msg`][payload: raw bytes]
//! The JSON header says what the message is; the optional raw payload carries
//! file contents, so binary files are never re-encoded.
//!
//! Two ways in:
//!  * LAN host (`pil host`): challenge–response with the 4-character code. The
//!    code never crosses the wire:
//!      host -> Challenge { nonce }
//!      client -> Auth { proof = sha256(nonce ":" sha256(code)), client_id, name }
//!      host -> AuthOk | AuthFail | Pending | Denied
//!  * pilhub (`pil hub`): the client sends HubAuth { token, repo } where the token
//!    came from `pil login` (HubLogin with username + password, once).
//! After that both speak the same sync messages (Push / Pull / GetObject ...).

use crate::repo::{hash_bytes, Commit};
use anyhow::{bail, Result};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const DEFAULT_PORT: u16 = 7878;
const MAX_HEADER: u32 = 64 * 1024 * 1024;
const MAX_PAYLOAD: u32 = 1024 * 1024 * 1024;

fn main_branch() -> String {
    crate::repo::DEFAULT_BRANCH.to_string()
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "type")]
pub enum Msg {
    // ── LAN host handshake ──
    Challenge {
        nonce: String,
    },
    Auth {
        proof: String,
        #[serde(default)]
        client_id: String,
        #[serde(default)]
        name: Option<String>,
    },
    AuthOk,
    AuthFail,
    /// The code was right, but the host has to approve you first.
    Pending,
    /// The code was right, but the host refuses you (blocked / not approved in time).
    Denied {
        reason: String,
    },

    // ── pilhub handshake ──
    HubLogin {
        username: String,
        password: String,
    },
    HubToken {
        token: String,
        username: String,
    },
    HubAuth {
        token: String,
        repo: String,
    },
    HubOk {
        user: String,
        default_branch: String,
        can_write: bool,
    },
    HubCreateRepo {
        token: String,
        name: String,
        public: bool,
    },
    HubCreated {
        repo: String,
    },

    // ── sync (host and hub) ──
    // push: Push -> NeedObjects -> Object* -> Accepted
    Push {
        #[serde(default = "main_branch")]
        branch: String,
        commits: Vec<Commit>,
    },
    NeedObjects {
        hashes: Vec<String>,
    },
    Object {
        hash: String,
    }, // bytes travel in the frame payload
    Accepted {
        head: Option<String>,
    },
    // pull: Pull -> PullPlan -> (GetObject -> Object)*
    Pull {
        #[serde(default = "main_branch")]
        branch: String,
        have: Option<String>,
    },
    PullPlan {
        commits: Vec<Commit>,
    },
    GetObject {
        hash: String,
    },
    ListBranches,
    Branches {
        tips: BTreeMap<String, String>,
        default: String,
    },

    // anything can fail
    Error {
        message: String,
    },
}

pub async fn send<W: AsyncWrite + Unpin>(w: &mut W, msg: &Msg, payload: &[u8]) -> Result<()> {
    let header = serde_json::to_vec(msg)?;
    w.write_u32(header.len() as u32).await?; // big-endian
    w.write_u32(payload.len() as u32).await?;
    w.write_all(&header).await?;
    w.write_all(payload).await?;
    w.flush().await?;
    Ok(())
}

pub async fn recv<R: AsyncRead + Unpin>(r: &mut R) -> Result<(Msg, Vec<u8>)> {
    recv_limited(r, MAX_HEADER, MAX_PAYLOAD).await
}

/// Same as `recv` but with tight size caps. Used before a peer is authenticated,
/// so strangers can't make us allocate big buffers.
pub async fn recv_limited<R: AsyncRead + Unpin>(r: &mut R, max_header: u32, max_payload: u32) -> Result<(Msg, Vec<u8>)> {
    let hlen = r.read_u32().await?;
    let plen = r.read_u32().await?;
    if hlen > max_header || plen > max_payload {
        bail!("frame too large");
    }
    let mut header = vec![0u8; hlen as usize];
    r.read_exact(&mut header).await?;
    let mut payload = vec![0u8; plen as usize];
    r.read_exact(&mut payload).await?;
    Ok((serde_json::from_slice(&header)?, payload))
}

// ───────────────────────────── PIN helpers ─────────────────────────────

const PIN_CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";

/// A random 4-character code like `q4r0` (36^4 ≈ 1.7M combinations).
pub fn generate_pin() -> String {
    let mut rng = rand::thread_rng();
    (0..4).map(|_| PIN_CHARS[rng.gen_range(0..PIN_CHARS.len())] as char).collect()
}

/// Accept user input like " Q4R0 " -> "q4r0"; reject anything that isn't 4 letters/digits.
pub fn normalize_pin(input: &str) -> Result<String> {
    let pin = input.trim().to_lowercase();
    if pin.len() != 4 || !pin.bytes().all(|b| PIN_CHARS.contains(&b)) {
        bail!("the code is 4 letters/digits, like q4r0");
    }
    Ok(pin)
}

pub fn pin_hash(pin: &str) -> String {
    hash_bytes(pin.as_bytes())
}

/// 16 random bytes as 32 hex characters (nonces, client IDs).
pub fn random_nonce() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill(&mut bytes);
    hex::encode(bytes)
}

/// 32 random bytes as 64 hex characters (login tokens, session cookies).
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill(&mut bytes);
    hex::encode(bytes)
}

pub fn proof(nonce: &str, pin_hash: &str) -> String {
    hash_bytes(format!("{nonce}:{pin_hash}").as_bytes())
}

// ───────────────────────────── identity helpers ─────────────────────────────

/// Who we are when we connect to a LAN host: a stable random ID plus an optional name.
pub struct Identity {
    pub id: String,
    pub name: Option<String>,
}

/// Client IDs are 32 lowercase hex characters (16 random bytes).
pub fn is_client_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Display names: no control characters, 1–32 characters.
pub fn clean_name(input: &str) -> Result<String> {
    let name: String = input.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim().to_owned();
    if name.is_empty() {
        bail!("the name can't be empty");
    }
    if name.chars().count() > 32 {
        bail!("the name can be at most 32 characters");
    }
    Ok(name)
}
