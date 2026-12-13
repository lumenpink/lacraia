//! Core embarcado do app desktop.
//!
//! Desde o ticket #91, isto é só um adaptador fino sobre o bootstrap
//! compartilhado da lib do core (`lacraia_core::bootstrap`), o mesmo
//! caminho usado pelo binário servidor e pelo JNI do Android.

use lacraia_core::{start_core, CoreConfig, CoreHandle};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::oneshot;

pub struct EmbeddedCoreHandle {
    pub port: u16,
    pub shutdown_tx: Option<oneshot::Sender<()>>,
    core: Option<CoreHandle>,
}

impl EmbeddedCoreHandle {
    pub fn stop(&mut self) {
        // Compatibilidade: o canal legado, se alguém ainda o segurar.
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(mut core) = self.core.take() {
            core.shutdown();
        }
    }
}

pub struct EmbeddedCoreManager;

impl EmbeddedCoreManager {
    /// Checks whether an external or already running server is alive at the specified URL.
    pub async fn is_server_alive(url: &str) -> bool {
        let health_url = format!("{}/health", url.trim_end_matches('/'));
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_millis(300))
            .build()
        {
            Ok(c) => c,
            Err(_) => return false,
        };

        match client.get(&health_url).send().await {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    /// Starts an autonomous embedded Lacraia Core daemon on the preferred port (or fallback if occupied).
    pub async fn start_embedded_server(
        preferred_port: u16,
        db_path: Option<&Path>,
        cache_dir: Option<&Path>,
    ) -> Result<EmbeddedCoreHandle, Box<dyn std::error::Error + Send + Sync>> {
        let data_dir = db_path
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        let mut config = CoreConfig::embedded(&data_dir, preferred_port);
        if let Some(p) = db_path {
            config.db_path = p.to_path_buf();
        }
        if let Some(c) = cache_dir {
            config.cache_dir = c.to_path_buf();
        }

        let core = start_core(config).await?;
        let port = core.port();
        Ok(EmbeddedCoreHandle {
            port,
            shutdown_tx: None,
            core: Some(core),
        })
    }
}
