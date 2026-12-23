//! Contrato do ticket #102: busca → fila com `mbid` explícito, busca sem
//! faixa sintética e gate do MusicBrainz preservado.
//!
//! O sintoma original: no standalone o app abria e nenhuma música
//! carregava, porque a busca do core descartava o `mbid` e o gate
//! (cockpit e `POST /api/queue`) recusava 100% dos próprios resultados.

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

fn setup_test_context(seeded: bool) -> (Database, axum::Router) {
    let db = Database::open_in_memory().unwrap();
    if seeded {
        // Ticket #114: não há mais seeds. A "seed" deste contrato é
        // uma fixture explícita e provada (com `mbid`), como uma
        // faixa que entrou pelo MusicBrainz e ficou no cache.
        db.upsert_track(&lacraia_core::TrackRecord {
            id: "mc serginho:vai lacraia".into(),
            artist: "MC Serginho".into(),
            title: "Vai Lacraia".into(),
            duration_sec: 240,
            cached_path: None,
            genres: Some("funk carioca".into()),
            last_played_at: None,
            mbid: Some("11111111-1111-4111-8111-111111111111".into()),
        })
        .unwrap();
    }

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

async fn post_queue(app: axum::Router, payload: serde_json::Value) -> (StatusCode, String) {
    let req = Request::builder()
        .uri("/api/queue")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&payload).unwrap()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

/// Aceite #102.1 (lado HTTP): o resultado de busca do MusicBrainz traz o
/// `mbid` em campo explícito e o `POST /api/queue` o consome como prova —
/// o `track_id` continua sendo o id `artista:título` que o daemon usa
/// para resolver artista/título.
#[tokio::test]
async fn test_queue_append_accepts_explicit_mbid_field() {
    let (_db, app) = setup_test_context(true);

    let payload = serde_json::json!({
        "track_id": "tim maia:azul da cor do mar",
        "mbid": "5b719463-e578-43bb-a320-c75c8d002f23",
        "cabin_id": "default",
        "action": "QUEUE_APPEND"
    });

    let (status, body) = post_queue(app, payload).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "Resultado de busca com mbid explícito deve ser enfileirável; corpo: {}",
        body
    );
}

/// O gate não pode ser afrouxado: sem nenhuma prova do MusicBrainz
/// (nem id validado, nem registro validado, nem campo `mbid`), a
/// recusa continua sendo 400 MUSICBRAINZ_REQUIRED.
#[tokio::test]
async fn test_queue_append_still_rejects_without_any_mb_proof() {
    let (_db, app) = setup_test_context(true);

    let payload = serde_json::json!({
        "track_id": "tim maia:azul da cor do mar",
        "cabin_id": "default",
        "action": "QUEUE_APPEND"
    });

    let (status, body) = post_queue(app, payload).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("MUSICBRAINZ_REQUIRED"),
        "corpo deve conter MUSICBRAINZ_REQUIRED: {}",
        body
    );
}

/// Um `mbid` que não é UUID do MusicBrainz não é prova: o campo
/// explícito passa pela mesma validação canônica dos ids.
#[tokio::test]
async fn test_queue_append_rejects_bogus_mbid_field() {
    let (_db, app) = setup_test_context(true);

    let payload = serde_json::json!({
        "track_id": "tim maia:azul da cor do mar",
        "mbid": "nao-e-um-uuid",
        "cabin_id": "default",
        "action": "QUEUE_APPEND"
    });

    let (status, _body) = post_queue(app, payload).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// Aceite #102.1/#102.2 (lado cockpit): o HTML consome o `mbid`
/// explícito no portão, mostra o erro de resolução em toast e tem
/// pill própria para `failed` — nada de PENDING eterno nem de
/// "sintonizando" sem fim.
#[test]
fn test_cockpit_consumes_mbid_and_surfaces_errors() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let html =
        std::fs::read_to_string(root.join("site/app/index.html")).expect("ler site/app/index.html");

    assert!(
        html.contains("candidate.mbid"),
        "o portão do cockpit deve consumir o campo mbid explícito"
    );
    assert!(
        html.contains("mbid: candidate.mbid"),
        "o fallback REST deve enviar o mbid ao POST /api/queue"
    );
    assert!(
        html.contains("FALHA NA RESOLUÇÃO"),
        "o erro de /api/resolve deve aparecer em toast"
    );
    assert!(
        html.contains("pill-failed") && html.contains("❌ FAILED"),
        "faixa failed deve ter pill própria, distinta de PENDING"
    );
}

/// A busca devolve o que o banco tem: com a faixa local provada
/// presente, o resultado a contém (mata o mutante que trocava o
/// corpo de `handle_search` por uma lista vazia constante).
#[tokio::test]
async fn test_search_returns_seeded_local_track() {
    let (_db, app) = setup_test_context(true);

    let req = Request::builder()
        .uri("/api/search?q=Vai%20Lacraia&limit=8")
        .method("GET")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let results: Vec<serde_json::Value> =
        serde_json::from_str(&String::from_utf8_lossy(&bytes)).unwrap();
    assert!(
        results.iter().any(|r| r["id"] == "mc serginho:vai lacraia"),
        "a seed local deve aparecer nos resultados: {:?}",
        results
    );
}

/// Aceite #102.3: busca sem resultado local nem online devolve lista
/// vazia — nunca a faixa sintética `Tripulação: <termo>`, que ninguém
/// consegue tocar.
#[tokio::test]
async fn test_search_without_results_returns_empty_not_synthetic() {
    let (_db, app) = setup_test_context(false);

    let req = Request::builder()
        .uri("/api/search?q=zxqwkjvut%20inexistente%2099999&limit=8")
        .method("GET")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let body = String::from_utf8_lossy(&bytes).to_string();
    let results: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert!(
        results.is_empty(),
        "busca sem resultado deve devolver [], obtido: {}",
        body
    );
    assert!(
        !body.contains("Tripula"),
        "nenhum item sintético da Tripulação pode aparecer: {}",
        body
    );
}
