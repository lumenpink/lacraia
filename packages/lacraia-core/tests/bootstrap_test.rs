//! Integração do bootstrap compartilhado (ticket #91): o mesmo caminho
//! que sobe o servidor sobe o core embarcado/JNI. Sem rede externa.

use lacraia_core::{start_core, CoreConfig, Database, ResolutionMode};
use std::time::Duration;

/// Ticket #102: o modo de resolução nasce da config — embarcado
/// proíbe o yt-dlp, servidor o admite. É esta fiação que faz o
/// standalone devolver o erro do Tier 1 em vez do erro do fallback.
#[test]
fn bootstrap_resolution_mode_comes_from_config_kind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let embedded = CoreConfig::embedded(dir.path(), 0);
    assert_eq!(embedded.resolution_mode, ResolutionMode::Embedded);

    let server = CoreConfig::server_from_env();
    assert_eq!(server.resolution_mode, ResolutionMode::Server);
}

async fn wait_health(port: u16) -> reqwest::Response {
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{}/health", port);
    let mut last_err = None;
    for _ in 0..50 {
        match client.get(&url).send().await {
            Ok(resp) => return resp,
            Err(e) => {
                last_err = Some(e);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    panic!("health não respondeu na porta {}: {:?}", port, last_err);
}

#[tokio::test]
async fn bootstrap_start_health_stop_and_restart_with_app_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    // Chave fictícia de teste, gerada para este teste — não é segredo real.
    let app_key = "mst_test_bootstrap_0000000000000000000000000000deadbeef";

    let mut config = CoreConfig::embedded(dir.path(), 0);
    config.master_key = Some(app_key.to_string());
    let handle = start_core(config).await.expect("primeira subida");
    let port = handle.port();
    assert!(port > 0, "porta efêmera deve ser resolvida");
    assert!(handle.is_running());

    let resp = wait_health(port).await;
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    assert_eq!(resp.text().await.unwrap(), "OK");

    // A chave fornecida por quem hospeda foi persistida no banco.
    let db = Database::open(dir.path().join("lacraia.sqlite")).expect("reabrir banco");
    assert_eq!(db.get_master_key().expect("ler chave"), app_key);
    drop(db);

    handle.stop().await;

    // Depois do stop, a porta não responde mais.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(300))
        .build()
        .unwrap();
    let after = client
        .get(format!("http://127.0.0.1:{}/health", port))
        .send()
        .await;
    assert!(after.is_err(), "porta deveria estar fechada após stop()");

    // Reinício limpo sobre os mesmos diretórios, sem chave no config:
    // a chave persistida continua sendo a do app.
    let config2 = CoreConfig::embedded(dir.path(), 0);
    let handle2 = start_core(config2).await.expect("segunda subida");
    let resp2 = wait_health(handle2.port()).await;
    assert_eq!(resp2.status(), reqwest::StatusCode::OK);
    handle2.stop().await;

    let db = Database::open(dir.path().join("lacraia.sqlite")).expect("reabrir banco 2");
    assert_eq!(db.get_master_key().expect("ler chave 2"), app_key);
}

#[tokio::test]
async fn bootstrap_without_key_generates_persisted_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = CoreConfig::embedded(dir.path(), 0);
    let handle = start_core(config).await.expect("subida");
    let resp = wait_health(handle.port()).await;
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    handle.stop().await;

    let db = Database::open(dir.path().join("lacraia.sqlite")).expect("reabrir banco");
    let key = db.get_master_key().expect("chave gerada");
    assert!(
        key.starts_with("mst_"),
        "chave gerada deve ter o prefixo mst_"
    );
}
