//! Ticket #111: a mescla local×online reconhece a mesma faixa
//! quando o id difere só por acento/caixa.
//!
//! Aceite 3 (contrato busca→fila, no padrão do #102/#114), no nível
//! da API real (`build_app`): a faixa local está gravada com o id
//! sem acento (`chico buarque:construcao`, como nasceu em bancos
//! antigos) e o MusicBrainz devolve a mesma gravação com o id
//! acentuado (`chico buarque:construção`). A busca tem que devolver
//! UMA linha só — a local, cacheada, com o `mbid` — e enfileirar
//! essa linha passa no portão.

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use lacraia_core::{
    build_app, AppState, CompositeSimilarityEngine, Database, MediaResolver, PlaybackHub,
    TrackRecord,
};
use lacraia_shared::WsMessage;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use tokio::sync::broadcast;
use tower::ServiceExt;

const MBID: &str = "22222222-2222-4222-8222-222222222222";

/// Fixture MusicBrainz mínima (padrão do `e2e_hermetic_env_test`):
/// responde sempre a mesma gravação — "Construção", com acento —
/// em thread destacada que aceita em laço (sem join: join travaria
/// o teste em vez de fazê-lo falhar se a borda não for chamada).
fn start_fixture_musicbrainz() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut buf = [0u8; 8192];
            let _ = stream.read(&mut buf);
            let body = r#"{"recordings":[{"id":"22222222-2222-4222-8222-222222222222","title":"Construção","length":258000,"score":100,"artist-credit":[{"name":"Chico Buarque"}]}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    port
}

fn setup_test_context() -> (Database, axum::Router) {
    let port = start_fixture_musicbrainz();
    std::env::set_var(
        "LACRAIA_MUSICBRAINZ_URL",
        format!("http://127.0.0.1:{}/ws/2/recording", port),
    );
    let db = Database::open_in_memory().unwrap();
    let cache_dir = tempfile::tempdir().unwrap().path().to_path_buf();
    let (tx, _rx) = broadcast::channel::<WsMessage>(16);
    let hub = Arc::new(PlaybackHub::new(db.clone(), tx));
    let similarity = Arc::new(CompositeSimilarityEngine::new(None, db.clone()));
    let resolver = Arc::new(MediaResolver::new(cache_dir.clone(), db.clone()));
    let state = AppState {
        db: db.clone(),
        similarity,
        resolver,
        hub,
        cache_dir,
        daemon: None,
    };
    let app = build_app(state, None);
    (db, app)
}

fn local_unaccented_track() -> TrackRecord {
    TrackRecord {
        id: "chico buarque:construcao".into(),
        artist: "Chico Buarque".into(),
        title: "Construção".into(),
        duration_sec: 258,
        cached_path: Some("/cache/chico_buarque_construcao.webm".into()),
        genres: None,
        last_played_at: None,
        mbid: Some(MBID.into()),
    }
}

async fn search(app: &axum::Router, q: &str) -> Vec<serde_json::Value> {
    let req = Request::builder()
        .uri(format!("/api/search?q={}", q))
        .method("GET")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn enqueue(app: &axum::Router, payload: serde_json::Value) -> StatusCode {
    let req = Request::builder()
        .uri("/api/queue")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&payload).unwrap()))
        .unwrap();
    app.clone().oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn acceptance3_merged_line_is_single_and_enqueues_through_gate() {
    let (db, app) = setup_test_context();
    db.upsert_track(&local_unaccented_track()).unwrap();

    // A busca casa a faixa local (id sem acento) com o candidato
    // online (id acentuado): uma linha só, a local.
    let results = search(&app, "Chico").await;
    assert_eq!(
        results.len(),
        1,
        "local×online da mesma faixa não pode duplicar: {:?}",
        results
    );
    assert_eq!(results[0]["id"], "chico buarque:construcao");
    assert_eq!(results[0]["mbid"], MBID);
    assert_eq!(results[0]["cached"], true);

    // Enfileirar a linha mesclada, como o cockpit faz (id + mbid
    // que a busca devolveu), passa no portão — sem 400.
    let status = enqueue(
        &app,
        serde_json::json!({
            "track_id": results[0]["id"],
            "mbid": results[0]["mbid"],
            "cabin_id": "default",
            "action": "QUEUE_APPEND"
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a linha mesclada tem que enfileirar sem MUSICBRAINZ_REQUIRED"
    );
}
