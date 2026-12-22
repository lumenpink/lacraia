use crate::db::{Database, TrackRecord};
use lacraia_shared::{
    is_title_clean, is_title_matching, is_valid_duration_delta, strip_accents, CacheEntry,
    CacheResolutionAttempt,
};
use rustypipe::client::RustyPipe;
use rustypipe::model::{AudioCodec, AudioFormat, TrackItem};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use thiserror::Error;
use tokio::process::Command as TokioCommand;
use tracing::{info, warn};

#[derive(Debug, Error)]
pub enum ResolverError {
    #[error("No valid candidate matching fuzzy criteria was found")]
    NoMatchingCandidate,
    #[error("IO/Process error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON deserialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Database error: {0}")]
    Db(#[from] crate::db::DbError),
    #[error("Extraction command failed: {0}")]
    ExtractionFailed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackResolution {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub duration_sec: u64,
    pub stream_url: String,
    pub cache_path: String,
}

/// Arquivo de áudio já persistido no cache, no formato nativo do stream
/// (`.webm` Opus ou `.m4a` AAC), sem remux/transcodificação.
#[derive(Debug, Clone)]
struct ResolvedFile {
    duration_sec: u64,
    filename: String,
    path: PathBuf,
    codec: &'static str,
}

#[derive(Debug, Deserialize)]
pub struct YtDlpSearchResult {
    pub id: String,
    pub title: String,
    pub duration: Option<f64>,
    pub webpage_url: Option<String>,
}

/// Modo de resolução do core (ticket #102). O mesmo código roda nos
/// dois modos; o que muda é o que é permitido quando o Tier 1 falha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResolutionMode {
    /// Daemon em servidor: se o Tier 1 (oxipipe) falhar, vale o
    /// fallback Tier 3 com o `yt-dlp` do sistema.
    #[default]
    Server,
    /// Core embarcado (standalone Android/desktop): **não há yt-dlp**
    /// no pacote, então o Tier 3 é proibido e a falha devolvida é a
    /// do Tier 1, com a mensagem original preservada.
    Embedded,
}

/// Teto padrão de uma resolução online (Tier 1 + download, ou
/// fallback), em segundos. Configurável por
/// `LACRAIA_RESOLVE_TIMEOUT_SECS`.
pub const DEFAULT_RESOLVE_TIMEOUT_SECS: u64 = 120;

#[derive(Clone)]
pub struct MediaResolver {
    cache_dir: PathBuf,
    db: Database,
    ytdlp_bin: String,
    rp: RustyPipe,
    offline: bool,
    mode: ResolutionMode,
    storage_dir: PathBuf,
    resolve_timeout: Duration,
}

impl MediaResolver {
    fn build(
        cache_dir: PathBuf,
        db: Database,
        mode: ResolutionMode,
        storage_dir: PathBuf,
        offline: bool,
    ) -> Self {
        let ytdlp_bin = std::env::var("YTDLP_BIN").unwrap_or_else(|_| "yt-dlp".to_string());
        let rp = Self::build_rustypipe(&storage_dir);
        let resolve_timeout =
            Self::resolve_timeout_from_env(std::env::var("LACRAIA_RESOLVE_TIMEOUT_SECS").ok());
        Self {
            cache_dir,
            db,
            ytdlp_bin,
            rp,
            offline,
            mode,
            storage_dir,
            resolve_timeout,
        }
    }

    fn env_offline() -> bool {
        std::env::var("LACRAIA_OFFLINE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    }

    /// Teto de resolução a partir de `LACRAIA_RESOLVE_TIMEOUT_SECS`:
    /// só vale inteiro positivo; ausente, inválido ou zero cai no
    /// padrão — teto zero desligaria a proteção sem querer.
    fn resolve_timeout_from_env(raw: Option<String>) -> Duration {
        raw.and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0)
            .map(Duration::from_secs)
            .unwrap_or(Duration::from_secs(DEFAULT_RESOLVE_TIMEOUT_SECS))
    }

    /// Constrói o cliente oxipipe com `storage_dir` explícito: o
    /// `rustypipe_cache.json` mora no diretório de dados de quem
    /// hospeda (no Android, o `filesDir`), nunca no CWD do processo.
    fn build_rustypipe(storage_dir: &Path) -> RustyPipe {
        let _ = std::fs::create_dir_all(storage_dir);
        RustyPipe::builder()
            .storage_dir(storage_dir.to_path_buf())
            .build()
            .or_else(|_| RustyPipe::builder().no_storage().build())
            .unwrap_or_else(|_| RustyPipe::new())
    }

    pub fn new(cache_dir: PathBuf, db: Database) -> Self {
        Self::build(
            cache_dir.clone(),
            db,
            ResolutionMode::Server,
            cache_dir,
            Self::env_offline(),
        )
    }

    pub fn new_offline(cache_dir: PathBuf, db: Database) -> Self {
        Self::build(
            cache_dir.clone(),
            db,
            ResolutionMode::Server,
            cache_dir,
            true,
        )
    }

    /// Construtor completo: modo de resolução e `storage_dir` do
    /// oxipipe explícitos. É o caminho do bootstrap (servidor e
    /// embarcado), para nenhum dos dois depender do CWD.
    pub fn with_options(
        cache_dir: PathBuf,
        db: Database,
        mode: ResolutionMode,
        storage_dir: PathBuf,
    ) -> Self {
        Self::build(cache_dir, db, mode, storage_dir, Self::env_offline())
    }

    pub fn mode(&self) -> ResolutionMode {
        self.mode
    }

    pub fn storage_dir(&self) -> &Path {
        &self.storage_dir
    }

    pub fn resolve_timeout(&self) -> Duration {
        self.resolve_timeout
    }

    pub fn build_ytdlp_search_args(search_query: &str) -> Vec<String> {
        vec![
            search_query.to_string(),
            "--dump-json".to_string(),
            "--default-search".to_string(),
            "ytsearch".to_string(),
            "--no-playlist".to_string(),
        ]
    }

    /// Args de download do yt-dlp (fallback do modo servidor): formato
    /// nativo (`.webm` Opus ou `.m4a` AAC), sem `-x` — nada de ffmpeg
    /// no caminho de resolução. `target_template` deve conter `%(ext)s`.
    pub fn build_ytdlp_download_args(target_template: &str, video_url: &str) -> Vec<String> {
        vec![
            "-f".to_string(),
            "ba[ext=webm]/ba[ext=m4a]/ba/bestaudio".to_string(),
            "--no-playlist".to_string(),
            "-o".to_string(),
            target_template.to_string(),
            video_url.to_string(),
        ]
    }

    /// Extensão do cache para o formato nativo do stream.
    pub fn extension_for_format(format: AudioFormat) -> &'static str {
        match format {
            AudioFormat::Webm => "webm",
            AudioFormat::M4a => "m4a",
            _ => "webm",
        }
    }

