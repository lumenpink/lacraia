//! Integração resolver → cache → serve com fixture gravada (sem rede):
//! faixa cacheada como `.webm` (Opus nativo, sem ffmpeg) resolve pelo
//! tier 0 e é servida em `/cache` com `audio/webm` e Range (206).
//! Cache legado `.opus` continua resolvendo e servindo.

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use lacraia_core::{
    build_app, AppState, CompositeSimilarityEngine, Database, MediaResolver, PlaybackHub,
};
use lacraia_shared::WsMessage;
use std::sync::Arc;
use tokio::sync::broadcast;
use tower::ServiceExt;

fn app_with_cache(cache_dir: std::path::PathBuf, db: Database) -> axum::Router {
    let similarity = Arc::new(CompositeSimilarityEngine::new(None, db.clone()));
    let resolver = Arc::new(MediaResolver::new_offline(cache_dir.clone(), db.clone()));
    let (tx, _rx) = broadcast::channel::<WsMessage>(10);
    let hub = Arc::new(PlaybackHub::new(db.clone(), tx));
    build_app(
        AppState {
            db,
            similarity,
            resolver,
            hub,
            cache_dir,
            daemon: None,
        },
        None,
    )
}

#[tokio::test]
async fn test_webm_fixture_resolves_and_serves_audio_webm_with_range() {
    let db = Database::open_in_memory().unwrap();
    let cache_dir = std::env::temp_dir().join(format!("lacraia_webm_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&cache_dir).unwrap();

    // Fixture gravada: bytes determinísticos no lugar do stream nativo.
    let fixture: Vec<u8> = (0u8..=255).cycle().take(4096).collect();
    std::fs::write(cache_dir.join("test_artist_test_track.webm"), &fixture).unwrap();

    let app = app_with_cache(cache_dir.clone(), db);

    // Resolver (tier 0, offline) aponta para o .webm.
    let req = Request::builder()
        .method("GET")
        .uri("/api/resolve?artist=Test%20Artist&title=Test%20Track&expectedDurationSec=210")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["streamUrl"].as_str().unwrap(),
        "/cache/test_artist_test_track.webm"
    );

    // Serve inteiro com content-type de áudio, não video/webm.
    let req = Request::builder()
        .method("GET")
        .uri("/cache/test_artist_test_track.webm")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        content_type.starts_with("audio/webm"),
        "content-type inesperado: {}",
        content_type
    );
    assert_eq!(resp.headers().get(header::ACCEPT_RANGES).unwrap(), "bytes");
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&body[..], &fixture[..]);

    // Range para seek: 206 com a fatia exata.
    let req = Request::builder()
        .method("GET")
        .uri("/cache/test_artist_test_track.webm")
        .header(header::RANGE, "bytes=1000-1999")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes 1000-1999/4096"
    );
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&body[..], &fixture[1000..2000]);

    // Range inválido: 416, sem vazar arquivo.
    let req = Request::builder()
        .method("GET")
        .uri("/cache/test_artist_test_track.webm")
        .header(header::RANGE, "bytes=99999-")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    let _ = std::fs::remove_dir_all(&cache_dir);
}

#[tokio::test]
async fn test_legacy_opus_cache_still_resolves_and_serves() {
    let db = Database::open_in_memory().unwrap();
    let cache_dir = std::env::temp_dir().join(format!("lacraia_opus_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::write(
        cache_dir.join("test_artist_test_track.opus"),
        b"LEGACY_OPUS_FIXTURE",
    )
    .unwrap();

    let app = app_with_cache(cache_dir.clone(), db);
    let req = Request::builder()
        .method("GET")
        .uri("/api/resolve?artist=Test%20Artist&title=Test%20Track&expectedDurationSec=210")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["streamUrl"].as_str().unwrap(),
        "/cache/test_artist_test_track.opus"
    );

    let req = Request::builder()
        .method("GET")
        .uri("/cache/test_artist_test_track.opus")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("audio/ogg"));

    let _ = std::fs::remove_dir_all(&cache_dir);
}
