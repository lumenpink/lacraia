use axum::{
    body::Body,
    extract::{ws::WebSocketUpgrade, Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use lacraia_shared::{Track, WsMessage};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
use tower_http::{
    cors::{Any, CorsLayer},
    services::ServeDir,
    trace::TraceLayer,
};
use tracing::info;

pub mod bootstrap;
pub mod db;
pub mod queue_daemon;
pub mod relay;
pub mod resolver;
pub mod similarity;
pub mod ws;

pub use bootstrap::{start_core, CoreConfig, CoreHandle, CoreResult};
pub use relay::{build_relay_app, start_relay_host_connector};

pub use db::{
    CabinPlaybackState, Database, DbError, QueueEntry, QueueState, SystemSettings, TrackRecord,
};
pub use queue_daemon::QueueDaemon;
pub use resolver::{MediaResolver, ResolutionMode, ResolverError, TrackResolution};
pub use similarity::{CompositeSimilarityEngine, SimilarityEngine};
pub use ws::PlaybackHub;

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub similarity: Arc<CompositeSimilarityEngine>,
    pub resolver: Arc<MediaResolver>,
    pub hub: Arc<PlaybackHub>,
    pub cache_dir: PathBuf,
    pub daemon: Option<Arc<QueueDaemon>>,
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TrackSearchResult {
    pub id: String,
    pub artist: String,
    pub title: String,
    /// Identificador da gravação no MusicBrainz, quando o provedor
    /// online o forneceu (ticket #102). É o campo explícito que o
    /// gate da fila consome: sem ele (e sem cache), o resultado não
    /// é enfileirável.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mbid: Option<String>,
    #[serde(rename = "durationSec")]
    pub duration_sec: u64,
    pub cached: bool,
    #[serde(
        rename = "streamUrl",
        alias = "stream_url",
        skip_serializing_if = "Option::is_none"
    )]
    pub stream_url: Option<String>,
    pub genres: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RadioQuery {
    pub artist: String,
    pub track: String,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct ResolveQuery {
    pub artist: String,
    pub title: String,
    #[serde(
        alias = "expected_duration_sec",
        rename = "expectedDurationSec",
        default = "default_resolve_duration"
    )]
    pub expected_duration_sec: u64,
}

pub fn default_resolve_duration() -> u64 {
    210
}

#[derive(Debug, Deserialize)]
pub struct CabinJoinRequest {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub name: String,
    pub device: Option<String>,
    pub key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CabinJoinResponse {
    pub token: String,
    #[serde(rename = "passengerId")]
    pub passenger_id: String,
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub role: String,
}

#[derive(Debug, Deserialize)]
pub struct CabinInfoQuery {
    pub token: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CabinDetailsResponse {
    pub id: String,
    pub name: String,
    #[serde(rename = "isLocked")]
    pub is_locked: bool,
    #[serde(rename = "passengersCount")]
    pub passengers_count: usize,
    #[serde(rename = "passengerKey", skip_serializing_if = "Option::is_none")]
    pub passenger_key: Option<String>,
    #[serde(rename = "isPilot", skip_serializing_if = "Option::is_none")]
    pub is_pilot: Option<bool>,
    #[serde(rename = "vanHash", skip_serializing_if = "Option::is_none")]
    pub van_hash: Option<String>,
    #[serde(rename = "pin", skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(rename = "bouncerEnabled")]
    pub bouncer_enabled: bool,
}

#[derive(Debug, Serialize)]
pub struct CabinListItem {
    pub id: String,
    pub name: String,
    #[serde(rename = "isLocked")]
    pub is_locked: bool,
    #[serde(rename = "passengersCount")]
    pub passengers_count: usize,
}

#[derive(Debug, Deserialize)]
pub struct CabinCreateRequest {
    pub id: String,
    pub name: String,
    #[serde(rename = "masterKey")]
    pub master_key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CabinCreateResponse {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub name: String,
    #[serde(rename = "pilotToken")]
    pub pilot_token: String,
    #[serde(rename = "passengerKey")]
    pub passenger_key: String,
    #[serde(rename = "pilotUrl")]
    pub pilot_url: String,
    #[serde(rename = "passengerUrl")]
    pub passenger_url: String,
    #[serde(rename = "vanHash", skip_serializing_if = "Option::is_none")]
    pub van_hash: Option<String>,
    #[serde(rename = "pin", skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CabinRotateKeyRequest {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub token: Option<String>,
    #[serde(rename = "masterKey")]
    pub master_key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CabinRotateKeyResponse {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    #[serde(rename = "passengerKey")]
    pub passenger_key: String,
}

#[derive(Debug, Deserialize)]
pub struct CabinVerifyPinRequest {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub pin: String,
}

#[derive(Debug, Serialize)]
pub struct CabinVerifyPinResponse {
    pub valid: bool,
}

#[derive(Debug, Deserialize)]
pub struct CabinRotatePinRequest {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub token: Option<String>,
    #[serde(rename = "masterKey")]
    pub master_key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CabinRotatePinResponse {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub pin: String,
}

#[derive(Debug, Deserialize)]
pub struct CabinSetBouncerRequest {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub enabled: bool,
    pub token: Option<String>,
    #[serde(rename = "masterKey")]
    pub master_key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CabinSetBouncerResponse {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    pub enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct CabinApprovePassengerRequest {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    #[serde(rename = "passengerId")]
    pub passenger_id: String,
    pub approved: bool,
    pub token: Option<String>,
    #[serde(rename = "masterKey")]
    pub master_key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CabinApprovePassengerResponse {
    #[serde(rename = "cabinId")]
    pub cabin_id: String,
    #[serde(rename = "passengerId")]
    pub passenger_id: String,
    pub approved: bool,
}

#[derive(Debug, Deserialize)]
pub struct MasterAuthRequest {
    #[serde(rename = "masterKey")]
    pub master_key: String,
}

#[derive(Debug, Serialize)]
pub struct MasterAuthResponse {
    pub valid: bool,
    pub role: String,
}

#[derive(Debug, Deserialize)]
pub struct EnqueueRequest {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(alias = "trackId")]
    pub track_id: String,
    /// Prova explícita do MusicBrainz que acompanha um resultado de
    /// busca (ticket #102): o `mbid` que `GET /api/search` devolveu
    /// para esta faixa. Passa pela mesma validação canônica dos ids.
    #[serde(default)]
    pub mbid: Option<String>,
    #[serde(alias = "requestedBy")]
    pub requested_by: Option<String>,
    #[serde(alias = "cabinId")]
    pub cabin_id: Option<String>,
}

pub async fn health_check() -> &'static str {
    "OK"
}

pub async fn handle_cabin_join(
    State(state): State<AppState>,
    Json(payload): Json<CabinJoinRequest>,
) -> Result<Json<CabinJoinResponse>, (StatusCode, String)> {
    if state.db.is_cabin_locked(&payload.cabin_id).unwrap_or(false) {
        return Err((
            StatusCode::FORBIDDEN,
            "CABIN_LOCKED: Portas trancadas pelo piloto".into(),
        ));
    }

    let cabin = state.db.get_cabin(&payload.cabin_id).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("DB error: {}", e),
        )
    })?;

    if let Some(cab) = cabin {
        if !cab.passenger_key.is_empty() {
            let provided = payload.key.as_deref().unwrap_or_default();
            if !state
                .db
                .verify_passenger_key(&payload.cabin_id, provided)
                .unwrap_or(false)
            {
                return Err((
                    StatusCode::FORBIDDEN,
                    "INVALID_KEY: Chave de embarque inválida ou expirada".into(),
                ));
            }
        }
    } else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("Cabine '{}' não encontrada", payload.cabin_id),
        ));
    }

