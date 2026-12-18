//! `lumora-vault-server`: run the Lumora Vault API on this computer.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use anyhow::Context;
use clap::Parser;
use vault_core::{Vault, VaultConfig, config::DEFAULT_OLLAMA_URL};
use vault_server::{AppState, router};

/// Lumora Vault API: a private knowledge base and agent engine on your computer.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Address to listen on. Keep the default loopback address unless you
    /// know every device that can reach this computer.
    #[arg(long, env = "LUMORA_VAULT_HOST", default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
    host: IpAddr,

    /// Port to listen on.
    #[arg(long, env = "LUMORA_VAULT_PORT", default_value_t = 4319)]
    port: u16,

    /// Folder for the vault's data. Defaults to the system data folder.
    #[arg(long, env = "LUMORA_VAULT_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Address of the Ollama runtime.
    #[arg(long, env = "LUMORA_VAULT_OLLAMA_URL", default_value = DEFAULT_OLLAMA_URL)]
    ollama_url: String,

    /// Extra host name accepted in the Host header (repeatable).
    #[arg(
        long = "allow-host",
        env = "LUMORA_VAULT_ALLOW_HOSTS",
        value_delimiter = ','
    )]
    allow_hosts: Vec<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,lance=warn,lancedb=warn".into()),
        )
        .init();

    let args = Args::parse();
    let data_dir = match args.data_dir {
        Some(dir) => dir,
        None => dirs::data_dir()
            .context("no data folder on this system; pass --data-dir")?
            .join("lumora-vault"),
    };
    let config = VaultConfig::new(&data_dir).with_ollama_url(&args.ollama_url);
    let vault = Vault::open(&config)
        .await
        .with_context(|| format!("could not open the vault in {}", data_dir.display()))?;

    if !args.host.is_loopback() {
        tracing::warn!(
            host = %args.host,
            "listening beyond this computer: the API has no sign-in, so anyone who can reach it can read your documents"
        );
    }
    let address = SocketAddr::new(args.host, args.port);
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("could not listen on {address}"))?;
    tracing::info!(%address, data = %data_dir.display(), ollama = %args.ollama_url, "Lumora Vault API is ready");

    let app = router(AppState {
        vault,
        extra_hosts: args.allow_hosts,
    });
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
