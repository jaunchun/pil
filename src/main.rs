//! pil — local-first version control over your LAN, plus pilhub, a self-hosted web hub.
//!
//! This file only defines the CLI (via clap's derive API) and dispatches to
//! `commands`. Keeping `main` thin makes the rest of the code easy to test.
// Copyright (C) 2026 jaunchun
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program. If not, see <https://www.gnu.org/licenses/>.
mod commands;
mod creds;
mod diff;
mod graph;
mod heatmap;
mod hub;
mod ignore;
mod merge;
mod net;
mod protocol;
mod repo;
mod sync;
mod users;

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "pil", version, about = "Local-first version control over your LAN, plus pilhub: a self-hosted web hub")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    // ── everyday ──
    /// Create the .pil metadata folder in the current directory
    Init,
    /// Show the current branch and which files changed since the last commit
    Status,
    /// Save a snapshot of your changes as a commit on the current branch (no network)
    Commit {
        /// What you changed
        #[arg(short, long)]
        message: String,
    },
    /// Commit any changes, then send the branch to the remote (LAN host or pilhub)
    Push {
        /// Commit message
        #[arg(short, long)]
        message: Option<String>,
    },
    /// Fetch the remote's latest changes for the current branch (your own work is merged in)
    Pull {
        /// Throw away local changes and unpushed commits; make the folder match the remote
        #[arg(long)]
        force: bool,
        /// If you and the remote changed the same file: ours = keep yours, theirs = take the remote's
        #[arg(long, value_enum)]
        prefer: Option<merge::Prefer>,
    },
    /// Show the history of the current branch
    Log,
    /// Restore the working directory to an earlier commit (recorded as a new commit)
    Rollback {
        /// Commit ID (a unique prefix of at least 4 characters is enough)
        id: String,
        /// Discard uncommitted changes
        #[arg(long)]
        force: bool,
    },

    // ── branches, diffs, visuals ──
    /// List branches, or create (`pil branch <name>`) / delete (`-d`) one; `-r` lists the remote's
    Branch {
        name: Option<String>,
        #[arg(short, long)]
        delete: bool,
        #[arg(short, long)]
        remote: bool,
    },
    /// Move to another branch (`-c` creates it first)
    Switch {
        name: String,
        #[arg(short = 'c', long)]
        create: bool,
        /// Discard uncommitted changes
        #[arg(long)]
        force: bool,
    },
    /// Merge another branch into the current one
    Merge {
        branch: String,
        /// How to settle files both branches changed
        #[arg(long, value_enum)]
        prefer: Option<merge::Prefer>,
        #[arg(short, long)]
        message: Option<String>,
    },
    /// Show line changes: working folder vs HEAD, one commit vs its parent, or two commits/branches
    Diff { a: Option<String>, b: Option<String> },
    /// Draw the commit graph of every branch
    Graph {
        /// Show at most this many commits
        #[arg(short, long, default_value_t = 100)]
        limit: usize,
    },
    /// GitHub-style contribution heatmap of commits per day
    Heatmap {
        /// Only your own commits
        #[arg(long)]
        me: bool,
        /// Only commits by this author
        #[arg(long)]
        author: Option<String>,
        /// How many weeks to show (52 = a year; use 26 on narrow terminals)
        #[arg(long, default_value_t = 52)]
        weeks: usize,
        /// ASCII characters instead of colored squares
        #[arg(long)]
        plain: bool,
    },

    // ── LAN host ──
    /// Serve this folder to the LAN; prints a 4-character code
    Host {
        /// TCP port to listen on
        #[arg(short, long, default_value_t = protocol::DEFAULT_PORT)]
        port: u16,
    },
    /// Find a LAN host by its code and save it for push/pull
    Join {
        /// The host's 4-character code, e.g. q4r0 (asked for if left out)
        code: Option<String>,
        /// Skip auto-discovery and connect to this address (IP or IP:PORT)
        #[arg(long)]
        ip: Option<String>,
        /// Your name as the host should show it (saved in this repo)
        #[arg(long)]
        name: Option<String>,
    },
    /// Show or set your name: shown to LAN hosts and used as the author of your commits
    Name {
        /// Your name (leave out to show the current one)
        name: Vec<String>,
    },
    /// Manage who may use this LAN host: list users, review newcomers, rename, block
    Um {
        #[command(subcommand)]
        action: Option<UmAction>,
    },

    // ── pilhub ──
    /// Run pilhub: a web hub with accounts and many repositories, on this computer
    Hub {
        /// Where accounts and repositories are stored
        #[arg(long, default_value = "pilhub-data")]
        dir: PathBuf,
        /// Port for the pil command line (login, push, pull, clone)
        #[arg(long, default_value_t = protocol::DEFAULT_PORT)]
        port: u16,
        /// Port for the web interface
        #[arg(long, default_value_t = 8080)]
        web_port: u16,
        /// Don't allow new sign-ups (the very first account is always allowed)
        #[arg(long)]
        no_signup: bool,
        /// Listen on this computer only (no LAN access, no auto-discovery)
        #[arg(long)]
        local_only: bool,
    },
    /// Log in to a pilhub from the command line
    Login {
        /// Hub address (IP or IP:PORT); found automatically if left out
        #[arg(long)]
        hub: Option<String>,
        #[arg(long)]
        user: Option<String>,
    },
    /// Forget your saved pilhub login(s)
    Logout {
        #[arg(long)]
        hub: Option<String>,
    },
    /// Show who you are logged in as, and what this folder is connected to
    Whoami,
    /// Download a pilhub repository into a new folder
    Clone {
        /// owner/name
        target: String,
        /// Folder to create (default: the repository name)
        dir: Option<String>,
        #[arg(long)]
        hub: Option<String>,
    },
    /// Connect this folder to a pilhub repository (`--create` makes it first)
    Link {
        /// owner/name
        target: String,
        #[arg(long)]
        hub: Option<String>,
        /// Create the repository on the hub
        #[arg(long)]
        create: bool,
        /// With --create: make it private
        #[arg(long)]
        private: bool,
    },
    /// Generate shell completions for bash, elvish, fish, powershell, or zsh
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
}

