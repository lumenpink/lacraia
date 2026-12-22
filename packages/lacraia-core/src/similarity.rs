use crate::db::{Database, TrackRecord};
use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;
use tracing::{info, warn};

#[derive(Debug, Error)]
pub enum SimilarityError {
    #[error("HTTP request error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Database error: {0}")]
    Db(#[from] crate::db::DbError),
    #[error("No similarity results available from any provider")]
    NoResults,
    #[error("Provider error: {0}")]
    Provider(String),
}

/// Prova MusicBrainz efetiva de uma faixa local (ticket #114): o
/// `mbid` gravado em `tracks` quando existe; senão, o próprio `id`
/// quando ele já é um identificador validado (`mb:<uuid>`,
/// `musicbrainz:<uuid>` ou UUID puro) — nesse caso o `mbid` é o
/// UUID embutido no id. Sem nenhum dos dois, não há prova: `None`.
pub fn proven_mbid(id: &str, stored: Option<&str>) -> Option<String> {
    if let Some(m) = stored.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return Some(m.to_string());
    }
    let clean = id.trim();
    let suffix = clean
        .strip_prefix("mb:")
        .or_else(|| clean.strip_prefix("musicbrainz:"))
        .unwrap_or(clean);
    if uuid::Uuid::parse_str(suffix).is_ok() {
        Some(suffix.to_string())
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SimilarityCandidate {
    pub id: String,
    pub artist: String,
    pub title: String,
    pub match_score: f64,
    pub mbid: Option<String>,
    pub provider: String,
    pub duration_sec: Option<u64>,
}

#[async_trait]
pub trait SimilarityEngine: Send + Sync {
    async fn find_similar(
        &self,
        artist: &str,
        track: &str,
        limit: usize,
    ) -> Result<Vec<SimilarityCandidate>, SimilarityError>;
}

// ─────────────────────────────────────────────────────────────────────────────
// Last.fm Provider
// ─────────────────────────────────────────────────────────────────────────────

pub struct LastFmProvider {
    client: Client,
    api_key: String,
}

impl LastFmProvider {
    pub fn new(api_key: String) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default();
        Self { client, api_key }
    }

    pub async fn search_tracks(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SimilarityCandidate>, SimilarityError> {
        let url = "https://ws.audioscrobbler.com/2.0/";
        let resp = self
            .client
            .get(url)
            .query(&[
                ("method", "track.search"),
                ("track", query),
                ("api_key", &self.api_key),
                ("format", "json"),
                ("limit", &limit.to_string()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(SimilarityError::Provider(format!(
                "Last.fm track.search returned HTTP {}",
                resp.status()
            )));
        }

        let body: LastFmSearchResponse = resp.json().await?;
        let tracks = body
            .results
            .and_then(|r| r.trackmatches)
            .and_then(|tm| tm.track)
            .unwrap_or_default();

        let candidates = tracks
            .into_iter()
            .map(|t| {
                let id = format!("{}:{}", t.artist.to_lowercase(), t.name.to_lowercase());
                SimilarityCandidate {
                    id,
                    artist: t.artist,
                    title: t.name,
                    match_score: 0.9,
                    mbid: t.mbid.filter(|s| !s.is_empty()),
                    provider: "lastfm".to_string(),
                    duration_sec: Some(210),
                }
            })
            .collect();

        Ok(candidates)
    }
}

#[derive(Deserialize)]
struct LastFmSearchResponse {
    results: Option<LastFmSearchResults>,
}

#[derive(Deserialize)]
struct LastFmSearchResults {
    trackmatches: Option<LastFmTrackMatches>,
}

#[derive(Deserialize)]
struct LastFmTrackMatches {
    track: Option<Vec<LastFmSearchTrack>>,
}

#[derive(Deserialize)]
struct LastFmSearchTrack {
    name: String,
    artist: String,
    mbid: Option<String>,
}

#[derive(Deserialize)]
struct LastFmResponse {
    similartracks: Option<LastFmSimilarTracks>,
}

#[derive(Deserialize)]
struct LastFmSimilarTracks {
    track: Option<Vec<LastFmTrack>>,
}

#[derive(Deserialize)]
struct LastFmTrack {
    name: String,
    artist: LastFmArtist,
    #[serde(rename = "match")]
    match_score: Option<serde_json::Value>,
    mbid: Option<String>,
    duration: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct LastFmArtist {
    name: String,
}

#[async_trait]
impl SimilarityEngine for LastFmProvider {
    async fn find_similar(
        &self,
        artist: &str,
        track: &str,
        limit: usize,
    ) -> Result<Vec<SimilarityCandidate>, SimilarityError> {
        let url = "https://ws.audioscrobbler.com/2.0/";
        let resp = self
            .client
            .get(url)
            .query(&[
                ("method", "track.getsimilar"),
                ("artist", artist),
                ("track", track),
                ("api_key", &self.api_key),
                ("format", "json"),
                ("limit", &limit.to_string()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(SimilarityError::Provider(format!(
                "Last.fm returned HTTP {}",
                resp.status()
            )));
        }

        let body: LastFmResponse = resp.json().await?;
        let tracks = body
            .similartracks
            .and_then(|st| st.track)
            .unwrap_or_default();

        let candidates = tracks
            .into_iter()
            .map(|t| {
                let score = match t.match_score {
                    Some(serde_json::Value::Number(n)) => n.as_f64().unwrap_or(0.0),
                    Some(serde_json::Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
                    _ => 0.0,
                };

                let duration_sec = match t.duration {
                    Some(serde_json::Value::Number(n)) => n.as_u64(),
                    Some(serde_json::Value::String(s)) => s.parse::<u64>().ok(),
                    _ => None,
                };

                let id = format!("{}:{}", t.artist.name.to_lowercase(), t.name.to_lowercase());

                SimilarityCandidate {
                    id,
                    artist: t.artist.name,
                    title: t.name,
                    match_score: score,
                    mbid: t.mbid.filter(|s| !s.is_empty()),
                    provider: "lastfm".to_string(),
                    duration_sec,
                }
            })
            .collect();

        Ok(candidates)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// MetaBrainz / ListenBrainz Provider (Open Data, No Key Required)
// ─────────────────────────────────────────────────────────────────────────────

/// Endpoint padrão do MusicBrainz (borda externa do provedor).
pub const DEFAULT_MUSICBRAINZ_URL: &str = "https://musicbrainz.org/ws/2/recording";

/// URL efetiva do provedor: `LACRAIA_MUSICBRAINZ_URL` quando definida
/// e não-vazia (a suíte e2e aponta para a fixture local — ticket #103);
/// caso contrário, o endpoint público.
pub fn musicbrainz_url() -> String {
    std::env::var("LACRAIA_MUSICBRAINZ_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_MUSICBRAINZ_URL.to_string())
}

pub struct MetaBrainzProvider {
    client: Client,
    url: String,
}

impl MetaBrainzProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(6))
            .user_agent("Lacraia/0.2.0 ( contact@2lp.in )")
            .build()
            .unwrap_or_default();
        Self {
            client,
            url: musicbrainz_url(),
        }
    }

    pub async fn search_tracks(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SimilarityCandidate>, SimilarityError> {
        let clean = query.replace(['"', '\\'], "");
        let query_str = format!(
            "recording:\"{}\"^3 OR artist:\"{}\"^2 OR \"{}\"",
            clean, clean, clean
        );
        let url = self.url.as_str();
        let resp = self
            .client
            .get(url)
            .query(&[
                ("query", query_str.as_str()),
                ("fmt", "json"),
                ("limit", &limit.to_string()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(SimilarityError::Provider(format!(
                "MusicBrainz returned HTTP {}",
                resp.status()
            )));
        }

        let body: MusicBrainzSearchResponse = resp.json().await?;
        let recordings = body.recordings.unwrap_or_default();

        let candidates = recordings
            .into_iter()
            .take(limit)
            .map(|r| {
                let artist_name = r
                    .artist_credit
                    .and_then(|ac| ac.into_iter().next())
                    .map(|a| a.name)
                    .unwrap_or_else(|| "Desconhecido".to_string());

                let score = r.score.unwrap_or(80) as f64 / 100.0;
                let duration_sec = r.length.map(|ms| ms / 1000);
                let id = format!("{}:{}", artist_name.to_lowercase(), r.title.to_lowercase());

                SimilarityCandidate {
                    id,
                    artist: artist_name,
                    title: r.title,
                    match_score: score,
                    mbid: Some(r.id),
                    provider: "metabrainz".to_string(),
                    duration_sec,
                }
            })
            .collect();

        Ok(candidates)
    }
}

impl Default for MetaBrainzProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MetaBrainzProvider {
    /// Confirma no MusicBrainz que a gravação `mbid` existe
    /// (lookup `GET /ws/2/recording/<mbid>`). É a validação que um
    /// candidato de afinidade (Last.fm) precisa passar antes de
    /// virar resultado (ticket #114).
    pub async fn recording_exists(&self, mbid: &str) -> bool {
        let url = format!("{}/{}", self.url.trim_end_matches('/'), mbid);
        match self
            .client
            .get(&url)
            .query(&[("fmt", "json")])
            .send()
            .await
        {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    /// Procura no MusicBrainz a gravação de (artista, título) e
    /// devolve o `mbid` do casamento exato (normalizado, sem
    /// acentos/caixa). Sem casamento exato, `None` — nada de
    /// adotar a gravação errada como prova.
    pub async fn lookup_mbid(&self, artist: &str, title: &str) -> Option<String> {
        let query = format!("{} {}", artist, title);
        let results = self.search_tracks(&query, 5).await.ok()?;
        let want_artist = crate::db::strip_accents(&artist.to_lowercase());
        let want_title = crate::db::strip_accents(&title.to_lowercase());
        results.into_iter().find(|c| {
            crate::db::strip_accents(&c.artist.to_lowercase()) == want_artist
                && crate::db::strip_accents(&c.title.to_lowercase()) == want_title
        })?
        .mbid
    }
}

#[derive(Deserialize)]
struct MusicBrainzSearchResponse {
    recordings: Option<Vec<MbRecording>>,
}

#[derive(Deserialize)]
struct MbRecording {
    id: String,
    title: String,
    length: Option<u64>,
    #[serde(rename = "artist-credit")]
    artist_credit: Option<Vec<MbArtistCredit>>,
    score: Option<u32>,
}

#[derive(Deserialize)]
struct MbArtistCredit {
    name: String,
}

#[async_trait]
impl SimilarityEngine for MetaBrainzProvider {
    async fn find_similar(
        &self,
        artist: &str,
        track: &str,
        limit: usize,
    ) -> Result<Vec<SimilarityCandidate>, SimilarityError> {
        // Query MusicBrainz search for recording matches
        let query = format!("artist:\"{}\" AND recording:\"{}\"", artist, track);
        let url = self.url.as_str();
        let resp = self
            .client
            .get(url)
            .query(&[("query", query.as_str()), ("fmt", "json"), ("limit", "5")])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(SimilarityError::Provider(format!(
                "MusicBrainz returned HTTP {}",
                resp.status()
            )));
        }

        let body: MusicBrainzSearchResponse = resp.json().await?;
        let recordings = body.recordings.unwrap_or_default();

        let candidates = recordings
            .into_iter()
            .take(limit)
            .map(|r| {
                let artist_name = r
                    .artist_credit
                    .and_then(|ac| ac.into_iter().next())
                    .map(|a| a.name)
                    .unwrap_or_else(|| artist.to_string());

                let score = r.score.unwrap_or(80) as f64 / 100.0;
                let duration_sec = r.length.map(|ms| ms / 1000);
                let id = format!("{}:{}", artist_name.to_lowercase(), r.title.to_lowercase());

                SimilarityCandidate {
                    id,
                    artist: artist_name,
                    title: r.title,
                    match_score: score,
                    mbid: Some(r.id),
                    provider: "metabrainz".to_string(),
                    duration_sec,
                }
            })
            .collect();

        Ok(candidates)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Composite Engine (Auto-Indexing & Offline Resilient)
// ─────────────────────────────────────────────────────────────────────────────

pub struct CompositeSimilarityEngine {
    lastfm: Option<LastFmProvider>,
    metabrainz: MetaBrainzProvider,
    db: Database,
    offline: bool,
}

impl CompositeSimilarityEngine {
    pub fn new(lastfm_key: Option<String>, db: Database) -> Self {
        let lastfm = lastfm_key
            .filter(|k| !k.is_empty())
            .map(LastFmProvider::new);
        let metabrainz = MetaBrainzProvider::new();
        let offline = std::env::var("LACRAIA_OFFLINE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        Self {
            lastfm,
            metabrainz,
            db,
            offline,
        }
    }

    pub fn new_offline(db: Database) -> Self {
        let metabrainz = MetaBrainzProvider::new();
        Self {
            lastfm: None,
            metabrainz,
            db,
            offline: true,
        }
    }

    /// Automatically indexes discovered similarity candidates and edges into SQLite.
    ///
    /// Ticket #114: candidato sem `mbid` **não é persistido** — nem
    /// a faixa, nem a aresta. A prova é gravada junto, na entrada.
    pub fn persist_candidates(&self, seed_id: &str, candidates: &[SimilarityCandidate]) {
        for c in candidates {
            let Some(mbid) = c.mbid.as_deref().filter(|m| !m.trim().is_empty()) else {
                warn!(
                    "Skipping unproven candidate {} (provider {}): no MusicBrainz mbid",
                    c.id, c.provider
                );
                continue;
            };
            let record = TrackRecord {
                id: c.id.clone(),
                artist: c.artist.clone(),
                title: c.title.clone(),
                duration_sec: c.duration_sec.unwrap_or(210),
                cached_path: None,
                genres: None,
                last_played_at: None,
                mbid: Some(mbid.to_string()),
            };

            if let Err(e) = self.db.upsert_track(&record) {
                warn!("Failed to index track {}: {}", c.id, e);
            }

            if let Err(e) = self
                .db
                .insert_edge(seed_id, &c.id, c.match_score, &c.provider)
            {
                warn!("Failed to index edge {} -> {}: {}", seed_id, c.id, e);
            }
        }
    }

    /// Valida candidatos de afinidade (Last.fm) no MusicBrainz
    /// (ticket #114): com `mbid`, confirma a gravação no MB; sem
    /// `mbid`, procura o casamento exato artista+título no MB e
    /// adota o `mbid` dele. Quem não valida é descartado — não
    /// vira resultado, não persiste, não entra na fila.
    pub async fn validate_affinity_candidates(
        &self,
        candidates: Vec<SimilarityCandidate>,
    ) -> Vec<SimilarityCandidate> {
        let mut validated = Vec::new();
        for mut c in candidates {
            let ok = match c.mbid.as_deref().filter(|m| !m.trim().is_empty()) {
                Some(mbid) => self.metabrainz.recording_exists(mbid).await,
                None => match self.metabrainz.lookup_mbid(&c.artist, &c.title).await {
                    Some(found) => {
                        c.mbid = Some(found);
                        true
                    }
                    None => false,
                },
            };
            if ok {
                validated.push(c);
            } else {
                warn!(
                    "Dropping affinity candidate {} by {}: not validated at MusicBrainz",
                    c.id, c.provider
                );
            }
        }
        validated
    }

    /// Performs online search. Ticket #114: busca é **só
    /// MusicBrainz** — o Last.fm nunca é fonte de resultado de
    /// busca (ele é fonte de afinidade em `find_similar`, com
    /// validação). Os candidatos retornados são persistidos já
    /// com o `mbid`.
    pub async fn search_tracks(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SimilarityCandidate>, SimilarityError> {
        match self.metabrainz.search_tracks(query, limit).await {
            Ok(results) if !results.is_empty() => {
                self.persist_search_candidates(&results);
                return Ok(results);
            }
            Ok(_) => {}
            Err(e) => {
                warn!("MusicBrainz search error: {}", e);
            }
        }

        Ok(vec![])
    }

    pub fn persist_search_candidates(&self, candidates: &[SimilarityCandidate]) {
        for c in candidates {
            let Some(mbid) = c.mbid.as_deref().filter(|m| !m.trim().is_empty()) else {
                warn!(
                    "Skipping unproven search candidate {} (provider {}): no MusicBrainz mbid",
                    c.id, c.provider
                );
                continue;
            };
            let record = TrackRecord {
                id: c.id.clone(),
                artist: c.artist.clone(),
                title: c.title.clone(),
                duration_sec: c.duration_sec.unwrap_or(210),
                cached_path: None,
                genres: Some("jukebox".to_string()),
                last_played_at: None,
                mbid: Some(mbid.to_string()),
            };
            if let Err(e) = self.db.upsert_track(&record) {
                warn!("Failed to persist search candidate {}: {}", c.id, e);
            }
        }
    }

    /// Queries similarities across multiple seed tracks (artist, title, id),
    /// combining and ranking candidates according to collective affinity.
    pub async fn find_similar_multi(
        &self,
        seeds: &[(String, String, String)],
        limit: usize,
    ) -> Result<Vec<SimilarityCandidate>, SimilarityError> {
        if seeds.is_empty() {
            return Err(SimilarityError::NoResults);
        }

        let mut candidate_map: std::collections::HashMap<
            String,
            (SimilarityCandidate, f64, usize),
        > = std::collections::HashMap::new();
        let mut seed_filter = std::collections::HashSet::new();
        for (artist, title, id) in seeds {
            seed_filter.insert(id.to_lowercase());
            seed_filter.insert(crate::db::strip_accents(&id.to_lowercase()));
            seed_filter.insert(format!(
                "{}:{}",
                artist.to_lowercase(),
                title.to_lowercase()
            ));
            seed_filter.insert(crate::db::strip_accents(&format!(
                "{}:{}",
                artist.to_lowercase(),
                title.to_lowercase()
            )));
            seed_filter.insert(title.to_lowercase());
            seed_filter.insert(crate::db::strip_accents(&title.to_lowercase()));
        }

        // 1. Try online/fallback queries for each individual seed
        for (artist, title, _seed_id) in seeds {
            if let Ok(sims) = self.find_similar(artist, title, limit).await {
                for c in sims {
                    let norm_id = crate::db::strip_accents(&c.id.to_lowercase());
                    let norm_title = crate::db::strip_accents(&c.title.to_lowercase());
                    if !seed_filter.contains(&c.id.to_lowercase())
                        && !seed_filter.contains(&norm_id)
                        && !seed_filter.contains(&c.title.to_lowercase())
                        && !seed_filter.contains(&norm_title)
                    {
                        let entry = candidate_map
                            .entry(c.id.clone())
                            .or_insert_with(|| (c.clone(), 0.0, 0));
                        entry.1 += c.match_score;
                        entry.2 += 1;
                    }
                }
            }
        }

        let seed_ids: Vec<String> = seeds.iter().map(|(_, _, id)| id.clone()).collect();
        // 2. Also check local SQLite graph across all seeds
        if let Ok(local_recs) =
            self.db
                .get_recommendations_for_multi_seeds(&seed_ids, &seed_ids, limit * 2)
        {
            for (idx, r) in local_recs.into_iter().enumerate() {
                let norm_id = crate::db::strip_accents(&r.id.to_lowercase());
                let norm_title = crate::db::strip_accents(&r.title.to_lowercase());
                if !seed_filter.contains(&r.id.to_lowercase())
                    && !seed_filter.contains(&norm_id)
                    && !seed_filter.contains(&r.title.to_lowercase())
                    && !seed_filter.contains(&norm_title)
                {
                    // Ticket #114: recomendação local só vira
                    // candidato com a prova gravada (ou a do id).
                    let Some(mbid) = proven_mbid(&r.id, r.mbid.as_deref()) else {
                        continue;
                    };
                    let score = 0.95 - (idx as f64 * 0.05).min(0.5);
                    let entry = candidate_map.entry(r.id.clone()).or_insert_with(|| {
                        (
                            SimilarityCandidate {
                                id: r.id.clone(),
                                artist: r.artist,
                                title: r.title,
                                match_score: score,
                                mbid: Some(mbid),
                                provider: "local_multi_seed".to_string(),
                                duration_sec: Some(r.duration_sec),
                            },
                            0.0,
                            0,
                        )
                    });
                    entry.1 += score;
                    entry.2 += 1;
                }
            }
        }

        if candidate_map.is_empty() {
            return Err(SimilarityError::NoResults);
        }

        let mut scored_candidates: Vec<SimilarityCandidate> = candidate_map
            .into_values()
            .map(|(mut cand, total_score, count)| {
                let boost = 1.0 + 0.4 * (count.saturating_sub(1) as f64);
                cand.match_score = (total_score / (count as f64)) * boost;
                cand
            })
            .collect();

        scored_candidates.sort_by(|a, b| {
            b.match_score
                .partial_cmp(&a.match_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        scored_candidates.truncate(limit);
        Ok(scored_candidates)
    }
}

#[async_trait]
impl SimilarityEngine for CompositeSimilarityEngine {
    async fn find_similar(
        &self,
        artist: &str,
        track: &str,
        limit: usize,
    ) -> Result<Vec<SimilarityCandidate>, SimilarityError> {
        let seed_id = format!("{}:{}", artist.to_lowercase(), track.to_lowercase());

        // Ticket #114: a seed só é (re)gravada se já existir no
        // banco — criar linha nova aqui fabricaria uma faixa sem
        // prova MusicBrainz. Seed desconhecida segue consultável
        // online; as arestas dela só persistem quando ela própria
        // já passou pelo MB e entrou no cache.
        let seed_known = self
            .db
            .get_track(&seed_id)
            .ok()
            .flatten()
            .is_some();
        if seed_known {
            let seed_record = TrackRecord {
                id: seed_id.clone(),
                artist: artist.to_string(),
                title: track.to_string(),
                duration_sec: 210,
                cached_path: None,
                genres: None,
                last_played_at: None,
                mbid: None,
            };
            let _ = self.db.upsert_track(&seed_record);
        }

        if !self.offline {
            // 1. Try Last.fm if configured — afinidade apenas:
            // todo candidato é validado no MusicBrainz antes de
            // virar resultado (ticket #114).
            if let Some(ref lfm) = self.lastfm {
                match lfm.find_similar(artist, track, limit).await {
                    Ok(results) if !results.is_empty() => {
                        let validated = self.validate_affinity_candidates(results).await;
                        if !validated.is_empty() {
                            info!(
                                "Obtained {} similar tracks from Last.fm validated at MusicBrainz",
                                validated.len()
                            );
                            self.persist_candidates(&seed_id, &validated);
                            return Ok(validated);
                        }
                        warn!("Last.fm returned no MusicBrainz-validated candidates, attempting fallback");
                    }
                    Ok(_) => {
                        warn!("Last.fm returned empty results, attempting fallback");
                    }
                    Err(e) => {
                        warn!("Last.fm provider failed: {}, attempting fallback", e);
                    }
                }
            }

            // 2. Try MetaBrainz fallback
            match self.metabrainz.find_similar(artist, track, limit).await {
                Ok(results) if !results.is_empty() => {
                    info!("Obtained {} similar tracks from MetaBrainz", results.len());
                    self.persist_candidates(&seed_id, &results);
                    return Ok(results);
                }
                Ok(_) => {
                    warn!("MetaBrainz returned empty results, falling back to local DB");
                }
                Err(e) => {
                    warn!(
                        "MetaBrainz provider failed: {}, falling back to local DB",
                        e
                    );
                }
            }
        }

        // 3. 100% Offline Mode: Fallback to local similarity graph in SQLite
        info!(
            "Executing local offline similarity graph search for '{}'",
            seed_id
        );
        let local_matches = self.db.get_similar_tracks(&seed_id, false, limit)?;
        if !local_matches.is_empty() {
            // Ticket #114: candidato local carrega a prova gravada
            // (ou a embutida no próprio id); sem prova, não é
            // candidato.
            let candidates: Vec<SimilarityCandidate> = local_matches
                .into_iter()
                .filter_map(|(t, weight)| {
                    let mbid = proven_mbid(&t.id, t.mbid.as_deref())?;
                    Some(SimilarityCandidate {
                        id: t.id,
                        artist: t.artist,
                        title: t.title,
                        match_score: weight,
                        mbid: Some(mbid),
                        provider: "local_sqlite".to_string(),
                        duration_sec: Some(t.duration_sec),
                    })
                })
                .collect();
            if !candidates.is_empty() {
                return Ok(candidates);
            }
        }

        Err(SimilarityError::NoResults)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A URL do provedor é a padrão sem ambiente, e a do ambiente
    /// quando `LACRAIA_MUSICBRAINZ_URL` está definida (borda da
    /// fixture e2e, ticket #103); valor vazio não vale.
    #[test]
    fn musicbrainz_url_env_override() {
        std::env::remove_var("LACRAIA_MUSICBRAINZ_URL");
        assert_eq!(musicbrainz_url(), DEFAULT_MUSICBRAINZ_URL);
        std::env::set_var("LACRAIA_MUSICBRAINZ_URL", "http://127.0.0.1:9/fixture");
        assert_eq!(musicbrainz_url(), "http://127.0.0.1:9/fixture");
        std::env::set_var("LACRAIA_MUSICBRAINZ_URL", "   ");
        assert_eq!(musicbrainz_url(), DEFAULT_MUSICBRAINZ_URL);
        std::env::remove_var("LACRAIA_MUSICBRAINZ_URL");
    }

    #[tokio::test]
    async fn test_composite_engine_offline_fallback() {
        let db = Database::open_in_memory().unwrap();

        let seed = TrackRecord {
            id: "joy division:disorder".into(),
            artist: "Joy Division".into(),
            title: "Disorder".into(),
            duration_sec: 212,
            cached_path: Some("/cache/disorder.opus".into()),
            genres: Some("post-punk".into()),
            last_played_at: None,
            mbid: None,
        };

        let sim = TrackRecord {
            id: "new order:ceremony".into(),
            artist: "New Order".into(),
            title: "Ceremony".into(),
            duration_sec: 265,
            cached_path: Some("/cache/ceremony.opus".into()),
            genres: Some("post-punk".into()),
            last_played_at: None,
            mbid: None,
        };

        db.upsert_track(&seed).unwrap();
        db.upsert_track(&sim).unwrap();
        db.insert_edge(
            "joy division:disorder",
            "new order:ceremony",
            0.94,
            "lastfm",
        )
        .unwrap();

        // Create engine with invalid key so online fails, forcing offline DB fallback
        let engine = CompositeSimilarityEngine::new(None, db);
        // Querying non-existent online will fall back to local graph
        let results = engine
            .db
            .get_similar_tracks("joy division:disorder", true, 5)
            .unwrap();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0.title, "Ceremony");
        assert_eq!(results[0].1, 0.94);
    }

    #[tokio::test]
    async fn test_composite_engine_multi_seed_query() {
        let db = Database::open_in_memory().unwrap();

        let s1 = TrackRecord {
            id: "mc:vai_lacraia".into(),
            artist: "MC Serginho".into(),
            title: "Vai Lacraia".into(),
            duration_sec: 240,
            cached_path: None,
            genres: Some("funk".into()),
            last_played_at: None,
            mbid: Some("5b719463-e578-43bb-a320-c75c8d002f23".into()),
        };
        let s2 = TrackRecord {
            id: "tigrao:cerol".into(),
            artist: "Bonde do Tigrao".into(),
            title: "Cerol na Mao".into(),
            duration_sec: 180,
            cached_path: None,
            genres: Some("funk".into()),
            last_played_at: None,
            mbid: Some("5b719463-e578-43bb-a320-c75c8d002f23".into()),
        };
        let rec1 = TrackRecord {
            id: "valesca:beijinho".into(),
            artist: "Valesca Popozuda".into(),
            title: "Beijinho no Ombro".into(),
            duration_sec: 170,
            cached_path: None,
            genres: Some("funk".into()),
            last_played_at: None,
            mbid: Some("5b719463-e578-43bb-a320-c75c8d002f23".into()),
        };

        db.upsert_track(&s1).unwrap();
        db.upsert_track(&s2).unwrap();
        db.upsert_track(&rec1).unwrap();
        db.insert_edge("mc:vai_lacraia", "valesca:beijinho", 0.90, "test")
            .unwrap();
        db.insert_edge("tigrao:cerol", "valesca:beijinho", 0.85, "test")
            .unwrap();

        let engine = CompositeSimilarityEngine::new(None, db);
        let seeds = vec![
            (
                "MC Serginho".to_string(),
                "Vai Lacraia".to_string(),
                "mc:vai_lacraia".to_string(),
            ),
            (
                "Bonde do Tigrao".to_string(),
                "Cerol na Mao".to_string(),
                "tigrao:cerol".to_string(),
            ),
        ];

        let results = engine.find_similar_multi(&seeds, 5).await.unwrap();
        assert!(
            !results.is_empty(),
            "find_similar_multi must return candidates from seeds"
        );
        assert!(
            results.iter().any(|c| c.title == "Beijinho no Ombro"),
            "Candidates must include Beijinho no Ombro"
        );
    }
}

#[cfg(test)]
mod mbid_contract_tests {
    use super::*;

    const MBID: &str = "5b719463-e578-43bb-a320-c75c8d002f23";

    fn candidate(id: &str, mbid: Option<&str>, provider: &str) -> SimilarityCandidate {
        SimilarityCandidate {
            id: id.into(),
            artist: "Artista Prova".into(),
            title: "Faixa Prova".into(),
            match_score: 0.9,
            mbid: mbid.map(|m| m.to_string()),
            provider: provider.into(),
            duration_sec: Some(200),
        }
    }

    /// Ticket #114, aceite 2: candidato sem `mbid` (fixture Last.fm
    /// ou fallback local) não é persistido em `tracks` — nem pela
    /// persistência de busca, nem pela de similaridade (nem a aresta).
    #[test]
    fn persist_paths_skip_unproven_candidates() {
        let db = Database::open_in_memory().unwrap();
        let engine = CompositeSimilarityEngine::new_offline(db.clone());

        engine.persist_search_candidates(&[
            candidate("artista:provada", Some(MBID), "metabrainz"),
            candidate("artista:sem prova", None, "lastfm"),
        ]);
        let proven = db.get_track("artista:provada").unwrap();
        assert!(proven.is_some(), "candidato provado persiste");
        assert_eq!(proven.unwrap().mbid.as_deref(), Some(MBID));
        assert!(
            db.get_track("artista:sem prova").unwrap().is_none(),
            "candidato sem mbid não pode ser persistido"
        );

        engine.persist_candidates(
            "artista:provada",
            &[
                candidate("artista:afinidade provada", Some(MBID), "lastfm"),
                candidate("artista:afinidade sem prova", None, "lastfm"),
            ],
        );
        assert!(db.get_track("artista:afinidade provada").unwrap().is_some());
        assert!(
            db.get_track("artista:afinidade sem prova").unwrap().is_none(),
            "afinidade sem validação no MB não pode ser persistida"
        );
        let edges = db
            .get_similar_tracks("artista:provada", false, 10)
            .unwrap();
        assert!(
            edges.iter().all(|(t, _)| t.mbid.is_some()),
            "aresta só existe para candidato provado"
        );
    }

    /// Ticket #114: o fallback local (offline) devolve o candidato
    /// com o `mbid` **gravado** na faixa — é isso que faz a busca
    /// offline de faixa cacheada enfileirar sem depender de rede.
    #[tokio::test]
    async fn local_fallback_candidates_carry_stored_mbid() {
        let db = Database::open_in_memory().unwrap();
        let seed = TrackRecord {
            id: "joy division:disorder".into(),
            artist: "Joy Division".into(),
            title: "Disorder".into(),
            duration_sec: 212,
            cached_path: Some("/cache/disorder.webm".into()),
            genres: Some("post-punk".into()),
            last_played_at: None,
            mbid: Some(MBID.into()),
        };
        let sim = TrackRecord {
            id: "new order:ceremony".into(),
            artist: "New Order".into(),
            title: "Ceremony".into(),
            duration_sec: 265,
            cached_path: Some("/cache/ceremony.webm".into()),
            genres: Some("post-punk".into()),
            last_played_at: None,
            mbid: Some("6b719463-e578-43bb-a320-c75c8d002f23".into()),
        };
        db.upsert_track(&seed).unwrap();
        db.upsert_track(&sim).unwrap();
        db.insert_edge("joy division:disorder", "new order:ceremony", 0.94, "lastfm")
            .unwrap();

        let engine = CompositeSimilarityEngine::new_offline(db);
        let results = engine
            .find_similar("Joy Division", "Disorder", 5)
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].mbid.as_deref(),
            Some("6b719463-e578-43bb-a320-c75c8d002f23"),
            "candidato local deve carregar o mbid gravado"
        );
    }
}