    let token = format!(
        "psg_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..12]
    );
    match state.db.add_passenger(
        &payload.cabin_id,
        &payload.name,
        payload.device.as_deref(),
        &token,
    ) {
        Ok(record) => {
            let passengers = state
                .db
                .get_active_passengers(&payload.cabin_id)
                .unwrap_or_default();
            let is_locked = state.db.is_cabin_locked(&payload.cabin_id).unwrap_or(false);
            let _ = state
                .hub
                .tx
                .send(WsMessage::CrewUpdate(lacraia_shared::CrewUpdate {
                    cabin_id: payload.cabin_id.clone(),
                    is_locked,
                    passengers,
                }));

            Ok(Json(CabinJoinResponse {
                token: record.token,
                passenger_id: record.id,
                cabin_id: record.cabin_id,
                role: "PASSENGER".into(),
            }))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to register passenger: {}", e),
        )),
    }
}

pub fn is_valid_master(provided: &str, configured: &str) -> bool {
    // Falha fechada: só a chave configurada (env ou gerada e persistida no
    // banco) autentica. Nenhum valor padrão/conhecido é aceito.
    !provided.trim().is_empty() && !configured.is_empty() && provided == configured
}

pub async fn handle_cabin_create(
    State(state): State<AppState>,
    Json(payload): Json<CabinCreateRequest>,
) -> Result<Json<CabinCreateResponse>, (StatusCode, String)> {
    let configured_master = state
        .db
        .get_master_key()
        .unwrap_or_else(|_| std::env::var("LACRAIA_MASTER_KEY").unwrap_or_default());
    let provided_master = payload.master_key.as_deref().unwrap_or_default();

    if !is_valid_master(provided_master, &configured_master) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED: Apenas a Master pode criar novas cabines".into(),
        ));
    }

    let cabin_id = payload.id.trim().to_lowercase().replace(' ', "-");
    if cabin_id.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "ID da cabine inválido".into()));
    }

    let pilot_token = format!(
        "plt_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..16]
    );
    let passenger_key = format!(
        "key_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..12]
    );

    match state
        .db
        .create_cabin(&cabin_id, &payload.name, &pilot_token, &passenger_key)
    {
        Ok(rec) => Ok(Json(CabinCreateResponse {
            cabin_id: rec.id.clone(),
            name: rec.name,
            pilot_token: rec.pilot_token.clone(),
            passenger_key: rec.passenger_key.clone(),
            pilot_url: format!("/app?cabin={}&pilot_token={}", rec.id, rec.pilot_token),
            passenger_url: format!("/app?cabin={}&key={}", rec.id, rec.passenger_key),
            van_hash: Some(rec.van_hash),
            pin: Some(rec.pin),
        })),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Falha ao criar cabine: {}", e),
        )),
    }
}

fn check_pilot_or_master(
    db: &Database,
    cabin_id: &str,
    token: Option<&str>,
    master_key: Option<&str>,
) -> bool {
    let configured_master = db
        .get_master_key()
        .unwrap_or_else(|_| std::env::var("LACRAIA_MASTER_KEY").unwrap_or_default());
    if is_valid_master(master_key.unwrap_or_default(), &configured_master) {
        return true;
    }
    if let Some(tok) = token {
        db.validate_token(cabin_id, tok, Some(&configured_master))
            .unwrap_or(None)
            == Some(lacraia_shared::Role::Pilot)
    } else {
        false
    }
}

pub async fn handle_cabin_rotate_key(
    State(state): State<AppState>,
    Json(payload): Json<CabinRotateKeyRequest>,
) -> Result<Json<CabinRotateKeyResponse>, (StatusCode, String)> {
    if !check_pilot_or_master(
        &state.db,
        &payload.cabin_id,
        payload.token.as_deref(),
        payload.master_key.as_deref(),
    ) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED: Apenas o Piloto da cabine ou a Master podem rotacionar a chave".into(),
        ));
    }

    let new_key = format!(
        "key_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..12]
    );
    match state.db.rotate_passenger_key(&payload.cabin_id, &new_key) {
        Ok(()) => Ok(Json(CabinRotateKeyResponse {
            cabin_id: payload.cabin_id,
            passenger_key: new_key,
        })),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Falha ao rotacionar chave: {}", e),
        )),
    }
}

pub async fn handle_cabin_verify_pin(
    State(state): State<AppState>,
    Json(payload): Json<CabinVerifyPinRequest>,
) -> Result<Json<CabinVerifyPinResponse>, (StatusCode, String)> {
    match state.db.verify_cabin_pin(&payload.cabin_id, &payload.pin) {
        Ok(valid) => Ok(Json(CabinVerifyPinResponse { valid })),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Falha ao verificar PIN: {}", e),
        )),
    }
}

pub async fn handle_cabin_rotate_pin(
    State(state): State<AppState>,
    Json(payload): Json<CabinRotatePinRequest>,
) -> Result<Json<CabinRotatePinResponse>, (StatusCode, String)> {
    if !check_pilot_or_master(
        &state.db,
        &payload.cabin_id,
        payload.token.as_deref(),
        payload.master_key.as_deref(),
    ) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED: Apenas o Piloto da cabine ou a Master podem rotacionar o PIN".into(),
        ));
    }

    match state.db.rotate_cabin_pin(&payload.cabin_id) {
        Ok(new_pin) => Ok(Json(CabinRotatePinResponse {
            cabin_id: payload.cabin_id,
            pin: new_pin,
        })),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Falha ao rotacionar PIN: {}", e),
        )),
    }
}

