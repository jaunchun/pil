//! pil — local-first version control & backup over your LAN.
//!
//! This file only defines the CLI (via clap's derive API) and dispatches to
//! `commands`. Keeping `main` thin makes the rest of the code easy to test.

mod commands;
mod net;
mod protocol;
mod repo;
mod users;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "pil", version, about = "Local-first version control over your LAN")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create the .pil metadata folder in the current directory
    Init,

    /// Serve this folder to the LAN; prints a 4-character PIN
    Host {
        /// TCP port to listen on
        #[arg(short, long, default_value_t = protocol::DEFAULT_PORT)]
        port: u16,
    },

    /// Find a host on your network by its code and save it for push/pull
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

    /// Show or set the name the host shows for you (saved in this repo)
    Name {
        /// Your name (leave out to show the current one)
        name: Vec<String>,
    },

    /// Manage who may use this host: list users, review newcomers, rename, block
    Um {
        #[command(subcommand)]
        action: Option<UmAction>,
    },

    /// Show which files changed since the last commit
    Status,

    /// Snapshot local changes and send them to the host
    Push {
        /// Commit message
        #[arg(short, long)]
        message: Option<String>,
    },

    /// Fetch the host's latest changes into this folder
    Pull {
        /// Overwrite local changes / unpushed commits with the host's state
        #[arg(long)]
        force: bool,
    },

    /// Show commit history
    Log,

    /// Restore the working directory to an earlier commit (recorded as a new commit)
    Rollback {
        /// Commit ID (a unique prefix of at least 4 characters is enough)
        id: String,
        /// Discard uncommitted changes
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum UmAction {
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
        Command::Host { port } => net::host(port).await,
        Command::Join { code, ip, name } => commands::join(code, ip, name).await,
        Command::Name { name } => commands::name(name),
        Command::Um { action } => commands::um(action),
        Command::Status => commands::status(),
        Command::Push { message } => commands::push(message).await,
        Command::Pull { force } => commands::pull(force).await,
        Command::Log => commands::log(),
        Command::Rollback { id, force } => commands::rollback(id, force),
    }
}
