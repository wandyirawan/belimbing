use clap::Parser;

use belimbing::cli::{Cli, Command};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    match &cli.command {
        // Tanpa subcommand = serve, pola sanca: binary utama adalah server.
        Some(Command::Migrate) => belimbing::cli::run_migrate().await,
        Some(Command::Serve) | None => belimbing::startup::run().await,
    }
}