pub async fn handle_cabin_set_bouncer(
    State(state): State<AppState>,
    Json(payload): Json<CabinSetBouncerRequest>,
) -> Result<Json<CabinSetBouncerResponse>, (StatusCode, String)> {
    if !check_pilot_or_master(
        &state.db,
        &payload.cabin_id,
        payload.token.as_deref(),
        payload.master_key.as_deref(),
    ) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED: Apenas o Piloto da cabine ou a Master podem alterar o modo porteiro"
                .into(),
        ));
    }

    match state
        .db
        .set_bouncer_mode(&payload.cabin_id, payload.enabled)
    {
        Ok(()) => {
            let update = state
                .hub
                .build_state_update_for_cabin(&payload.cabin_id)
                .await;
            let _ = state.hub.tx.send(update);
            Ok(Json(CabinSetBouncerResponse {
                cabin_id: payload.cabin_id,
                enabled: payload.enabled,
            }))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Falha ao alterar modo porteiro: {}", e),
        )),
    }
}

pub async fn handle_cabin_approve_passenger(
    State(state): State<AppState>,
    Json(payload): Json<CabinApprovePassengerRequest>,
) -> Result<Json<CabinApprovePassengerResponse>, (StatusCode, String)> {
    if !check_pilot_or_master(
        &state.db,
        &payload.cabin_id,
        payload.token.as_deref(),
        payload.master_key.as_deref(),
    ) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED: Apenas o Piloto da cabine ou a Master podem aprovar passageiros".into(),
        ));
    }

    match state
        .db
        .approve_passenger(&payload.passenger_id, payload.approved)
    {
        Ok(()) => {
            let update = state
                .hub
                .build_state_update_for_cabin(&payload.cabin_id)
                .await;
            let _ = state.hub.tx.send(update);
            Ok(Json(CabinApprovePassengerResponse {
                cabin_id: payload.cabin_id,
                passenger_id: payload.passenger_id,
                approved: payload.approved,
            }))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Falha ao atualizar aprovação de passageiro: {}", e),
        )),
    }
}

pub async fn handle_cabin_by_van_hash(
    State(state): State<AppState>,
    AxumPath(van_hash): AxumPath<String>,
) -> Result<Json<CabinDetailsResponse>, (StatusCode, String)> {
    let cabin = state.db.get_cabin_by_van_hash(&van_hash).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("DB error: {}", e),
        )
    })?;

    if let Some(c) = cabin {
        let passengers = state.db.get_active_passengers(&c.id).unwrap_or_default();
        Ok(Json(CabinDetailsResponse {
            id: c.id,
            name: c.name,
            is_locked: c.is_locked,
            passengers_count: passengers.len(),
            passenger_key: None,
            is_pilot: Some(false),
            van_hash: Some(c.van_hash),
            pin: None,
            bouncer_enabled: c.bouncer_enabled,
        }))
    } else {
        Err((StatusCode::NOT_FOUND, "Cabine da Van não encontrada".into()))
    }
}

pub async fn handle_list_cabins(
    State(state): State<AppState>,
) -> Result<Json<Vec<CabinListItem>>, (StatusCode, String)> {
    match state.db.list_cabins() {
        Ok(cabins) => {
            let list = cabins
                .into_iter()
                .map(|c| {
                    let passengers = state.db.get_active_passengers(&c.id).unwrap_or_default();
                    CabinListItem {
                        id: c.id,
                        name: c.name,
                        is_locked: c.is_locked,
                        passengers_count: passengers.len(),
                    }
                })
                .collect();
            Ok(Json(list))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to list cabins: {}", e),
        )),
    }
}

pub async fn handle_master_auth(
    State(state): State<AppState>,
    Json(payload): Json<MasterAuthRequest>,
) -> Result<Json<MasterAuthResponse>, (StatusCode, String)> {
    let configured_master = state
        .db
        .get_master_key()
        .unwrap_or_else(|_| std::env::var("LACRAIA_MASTER_KEY").unwrap_or_default());
    if is_valid_master(&payload.master_key, &configured_master) {
        Ok(Json(MasterAuthResponse {
            valid: true,
            role: "MASTER".into(),
        }))
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED: Chave Master incorreta".into(),
        ))
    }
}

pub async fn handle_cabin_info(
    State(state): State<AppState>,
    AxumPath(cabin_id): AxumPath<String>,
    Query(query): Query<CabinInfoQuery>,
) -> Result<Json<CabinDetailsResponse>, (StatusCode, String)> {
    let configured_master = state
        .db
        .get_master_key()
        .unwrap_or_else(|_| std::env::var("LACRAIA_MASTER_KEY").unwrap_or_default());
    let role = if let Some(ref tok) = query.token {
        state
            .db
            .validate_token(&cabin_id, tok, Some(&configured_master))
            .unwrap_or(None)
    } else {
        None
    };

    let is_pilot = role == Some(lacraia_shared::Role::Pilot);
    let cabin = state.db.get_cabin(&cabin_id).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("DB error: {}", e),
        )
    })?;

    if let Some(c) = cabin {
        let passengers = state
            .db
            .get_active_passengers(&cabin_id)
            .unwrap_or_default();
        Ok(Json(CabinDetailsResponse {
            id: c.id,
            name: c.name,
            is_locked: c.is_locked,
            passengers_count: passengers.len(),
            passenger_key: if is_pilot {
                Some(c.passenger_key)
            } else {
                None
            },
            is_pilot: Some(is_pilot),
            van_hash: Some(c.van_hash),
            pin: if is_pilot { Some(c.pin) } else { None },
            bouncer_enabled: c.bouncer_enabled,
        }))
    } else {
        Err((StatusCode::NOT_FOUND, "Cabine não encontrada".into()))
    }
}

