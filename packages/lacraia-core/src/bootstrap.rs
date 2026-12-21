//! Bootstrap compartilhado do core (ticket #91).
//!
//! Um único caminho de subida do daemon, usado pelo binário servidor
//! (`main.rs`), pelo core embarcado do app desktop (`lacraia-app`) e pelo
//! JNI do Android (`lacraia-jni`). Nada de fork de lógica entre modos:
//! muda só a `CoreConfig`.

use crate::{
    build_app, AppState, CompositeSimilarityEngine, Database, MediaResolver, PlaybackHub,
    QueueDaemon, ResolutionMode,
};
use lacraia_shared::WsMessage;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;
use tracing::info;

pub type CoreResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// Endereço de escuta. Servidor: `0.0.0.0`. Embarcado: `127.0.0.1`.
    pub host: IpAddr,
    /// Porta pedida. `0` = efêmera (o sistema escolhe).
    pub port: u16,
    /// Se `true` e a porta estiver ocupada, tenta as 50 seguintes antes de
    /// cair para uma efêmera (comportamento histórico do embarcado).
    pub port_fallback_scan: bool,
    pub db_path: PathBuf,
    pub cache_dir: PathBuf,
    pub site_dir: Option<PathBuf>,
    pub lastfm_key: Option<String>,
    /// Modo de resolução (ticket #102): servidor admite o fallback
    /// `yt-dlp`; embarcado o proíbe e preserva o erro do Tier 1.
    pub resolution_mode: ResolutionMode,
    /// Chave master fornecida por quem sobe o core (standalone: gerada e
    /// guardada pelo app). Quando presente, é a fonte da verdade e é
    /// persistida no banco. Quando ausente, vale o comportamento do
    /// servidor: `LACRAIA_MASTER_KEY` do ambiente ou chave aleatória
    /// gerada e persistida.
    pub master_key: Option<String>,
}

/// Modo de resolução a partir de `LACRAIA_RESOLUTION_MODE`: só o
/// valor `embedded` seleciona o modo embarcado; ausente ou qualquer
/// outro valor mantém o padrão histórico do binário (servidor). É a
/// forma de a suíte e2e rodar o binário real na configuração do
/// standalone (ticket #103) sem fork de lógica.
fn resolution_mode_from_env(raw: Option<&str>) -> ResolutionMode {
    match raw.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("embedded") => ResolutionMode::Embedded,
        _ => ResolutionMode::Server,
    }
}

impl CoreConfig {
    /// Config do binário servidor, a partir do ambiente — mesmos defaults
    /// históricos do `main.rs`.
    pub fn server_from_env() -> Self {
        let cache_dir =
            PathBuf::from(std::env::var("LACRAIA_CACHE_DIR").unwrap_or_else(|_| "./cache".into()));
        let db_path = PathBuf::from(
            std::env::var("LACRAIA_DB_PATH").unwrap_or_else(|_| "./lacraia.sqlite".into()),
        );
        let site_dir = std::env::var("LACRAIA_SITE_DIR")
            .map(PathBuf::from)
            .ok()
            .or_else(|| {
                let default_dir = PathBuf::from("./site");
                if default_dir.exists() {
                    Some(default_dir)
                } else {
                    None
                }
            });
        let port: u16 = std::env::var("PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(8080);
        Self {
            host: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port,
            port_fallback_scan: false,
            db_path,
            cache_dir,
            site_dir,
            lastfm_key: std::env::var("LASTFM_API_KEY").ok(),
            resolution_mode: resolution_mode_from_env(
                std::env::var("LACRAIA_RESOLUTION_MODE").ok().as_deref(),
            ),
            master_key: None,
        }
    }

    /// Config do core embarcado (desktop/Android): loopback, dados dentro
    /// do diretório privado de quem hospeda.
    pub fn embedded(data_dir: &std::path::Path, port: u16) -> Self {
        Self {
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
            port_fallback_scan: port != 0,
            db_path: data_dir.join("lacraia.sqlite"),
            cache_dir: data_dir.join("cache"),
            site_dir: None,
            lastfm_key: None,
            resolution_mode: ResolutionMode::Embedded,
            master_key: None,
        }
    }
}

/// Diretório de storage do oxipipe: o pai do banco quando ele existe
/// (é o diretório de dados de quem hospeda); sem pai utilizável
/// (banco relativo ao CWD), cai para o diretório de cache.
fn storage_dir_for(db_path: &std::path::Path, cache_dir: &std::path::Path) -> PathBuf {
    db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| cache_dir.to_path_buf())
}

/// Handle de um core em execução. `stop()` encerra o servidor HTTP com
/// graceful shutdown e aborta as tarefas de fundo (daemon de fila e
/// ticker de telemetria).
pub struct CoreHandle {
    port: u16,
    shutdown_tx: Option<oneshot::Sender<()>>,
    server_task: Option<JoinHandle<()>>,
    background: Vec<JoinHandle<()>>,
}

