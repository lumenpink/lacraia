//! Contrato hermético da suíte e2e (ticket #103): as bordas externas
//! do core são substituíveis por fixtures via ambiente.
//!
//! - `LACRAIA_MUSICBRAINZ_URL` aponta o provedor MusicBrainz para um
//!   servidor fixture local (a suíte Playwright sobe o dela em Node).
//! - `LACRAIA_RESOLUTION_MODE=embedded` faz o binário servidor subir
//!   no modo embarcado, para o cenário standalone rodar o binário real
//!   na configuração do APK (sem fallback yt-dlp).

use lacraia_core::similarity::MetaBrainzProvider;
use lacraia_core::{CoreConfig, ResolutionMode};
use std::io::{Read, Write};
use std::net::TcpListener;

/// O binário servidor (`server_from_env`) é o que a suíte e2e spawna:
/// sem uma forma de selecionar o modo embarcado por ambiente, o
/// cenário standalone testaria o modo errado (servidor, com yt-dlp).
#[test]
fn test_server_from_env_selects_embedded_mode() {
    std::env::remove_var("LACRAIA_RESOLUTION_MODE");
    assert_eq!(
        CoreConfig::server_from_env().resolution_mode,
        ResolutionMode::Server,
        "sem a variável, o padrão continua sendo o modo servidor"
    );

    std::env::set_var("LACRAIA_RESOLUTION_MODE", "embedded");
    let embedded = CoreConfig::server_from_env();
    std::env::remove_var("LACRAIA_RESOLUTION_MODE");
    assert_eq!(
        embedded.resolution_mode,
        ResolutionMode::Embedded,
        "LACRAIA_RESOLUTION_MODE=embedded deve selecionar o modo embarcado"
    );
}

/// A busca do provedor deve ir para a URL do ambiente — é assim que a
/// suíte troca o MusicBrainz real pela fixture local, sem rede externa
/// e com mbids determinísticos para o gate busca -> fila.
#[tokio::test]
async fn test_musicbrainz_provider_honors_env_url() {
    // Servidor fixture mínimo: uma resposta canned com título/mbid
    // inconfundíveis, em porta efêmera.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Thread destacada, sem join: se o provedor ignorar a fixture
    // (estado red), o accept nunca volta e um join travaria o teste
    // em vez de fazê-lo falhar.
    let _server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        let body = r#"{"recordings":[{"id":"42424242-4242-4242-4242-424242424242","title":"Faixa Fixture E2E","length":123000,"score":100,"artist-credit":[{"name":"Artista Fixture"}]}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(resp.as_bytes()).unwrap();
    });

    std::env::set_var(
        "LACRAIA_MUSICBRAINZ_URL",
        format!("http://127.0.0.1:{}/ws/2/recording", port),
    );
    let provider = MetaBrainzProvider::new();
    let results = provider.search_tracks("fixture", 5).await;
    std::env::remove_var("LACRAIA_MUSICBRAINZ_URL");

    let results = results.expect("a busca na fixture deve responder");
    assert_eq!(results.len(), 1, "a fixture devolve exatamente 1 gravação");
    assert_eq!(results[0].title, "Faixa Fixture E2E");
    assert_eq!(
        results[0].mbid.as_deref(),
        Some("42424242-4242-4242-4242-424242424242"),
        "o mbid da fixture deve chegar intacto ao candidato"
    );
}