/// Junta resultados locais (banco) e candidatos online na resposta
/// da busca, propagando o `mbid` do provedor (ticket #102):
///
/// - candidato online novo entra com o seu `mbid`;
/// - faixa local que o provedor também retornou (mesma faixa) é
///   anotada com o `mbid` dele, sem duplicar;
/// - nada é inventado: sem resultado local nem online, a lista é
///   vazia — a faixa sintética `Tripulação: <termo>` não existe mais.
///
/// "Mesma faixa" é casamento por id **normalizado** (ticket #111):
/// sem acentos e em caixa baixa, por `db::strip_accents` — a
/// normalização canônica do projeto, a mesma do resolver e da busca
/// normalizada no banco. Sem ela, o id local sem acento
/// (`chico buarque:construcao`, como nasceu em bancos antigos) e o
/// id online acentuado (`chico buarque:construção`) viravam duas
/// linhas para a mesma música.
fn merge_search_results(
    local: Vec<TrackRecord>,
    online: Vec<similarity::SimilarityCandidate>,
    limit: usize,
) -> Vec<TrackSearchResult> {
    let mbid_by_normalized_id: std::collections::HashMap<String, &str> = online
        .iter()
        .filter_map(|c| {
            c.mbid
                .as_deref()
                .map(|m| (db::strip_accents(&c.id), m))
        })
        .collect();

    let mut results: Vec<TrackSearchResult> = Vec::new();
    for t in local {
        let stream_url = t.cached_path.as_deref().map(|p| {
            let filename = std::path::Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(p);
            format!("/cache/{}", filename)
        });
        // Ticket #114: a prova da faixa local é o `mbid` **gravado**
        // nela; a anotação do candidato online da mesma consulta é
        // só o reforço (é o que a mescla do #102 fazia, e segue
        // valendo para linhas antigas anotáveis).
        let mbid = t.mbid.clone().or_else(|| {
            mbid_by_normalized_id
                .get(&db::strip_accents(&t.id))
                .map(|m| m.to_string())
        });
        results.push(TrackSearchResult {
            id: t.id,
            artist: t.artist,
            title: t.title,
            mbid,
            duration_sec: t.duration_sec,
            cached: t.cached_path.is_some(),
            stream_url,
            genres: t.genres,
        });
    }

    for c in online {
        if results.len() >= limit {
            break;
        }
        // Ticket #111: o candidato é duplicata se alguma linha já
        // presente (local ou online anterior) tem o mesmo id
        // normalizado — acento/caixa não criam faixa nova.
        let normalized = db::strip_accents(&c.id);
        if results
            .iter()
            .any(|r| db::strip_accents(&r.id) == normalized)
        {
            continue;
        }
        results.push(TrackSearchResult {
            id: c.id,
            artist: c.artist,
            title: c.title,
            mbid: c.mbid,
            duration_sec: c.duration_sec.unwrap_or(210),
            cached: false,
            stream_url: None,
            genres: Some("jukebox".to_string()),
        });
    }

    results.truncate(limit);
    results
}

pub async fn handle_search(
    State(state): State<AppState>,
    Query(params): Query<SearchQuery>,
) -> Result<Json<Vec<TrackSearchResult>>, (StatusCode, String)> {
    let term = params.q.unwrap_or_default();
    let limit = params.limit.unwrap_or(10).min(50);
    let trimmed = term.trim();

    if trimmed.is_empty() {
        return Ok(Json(vec![]));
    }

    let local = state.db.search_tracks(trimmed, limit).unwrap_or_default();

    let mut online = Vec::new();
    if local.len() < limit && trimmed.len() >= 2 {
        let needed = limit.saturating_sub(local.len());
        if let Ok(candidates) = state.similarity.search_tracks(trimmed, needed).await {
            online = candidates;
        }
    }

    Ok(Json(merge_search_results(local, online, limit)))
}

pub async fn handle_radio(
    State(state): State<AppState>,
    Query(query): Query<RadioQuery>,
) -> Result<Json<Vec<Track>>, (StatusCode, String)> {
    let limit = query.limit.unwrap_or(20);
    info!(
        "Radio query for artist={}, track={}",
        query.artist, query.track
    );

    match state
        .similarity
        .find_similar(&query.artist, &query.track, limit)
        .await
    {
        Ok(candidates) => {
            let tracks: Vec<Track> = candidates
                .into_iter()
                .map(|c| Track {
                    id: c.id,
                    title: c.title,
                    artist: c.artist,
                    album: None,
                    duration_ms: c.duration_sec.unwrap_or(210) * 1000,
                    cover_url: None,
                    stream_url: None,
                    requested_by: None,
                })
                .collect();
            Ok(Json(tracks))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Similarity query failed: {}", e),
        )),
    }
}

pub async fn handle_resolve(
    State(state): State<AppState>,
    Query(query): Query<ResolveQuery>,
) -> Result<Json<Track>, (StatusCode, String)> {
    info!(
        "Resolving stream for '{}' by '{}' (expected: {}s)",
        query.title, query.artist, query.expected_duration_sec
    );

    match state
        .resolver
        .resolve_and_cache(&query.artist, &query.title, query.expected_duration_sec)
        .await
    {
        Ok(resolution) => Ok(Json(Track {
            id: resolution.track_id,
            title: resolution.title,
            artist: resolution.artist,
            album: None,
            duration_ms: resolution.duration_sec * 1000,
            cover_url: None,
            stream_url: Some(resolution.stream_url),
            requested_by: None,
        })),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Stream resolution failed: {}", e),
        )),
    }
}

pub async fn handle_queue(
    State(state): State<AppState>,
    Query(params): Query<ws::WsParams>,
) -> Result<Json<Vec<lacraia_shared::QueueItem>>, (StatusCode, String)> {
    let cabin_id = params.cabin.unwrap_or_else(|| "default".to_string());
    match state.db.get_queue_for_cabin(&cabin_id) {
        Ok(entries) => {
            let items: Vec<lacraia_shared::QueueItem> = entries
                .into_iter()
                .map(|(q, t)| lacraia_shared::QueueItem {
                    id: q.id,
                    track_id: q.track_id,
                    title: t.title,
                    artist: t.artist,
                    duration_ms: t.duration_sec * 1000,
                    position: q.position,
                    state: q.state.as_str().to_string(),
                    requested_by: q.requested_by,
                })
                .collect();
            Ok(Json(items))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to retrieve queue: {}", e),
        )),
    }
}

pub fn is_musicbrainz_validated(track_id: &str) -> bool {
    let clean = track_id.trim();
    if let Some(suffix) = clean.strip_prefix("mb:") {
        return !suffix.is_empty();
    }
    if let Some(suffix) = clean.strip_prefix("musicbrainz:") {
        return !suffix.is_empty();
    }
    // Suporte a UUID canônico do MusicBrainz (36 caracteres hexadecimais com 4 hífens)
    clean.len() == 36 && uuid::Uuid::parse_str(clean).is_ok()
}

