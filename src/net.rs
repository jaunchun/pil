//! Tokio networking: the LAN host (`pil host`), host discovery, and the client
//! used by join/push/pull/clone/login. (pilhub's own server is in `hub/`.)

use crate::protocol::{self, Identity, Msg};
use crate::repo::{short, verify_chain, Commit, Repo};
use crate::sync::{self, Ctx};
use crate::users::{self, Status};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Mutex;

/// UDP port used so clients can find hosts and hubs without knowing their IP.
pub const DISCOVERY_PORT: u16 = 7879;
const DISCOVERY_QUERY: &[u8] = b"pil?";

/// How long a connection waits for the host to approve a newcomer (manual mode).
const APPROVAL_WAIT_SECS: u64 = 120;

/// After this many wrong PINs the host stops accepting logins (restart it for a new PIN).
const MAX_FAILED_LOGINS: u32 = 10;

/// State shared by all connections to one host.
struct Shared {
    /// Only one push may modify the repo at a time.
    push_lock: Mutex<()>,
    failed_logins: AtomicU32,
}

// ═══════════════════════════════ HOST ═══════════════════════════════

pub async fn host(port: u16) -> Result<()> {
    let repo = Repo::open()?;

    // Fresh PIN every time the host starts; only its hash is written to disk.
    let pin = protocol::generate_pin();
    let mut cfg = repo.load_config()?;
    cfg.pin_hash = Some(protocol::pin_hash(&pin));
    repo.save_config(&cfg)?;

    // If this folder already has files but no history, record them as the first commit.
    if cfg.head().is_none() && !repo.snapshot(false)?.is_empty() {
        let c = repo.create_commit("initial host snapshot".into(), Some("host".into()))?;
        println!("Recorded existing files as commit {}", short(&c.id));
    }

    let listener = TcpListener::bind(("0.0.0.0", port)).await.with_context(|| format!("cannot listen on port {port}"))?;
    println!("pil host is running");
    println!("  folder : {}", repo.root().display());
    println!("  PIN    : {pin}");
    println!("  access : {}", users::Registry::load(&repo)?.mode.describe());
    println!("  join   : pil join {pin}");
    if let Some(ip) = local_ip() {
        println!("  (if discovery is blocked on your network: pil join {pin} --ip {ip}:{port})");
    }
    println!("Press Ctrl+C to stop.");

    // Answer "who's out there?" broadcasts so clients only need the code.
    tokio::spawn(async move {
        if let Err(e) = answer_discovery(format!("pil! {port}")).await {
            eprintln!("auto-discovery is off ({e}); clients must use --ip");
        }
    });

    let shared = Arc::new(Shared { push_lock: Mutex::new(()), failed_logins: AtomicU32::new(0) });
    loop {
        let (stream, peer) = listener.accept().await?;
        let (repo, shared) = (repo.clone(), shared.clone());
        // One lightweight task per connection.
        tokio::spawn(async move {
            if let Err(e) = handle_connection(stream, repo, shared).await {
                eprintln!("[{peer}] {e:#}");
            }
        });
    }
}