    /// Nome do codec gravado na telemetria/cache a partir da extensão.
    /// `.opus` é o cache legado (remux antigo) e continua aceito na leitura.
    pub fn codec_for_extension(ext: &str) -> &'static str {
        match ext.to_ascii_lowercase().as_str() {
            "webm" | "opus" => "opus",
            "m4a" => "aac",
            _ => "unknown",
        }
    }

    /// Extensões aceitas na leitura do cache, em ordem de preferência.
    pub const CACHE_EXTENSIONS: [&'static str; 3] = ["webm", "m4a", "opus"];

    /// Baixa o stream direto para `target_path` sob um teto de tempo:
    /// servidor que aceita a conexão e nunca responde aborta com erro
    /// explícito de timeout, em vez de pendurar a fila (ticket #102).
    async fn download_stream_direct(
        url: &str,
        expected_size: u64,
        target_path: &Path,
        timeout: Duration,
    ) -> Result<u64, String> {
        match tokio::time::timeout(
            timeout,
            Self::download_stream_direct_inner(url, expected_size, target_path),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => Err(format!(
                "Stream download timed out after {:.1}s (resolve time budget exceeded)",
                timeout.as_secs_f64()
            )),
        }
    }

    /// Baixa o stream direto para `target_path` em janelas Range de 1 MiB
    /// (o CDN paceia downloads grandes sem range), escrevendo em `.part`
    /// e renomeando só com o tamanho conferido. Sem subprocesso.
    async fn download_stream_direct_inner(
        url: &str,
        expected_size: u64,
        target_path: &Path,
    ) -> Result<u64, String> {
        use tokio::io::AsyncWriteExt;

        let client = reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15")
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {}", e))?;
        if let Some(parent) = target_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("Failed to create cache dir: {}", e))?;
        }
        let part_path = target_path.with_extension(format!(
            "{}.part",
            target_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("bin")
        ));
        let mut file = tokio::fs::File::create(&part_path)
            .await
            .map_err(|e| format!("Failed to create {}: {}", part_path.display(), e))?;