pub async fn handle_queue_append(
    State(state): State<AppState>,
    Json(payload): Json<EnqueueRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let cabin_id = payload.cabin_id.unwrap_or_else(|| "default".to_string());
    let action_str = payload.action.as_deref().unwrap_or("QUEUE_APPEND");

    // Autorização do bouncer: passageiros não aprovados não podem interagir com a fila
    if let Some(ref user) = payload.requested_by {
        match state.db.is_passenger_unapproved(&cabin_id, user) {
            Ok(true) => {
                return Err((
                    StatusCode::FORBIDDEN,
                    "Passageiro não-aprovado pelo porteiro da cabine".into(),
                ));
            }
            Err(e) => {
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Erro ao verificar autorização do passageiro: {}", e),
                ));
            }
            Ok(false) => {}
        }
    }

    // Restrição obrigatória do MusicBrainz (Issue #70), com a prova
    // explícita do ticket #102: o campo `mbid` que a busca devolveu.
    let is_mb = is_musicbrainz_validated(&payload.track_id);
    let has_mbid_proof = payload
        .mbid
        .as_deref()
        .map(is_musicbrainz_validated)
        .unwrap_or(false);
    let is_registered = if !is_mb {
        state
            .db
            .get_track(&payload.track_id)
            .ok()
            .flatten()
            .map(|t| {
                !t.title.is_empty()
                    && !t.artist.is_empty()
                    && (is_musicbrainz_validated(&t.id)
                        // Ticket #114: a prova gravada na faixa
                        // registrada vale — o cache é pré-validado
                        // por construção (só contém o que passou
                        // pelo MusicBrainz, com o mbid na entrada).
                        || t.mbid
                            .as_deref()
                            .map(is_musicbrainz_validated)
                            .unwrap_or(false))
            })
            .unwrap_or(false)
    } else {
        true
    };

    if !is_mb && !is_registered && !has_mbid_proof {
        return Err((
            StatusCode::BAD_REQUEST,
            "MUSICBRAINZ_REQUIRED: Apenas faixas validadas pelo MusicBrainz podem ser adicionadas à fila".into(),
        ));
    }
    let result = match action_str {
        "QUEUE_NEXT" => state.db.enqueue_track_next_with_meta(
            &payload.track_id,
            payload.requested_by.as_deref(),
            &cabin_id,
        ),
        "PLAY_NOW" => {
            let _ = state.db.record_playback_history(
                &cabin_id,
                &payload.track_id,
                payload.requested_by.as_deref(),
            );
            if let Ok(Some(ref record)) = state.db.get_track(&payload.track_id) {
                state
                    .hub
                    .check_and_emit_track_cache_alert(&cabin_id, record)
                    .await;
            }
            if cabin_id == "default" {
                if let Ok(Some(record)) = state.db.get_track(&payload.track_id) {
                    *state.hub.current_track.lock().await = Some(Track {
                        id: record.id.clone(),
                        title: record.title,
                        artist: record.artist,
                        album: None,
                        duration_ms: record.duration_sec * 1000,
                        cover_url: None,
                        stream_url: record.cached_path.as_deref().map(ws::clean_stream_url),
                        requested_by: payload.requested_by.clone(),
                    });
                    *state.hub.playback_state.lock().await = lacraia_shared::PlaybackState::Playing;
                }
            }
            state
                .db
                .play_now_with_meta(
                    &payload.track_id,
                    payload.requested_by.as_deref(),
                    &cabin_id,
                )
                .map(|e| e.id)
        }
        "START_RADIO" => {
            let _ = state.db.record_playback_history(
                &cabin_id,
                &payload.track_id,
                payload.requested_by.as_deref(),
            );
            if let Ok(Some(ref record)) = state.db.get_track(&payload.track_id) {
                state
                    .hub
                    .check_and_emit_track_cache_alert(&cabin_id, record)
                    .await;
            }
            if cabin_id == "default" {
                if let Ok(Some(record)) = state.db.get_track(&payload.track_id) {
                    *state.hub.current_track.lock().await = Some(Track {
                        id: record.id.clone(),
                        title: record.title,
                        artist: record.artist,
                        album: None,
                        duration_ms: record.duration_sec * 1000,
                        cover_url: None,
                        stream_url: record.cached_path.as_deref().map(ws::clean_stream_url),
                        requested_by: payload.requested_by.clone(),
                    });
                    *state.hub.playback_state.lock().await = lacraia_shared::PlaybackState::Playing;
                }
            }
            state
                .db
                .start_radio_with_meta(
                    &payload.track_id,
                    payload.requested_by.as_deref(),
                    &cabin_id,
                )
                .map(|e| e.id)
        }
        _ => state.db.enqueue_track_with_quota(
            &payload.track_id,
            payload.requested_by.as_deref(),
            &cabin_id,
            3,
        ),
    };

    match result {
        Ok(queue_id) => {
            let update = state.hub.build_state_update_for_cabin(&cabin_id).await;
            let _ = state.hub.tx.send(update);
            Ok(Json(serde_json::json!({
                "success": true,
                "queueId": queue_id,
                "cabinId": cabin_id
            })))
        }
        Err(e) => {
            let status = match e {
                DbError::QuotaExceeded(_) => StatusCode::TOO_MANY_REQUESTS,
                DbError::BouncerBlocked(_) => StatusCode::FORBIDDEN,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            Err((status, format!("Failed to enqueue track: {}", e)))
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Default)]
pub struct ClearQueueRequest {
    #[serde(rename = "cabinId", default)]
    pub cabin_id: Option<String>,
}

pub async fn handle_queue_clear(
    State(state): State<AppState>,
    payload: Option<Json<ClearQueueRequest>>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let cabin_id = payload
        .and_then(|Json(p)| p.cabin_id)
        .unwrap_or_else(|| "default".to_string());

    match state.db.clear_queue_for_cabin(&cabin_id) {
        Ok(count) => {
            if cabin_id == "default" {
                *state.hub.current_track.lock().await = None;
                *state.hub.playback_state.lock().await = lacraia_shared::PlaybackState::Stopped;
            }
            let update = state.hub.build_state_update_for_cabin(&cabin_id).await;
            let _ = state.hub.tx.send(update);
            Ok(Json(serde_json::json!({
                "status": "ok",
                "cleared": count,
                "cabinId": cabin_id
            })))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to clear queue: {}", e),
        )),
    }
}

#[derive(Debug, Deserialize)]
pub struct HistoryQuery {
    pub cabin: Option<String>,
    pub user: Option<String>,
    pub limit: Option<usize>,
}

pub async fn handle_history(
    State(state): State<AppState>,
    Query(params): Query<HistoryQuery>,
) -> Result<Json<Vec<lacraia_shared::PlaybackHistoryEntry>>, (StatusCode, String)> {
    let limit = params.limit.unwrap_or(20).clamp(1, 100);
    match state
        .db
        .get_playback_history(params.cabin.as_deref(), params.user.as_deref(), limit)
    {
        Ok(entries) => Ok(Json(entries)),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to retrieve playback history: {}", e),
        )),
    }
}