#[derive(Subcommand)]
pub enum UmAction {
    /// auto = everyone with the code gets in; manual = newcomers wait for your OK
    Mode {
        #[arg(value_enum)]
        mode: users::AccessMode,
    },
    /// Let a user in (also un-blocks them)
    Accept { who: String },
    /// Block a user
    Kick { who: String },
    /// Give a user a name (use `-` to go back to the name they chose themselves)
    Rename {
        who: String,
        #[arg(required = true)]
        name: Vec<String>,
    },
}

// `#[tokio::main]` turns async main into a normal main that starts the runtime.
#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Init => commands::init(),
        Command::Status => commands::status(),
        Command::Commit { message } => commands::commit(message),
        Command::Push { message } => commands::push(message).await,
        Command::Pull { force, prefer } => commands::pull(force, prefer).await,
        Command::Log => commands::log(),
        Command::Rollback { id, force } => commands::rollback(id, force),
        Command::Branch { name, delete, remote } => commands::branch(name, delete, remote).await,
        Command::Switch { name, create, force } => commands::switch(name, create, force).await,
        Command::Merge { branch, prefer, message } => commands::merge(branch, prefer, message),
        Command::Diff { a, b } => commands::diff(a, b),
        Command::Graph { limit } => commands::graph(limit),
        Command::Heatmap { me, author, weeks, plain } => commands::heatmap(me, author, weeks, plain),
        Command::Host { port } => net::host(port).await,
        Command::Join { code, ip, name } => commands::join(code, ip, name).await,
        Command::Name { name } => commands::name(name),
        Command::Um { action } => commands::um(action),
        Command::Hub { dir, port, web_port, no_signup, local_only } => {
            commands::hub(hub::Options { dir, port, web_port, no_signup, local_only }).await
        }
        Command::Login { hub, user } => commands::login(hub, user).await,
        Command::Logout { hub } => commands::logout(hub),
        Command::Whoami => commands::whoami(),
        Command::Clone { target, dir, hub } => commands::clone(target, dir, hub).await,
        Command::Link { target, hub, create, private } => commands::link(target, hub, create, private).await,
        Command::Completions { shell } => {
            let mut command = Cli::command();
            clap_complete::generate(shell, &mut command, "pil", &mut std::io::stdout());
            Ok(())
        }
    }
}
