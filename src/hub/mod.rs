//! pilhub: a self-hosted, GitHub-like server for pil repositories.
//!
//!  * a web UI + JSON API over HTTP (`http.rs`, `api.rs`, `web/index.html`)
//!  * the pil protocol over TCP for the command line (`tcp.rs`)
//!  * accounts, tokens and repository metadata (`state.rs`)

mod api;
mod http;
mod state;
mod tcp;

use crate::net;
use anyhow::{Context, Result};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

pub struct Options {
    pub dir: PathBuf,
    pub port: u16,
    pub web_port: u16,
    pub no_signup: bool,
    pub local_only: bool,
}

pub async fn run(opts: Options) -> Result<()> {
    let hub = state::Hub::open(opts.dir.clone(), !opts.no_signup, opts.port, opts.web_port)?;
    let bind = if opts.local_only { "127.0.0.1" } else { "0.0.0.0" };
    let web =
        TcpListener::bind((bind, opts.web_port)).await.with_context(|| format!("cannot listen on web port {}", opts.web_port))?;
    let tcp = TcpListener::bind((bind, opts.port)).await.with_context(|| format!("cannot listen on pil port {}", opts.port))?;

    println!("pilhub is running");
    println!("  data     : {}", opts.dir.display());
    println!("  web UI   : http://localhost:{}", opts.web_port);
    if !opts.local_only {
        if let Some(ip) = net::local_ip() {
            println!("  on LAN   : http://{ip}:{}   (pil login finds this hub by itself)", opts.web_port);
        }
    }
    println!("  pil port : {}", opts.port);
    match hub.account_count() {
        0 => println!("  accounts : none yet — open the web UI and sign up; the first account becomes the admin"),
        n => println!("  accounts : {n}   sign-up is {}", if opts.no_signup { "closed" } else { "open" }),
    }
    println!("Traffic is not encrypted (plain HTTP / TCP): use it on a network you trust.");
    println!("Press Ctrl+C to stop.");

    if !opts.local_only {
        let reply = format!("pilhub! {} {}", opts.port, opts.web_port);
        tokio::spawn(async move {
            if let Err(e) = net::answer_discovery(reply).await {
                eprintln!("auto-discovery is off ({e}); use `pil login --hub <ip>:{}`", 7878);
            }
        });
    }
    tokio::spawn(tcp::serve(hub.clone(), tcp));

    loop {
        let (mut stream, _) = web.accept().await?;
        let hub: Arc<state::Hub> = hub.clone();
        tokio::spawn(async move {
            let response = match http::read_request(&mut stream).await {
                Ok(Some(req)) => api::handle(&hub, req).await,
                Ok(None) => return,
                Err(http::Reject(code, msg)) => http::Response::json(code, &serde_json::json!({ "error": msg })),
            };
            let _ = http::write_response(&mut stream, response).await;
            let _ = stream.shutdown().await;
        });
    }
}