pub async fn handle_get_config(
    State(state): State<AppState>,
) -> Result<Json<db::SystemSettings>, (StatusCode, String)> {
    match state.db.get_system_settings() {
        Ok(mut settings) => {
            // Nunca expor a chave master: este GET não é autenticado.
            settings.master_key = None;
            Ok(Json(settings))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to retrieve settings: {}", e),
        )),
    }
}

pub async fn handle_update_config(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(settings): Json<db::SystemSettings>,
) -> Result<Json<db::SystemSettings>, (StatusCode, String)> {
    let configured_master = state
        .db
        .get_master_key()
        .unwrap_or_else(|_| std::env::var("LACRAIA_MASTER_KEY").unwrap_or_default());

    let header_master = headers.get("X-Master-Key").and_then(|v| v.to_str().ok());
    let provided_master = header_master
        .or(settings.master_key.as_deref())
        .unwrap_or_default();

    if !is_valid_master(provided_master, &configured_master) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED: Chave Master inválida ou ausente para atualizar configurações".into(),
        ));
    }

    if settings.target_queue_duration_sec < 300 || settings.target_queue_duration_sec > 86400 {
        return Err((
            StatusCode::BAD_REQUEST,
            "targetQueueDurationSec must be between 300s (5m) and 86400s (24h)".into(),
        ));
    }
    if settings.target_cache_duration_sec < 300 || settings.target_cache_duration_sec > 86400 {
        return Err((
            StatusCode::BAD_REQUEST,
            "targetCacheDurationSec must be between 300s (5m) and 86400s (24h)".into(),
        ));
    }
    if settings.max_disk_cache_mb < 50 || settings.max_disk_cache_mb > 1048576 {
        return Err((
            StatusCode::BAD_REQUEST,
            "maxDiskCacheMb must be between 50MB and 1048576MB (1TB)".into(),
        ));
    }

    if let Err(e) = state.db.update_system_settings(&settings) {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to save settings: {}", e),
        ));
    }

    if let Some(ref daemon) = state.daemon {
        daemon.set_temporal_window(
            settings.target_cache_duration_sec,
            settings.target_queue_duration_sec,
        );
    }

    Ok(Json(settings))
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(params): Query<ws::WsParams>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| ws::handle_socket(socket, state.hub, params))
}

#[derive(Debug, Deserialize)]
pub struct CreatePlaylistRequest {
    pub name: String,
    #[serde(rename = "cabinId", default = "default_cabin_id_str")]
    pub cabin_id: String,
    #[serde(default)]
    pub items: Vec<lacraia_shared::PlaylistItem>,
}

pub fn default_cabin_id_str() -> String {
    "default".to_string()
}

#[derive(Debug, Deserialize)]
pub struct PlaylistsQuery {
    pub cabin_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LoadPlaylistRequest {
    #[serde(rename = "cabinId", default = "default_cabin_id_str")]
    pub cabin_id: String,
    #[serde(rename = "requestedBy")]
    pub requested_by: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SaveQueueRequest {
    pub name: String,
    #[serde(rename = "cabinId", default = "default_cabin_id_str")]
    pub cabin_id: String,
}

pub async fn handle_list_playlists(
    State(state): State<AppState>,
    Query(params): Query<PlaylistsQuery>,
) -> Result<Json<Vec<lacraia_shared::Playlist>>, (StatusCode, String)> {
    let cabin_id = params.cabin_id.unwrap_or_else(|| "default".to_string());
    match state.db.get_playlists_for_cabin(&cabin_id) {
        Ok(lists) => Ok(Json(lists)),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to get playlists: {}", e),
        )),
    }
}

pub async fn handle_create_playlist(
    State(state): State<AppState>,
    Json(payload): Json<CreatePlaylistRequest>,
) -> Result<(StatusCode, Json<lacraia_shared::Playlist>), (StatusCode, String)> {
    let name = payload.name.trim();
    if name.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Nome da playlist não pode ser vazio".into(),
        ));
    }
    match state
        .db
        .create_playlist(name, &payload.cabin_id, &payload.items)
    {
        Ok(created) => Ok((StatusCode::CREATED, Json(created))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to create playlist: {}", e),
        )),
    }
}

pub async fn handle_get_playlist(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<lacraia_shared::Playlist>, (StatusCode, String)> {
    match state.db.get_playlist_by_id(&id) {
        Ok(Some(pl)) => Ok(Json(pl)),
        Ok(None) => Err((StatusCode::NOT_FOUND, "Playlist não encontrada".into())),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to get playlist: {}", e),
        )),
    }
}

pub async fn handle_delete_playlist(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    match state.db.delete_playlist(&id) {
        Ok(true) => Ok(StatusCode::NO_CONTENT),
        Ok(false) => Err((StatusCode::NOT_FOUND, "Playlist não encontrada".into())),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to delete playlist: {}", e),
        )),
    }
}

pub async fn handle_load_playlist(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(payload): Json<LoadPlaylistRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let req_user = payload.requested_by.as_deref().unwrap_or("ZapPlaylist");
    match state
        .db
        .load_playlist_to_queue(&id, &payload.cabin_id, Some(req_user))
    {
        Ok(count) => {
            state.hub.broadcast_state_for_cabin(&payload.cabin_id).await;
            Ok(Json(serde_json::json!({ "loaded": count })))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to load playlist to queue: {}", e),
        )),
    }
}

pub async fn handle_save_queue_as_playlist(
    State(state): State<AppState>,
    Json(payload): Json<SaveQueueRequest>,
) -> Result<(StatusCode, Json<lacraia_shared::Playlist>), (StatusCode, String)> {
    let name = payload.name.trim();
    if name.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Nome da playlist não pode ser vazio".into(),
        ));
    }
    match state
        .db
        .save_current_queue_as_playlist(name, &payload.cabin_id)
    {
        Ok(pl) => Ok((StatusCode::CREATED, Json(pl))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to save queue as playlist: {}", e),
        )),
    }
}

/// Content-Type de áudio por extensão do cache. `.webm` aqui é sempre
/// Opus (não vídeo): o guesser genérico devolvia `video/webm`, que a
/// WebView pode recusar num `<audio>`. `.opus` é o cache legado.
pub fn cache_content_type(filename: &str) -> &'static str {
    match filename
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "webm" => "audio/webm; codecs=opus",
        "m4a" => "audio/mp4",
        "opus" => "audio/ogg; codecs=opus",
        _ => "application/octet-stream",
    }
}

