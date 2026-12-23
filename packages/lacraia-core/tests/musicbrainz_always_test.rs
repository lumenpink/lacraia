//! Ticket #114: resultado de busca é sempre MusicBrainz.
//!
//! Aceites cobertos aqui, no nível da API real (`build_app`):
//! 1. Busca offline de faixa já cacheada devolve o resultado com o
//!    `mbid` gravado e enfileira sem 400 — inclusive enfileirando
//!    só pelo `track_id`, porque a prova mora na faixa registrada.
//! 2. Faixa sem `mbid` não aparece em `/api/search`.
//! 3. Banco novo nasce vazio: nenhuma faixa local existe antes de
//!    qualquer candidato passar pelo MusicBrainz (sem seeds).

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use lacraia_core::{
    build_app, AppState, CompositeSimilarityEngine, Database, MediaResolver, PlaybackHub,
    TrackRecord,
};
use lacraia_shared::WsMessage;
use std::sync::Arc;
use tokio::sync::broadcast;
use tower::ServiceExt;

const MBID: &str = "5b719463-e578-43bb-a320-c75c8d002f23";

fn setup_test_context() -> (Database, axum::Router) {
    // Borda MusicBrainz fechada (porta morta): a busca online falha
    // rápido e o que se exercita é o caminho local/cache — o cenário
    // offline do aceite 1.
    std::env::set_var(
        "LACRAIA_MUSICBRAINZ_URL",
        "http://127.0.0.1:9/ws/2/recording",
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

fn proven_cached_track() -> TrackRecord {
    TrackRecord {
        id: "artista prova:faixa cacheada".into(),
        artist: "Artista Prova".into(),
        title: "Faixa Cacheada".into(),
        duration_sec: 200,
        cached_path: Some("/cache/faixa-cacheada.webm".into()),
        genres: Some("prova".into()),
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
async fn acceptance1_offline_cached_track_searches_with_mbid_and_enqueues() {
    let (db, app) = setup_test_context();
    db.upsert_track(&proven_cached_track()).unwrap();

    // Busca offline: o resultado local carrega o mbid gravado.
    let results = search(&app, "cacheada").await;
    assert_eq!(results.len(), 1, "resultados: {:?}", results);
    assert_eq!(results[0]["mbid"], MBID, "resultado: {:?}", results[0]);
    assert_eq!(results[0]["cached"], true);

    // Enfileira com a prova que a busca devolveu: sem 400.
    let status = enqueue(
        &app,
        serde_json::json!({
            "track_id": "artista prova:faixa cacheada",
            "mbid": MBID,
            "cabin_id": "default",
            "action": "QUEUE_APPEND"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "enfileirar com mbid da busca");

    // Enfileira só pelo track_id: a prova gravada na faixa
    // registrada basta — o cache é pré-validado por construção.
    let status = enqueue(
        &app,
        serde_json::json!({
            "track_id": "artista prova:faixa cacheada",
            "cabin_id": "default",
            "action": "QUEUE_APPEND"
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "faixa registrada com mbid gravado deve enfileirar pelo id"
    );
}

#[tokio::test]
async fn acceptance2_unproven_track_never_appears_in_search() {
    let (db, app) = setup_test_context();
    let mut unproven = proven_cached_track();
    unproven.id = "artista prova:faixa sem prova".into();
    unproven.title = "Faixa Sem Prova".into();
    unproven.mbid = None;
    db.upsert_track(&unproven).unwrap();

    let results = search(&app, "prova").await;
    assert!(
        results
            .iter()
            .all(|r| r["id"] != "artista prova:faixa sem prova"),
        "faixa sem mbid não pode aparecer na busca: {:?}",
        results
    );
    assert!(
        results.iter().all(|r| !r["mbid"].is_null()),
        "todo resultado de busca carrega mbid: {:?}",
        results
    );
}

#[tokio::test]
async fn acceptance3_fresh_database_is_born_empty() {
    let (db, _app) = setup_test_context();
    // Sem seeds: banco novo não tem catálogo local nenhum.
    let all = db.search_tracks("", 50).unwrap();
    assert!(all.is_empty(), "banco novo nasce vazio, sem seeds");
    let any = db.search_tracks("lacraia", 50).unwrap();
    assert!(any.is_empty(), "nada de Vai Lacraia pré-carregado");
}
