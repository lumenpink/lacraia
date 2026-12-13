pub mod cli;

use cli::{handle_cli_args, spawn_startup_check};
use lacraia_core::{start_core, CoreConfig};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if handle_cli_args(&args).await? {
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "lacraia_core=info,tower_http=info".into()),
        )
        .init();

    // Bootstrap compartilhado com o core embarcado (desktop/Android):
    // ver `lacraia_core::bootstrap`. Aqui só muda a config (ambiente).
    let config = CoreConfig::server_from_env();
    spawn_startup_check();
    let handle = start_core(config)
        .await
        .map_err(|e| -> Box<dyn std::error::Error> { e })?;

    // Servidor roda até Ctrl-C / SIGINT, como antes.
    let _ = tokio::signal::ctrl_c().await;
    handle.stop().await;
    Ok(())
}