/// Reply with `reply` to every "pil?" datagram. The reply's source address
/// tells the client our IP. No secrets are involved: the code is only checked
/// afterwards, in the normal handshake.
pub async fn answer_discovery(reply: String) -> Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)).await?;
    let mut buf = [0u8; 64];
    loop {
        let (n, from) = sock.recv_from(&mut buf).await?;
        if &buf[..n] == DISCOVERY_QUERY {
            let _ = sock.send_to(reply.as_bytes(), from).await;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FoundKind {
    Host,
    Hub,
}

pub struct Found {
    /// `ip:tcp_port` — where `pil join` / `pil login` connect.
    pub addr: String,
    pub kind: FoundKind,
    /// Hubs also tell us their web port.
    pub web_port: Option<u16>,
}

/// Broadcast "pil?" and collect every host/hub that answers within 2 seconds.
async fn discover_all() -> Result<Vec<Found>> {
    let sock = UdpSocket::bind("0.0.0.0:0").await?;
    sock.set_broadcast(true)?;
    // Broadcast reaches other machines; loopback covers a host on this machine.
    let _ = sock.send_to(DISCOVERY_QUERY, ("255.255.255.255", DISCOVERY_PORT)).await;
    let _ = sock.send_to(DISCOVERY_QUERY, ("127.0.0.1", DISCOVERY_PORT)).await;

    let mut found: Vec<Found> = Vec::new();
    let mut buf = [0u8; 64];
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while let Ok(Ok((n, from))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
        let text = String::from_utf8_lossy(&buf[..n]).to_string();
        let nums = |rest: &str| rest.split_whitespace().filter_map(|p| p.parse::<u16>().ok()).collect::<Vec<_>>();
        let (kind, ports) = if let Some(rest) = text.strip_prefix("pilhub! ") {
            (FoundKind::Hub, nums(rest))
        } else if let Some(rest) = text.strip_prefix("pil! ") {
            (FoundKind::Host, nums(rest))
        } else {
            continue;
        };
        let Some(&port) = ports.first() else { continue };
        // A host on this machine answers both our broadcast and our loopback
        // probe; report it under its LAN address so it only appears once.
        let ip = if from.ip().is_loopback() { local_ip().unwrap_or(from.ip()) } else { from.ip() };
        let addr = format!("{ip}:{port}");
        if !found.iter().any(|f| f.addr == addr && f.kind == kind) {
            found.push(Found { addr, kind, web_port: ports.get(1).copied() });
            // Don't make people wait the full 2s: allow a short grace period for
            // other hosts to answer, then stop.
            deadline = deadline.min(tokio::time::Instant::now() + Duration::from_millis(300));
        }
    }
    Ok(found)
}

/// LAN hosts (`pil host`) that answered.
pub async fn discover() -> Result<Vec<String>> {
    Ok(discover_all().await?.into_iter().filter(|f| f.kind == FoundKind::Host).map(|f| f.addr).collect())
}

/// pilhub servers (`pil hub`) that answered.
pub async fn discover_hubs() -> Result<Vec<Found>> {
    Ok(discover_all().await?.into_iter().filter(|f| f.kind == FoundKind::Hub).collect())
}

/// Trick to learn our LAN IP without extra crates: "connecting" a UDP socket
/// sends nothing, but makes the OS pick the outgoing interface.
pub fn local_ip() -> Option<std::net::IpAddr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip())
}

async fn handle_connection(mut stream: TcpStream, repo: Repo, shared: Arc<Shared>) -> Result<()> {
    // ── 1. the code: challenge–response ──
    let pin_hash = repo.load_config()?.pin_hash.ok_or_else(|| anyhow!("host has no PIN set"))?;
    let nonce = protocol::random_nonce();
    protocol::send(&mut stream, &Msg::Challenge { nonce: nonce.clone() }, &[]).await?;

    let (reply, _) = protocol::recv_limited(&mut stream, 1024, 0).await?;
    let locked_out = shared.failed_logins.load(Ordering::Relaxed) >= MAX_FAILED_LOGINS;
    let (code_ok, client_id, reported_name) = match reply {
        Msg::Auth { proof, client_id, name } => {
            (proof == protocol::proof(&nonce, &pin_hash), client_id, name.and_then(|n| protocol::clean_name(&n).ok()))
        }
        _ => (false, String::new(), None),
    };
    if locked_out || !code_ok {
        shared.failed_logins.fetch_add(1, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_secs(1)).await; // slow down guessing
        protocol::send(&mut stream, &Msg::AuthFail, &[]).await?;
        bail!(if locked_out { "login refused: too many failed attempts" } else { "wrong PIN" });
    }
    if !protocol::is_client_id(&client_id) {
        let reason = "your pil is out of date — please update it".to_string();
        protocol::send(&mut stream, &Msg::Denied { reason }, &[]).await?;
        bail!("client without a valid ID (old pil version?)");
    }

    // ── 2. the person: is this user allowed in? ──
    let adm = users::admit(&repo, &client_id, reported_name)?;
    let who = adm.display.clone();
    let mut status = adm.status;
    if adm.is_new && status == Status::Pending {
        println!("[pending] {who} ({}) wants to join — run `pil um` to review", &client_id[..6]);
    } else if adm.is_new {
        println!("[joined] {who} ({})", &client_id[..6]);
    }
    if status == Status::Pending {
        protocol::send(&mut stream, &Msg::Pending, &[]).await?;
        // The host approves from another terminal (`pil um`), which edits users.json.
        for _ in 0..APPROVAL_WAIT_SECS * 2 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            match users::status_of(&repo, &client_id) {
                Some(s) if s != Status::Pending => {
                    status = s;
                    break;
                }
                _ => {}
            }
        }
    }
    match status {
        Status::Approved => protocol::send(&mut stream, &Msg::AuthOk, &[]).await?,
        Status::Blocked => {
            protocol::send(&mut stream, &Msg::Denied { reason: "the host has blocked you".into() }, &[]).await?;
            bail!("[{who}] refused: blocked");
        }
        Status::Pending => {
            let reason = "the host didn't approve you in time — try again".to_string();
            protocol::send(&mut stream, &Msg::Denied { reason }, &[]).await?;
            bail!("[{who}] was not approved within {APPROVAL_WAIT_SECS}s");
        }
    }

    // ── 3. request loop ──
    let ctx = Ctx { repo: &repo, who: &who, can_write: true, work_tree: true, lock: &shared.push_lock };
    loop {
        let msg = match protocol::recv(&mut stream).await {
            Ok((msg, _)) => msg,
            Err(_) => return Ok(()), // client disconnected
        };
        if let Err(e) = sync::handle(&mut stream, &ctx, msg).await {
            let _ = protocol::send(&mut stream, &Msg::Error { message: format!("{e:#}") }, &[]).await;
            return Err(e);
        }
    }
}

