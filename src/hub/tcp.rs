//! pilhub's pil-protocol port: `pil login`, `pil push`, `pil pull`, `pil clone`.
//! The first message says what the connection is for; sync requests then go
//! through the same code as a LAN host (`crate::sync`).

use super::state::{Access, Hub};
use crate::protocol::{self, Msg};
use crate::sync::{self, Ctx};
use anyhow::{bail, Result};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

pub async fn serve(hub: Arc<Hub>, listener: TcpListener) {
    loop {
        let Ok((stream, peer)) = listener.accept().await else { continue };
        let hub = hub.clone();
        tokio::spawn(async move {
            if let Err(e) = handle(hub, stream).await {
                eprintln!("[pil {peer}] {e:#}");
            }
        });
    }
}

async fn fail(stream: &mut TcpStream, message: &str) -> Result<()> {
    protocol::send(stream, &Msg::Error { message: message.to_string() }, &[]).await
}

async fn handle(hub: Arc<Hub>, mut stream: TcpStream) -> Result<()> {
    // The very first message is small; refuse anything big before knowing who this is.
    let (msg, _) = protocol::recv_limited(&mut stream, 8192, 0).await?;
    match msg {
        Msg::HubLogin { username, password } => {
            if hub.verify(&username, &password).await {
                let token = hub.create_token(&username)?;
                let username = username.trim().to_lowercase();
                println!("[pil] {username} logged in from the command line");
                protocol::send(&mut stream, &Msg::HubToken { token, username }, &[]).await
            } else {
                tokio::time::sleep(Duration::from_secs(1)).await; // slow down guessing
                fail(&mut stream, "wrong username or password").await
            }
        }
        Msg::HubCreateRepo { token, name, public } => {
            let Some(user) = hub.user_for_token(&token) else {
                return fail(&mut stream, "your login has expired — run `pil login` again").await;
            };
            match hub.create_repo(&user, &name, "", public) {
                Ok(meta) => {
                    println!("[pil] {user} created {}/{}", meta.owner, meta.name);
                    protocol::send(&mut stream, &Msg::HubCreated { repo: format!("{}/{}", meta.owner, meta.name) }, &[]).await
                }
                Err(e) => fail(&mut stream, &e.to_string()).await,
            }
        }
        Msg::HubAuth { token, repo } => {
            let Some(user) = hub.user_for_token(&token) else {
                return fail(&mut stream, "your login has expired — run `pil login` again").await;
            };
            let found = repo.split_once('/').and_then(|(o, n)| hub.find_repo(o, n));
            let Some(meta) = found else {
                return fail(&mut stream, "repository not found (or you don't have access to it)").await;
            };
            let access = hub.access(&meta, Some(&user));
            if access == Access::None {
                return fail(&mut stream, "repository not found (or you don't have access to it)").await;
            }
            let bare = hub.open_repo(&meta)?;
            let default_branch = bare.current_branch()?;
            let ok = Msg::HubOk { user: user.clone(), default_branch, can_write: access >= Access::Write };
            protocol::send(&mut stream, &ok, &[]).await?;

            let ctx =
                Ctx { repo: &bare, who: &user, can_write: access >= Access::Write, work_tree: false, lock: &hub.write_lock };
            loop {
                let msg = match protocol::recv(&mut stream).await {
                    Ok((m, _)) => m,
                    Err(_) => return Ok(()), // client hung up
                };
                if let Err(e) = sync::handle(&mut stream, &ctx, msg).await {
                    let _ = fail(&mut stream, &format!("{e:#}")).await;
                    return Err(e);
                }
            }
        }
        _ => bail!("unexpected first message"),
    }
}