impl CoreHandle {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn local_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn is_running(&self) -> bool {
        self.server_task
            .as_ref()
            .map(|t| !t.is_finished())
            .unwrap_or(false)
    }

    /// Sinaliza o encerramento sem esperar as tarefas terminarem.
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        for task in self.background.drain(..) {
            task.abort();
        }
    }

    /// Encerra e espera o servidor terminar (com teto de 5 s).
    pub async fn stop(mut self) {
        self.shutdown();
        if let Some(task) = self.server_task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
        }
    }
}

/// Sobe o core completo: banco, motores, daemon de fila, hub e servidor
/// HTTP, numa tarefa em segundo plano.
pub async fn start_core(config: CoreConfig) -> CoreResult<CoreHandle> {
    tokio::fs::create_dir_all(&config.cache_dir).await?;
    if let Some(parent) = config.db_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    let db = Database::open(&config.db_path)?;
    // A chave fornecida por quem hospeda (standalone) é persistida antes
    // de qualquer seed, para o seed reutilizá-la em vez de gerar outra.
    db.ensure_master_key_with(config.master_key.as_deref())?;
    db.seed_defaults_if_empty()?;

    let similarity = Arc::new(CompositeSimilarityEngine::new(
        config.lastfm_key.clone(),
        db.clone(),
    ));
    // O storage do oxipipe mora no diretório de dados de quem hospeda
    // (pai do banco; no Android, o filesDir) — nunca no CWD.
    let storage_dir = storage_dir_for(&config.db_path, &config.cache_dir);
    let resolver = Arc::new(MediaResolver::with_options(
        config.cache_dir.clone(),
        db.clone(),
        config.resolution_mode,
        storage_dir,
    ));

    let (tx, _rx) = broadcast::channel::<WsMessage>(100);
    let hub = Arc::new(PlaybackHub::new(db.clone(), tx));
    let ticker = hub.clone().start_telemetry_ticker();

    let daemon = Arc::new(QueueDaemon::new(
        db.clone(),
        resolver.clone(),
        similarity.clone(),
        hub.clone(),
        5, // Lookahead window of 5 tracks ahead
        Duration::from_secs(3),
    ));
    let daemon_task = daemon.clone().start();

    let state = AppState {
        db,
        similarity,
        resolver,
        hub,
        cache_dir: config.cache_dir.clone(),
        daemon: Some(daemon),
    };

    let (listener, actual_port) = bind_listener(&config).await?;
    let app = build_app(state, config.site_dir.clone());
    info!(
        "La Craia Core listening on http://{}",
        listener.local_addr()?
    );

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let server_task = tokio::spawn(async move {
        let server = axum::serve(listener, app).with_graceful_shutdown(async move {
            let _ = shutdown_rx.await;
        });
        if let Err(e) = server.await {
            tracing::warn!("Core server finished with error: {}", e);
        }
    });

    Ok(CoreHandle {
        port: actual_port,
        shutdown_tx: Some(shutdown_tx),
        server_task: Some(server_task),
        background: vec![ticker, daemon_task],
    })
}

async fn bind_listener(config: &CoreConfig) -> CoreResult<(TcpListener, u16)> {
    if config.port == 0 || !config.port_fallback_scan {
        let listener = TcpListener::bind(SocketAddr::new(config.host, config.port)).await?;
        let port = listener.local_addr()?.port();
        return Ok((listener, port));
    }

    let mut candidate = config.port;
    let max_port = config.port.saturating_add(50);
    while candidate <= max_port {
        if let Ok(listener) = TcpListener::bind(SocketAddr::new(config.host, candidate)).await {
            return Ok((listener, candidate));
        }
        candidate += 1;
    }

    let listener = TcpListener::bind(SocketAddr::new(config.host, 0)).await?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Só `embedded` (qualquer caixa, com espaços) muda o modo; o
    /// resto — inclusive ausência — é o servidor histórico.
    #[test]
    fn resolution_mode_from_env_only_embedded_switches() {
        assert_eq!(resolution_mode_from_env(None), ResolutionMode::Server);
        assert_eq!(
            resolution_mode_from_env(Some("server")),
            ResolutionMode::Server
        );
        assert_eq!(
            resolution_mode_from_env(Some("qualquer")),
            ResolutionMode::Server
        );
        assert_eq!(
            resolution_mode_from_env(Some("embedded")),
            ResolutionMode::Embedded
        );
        assert_eq!(
            resolution_mode_from_env(Some(" Embedded ")),
            ResolutionMode::Embedded
        );
    }

    /// O pai do banco manda no storage; pai vazio (banco relativo)
    /// cai para o cache — nunca o CWD implícito do oxipipe.
    #[test]
    fn storage_dir_for_prefers_db_parent() {
        let cache = PathBuf::from("/dados/cache");
        assert_eq!(
            storage_dir_for(std::path::Path::new("/dados/lacraia.sqlite"), &cache),
            PathBuf::from("/dados")
        );
        assert_eq!(
            storage_dir_for(std::path::Path::new("lacraia.sqlite"), &cache),
            cache
        );
    }
}