// ═══════════════════════════════ CLIENT ═══════════════════════════════

pub struct Client {
    stream: TcpStream,
    /// Hub connections: the repository's default branch.
    pub default_branch: String,
    pub can_write: bool,
}

/// "192.168.1.5" -> "192.168.1.5:7878"
pub fn normalize_addr(addr: &str) -> String {
    if addr.contains(':') {
        addr.to_owned()
    } else {
        format!("{addr}:{}", protocol::DEFAULT_PORT)
    }
}

impl Client {
    /// LAN host: connect, prove we know the code, and (in manual mode) wait for the host's OK.
    pub async fn connect(addr: &str, pin_hash: &str, who: &Identity) -> Result<Client> {
        let mut stream = TcpStream::connect(addr).await.with_context(|| format!("cannot reach host at {addr}"))?;
        let nonce = match protocol::recv_limited(&mut stream, 1024, 0).await?.0 {
            Msg::Challenge { nonce } => nonce,
            _ => bail!("that doesn't look like a pil host"),
        };
        let auth = Msg::Auth { proof: protocol::proof(&nonce, pin_hash), client_id: who.id.clone(), name: who.name.clone() };
        protocol::send(&mut stream, &auth, &[]).await?;

        let mut told_user = false;
        loop {
            match protocol::recv_limited(&mut stream, 1024, 0).await?.0 {
                Msg::AuthOk => return Ok(Client { stream, default_branch: "main".into(), can_write: true }),
                Msg::AuthFail => bail!("wrong code (or the host locked out logins)"),
                Msg::Denied { reason } => bail!("the host said no: {reason}"),
                Msg::Pending => {
                    if !told_user {
                        println!("Code accepted. Waiting for the host to approve you (they run `pil um`)...");
                        told_user = true;
                    }
                }
                _ => bail!("unexpected reply during login"),
            }
        }
    }

    /// pilhub: log in with a username and password; returns the login token.
    pub async fn login(addr: &str, username: &str, password: &str) -> Result<String> {
        let mut stream = TcpStream::connect(addr).await.with_context(|| format!("cannot reach hub at {addr}"))?;
        let msg = Msg::HubLogin { username: username.to_string(), password: password.to_string() };
        protocol::send(&mut stream, &msg, &[]).await?;
        match protocol::recv_limited(&mut stream, 4096, 0).await?.0 {
            Msg::HubToken { token, .. } => Ok(token),
            Msg::Error { message } => bail!("{message}"),
            _ => bail!("that doesn't look like a pilhub server"),
        }
    }