/// Serve `/cache/{filename}` com Range (206) para seek no player.
pub async fn handle_cache_file(
    State(state): State<AppState>,
    AxumPath(filename): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    // Só nome de arquivo puro: sem separadores nem travessia de diretório.
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let path = state.cache_dir.join(&filename);
    let metadata = match tokio::fs::metadata(&path).await {
        Ok(m) if m.is_file() => m,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let total = metadata.len();

    let (start, end) = match headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| parse_byte_range(v, total))
    {
        Some(range) => range,
        None if headers.contains_key(header::RANGE) => {
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{}", total))],
            )
                .into_response();
        }
        None => (0, total.saturating_sub(1)),
    };
    let length = if total == 0 { 0 } else { end - start + 1 };

    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    if file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let stream = futures::stream::unfold((file, length), |(mut file, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let mut buf = vec![0u8; (64 * 1024).min(remaining) as usize];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((
                    Ok::<_, std::io::Error>(axum::body::Bytes::from(buf)),
                    (file, remaining - n as u64),
                ))
            }
            Err(e) => Some((Err(e), (file, 0))),
        }
    });

    let mut response = Response::new(Body::from_stream(stream));
    if headers.contains_key(header::RANGE) {
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static(cache_content_type(&filename)),
    );
    h.insert(
        header::ACCEPT_RANGES,
        header::HeaderValue::from_static("bytes"),
    );
    h.insert(
        header::CONTENT_LENGTH,
        header::HeaderValue::from_str(&length.to_string()).unwrap(),
    );
    if headers.contains_key(header::RANGE) {
        h.insert(
            header::CONTENT_RANGE,
            header::HeaderValue::from_str(&format!("bytes {}-{}/{}", start, end, total)).unwrap(),
        );
    }
    response
}

/// Parse de um único `Range: bytes=...` (start-end, start-, -suffix).
fn parse_byte_range(value: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        Some((start, total - 1))
    } else {
        let start: u64 = start_s.parse().ok()?;
        if start >= total {
            return None;
        }
        let end = if end_s.is_empty() {
            total - 1
        } else {
            end_s.parse::<u64>().ok()?.min(total - 1)
        };
        if end < start {
            return None;
        }
        Some((start, end))
    }
}

