//! Tokio networking: the host (server) and the client used by push/pull/join.

use crate::protocol::{self, Identity, Msg};
use crate::repo::{short, verify_chain, Commit, Repo};
use crate::users::{self, Status};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Mutex;

/// UDP port used so clients can find hosts without knowing their IP.
const DISCOVERY_PORT: u16 = 7879;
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
    if cfg.head.is_none() && !repo.snapshot(false)?.is_empty() {
        let c = repo.create_commit("initial host snapshot".into())?;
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
        if let Err(e) = answer_discovery(port).await {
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

/// Reply "pil! <tcp port>" to every "pil?" datagram. The reply's source address
/// tells the client our IP. No secrets are involved: the PIN is only checked
/// afterwards, in the normal handshake.
async fn answer_discovery(tcp_port: u16) -> Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)).await?;
    let reply = format!("pil! {tcp_port}");
    let mut buf = [0u8; 64];
    loop {
        let (n, from) = sock.recv_from(&mut buf).await?;
        if &buf[..n] == DISCOVERY_QUERY {
            let _ = sock.send_to(reply.as_bytes(), from).await;
        }
    }
}

/// Client side: broadcast "pil?" and collect every host that answers within 2 seconds.
pub async fn discover() -> Result<Vec<String>> {
    let sock = UdpSocket::bind("0.0.0.0:0").await?;
    sock.set_broadcast(true)?;
    // Broadcast reaches other machines; loopback covers a host on this machine.
    let _ = sock.send_to(DISCOVERY_QUERY, ("255.255.255.255", DISCOVERY_PORT)).await;
    let _ = sock.send_to(DISCOVERY_QUERY, ("127.0.0.1", DISCOVERY_PORT)).await;

    let mut found: Vec<String> = Vec::new();
    let mut buf = [0u8; 64];
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while let Ok(Ok((n, from))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
        let text = String::from_utf8_lossy(&buf[..n]);
        if let Some(port) = text.strip_prefix("pil! ").and_then(|p| p.trim().parse::<u16>().ok()) {
            // A host on this machine answers both our broadcast and our loopback
            // probe; report it under its LAN address so it only appears once.
            let ip = if from.ip().is_loopback() { local_ip().unwrap_or(from.ip()) } else { from.ip() };
            let addr = format!("{ip}:{port}");
            if !found.contains(&addr) {
                found.push(addr);
                // Don't make people wait the full 2s: allow a short grace period for
                // other hosts to answer, then stop.
                deadline = deadline.min(tokio::time::Instant::now() + Duration::from_millis(300));
            }
        }
    }
    Ok(found)
}

/// Trick to learn our LAN IP without extra crates: "connecting" a UDP socket
/// sends nothing, but makes the OS pick the outgoing interface.
fn local_ip() -> Option<std::net::IpAddr> {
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
    loop {
        let msg = match protocol::recv(&mut stream).await {
            Ok((msg, _)) => msg,
            Err(_) => return Ok(()), // client disconnected
        };
        let result = match msg {
            Msg::Pull { have } => serve_pull(&mut stream, &repo, have).await,
            Msg::GetObject { hash } => serve_object(&mut stream, &repo, hash).await,
            Msg::Push { commits } => serve_push(&mut stream, &repo, &shared, commits, &who).await,
            other => Err(anyhow!("unexpected message: {other:?}")),
        };
        if let Err(e) = result {
            let _ = protocol::send(&mut stream, &Msg::Error { message: format!("{e:#}") }, &[]).await;
            return Err(e);
        }
    }
}

async fn serve_pull(stream: &mut TcpStream, repo: &Repo, have: Option<String>) -> Result<()> {
    let head = repo.load_config()?.head;
    let commits = repo.chain(head.as_deref(), have.as_deref())?;
    protocol::send(stream, &Msg::PullPlan { commits }, &[]).await
}

async fn serve_object(stream: &mut TcpStream, repo: &Repo, hash: String) -> Result<()> {
    let bytes = repo.read_object(&hash)?;
    protocol::send(stream, &Msg::Object { hash }, &bytes).await
}

async fn serve_push(stream: &mut TcpStream, repo: &Repo, shared: &Shared, commits: Vec<Commit>, who: &str) -> Result<()> {
    let _guard = shared.push_lock.lock().await; // released when this function returns

    // Must be a fast-forward of the host's current HEAD.
    let head = repo.load_config()?.head;
    if commits.is_empty() {
        bail!("nothing to push");
    }
    if commits[0].parent != head {
        bail!("rejected: the host has newer commits — run `pil pull` first");
    }
    verify_chain(&commits, head.as_deref())?;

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
            (Msg::Object { hash }, bytes) if need.contains(&hash) => repo.write_object(&hash, &bytes)?, // verifies hash
            _ => bail!("expected a requested object"),
        }
    }
    if need.iter().any(|h| !repo.has_object(h)) {
        bail!("client did not send every requested object");
    }

    // Everything checks out: save commits, update the main folder, move HEAD.
    for c in &commits {
        repo.save_commit(c)?;
    }
    let new_head = commits.last().expect("checked non-empty");
    repo.checkout(new_head)?;
    let mut cfg = repo.load_config()?;
    cfg.head = Some(new_head.id.clone());
    repo.save_config(&cfg)?;
    println!("[{who}] push accepted: {} commit(s), HEAD is now {}", commits.len(), short(&new_head.id));
    protocol::send(stream, &Msg::Accepted { head: cfg.head }, &[]).await
}

// ═══════════════════════════════ CLIENT ═══════════════════════════════

pub struct Client {
    stream: TcpStream,
}

/// "192.168.1.5" -> "192.168.1.5:7878"
pub fn normalize_addr(addr: &str) -> String {
    if addr.contains(':') { addr.to_owned() } else { format!("{addr}:{}", protocol::DEFAULT_PORT) }
}

impl Client {
    /// Connect, prove we know the code, and (in manual mode) wait for the host's OK.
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
                Msg::AuthOk => return Ok(Client { stream }),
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

    /// Send commits (oldest first) plus whatever objects the host asks for.
    /// Returns the host's new HEAD.
    pub async fn push(&mut self, repo: &Repo, commits: Vec<Commit>) -> Result<Option<String>> {
        protocol::send(&mut self.stream, &Msg::Push { commits }, &[]).await?;
        match protocol::recv(&mut self.stream).await?.0 {
            Msg::NeedObjects { hashes } => {
                for hash in hashes {
                    let bytes = repo.read_object(&hash)?;
                    protocol::send(&mut self.stream, &Msg::Object { hash }, &bytes).await?;
                }
            }
            Msg::Error { message } => bail!("host: {message}"),
            other => bail!("unexpected reply: {other:?}"),
        }
        match protocol::recv(&mut self.stream).await?.0 {
            Msg::Accepted { head } => Ok(head),
            Msg::Error { message } => bail!("host: {message}"),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// Ask for everything after `have`; downloads the needed objects into the local store.
    /// Returns the new commits, oldest first.
    pub async fn pull(&mut self, repo: &Repo, have: Option<String>) -> Result<Vec<Commit>> {
        protocol::send(&mut self.stream, &Msg::Pull { have: have.clone() }, &[]).await?;
        let commits = match protocol::recv(&mut self.stream).await?.0 {
            Msg::PullPlan { commits } => commits,
            Msg::Error { message } => bail!("host: {message}"),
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
                (Msg::Error { message }, _) => bail!("host: {message}"),
                _ => bail!("unexpected reply while downloading objects"),
            }
        }
        Ok(commits)
    }
}