    /// pilhub: create `<you>/<name>` on the hub. Returns "owner/name".
    pub async fn create_repo(addr: &str, token: &str, name: &str, public: bool) -> Result<String> {
        let mut stream = TcpStream::connect(addr).await.with_context(|| format!("cannot reach hub at {addr}"))?;
        let msg = Msg::HubCreateRepo { token: token.to_string(), name: name.to_string(), public };
        protocol::send(&mut stream, &msg, &[]).await?;
        match protocol::recv_limited(&mut stream, 4096, 0).await?.0 {
            Msg::HubCreated { repo } => Ok(repo),
            Msg::Error { message } => bail!("{message}"),
            _ => bail!("unexpected reply from the hub"),
        }
    }

    /// pilhub: open `owner/name` with a login token.
    pub async fn connect_hub(addr: &str, token: &str, repo: &str) -> Result<Client> {
        let mut stream = TcpStream::connect(addr).await.with_context(|| format!("cannot reach hub at {addr}"))?;
        protocol::send(&mut stream, &Msg::HubAuth { token: token.to_string(), repo: repo.to_string() }, &[]).await?;
        match protocol::recv_limited(&mut stream, 4096, 0).await?.0 {
            Msg::HubOk { default_branch, can_write, .. } => Ok(Client { stream, default_branch, can_write }),
            Msg::Error { message } => bail!("{message}"),
            _ => bail!("that doesn't look like a pilhub server"),
        }
    }

    /// Remote branch tips and the remote's default branch.
    pub async fn branches(&mut self) -> Result<(BTreeMap<String, String>, String)> {
        protocol::send(&mut self.stream, &Msg::ListBranches, &[]).await?;
        match protocol::recv(&mut self.stream).await?.0 {
            Msg::Branches { tips, default } => Ok((tips, default)),
            Msg::Error { message } => bail!("remote: {message}"),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// Send commits (oldest first) plus whatever objects the remote asks for.
    /// Returns the remote's new tip.
    pub async fn push(&mut self, repo: &Repo, branch: &str, commits: Vec<Commit>) -> Result<Option<String>> {
        protocol::send(&mut self.stream, &Msg::Push { branch: branch.to_string(), commits }, &[]).await?;
        match protocol::recv(&mut self.stream).await?.0 {
            Msg::NeedObjects { hashes } => {
                for hash in hashes {
                    let bytes = repo.read_object(&hash)?;
                    protocol::send(&mut self.stream, &Msg::Object { hash }, &bytes).await?;
                }
            }
            Msg::Error { message } => bail!("remote: {message}"),
            other => bail!("unexpected reply: {other:?}"),
        }
        match protocol::recv(&mut self.stream).await?.0 {
            Msg::Accepted { head } => Ok(head),
            Msg::Error { message } => bail!("remote: {message}"),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// Ask for everything on `branch` after `have`; downloads the needed objects into the local store.
    /// Returns the new commits, oldest first.
    pub async fn pull(&mut self, repo: &Repo, branch: &str, have: Option<String>) -> Result<Vec<Commit>> {
        protocol::send(&mut self.stream, &Msg::Pull { branch: branch.to_string(), have: have.clone() }, &[]).await?;
        let commits = match protocol::recv(&mut self.stream).await?.0 {
            Msg::PullPlan { commits } => commits,
            Msg::Error { message } => bail!("remote: {message}"),
            other => bail!("unexpected reply: {other:?}"),
        };
        verify_chain(&commits, have.as_deref())?; // never trust the network

        let mut wanted = BTreeSet::new();
        for c in &commits {
            wanted.extend(c.files.values().filter(|h| !repo.has_object(h)).cloned());
        }
        for hash in wanted {
            protocol::send(&mut self.stream, &Msg::GetObject { hash: hash.clone() }, &[]).await?;
            match protocol::recv(&mut self.stream).await? {
                (Msg::Object { hash: got }, bytes) if got == hash => repo.write_object(&hash, &bytes)?,
                (Msg::Error { message }, _) => bail!("remote: {message}"),
                _ => bail!("unexpected reply while downloading objects"),
            }
        }
        Ok(commits)
    }
}