pub fn build_app(state: AppState, site_dir: Option<PathBuf>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let relay_app = relay::build_relay_app();
    let mut app = Router::new()
        .route("/health", get(health_check))
        .route(
            "/api/config",
            get(handle_get_config).post(handle_update_config),
        )
        .route("/api/search", get(handle_search))
        .route("/api/radio", get(handle_radio))
        .route("/api/resolve", get(handle_resolve))
        .route(
            "/api/queue",
            get(handle_queue)
                .post(handle_queue_append)
                .delete(handle_queue_clear),
        )
        .route("/api/queue/clear", post(handle_queue_clear))
        .route("/api/history", get(handle_history))
        .route(
            "/api/playlists",
            get(handle_list_playlists).post(handle_create_playlist),
        )
        .route(
            "/api/playlists/:id",
            get(handle_get_playlist).delete(handle_delete_playlist),
        )
        .route("/api/playlists/:id/load", post(handle_load_playlist))
        .route(
            "/api/playlists/save-queue",
            post(handle_save_queue_as_playlist),
        )
        .route("/api/cabins", get(handle_list_cabins))
        .route("/api/cabin/create", post(handle_cabin_create))
        .route("/api/cabin/rotate-key", post(handle_cabin_rotate_key))
        .route("/api/cabin/verify-pin", post(handle_cabin_verify_pin))
        .route("/api/cabin/rotate-pin", post(handle_cabin_rotate_pin))
        .route("/api/cabin/bouncer", post(handle_cabin_set_bouncer))
        .route(
            "/api/cabin/approve-passenger",
            post(handle_cabin_approve_passenger),
        )
        .route("/api/cabin/by-van/:van_hash", get(handle_cabin_by_van_hash))
        .route("/api/cabin/auth/master", post(handle_master_auth))
        .route("/api/cabin/join", post(handle_cabin_join))
        .route("/api/cabin/:id", get(handle_cabin_info))
        .route("/ws", get(ws_handler))
        .route("/cache/:filename", get(handle_cache_file));

    if let Some(dir) = site_dir {
        let cockpit_dir = dir.join("app");
        let target_dir = if cockpit_dir.exists() {
            cockpit_dir
        } else {
            dir
        };
        if target_dir.exists() {
            // Cockpit na raiz e também em /app (URL canônica do site/APK);
            // sem o nest, /app/ caía no fallback e retornava 404.
            app = app
                .nest_service("/app", ServeDir::new(target_dir.clone()))
                .fallback_service(ServeDir::new(target_dir));
        }
    }

    app.layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
        .merge(relay_app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::similarity::SimilarityCandidate;

    fn local_track(id: &str, artist: &str, title: &str) -> TrackRecord {
        TrackRecord {
            id: id.to_string(),
            artist: artist.to_string(),
            title: title.to_string(),
            duration_sec: 210,
            cached_path: None,
            genres: None,
            last_played_at: None,
            mbid: None,
        }
    }

    fn mb_candidate(id: &str, artist: &str, title: &str, mbid: &str) -> SimilarityCandidate {
        SimilarityCandidate {
            id: id.to_string(),
            artist: artist.to_string(),
            title: title.to_string(),
            match_score: 0.95,
            mbid: Some(mbid.to_string()),
            provider: "metabrainz".to_string(),
            duration_sec: Some(210),
        }
    }

    /// Aceite #102.1: o candidato online do MusicBrainz entra no
    /// resultado com o `mbid` propagado — é esse campo que o gate do
    /// cockpit e do `POST /api/queue` consomem.
    #[test]
    fn merge_search_results_propagates_mbid_from_online_candidate() {
        let uuid = "5b719463-e578-43bb-a320-c75c8d002f23";
        let results = merge_search_results(
            vec![],
            vec![mb_candidate(
                "tim maia:azul da cor do mar",
                "Tim Maia",
                "Azul da Cor do Mar",
                uuid,
            )],
            10,
        );
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "tim maia:azul da cor do mar");
        assert_eq!(results[0].mbid.as_deref(), Some(uuid));
    }

    /// A faixa local que o provedor online também retornou ganha o
    /// `mbid` por anotação (mesmo id), sem duplicar o resultado —
    /// é o caminho da seed "Vai Lacraia" no standalone.
    #[test]
    fn merge_search_results_annotates_local_track_with_same_id() {
        let uuid = "11111111-2222-3333-4444-555555555555";
        let results = merge_search_results(
            vec![local_track(
                "mc serginho:vai lacraia",
                "MC Serginho",
                "Vai Lacraia",
            )],
            vec![mb_candidate(
                "mc serginho:vai lacraia",
                "MC Serginho",
                "Vai Lacraia",
                uuid,
            )],
            10,
        );
        assert_eq!(results.len(), 1, "candidato repetido não duplica");
        assert_eq!(results[0].mbid.as_deref(), Some(uuid));
    }

    /// Aceite #111.1: local `chico buarque:construcao` × online
    /// `chico buarque:construção` são a MESMA faixa — a mescla
    /// devolve uma linha só, com o id local (o que aponta pro
    /// cache), o `mbid` do candidato online e `cached` preservado.
    #[test]
    fn merge_search_results_merges_ids_differing_only_by_accents() {
        let uuid = "22222222-2222-4222-8222-222222222222";
        let mut local = local_track(
            "chico buarque:construcao",
            "Chico Buarque",
            "Construção",
        );
        local.cached_path = Some("/cache/chico_buarque_construcao.webm".to_string());
        let results = merge_search_results(
            vec![local],
            vec![mb_candidate(
                "chico buarque:construção",
                "Chico Buarque",
                "Construção",
                uuid,
            )],
            10,
        );
        assert_eq!(results.len(), 1, "acento só não pode duplicar a linha");
        assert_eq!(results[0].id, "chico buarque:construcao");
        assert_eq!(results[0].mbid.as_deref(), Some(uuid));
        assert!(results[0].cached, "a linha mesclada é a local, cacheada");
    }

    /// Aceite #111.1 (caixa): a divergência pode ser só de caixa —
    /// id online com maiúsculas casa com o local normalizado.
    #[test]
    fn merge_search_results_merges_ids_differing_only_by_case() {
        let uuid = "22222222-2222-4222-8222-222222222222";
        let results = merge_search_results(
            vec![local_track(
                "chico buarque:construcao",
                "Chico Buarque",
                "Construção",
            )],
            vec![mb_candidate(
                "Chico Buarque:Construção",
                "Chico Buarque",
                "Construção",
                uuid,
            )],
            10,
        );
        assert_eq!(results.len(), 1, "caixa só não pode duplicar a linha");
        assert_eq!(results[0].id, "chico buarque:construcao");
        assert_eq!(results[0].mbid.as_deref(), Some(uuid));
    }

    /// Aceite #111.1 (espelho): a divergência também ocorre ao
    /// contrário — local gravada com o id acentuado (como o
    /// provedor persiste desde o #114) × online sem acento. A
    /// normalização é dos DOIS lados: uma linha só, id local
    /// preservado. (Cobertura aberta pela mutação manual da ph7:
    /// o mutante que normalizava um lado só sobrevivia sem ela.)
    #[test]
    fn merge_search_results_merges_accented_local_with_unaccented_online() {
        let uuid = "22222222-2222-4222-8222-222222222222";
        let mut local = local_track(
            "chico buarque:construção",
            "Chico Buarque",
            "Construção",
        );
        local.cached_path = Some("/cache/chico_buarque_construção.webm".to_string());
        let results = merge_search_results(
            vec![local],
            vec![mb_candidate(
                "chico buarque:construcao",
                "Chico Buarque",
                "Construção",
                uuid,
            )],
            10,
        );
        assert_eq!(results.len(), 1, "a mescla normaliza os dois lados");
        assert_eq!(results[0].id, "chico buarque:construção");
        assert_eq!(results[0].mbid.as_deref(), Some(uuid));
        assert!(results[0].cached);
    }

    /// Aceite #111.2: ids que diferem além de acento/caixa são
    /// faixas diferentes e continuam em linhas separadas — a
    /// normalização não vira fuzzy.
    #[test]
    fn merge_search_results_keeps_genuinely_different_ids_separate() {
        let results = merge_search_results(
            vec![local_track(
                "chico buarque:construcao",
                "Chico Buarque",
                "Construção",
            )],
            vec![
                mb_candidate(
                    "chico buarque:apesar de voce",
                    "Chico Buarque",
                    "Apesar de Você",
                    "33333333-3333-4333-8333-333333333333",
                ),
                mb_candidate(
                    "elis regina:aguas de marco",
                    "Elis Regina",
                    "Águas de Março",
                    "44444444-4444-4444-8444-444444444444",
                ),
            ],
            10,
        );
        assert_eq!(results.len(), 3);
        assert!(results
            .iter()
            .any(|r| r.id == "chico buarque:apesar de voce"));
        assert!(results.iter().any(|r| r.id == "elis regina:aguas de marco"));
    }

    /// Aceite #102.3: sem resultado local nem online, o merge devolve
    /// vazio — a faixa sintética da Tripulação não nasce aqui.
    #[test]
    fn merge_search_results_never_invents_synthetic_track() {
        let results = merge_search_results(vec![], vec![], 10);
        assert!(results.is_empty());
    }

    /// O limite da busca é respeitado somando local + online.
    #[test]
    fn merge_search_results_respects_limit() {
        let results = merge_search_results(
            vec![local_track("a:um", "A", "Um")],
            vec![
                mb_candidate(
                    "b:dois",
                    "B",
                    "Dois",
                    "11111111-2222-3333-4444-555555555555",
                ),
                mb_candidate(
                    "c:tres",
                    "C",
                    "Três",
                    "66666666-7777-8888-9999-000000000000",
                ),
            ],
            2,
        );
        assert_eq!(results.len(), 2);
    }
}

#[cfg(test)]
mod mbid_merge_tests {
    use super::*;

    /// Ticket #114, aceite 1 (metade da busca): resultado local
    /// devolve o `mbid` **gravado** na faixa, mesmo sem nenhum
    /// candidato online na mesma consulta — busca offline de faixa
    /// cacheada não depende de anotação online.
    #[test]
    fn merge_search_results_uses_stored_local_mbid() {
        let local = vec![TrackRecord {
            id: "artista:faixa".into(),
            artist: "Artista".into(),
            title: "Faixa".into(),
            duration_sec: 200,
            cached_path: Some("/cache/faixa.webm".into()),
            genres: None,
            last_played_at: None,
            mbid: Some("5b719463-e578-43bb-a320-c75c8d002f23".into()),
        }];
        let results = merge_search_results(local, vec![], 10);
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].mbid.as_deref(),
            Some("5b719463-e578-43bb-a320-c75c8d002f23"),
            "o mbid gravado na faixa local deve ir para o resultado"
        );
        assert!(results[0].cached);
    }
}
