mod adb;
mod cancel;
mod profile;
mod sdk;
mod server;
mod session;
mod status;
mod tree;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(about, version)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Install Android command-line tools, accept licenses and install missing SDK components.
    InstallSdk,
    /// Accept pending SDK licenses non-interactively.
    AcceptSdkLicenses,
    /// Accept SDK licenses, ensure the system image and create the named AVD if missing.
    CreateAvd { profile: Option<String> },
    /// Configure and supervise a single emulator until it exits.
    StartAvd { profile: Option<String> },
    /// Print a read-only JSON snapshot of configured and connected emulators.
    Status,
    /// Serve read-only status over MCP stdio with the specified HTML panel.
    Serve {
        #[arg(long)]
        panel: PathBuf,
    },
}

fn run(action: Action) -> Result<i32> {
    match action {
        Action::InstallSdk => sdk::install()?,
        Action::AcceptSdkLicenses => sdk::accept(&profile::Tools::new(&Default::default())?)?,
        Action::CreateAvd { profile } => sdk::create(&profile::load(profile)?)?,
        Action::StartAvd { profile } => {
            cancel::install()?;
            return session::start(&profile::load(profile)?);
        }
        other => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                if let Action::Serve { panel } = other {
                    server::serve(std::fs::read_to_string(panel)?).await
                } else {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&status::snapshot().await?)?
                    );
                    Ok(())
                }
            })?,
    }
    Ok(0)
}

fn main() -> ExitCode {
    match run(Cli::parse().action) {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::from(cancel::exit_code().unwrap_or(1) as u8)
        }
    }
}
