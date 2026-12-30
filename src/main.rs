use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use salem_drop::{
    files::Exchange,
    model::Receipt,
    net::{Peer, Server, Ticket},
    store::Store,
    verify,
};
use std::{env, io::Write, net::SocketAddrV4, path::PathBuf};

#[derive(Parser)]
#[command(version, about="SalemDrop | Local file transfers",long_about=None)]
struct Options {
    /// Private data folder. Never share this folder over SMB.
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Test both directions on loopback with synthetic files, then exit.
    SelfTest,
    /// Print the private and received paths.
    Paths,
    /// Prepare folders or copy selected files for the iPhone Files app.
    Files {
        /// A dedicated exchange directory, separate from --home.
        folder: PathBuf,
        #[command(subcommand)]
        command: Files,
    },
    /// Review pending items. No network service is required.
    Pending,
    /// Verify and save a pending item to Received.
    Accept { id: String },
    /// Discard one private pending copy without touching its source.
    Reject { id: String },
    /// Start an expiring TLS session for a second SalemDrop client.
    Serve {
        /// Explicit IPv4 address and port. Use port 0 to select a free port.
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddrV4,
        /// Hard lifetime including active transfers.
        #[arg(long,default_value_t=900,value_parser=clap::value_parser!(u64).range(1..=3600))]
        seconds: u64,
        /// Publish only these snapshots. Repeat once per file.
        #[arg(long)]
        offer: Vec<PathBuf>,
    },
    /// Connect using a ticket received through a trusted, private channel.
    Peer {
        ticket: PathBuf,
        #[command(subcommand)]
        command: Remote,
    },
}
#[derive(Subcommand)]
enum Files {
    /// Create To PC and From PC without changing any Windows settings.
    Init,
    /// List eligible files in To PC.
    List,
    /// Stage completed copies from To PC using their exact file names.
    Import {
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Copy local files into From PC without replacing anything.
    Publish {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
}
#[derive(Subcommand)]
enum Remote {
    /// Show the single session's offered files.
    List,
    /// Send one or more files to the host's private pending queue.
    Send {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Retrieve a specific offer into this computer's Received folder.
    Pull { id: String },
}
fn default_home() -> Result<PathBuf> {
    #[cfg(windows)]
    let (key, suffix) = ("LOCALAPPDATA", "SalemDrop");
    #[cfg(not(windows))]
    let (key, suffix) = ("HOME", ".local/share/salem-drop");
    Ok(PathBuf::from(env::var_os(key).context("specify --home")?).join(suffix))
}
fn show(item: &Receipt) -> Result<()> {
    println!("{}", serde_json::to_string(item)?);
    Ok(())
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let opts = Options::parse();
    if matches!(opts.command, Action::SelfTest) {
        return verify::self_test().await;
    }
    let root = match opts.home {
        Some(path) => path,
        None => default_home()?,
    };
    let store = Store::new(&root)?;
    match opts.command {
        Action::SelfTest => unreachable!(),
        Action::Paths => {
            println!("Private folder  {}", store.root().display());
            println!("Accepted files  {}", store.received().display());
        }
        Action::Pending => {
            let entries = store.pending()?;
            if entries.is_empty() {
                eprintln!("No pending files.");
            }
            for r in entries {
                show(&r)?;
            }
        }
        Action::Accept { id } => println!("Saved  {}", store.accept(&id).await?.display()),
        Action::Reject { id } => {
            store.reject(&id)?;
            println!("Discarded pending copy {id}");
        }
        Action::Files { folder, command } => {
            let exchange = Exchange::open(&store, &folder, matches!(command, Files::Init))?;
            match command {
                Files::Init => println!(
                    "Prepared  {}\nWindows sharing settings are unchanged.",
                    folder.display()
                ),
                Files::List => {
                    for name in exchange.names()? {
                        println!("{name}");
                    }
                }
                Files::Import { names } => {
                    for name in names {
                        show(&exchange.import(&store, &name).await?)?;
                    }
                }
                Files::Publish { paths } => {
                    for path in paths {
                        let (target, digest) = exchange.publish(&path).await?;
                        println!("{digest}  {}", target.display());
                    }
                }
            }
        }
        Action::Serve {
            bind,
            seconds,
            offer,
        } => {
            let server = Server::prepare(store, bind, seconds, &offer).await?;
            println!("Address  {}", server.ticket().address);
            println!("Private ticket  {}", server.ticket_path().display());
            println!("Ready for {seconds} seconds. Keep this window open. Press Ctrl+C to stop.");
            std::io::stdout().flush()?;
            server
                .run(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await?;
            println!("Session stopped.");
        }
        Action::Peer { ticket, command } => {
            let client = Peer::new(Ticket::read(&ticket)?)?;
            match command {
                Remote::List => {
                    for r in client.list().await? {
                        show(&r)?;
                    }
                }
                Remote::Send { paths } => {
                    for path in paths {
                        show(&client.send(&path).await?)?;
                    }
                }
                Remote::Pull { id } => {
                    println!("Saved  {}", client.pull(&store, &id).await?.display())
                }
            }
        }
    }
    Ok(())
}