        const RANGE_CHUNK: u64 = 1024 * 1024;
        let mut downloaded: u64 = 0;
        let result = async {
            loop {
                // Sem Referer e com UA coerente com o cliente VisionOS:
                // a URL assinada do CDN devolve 403 com UA/Referer de
                // outro cliente (verificado no smoke do #87).
                let mut req = client.get(url);
                if expected_size > 0 {
                    if downloaded >= expected_size {
                        break;
                    }
                    let end = (downloaded + RANGE_CHUNK - 1).min(expected_size - 1);
                    req = req.header(
                        reqwest::header::RANGE,
                        format!("bytes={}-{}", downloaded, end),
                    );
                }
                let resp = req
                    .send()
                    .await
                    .map_err(|e| format!("Stream download request failed: {}", e))?;
                if !resp.status().is_success() {
                    return Err(format!(
                        "Stream download failed with HTTP {}",
                        resp.status()
                    ));
                }
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| format!("Stream download body failed: {}", e))?;
                if bytes.is_empty() {
                    break;
                }
                file.write_all(&bytes)
                    .await
                    .map_err(|e| format!("Failed writing cache file: {}", e))?;
                downloaded += bytes.len() as u64;
                if expected_size == 0 {
                    break;
                }
            }
            file.flush()
                .await
                .map_err(|e| format!("Failed flushing cache file: {}", e))?;
            Ok::<(), String>(())
        }
        .await;

        drop(file);
        if let Err(e) = result {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(e);
        }
        if expected_size > 0 && downloaded != expected_size {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(format!(
                "Stream download incomplete: {} of {} bytes",
                downloaded, expected_size
            ));
        }
        if downloaded == 0 {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err("Stream download produced an empty file".to_string());
        }
        tokio::fs::rename(&part_path, target_path)
            .await
            .map_err(|e| format!("Failed to finalize cache file: {}", e))?;
        Ok(downloaded)
    }

    /// Evaluates whether a search candidate satisfies duration delta (<=15s) and noise filter.
    pub fn evaluate_candidate(
        candidate_title: &str,
        candidate_duration_sec: u64,
        seed_title: &str,
        expected_duration_sec: u64,
    ) -> bool {
        // If expected duration is the generic placeholder (210s), allow standard musical range (30s - 30min)
        if expected_duration_sec == 210 {
            if !(30..=1800).contains(&candidate_duration_sec) {
                return false;
            }
        } else if !is_valid_duration_delta(expected_duration_sec, candidate_duration_sec) {
            return false;
        }
        if !is_title_clean(candidate_title, seed_title) {
            return false;
        }
        if !is_title_matching(candidate_title, seed_title) {
            return false;
        }
        true
    }

    /// Tier principal: oxipipe (fork do RustyPipe, cliente VisionOS),
    /// mesmo código no standalone e no servidor. Baixa o stream nativo
    /// direto para o cache, sem ffmpeg/remux.
    async fn resolve_via_rustypipe(
        &self,
        artist: &str,
        title: &str,
        expected_duration_sec: u64,
        cache_stem: &str,
    ) -> Result<ResolvedFile, String> {
        let query = format!("{} {}", artist, title);
        info!(
            "MediaResolver (Tier 1): Querying YouTube Music via oxipipe/VisionOS for '{}'",
            query
        );

        let search_res = self
            .rp
            .query()
            .music_search::<TrackItem, _>(&query, None)
            .await
            .map_err(|e| format!("oxipipe music search failed: {}", e))?;

        let mut candidate_id = None;
        let mut candidate_duration = expected_duration_sec;

        for item in search_res.items.items {
            let duration_sec = item.duration.unwrap_or(expected_duration_sec as u32) as u64;
            if Self::evaluate_candidate(&item.name, duration_sec, title, expected_duration_sec) {
                info!(
                    "oxipipe candidate accepted: '{}' ({}s) [id={}]",
                    item.name, duration_sec, item.id
                );
                candidate_id = Some(item.id);
                candidate_duration = duration_sec;
                break;
            } else {
                info!(
                    "oxipipe candidate rejected: '{}' ({}s)",
                    item.name, duration_sec
                );
            }
        }

        let video_id = match candidate_id {
            Some(id) => id,
            None => {
                // Secondary check in standard YouTube search
                let yt_search = self
                    .rp
                    .query()
                    .search::<rustypipe::model::VideoItem, _>(&query)
                    .await
                    .map_err(|e| format!("oxipipe fallback video search failed: {}", e))?;

                let mut found = None;
                for item in yt_search.items.items {
                    let d = item.duration.unwrap_or(expected_duration_sec as u32) as u64;
                    if Self::evaluate_candidate(&item.name, d, title, expected_duration_sec) {
                        found = Some((item.id, d));
                        break;
                    }
                }
                let (id, d) = found.ok_or_else(|| {
                    "No candidate matched fuzzy duration/filter in oxipipe".to_string()
                })?;
                candidate_duration = d;
                id
            }
        };

        info!("oxipipe fetching player stream for video ID: {}", video_id);
        let player = self
            .rp
            .query()
            .player(&video_id)
            .await
            .map_err(|e| format!("oxipipe player query failed: {}", e))?;

        let audio_stream = player
            .audio_streams
            .iter()
            .filter(|s| s.codec == AudioCodec::Opus)
            .max_by_key(|s| s.bitrate)
            .or_else(|| player.audio_streams.iter().max_by_key(|s| s.bitrate))
            .cloned()
            .ok_or_else(|| "No suitable audio stream found in oxipipe response".to_string())?;

        let ext = Self::extension_for_format(audio_stream.format);
        let filename = format!("{}.{}", cache_stem, ext);
        let target_path = self.cache_dir.join(&filename);
        info!(
            "oxipipe downloading native stream itag={} codec={:?} format={:?} size={} to {}",
            audio_stream.itag,
            audio_stream.codec,
            audio_stream.format,
            audio_stream.size,
            target_path.display()
        );

        let downloaded = Self::download_stream_direct(
            &audio_stream.url,
            audio_stream.size,
            &target_path,
            self.resolve_timeout,
        )
        .await?;
        info!(
            "oxipipe: saved {} bytes to {} without remux",
            downloaded,
            target_path.display()
        );
        Ok(ResolvedFile {
            duration_sec: candidate_duration,
            filename,
            path: target_path,
            codec: Self::codec_for_extension(ext),
        })
    }

    /// Fallback do modo servidor: yt-dlp do sistema baixando o formato
    /// nativo (sem `-x`, sem ffmpeg). Não é o caminho do standalone.
    async fn resolve_via_ytdlp(
        &self,
        artist: &str,
        title: &str,
        expected_duration_sec: u64,
        cache_stem: &str,
    ) -> Result<ResolvedFile, ResolverError> {
        info!(
            "MediaResolver (Tier 3 Fallback): Searching audio candidate via yt-dlp for '{} - {}'",
            artist, title
        );

        let clean_artist = strip_accents(artist)
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c.is_whitespace() {
                    c
                } else {
                    ' '
                }
            })
            .collect::<String>();
        let clean_title = strip_accents(title)
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c.is_whitespace() {
                    c
                } else {
                    ' '
                }
            })
            .collect::<String>();
        let search_query = format!(
            "ytsearch5:{} {} audio",
            clean_artist.trim(),
            clean_title.trim()
        );
        let search_args = Self::build_ytdlp_search_args(&search_query);
        let output = TokioCommand::new(&self.ytdlp_bin)
            .args(&search_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .await?;

        if !output.status.success() {
            warn!("yt-dlp search returned status {:?}", output.status);
        }

        let stdout_str = String::from_utf8_lossy(&output.stdout);
        let mut chosen_candidate: Option<YtDlpSearchResult> = None;

        for line in stdout_str.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }

            if let Ok(item) = serde_json::from_str::<YtDlpSearchResult>(line) {
                let duration_sec = item.duration.map(|d| d as u64).unwrap_or(0);
                if Self::evaluate_candidate(&item.title, duration_sec, title, expected_duration_sec)
                {
                    info!(
                        "yt-dlp candidate accepted: '{}' ({}s) [id={}]",
                        item.title, duration_sec, item.id
                    );
                    chosen_candidate = Some(item);
                    break;
                } else {
                    info!(
                        "yt-dlp candidate rejected: '{}' ({}s)",
                        item.title, duration_sec
                    );
                }
            }
        }

        let candidate = chosen_candidate.ok_or(ResolverError::NoMatchingCandidate)?;

        let video_url = candidate
            .webpage_url
            .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={}", candidate.id));

        let stem_path = self.cache_dir.join(cache_stem);
        let target_template = format!("{}.%(ext)s", stem_path.to_string_lossy());
        info!(
            "Extracting native audio via yt-dlp from {} to {}",
            video_url, target_template
        );

        let dl_args = Self::build_ytdlp_download_args(&target_template, &video_url);
        let dl_output = TokioCommand::new(&self.ytdlp_bin)
            .args(&dl_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await?;

        if !dl_output.status.success() {
            let err = String::from_utf8_lossy(&dl_output.stderr);
            return Err(ResolverError::ExtractionFailed(format!(
                "yt-dlp extraction failed: {}",
                err
            )));
        }

        // O yt-dlp escolhe a extensão nativa; localizar o arquivo gerado.
        let mut found: Option<(String, PathBuf)> = None;
        for ext in Self::CACHE_EXTENSIONS {
            let candidate_path = self.cache_dir.join(format!("{}.{}", cache_stem, ext));
            if candidate_path.exists()
                && std::fs::metadata(&candidate_path)
                    .map(|m| m.len() > 0)
                    .unwrap_or(false)
            {
                found = Some((format!("{}.{}", cache_stem, ext), candidate_path));
                break;
            }
        }
        let (filename, path) = found.ok_or_else(|| {
            ResolverError::ExtractionFailed(
                "yt-dlp finished without producing a native .webm/.m4a cache file".to_string(),
            )
        })?;
        let ext = filename.rsplit('.').next().unwrap_or_default().to_string();

        let final_duration_sec = candidate
            .duration
            .map(|d| d as u64)
            .unwrap_or(expected_duration_sec);

        Ok(ResolvedFile {
            duration_sec: final_duration_sec,
            filename,
            path,
            codec: Self::codec_for_extension(&ext),
        })
    }

    /// O que acontece quando o Tier 1 falha — a decisão depende do
    /// modo de resolução (ticket #102):
    ///
    /// - `Embedded`: não há `yt-dlp` dentro do pacote, então nenhum
    ///   processo é tentado e o erro devolvido é o do Tier 1, com a
    ///   mensagem original preservada.
    /// - `Server`: cai para o Tier 3 (`yt-dlp` do sistema), sob o
    ///   mesmo teto de tempo, registrando a tentativa `tier_3_ytdlp`
    ///   (número 2; a do Tier 1 é a 1).
    async fn fallback_after_tier1_failure(
        &self,
        artist: &str,
        title: &str,
        expected_duration_sec: u64,
        cache_stem: &str,
        tier1_error: String,
    ) -> Result<ResolvedFile, ResolverError> {
        match self.mode {
            ResolutionMode::Embedded => Err(ResolverError::ExtractionFailed(tier1_error)),
            ResolutionMode::Server => {
                warn!(
                    "MediaResolver: Tier 1 (oxipipe) failed: {}. Activating yt-dlp server fallback...",
                    tier1_error
                );
                let track_id = format!(
                    "{}:{}",
                    strip_accents(artist).to_lowercase().trim(),
                    strip_accents(title).to_lowercase().trim()
                );
                let t1 = std::time::Instant::now();
                let ytdlp_res = match tokio::time::timeout(
                    self.resolve_timeout,
                    self.resolve_via_ytdlp(artist, title, expected_duration_sec, cache_stem),
                )
                .await
                {
                    Ok(res) => res,
                    Err(_) => Err(ResolverError::ExtractionFailed(format!(
                        "yt-dlp fallback timed out after {}s",
                        self.resolve_timeout.as_secs()
                    ))),
                };
                let ytdlp_duration_ms = t1.elapsed().as_millis() as u64;
                let now = chrono::Utc::now().timestamp();

                match ytdlp_res {
                    Ok(resolved_file) => {
                        let file_size_bytes = std::fs::metadata(&resolved_file.path)
                            .map(|m| m.len())
                            .unwrap_or(0);
                        let _ = self.db.record_resolution_attempt(&CacheResolutionAttempt {
                            id: 0,
                            track_id: track_id.clone(),
                            attempt_number: 2,
                            tier: "tier_3_ytdlp".to_string(),
                            method: "ytdlp_native_format".to_string(),
                            command_line: Some(format!("{} ytsearch5:...", self.ytdlp_bin)),
                            success: true,
                            exit_code: Some(0),
                            error_code: None,
                            error_output: None,
                            duration_ms: ytdlp_duration_ms,
                            bytes_received: file_size_bytes,
                            validation_status: "valid".to_string(),
                            cabin_id: None,
                            created_at: now,
                        });
                        Ok(resolved_file)
                    }
                    Err(e) => {
                        let err_msg = e.to_string();
                        let _ = self.db.record_resolution_attempt(&CacheResolutionAttempt {
                            id: 0,
                            track_id,
                            attempt_number: 2,
                            tier: "tier_3_ytdlp".to_string(),
                            method: "ytdlp_native_format".to_string(),
                            command_line: Some(format!("{} ytsearch5:...", self.ytdlp_bin)),
                            success: false,
                            exit_code: Some(1),
                            error_code: Some("YTDLP_FAILED".to_string()),
                            error_output: Some(err_msg),
                            duration_ms: ytdlp_duration_ms,
                            bytes_received: 0,
                            validation_status: "empty_file".to_string(),
                            cabin_id: None,
                            created_at: now,
                        });
                        Err(e)
                    }
                }
            }
        }
    }

    /// Resolve e cacheia a faixa em `/cache/{stem}.webm` (Opus) ou
    /// `.m4a` (AAC), formato nativo sem ffmpeg: tier 0 cache (inclui
    /// `.opus` legado), tier 1 oxipipe/VisionOS, fallback yt-dlp do
    /// modo servidor.
    pub async fn resolve_and_cache(
        &self,
        artist: &str,
        title: &str,
        expected_duration_sec: u64,
    ) -> Result<TrackResolution, ResolverError> {
        let clean_artist = strip_accents(artist).to_lowercase();
        let clean_title = strip_accents(title).to_lowercase();
        let track_id = format!("{}:{}", clean_artist.trim(), clean_title.trim());
        let raw_track_id = format!(
            "{}:{}",
            artist.to_lowercase().trim(),
            title.to_lowercase().trim()
        );
        let cache_stem = track_id.replace(|c: char| !c.is_alphanumeric(), "_");

        // 1. Check if DB already knows a cached_path for this track (either track_id or raw_track_id or artist/title)
        let db_existing = self
            .db
            .get_track(&track_id)
            .ok()
            .flatten()
            .or_else(|| self.db.get_track(&raw_track_id).ok().flatten())
            .or_else(|| {
                self.db
                    .find_track_by_artist_and_title(artist, title)
                    .ok()
                    .flatten()
            });

        if let Some(ref existing) = db_existing {
            if let Some(ref path) = existing.cached_path {
                let p = Path::new(path);
                let hit_path = if p.exists() {
                    Some(p.to_path_buf())
                } else if let Some(fname) = p.file_name() {
                    let in_cache = self.cache_dir.join(fname);
                    if in_cache.exists() {
                        Some(in_cache)
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some(hit) = hit_path {
                    let hit_file = hit
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&cache_stem)
                        .to_string();
                    let hit_path_str = hit.to_string_lossy().to_string();
                    info!(
                        "Tier 0 Cache hit for track '{}' from DB record at {}",
                        track_id, hit_path_str
                    );
                    let hit_codec = Self::codec_for_extension(
                        hit.extension().and_then(|e| e.to_str()).unwrap_or_default(),
                    );
                    let file_size_bytes = std::fs::metadata(&hit).map(|m| m.len()).unwrap_or(0);
                    let now = chrono::Utc::now().timestamp();
                    let _ = self.db.upsert_cache_entry(&CacheEntry {
                        id: 0,
                        track_id: existing.id.clone(),
                        file_path: hit_path_str.clone(),
                        file_size_bytes,
                        duration_sec: existing.duration_sec,
                        audio_codec: hit_codec.to_string(),
                        hit_count: 1,
                        last_served_at: now,
                        created_at: now,
                    });
                    let _ = self.db.record_resolution_attempt(&CacheResolutionAttempt {
                        id: 0,
                        track_id: existing.id.clone(),
                        attempt_number: 1,
                        tier: "tier_0_local".to_string(),
                        method: "db_cache".to_string(),
                        command_line: None,
                        success: true,
                        exit_code: Some(0),
                        error_code: None,
                        error_output: None,
                        duration_ms: 0,
                        bytes_received: file_size_bytes,
                        validation_status: "valid".to_string(),
                        cabin_id: None,
                        created_at: now,
                    });
                    return Ok(TrackResolution {
                        track_id: existing.id.clone(),
                        title: existing.title.clone(),
                        artist: existing.artist.clone(),
                        duration_sec: existing.duration_sec,
                        stream_url: format!("/cache/{}", hit_file),
                        cache_path: hit_path_str,
                    });
                }
            }
        }

        // 2. Cache no filesystem: qualquer extensão aceita (.webm/.m4a
        // novos, .opus legado), com fuzzy de acentos/caixa no nome.
        let found_path = {
            let mut found = None;
            for ext in Self::CACHE_EXTENSIONS {
                let name = format!("{}.{}", cache_stem, ext);
                let path = self.cache_dir.join(&name);
                if path.exists() {
                    found = Some((name, path));
                    break;
                }
            }
            if found.is_none() {
                if let Ok(entries) = std::fs::read_dir(&self.cache_dir) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().to_string();
                        let normalized = strip_accents(&name).to_lowercase();
                        if Self::CACHE_EXTENSIONS
                            .iter()
                            .any(|ext| normalized == format!("{}.{}", cache_stem, ext))
                        {
                            found = Some((name, entry.path()));
                            break;
                        }
                    }
                }
            }
            found
        };

        if let Some((hit_file, hit_path)) = found_path {
            let hit_path_str = hit_path.to_string_lossy().to_string();
            info!(
                "Tier 0 Filesystem Cache hit for track '{}' at {}",
                track_id, hit_path_str
            );
            let (tit, art, dur) = if let Some(existing) = db_existing {
                (existing.title, existing.artist, existing.duration_sec)
            } else {
                (title.to_string(), artist.to_string(), expected_duration_sec)
            };
            let _ = self.db.mark_cached(&track_id, &hit_file);
            let _ = self.db.mark_cached(&raw_track_id, &hit_file);
            let hit_codec = Self::codec_for_extension(
                hit_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default(),
            );
            let file_size_bytes = std::fs::metadata(&hit_path).map(|m| m.len()).unwrap_or(0);
            let now = chrono::Utc::now().timestamp();
            let _ = self.db.upsert_cache_entry(&CacheEntry {
                id: 0,
                track_id: track_id.clone(),
                file_path: hit_path_str.clone(),
                file_size_bytes,
                duration_sec: dur,
                audio_codec: hit_codec.to_string(),
                hit_count: 1,
                last_served_at: now,
                created_at: now,
            });
            let _ = self.db.record_resolution_attempt(&CacheResolutionAttempt {
                id: 0,
                track_id: track_id.clone(),
                attempt_number: 1,
                tier: "tier_0_local".to_string(),
                method: "filesystem_cache".to_string(),
                command_line: None,
                success: true,
                exit_code: Some(0),
                error_code: None,
                error_output: None,
                duration_ms: 0,
                bytes_received: file_size_bytes,
                validation_status: "valid".to_string(),
                cabin_id: None,
                created_at: now,
            });
            return Ok(TrackResolution {
                track_id,
                title: tit,
                artist: art,
                duration_sec: dur,
                stream_url: format!("/cache/{}", hit_file),
                cache_path: hit_path_str,
            });
        }

        if self.offline {
            return Err(ResolverError::ExtractionFailed(
                "offline mode: network resolution disabled".to_string(),
            ));
        }

        // Tier 1: oxipipe/VisionOS, isolado em task contra panics de terceiros
        let attempt_num = 1;
        let t0 = std::time::Instant::now();
        let self_clone = self.clone();
        let artist_s = artist.to_string();
        let title_s = title.to_string();
        let cache_stem_s = cache_stem.clone();
        let rp_handle = tokio::spawn(async move {
            self_clone
                .resolve_via_rustypipe(&artist_s, &title_s, expected_duration_sec, &cache_stem_s)
                .await
        });
        let rp_res = match tokio::time::timeout(self.resolve_timeout, rp_handle).await {
            Ok(Ok(res)) => res,
            Ok(Err(join_err)) => Err(format!("oxipipe task panicked or failed: {}", join_err)),
            Err(_) => Err(format!(
                "Tier 1 (oxipipe) resolution timed out after {}s",
                self.resolve_timeout.as_secs()
            )),
        };
        let rp_duration_ms = t0.elapsed().as_millis() as u64;

        let resolved = match rp_res {
            Ok(resolved_file) => {
                let file_size_bytes = std::fs::metadata(&resolved_file.path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                let now = chrono::Utc::now().timestamp();
                let _ = self.db.record_resolution_attempt(&CacheResolutionAttempt {
                    id: 0,
                    track_id: track_id.clone(),
                    attempt_number: attempt_num,
                    tier: "tier_1_direct".to_string(),
                    method: "oxipipe_visionos".to_string(),
                    command_line: None,
                    success: true,
                    exit_code: Some(0),
                    error_code: None,
                    error_output: None,
                    duration_ms: rp_duration_ms,
                    bytes_received: file_size_bytes,
                    validation_status: "valid".to_string(),
                    cabin_id: None,
                    created_at: now,
                });
                resolved_file
            }
            Err(rp_err) => {
                let now = chrono::Utc::now().timestamp();
                let _ = self.db.record_resolution_attempt(&CacheResolutionAttempt {
                    id: 0,
                    track_id: track_id.clone(),
                    attempt_number: attempt_num,
                    tier: "tier_1_direct".to_string(),
                    method: "oxipipe_visionos".to_string(),
                    command_line: None,
                    success: false,
                    exit_code: Some(1),
                    error_code: Some("OXIPIPE_FAILED".to_string()),
                    error_output: Some(rp_err.clone()),
                    duration_ms: rp_duration_ms,
                    bytes_received: 0,
                    validation_status: "network_error".to_string(),
                    cabin_id: None,
                    created_at: now,
                });
                match self
                    .fallback_after_tier1_failure(
                        artist,
                        title,
                        expected_duration_sec,
                        &cache_stem,
                        rp_err,
                    )
                    .await
                {
                    Ok(resolved_file) => resolved_file,
                    Err(e) => return Err(e),
                }
            }
        };

        // Update SQLite record with cached_path
        let target_path_str = resolved.path.to_string_lossy().to_string();
        let record = TrackRecord {
            id: track_id.clone(),
            artist: artist.to_string(),
            title: title.to_string(),
            duration_sec: resolved.duration_sec,
            cached_path: Some(target_path_str.clone()),
            genres: None,
            last_played_at: None,
            mbid: None,
        };
        self.db.upsert_track(&record)?;
        self.db.mark_cached(&track_id, &target_path_str)?;

        let file_size_bytes = std::fs::metadata(&resolved.path)
            .map(|m| m.len())
            .unwrap_or(0);
        let now = chrono::Utc::now().timestamp();
        let _ = self.db.upsert_cache_entry(&CacheEntry {
            id: 0,
            track_id: track_id.clone(),
            file_path: target_path_str.clone(),
            file_size_bytes,
            duration_sec: resolved.duration_sec,
            audio_codec: resolved.codec.to_string(),
            hit_count: 1,
            last_served_at: now,
            created_at: now,
        });

        Ok(TrackResolution {
            track_id,
            title: title.to_string(),
            artist: artist.to_string(),
            duration_sec: resolved.duration_sec,
            stream_url: format!("/cache/{}", resolved.filename),
            cache_path: target_path_str,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ytdlp_args_resilience_and_omits_android_client() {
        let search_args =
            MediaResolver::build_ytdlp_search_args("ytsearch5:chico buarque construcao audio");
        assert!(
            !search_args
                .iter()
                .any(|arg| arg.contains("player_client=android")),
            "Search args must not contain player_client=android to prevent SABR extraction failure"
        );

        let dl_args = MediaResolver::build_ytdlp_download_args(
            "/tmp/out.%(ext)s",
            "https://youtube.com/watch?v=123",
        );
        assert!(
            !dl_args.iter().any(|arg| arg.contains("player_client=android")),
            "Download args must not contain player_client=android to prevent SABR extraction failure"
        );
    }

    #[test]
    fn test_mutation_resistance_resolver_offline_and_args() {
        // Mutant A: Verify search args must include --no-playlist
        let s_args = MediaResolver::build_ytdlp_search_args("sample query");
        assert!(
            s_args.contains(&"--no-playlist".to_string()),
            "Mutant A caught: search args must include --no-playlist"
        );

        // Mutant B: download nativo, sem -x/--audio-format (nada de ffmpeg)
        let d_args = MediaResolver::build_ytdlp_download_args("/tmp/t.%(ext)s", "http://yt.com/1");
        assert!(
            d_args.contains(&"ba[ext=webm]/ba[ext=m4a]/ba/bestaudio".to_string()),
            "Mutant B caught: download args must prefer native webm/m4a"
        );
        assert!(
            !d_args.iter().any(|a| a == "-x" || a == "--audio-format"),
            "Mutant B caught: download args must not invoke ffmpeg post-processing"
        );

        // Mutant C: Verify offline resolver has offline flag set
        let db = Database::open_in_memory().unwrap();
        let resolver = MediaResolver::new_offline(PathBuf::from("/tmp"), db);
        assert!(
            resolver.offline,
            "Mutant C caught: offline resolver must be flagged offline"
        );
    }

    #[tokio::test]
    async fn test_media_resolver_offline_mode_fails_fast_without_network() {
        let tmp_dir = std::env::temp_dir().join(format!("lacraia_off_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let db = Database::open_in_memory().unwrap();

        let resolver = MediaResolver::new_offline(tmp_dir.clone(), db.clone());
        let res = resolver
            .resolve_and_cache("Ghost Artist", "Ghost Title", 180)
            .await;
        assert!(
            res.is_err(),
            "Offline resolver must return error on uncached tracks"
        );
        match res.unwrap_err() {
            ResolverError::ExtractionFailed(msg) => {
                assert!(msg.contains("offline"), "Error must indicate offline mode");
            }
            other => panic!("Expected ResolverError::ExtractionFailed, got: {:?}", other),
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_candidate_evaluation() {
        assert!(MediaResolver::evaluate_candidate(
            "David Bowie - Rebel Rebel (Official Audio)",
            270,
            "Rebel Rebel",
            274
        ));

        // Rejected: live version
        assert!(!MediaResolver::evaluate_candidate(
            "David Bowie - Rebel Rebel (Live at BBC)",
            270,
            "Rebel Rebel",
            274
        ));

        // Rejected: duration discrepancy > 15s
        assert!(!MediaResolver::evaluate_candidate(
            "David Bowie - Rebel Rebel (Extended)",
            310,
            "Rebel Rebel",
            274
        ));

        // Rejected: false positive with unrelated title
        assert!(!MediaResolver::evaluate_candidate(
            "RIO", 210, "lacraia", 210
        ));

        // Accepted: fuzzy matching with diacritics
        assert!(MediaResolver::evaluate_candidate(
            "Construção | Chico Buarque (Vídeo Oficial)",
            258,
            "Construcao",
            258
        ));
    }

    #[tokio::test]
    async fn test_media_resolver_attempts_logging_and_cache_inventory() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "lacraia_test_cache_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let db = Database::open_in_memory().unwrap();
        let resolver = MediaResolver::new(tmp_dir.clone(), db.clone());

        // 1. Simulate an existing file in cache (Tier 0 local cache hit)
        let safe_filename = "chico_buarque_construcao.opus";
        let file_path = tmp_dir.join(safe_filename);
        std::fs::write(&file_path, b"FAKE_OPUS_AUDIO_BYTES_TEST").unwrap();

        let res = resolver
            .resolve_and_cache("Chico Buarque", "Construção", 258)
            .await
            .unwrap();
        assert_eq!(res.track_id, "chico buarque:construcao");

        // Must create/update cache_entries
        let entry = db
            .get_cache_entry("chico buarque:construcao")
            .unwrap()
            .expect("Cache entry must be recorded in DB");
        assert_eq!(entry.file_path, file_path.to_string_lossy().to_string());
        assert_eq!(entry.file_size_bytes, 26);
        assert!(entry.hit_count >= 1);

        // Must record a Tier 0 success attempt
        let attempts = db
            .get_resolution_attempts_for_track("chico buarque:construcao")
            .unwrap();
        assert!(
            !attempts.is_empty(),
            "Resolution attempts must record Tier 0 local cache hit"
        );
        assert!(attempts
            .iter()
            .any(|a| a.tier == "tier_0_local" && a.success));

        // Cleanup
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_native_format_extension_and_codec_mapping() {
        assert_eq!(
            MediaResolver::extension_for_format(AudioFormat::Webm),
            "webm"
        );
        assert_eq!(MediaResolver::extension_for_format(AudioFormat::M4a), "m4a");
        assert_eq!(MediaResolver::codec_for_extension("webm"), "opus");
        assert_eq!(MediaResolver::codec_for_extension("m4a"), "aac");
        // Cache legado do remux antigo continua legível.
        assert_eq!(MediaResolver::codec_for_extension("opus"), "opus");
        assert_eq!(MediaResolver::CACHE_EXTENSIONS, ["webm", "m4a", "opus"]);
    }

    /// Escreve um `yt-dlp` falso que só registra a invocação num arquivo
    /// marcador. Serve para provar quem tentou (ou não) o Tier 3.
    #[cfg(unix)]
    fn write_fake_ytdlp(dir: &Path, marker: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("fake-yt-dlp");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho invoked >> \"{}\"\nexit 0\n",
                marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    /// Aceite #102.2 (modo embarcado): com o Tier 1 falhando, o erro
    /// devolvido é o do Tier 1, com a mensagem original — e nenhum
    /// processo `yt-dlp` é tentado, porque ele não existe no APK.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_embedded_fallback_preserves_tier1_error_and_never_calls_ytdlp() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ytdlp-invocado.txt");
        let fake = write_fake_ytdlp(dir.path(), &marker);

        let db = Database::open_in_memory().unwrap();
        let mut resolver = MediaResolver::with_options(
            dir.path().join("cache"),
            db,
            ResolutionMode::Embedded,
            dir.path().join("storage"),
        );
        resolver.ytdlp_bin = fake.to_string_lossy().to_string();

        let tier1_error = "oxipipe music search failed: simulated tier1 boom".to_string();
        let err = resolver
            .fallback_after_tier1_failure(
                "Tim Maia",
                "Azul da Cor do Mar",
                210,
                "tim_maia_azul_da_cor_do_mar",
                tier1_error.clone(),
            )
            .await
            .expect_err("modo embarcado deve propagar o erro do Tier 1");
        assert!(
            err.to_string().contains(&tier1_error),
            "o erro devolvido deve preservar a mensagem do Tier 1, obtido: {}",
            err
        );
        assert!(
            !marker.exists(),
            "yt-dlp jamais pode ser invocado no modo embarcado"
        );
    }

    /// Aceite #102.2 (modo servidor): o fallback yt-dlp continua
    /// existindo no servidor — a tentativa acontece (marcador criado) e
    /// o erro é o do yt-dlp, não o do Tier 1.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_server_fallback_attempts_ytdlp() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ytdlp-invocado.txt");
        let fake = write_fake_ytdlp(dir.path(), &marker);

        let db = Database::open_in_memory().unwrap();
        let mut resolver = MediaResolver::with_options(
            dir.path().join("cache"),
            db,
            ResolutionMode::Server,
            dir.path().join("storage"),
        );
        resolver.ytdlp_bin = fake.to_string_lossy().to_string();

        let err = resolver
            .fallback_after_tier1_failure(
                "Tim Maia",
                "Azul da Cor do Mar",
                210,
                "tim_maia_azul_da_cor_do_mar",
                "tier1 boom que nao deve vazar no modo servidor".to_string(),
            )
            .await
            .expect_err("yt-dlp falso sem saída deve falhar a resolução");
        assert!(
            marker.exists(),
            "no modo servidor o yt-dlp deve ser tentado como fallback"
        );
        assert!(
            !err.to_string().contains("tier1 boom"),
            "no modo servidor o erro final é o do fallback, obtido: {}",
            err
        );
    }

    /// Aceite #102.5 (resolver): um servidor de stream que aceita a
    /// conexão e nunca responde não pode pendurar o download — o teto
    /// de tempo aborta com erro explícito de timeout.
    #[tokio::test]
    async fn test_download_stream_direct_aborts_on_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            if let Ok((_socket, _)) = listener.accept().await {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("pendurado.webm");
        let start = std::time::Instant::now();
        let res = MediaResolver::download_stream_direct(
            &format!("http://{}/stream", addr),
            1024,
            &target,
            std::time::Duration::from_millis(300),
        )
        .await;
        let elapsed = start.elapsed();
        server.abort();

        let err = res.expect_err("download pendurado deve abortar no teto de tempo");
        assert!(
            err.contains("timed out"),
            "o erro deve nomear o timeout, obtido: {}",
            err
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "o download deve abortar perto do teto, levou {:?}",
            elapsed
        );
    }

    /// Fase 7 (mutação): o teto de tempo só aceita inteiro positivo;
    /// zero, lixo e ausência caem no padrão de 120 s.
    #[test]
    fn test_resolve_timeout_from_env_only_accepts_positive() {
        let default = Duration::from_secs(DEFAULT_RESOLVE_TIMEOUT_SECS);
        assert_eq!(MediaResolver::resolve_timeout_from_env(None), default);
        assert_eq!(
            MediaResolver::resolve_timeout_from_env(Some("0".to_string())),
            default
        );
        assert_eq!(
            MediaResolver::resolve_timeout_from_env(Some("abc".to_string())),
            default
        );
        assert_eq!(
            MediaResolver::resolve_timeout_from_env(Some("-5".to_string())),
            default
        );
        assert_eq!(
            MediaResolver::resolve_timeout_from_env(Some("30".to_string())),
            Duration::from_secs(30)
        );
    }

    /// Fase 7 (mutação): `LACRAIA_OFFLINE` só liga com `1` ou `true`
    /// (sem caixa); qualquer outra coisa é desligado.
    #[test]
    fn test_env_offline_values() {
        std::env::remove_var("LACRAIA_OFFLINE");
        assert!(!MediaResolver::env_offline());
        std::env::set_var("LACRAIA_OFFLINE", "1");
        assert!(MediaResolver::env_offline());
        std::env::set_var("LACRAIA_OFFLINE", "TRUE");
        assert!(MediaResolver::env_offline());
        std::env::set_var("LACRAIA_OFFLINE", "0");
        assert!(!MediaResolver::env_offline());
        std::env::set_var("LACRAIA_OFFLINE", "sim");
        assert!(!MediaResolver::env_offline());
        std::env::remove_var("LACRAIA_OFFLINE");
    }

    /// Aceite #102.4 (lado que compila): o resolver construído para o
    /// modo embarcado guarda o `storage_dir` configurado (dentro do
    /// filesDir de quem hospeda) e o modo — nada de CWD implícito.
    #[test]
    fn test_resolver_with_options_keeps_mode_and_storage_dir() {
        let dir = tempfile::tempdir().unwrap();
        let storage = dir.path().join("files").join("oxipipe");
        let db = Database::open_in_memory().unwrap();
        let resolver = MediaResolver::with_options(
            dir.path().join("cache"),
            db,
            ResolutionMode::Embedded,
            storage.clone(),
        );
        assert_eq!(resolver.mode(), ResolutionMode::Embedded);
        assert_eq!(resolver.storage_dir(), storage.as_path());
        assert!(resolver.resolve_timeout().as_secs() > 0);
    }

    #[tokio::test]
    async fn test_cache_hit_accepts_webm_m4a_and_legacy_opus() {
        for ext in ["webm", "m4a", "opus"] {
            let tmp_dir =
                std::env::temp_dir().join(format!("lacraia_ext_{}_{}", ext, uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&tmp_dir).unwrap();
            let filename = format!("chico_buarque_construcao.{}", ext);
            std::fs::write(tmp_dir.join(&filename), b"FIXTURE_AUDIO_BYTES").unwrap();

            let db = Database::open_in_memory().unwrap();
            let resolver = MediaResolver::new_offline(tmp_dir.clone(), db);
            let res = resolver
                .resolve_and_cache("Chico Buarque", "Construção", 258)
                .await
                .unwrap();
            assert_eq!(res.stream_url, format!("/cache/{}", filename));
            let _ = std::fs::remove_dir_all(&tmp_dir);
        }
    }
}
