//! tailtoss — send files, clipboard text and images over Tailscale Taildrop.
//!
//! This binary deliberately does not link the GUI: it is what COSMIC keyboard
//! shortcuts invoke, so it must start fast and keep working even if the tray or the
//! window is broken.

mod cmd;
mod daemon;

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use tailtoss_core::{Config, error::exit_code};

#[derive(Parser, Debug)]
#[command(
    name = "tailtoss",
    version,
    about = "Send files and clipboard content to your other Tailscale devices",
    long_about = "tailtoss is a thin companion around Tailscale's Taildrop.\n\
                  Bind the quick-send subcommands to COSMIC custom shortcuts:\n\
                  Settings > Keyboard > Shortcuts > Custom."
)]
struct Cli {
    /// Device to send to (hostname, MagicDNS name or 100.x address).
    #[arg(long, short = 't', global = true)]
    to: Option<String>,

    /// Print more detail about what is happening.
    #[arg(long, short, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Send one or more files.
    SendFile {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Rename the payload on the receiving side (single file only).
        #[arg(long)]
        name: Option<String>,
    },
    /// Send the clipboard's text, as a `.clip.txt` the receiver copies automatically.
    SendClipboard,
    /// Send the clipboard's image as a PNG.
    SendImage,
    /// Send the most recent file from the history again.
    SendLast,
    /// List devices on the tailnet.
    Devices {
        #[arg(long)]
        json: bool,
    },
    /// Remember a device as the default send target.
    SetDefault { device: String },
    /// Run the tray and the receive-directory watcher.
    Daemon,
    /// Run the Taildrop receiver (`tailscale file get --loop`).
    Recv,
    /// Open the tailtoss window.
    Ui,
    /// Check the environment and report what works.
    Doctor,
    /// Print the clipboard's MIME types (useful when a send says "no image").
    ClipDebug {
        #[arg(long)]
        image: bool,
    },
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    init_tracing(cli.verbose);

    let runtime = match &cli.command {
        // The daemon needs real concurrency; everything else is one short task.
        Command::Daemon | Command::Recv => tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build(),
        _ => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build(),
    };
    let runtime = match runtime {
        Ok(r) => r,
        Err(e) => {
            eprintln!("tailtoss: could not start the async runtime: {e}");
            return std::process::ExitCode::from(1);
        }
    };

    let cfg = Config::load();
    let result = runtime.block_on(run(cli, cfg));

    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tailtoss: {e}");
            if let Some(hint) = e.hint() {
                eprintln!("  {hint}");
            }
            std::process::ExitCode::from(exit_code(&e) as u8)
        }
    }
}

async fn run(cli: Cli, cfg: Config) -> tailtoss_core::Result<()> {
    let to = cli.to.as_deref();
    match cli.command {
        Command::SendFile { paths, name } => {
            cmd::send::files(&cfg, to, &paths, name.as_deref()).await
        }
        Command::SendClipboard => cmd::send::clipboard_text(&cfg, to).await,
        Command::SendImage => cmd::send::clipboard_image(&cfg, to).await,
        Command::SendLast => cmd::send::last(&cfg, to).await,
        Command::Devices { json } => cmd::devices::list(&cfg, json).await,
        Command::SetDefault { device } => cmd::devices::set_default(&cfg, &device).await,
        Command::Daemon => daemon::run(cfg).await,
        Command::Recv => cmd::recv::run(cfg).await,
        Command::Ui => cmd::ui::open(),
        Command::Doctor => cmd::doctor::run(&cfg).await,
        Command::ClipDebug { image } => cmd::doctor::clip_debug(&cfg, image).await,
    }
}

fn init_tracing(verbose: bool) {
    use tracing_subscriber::{EnvFilter, fmt};
    let default = if verbose { "debug" } else { "warn" };
    let filter = EnvFilter::try_from_env("RUST_LOG").unwrap_or_else(|_| EnvFilter::new(default));
    let _ = fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_writer(std::io::stderr)
        .try_init();
}
