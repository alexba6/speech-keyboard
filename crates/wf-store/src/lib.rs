//! Persistance SQLite de l'historique des sessions et gestion des fichiers
//! audio associés. Schéma unique `sessions`, mode WAL. Toutes les opérations
//! sont async côté appelant (`tokio::task::spawn_blocking` interne) :
//! `rusqlite::Connection` n'est pas `Sync`, et ses appels sont bloquants.

mod error;
mod models;
mod stats;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension};
use wf_core::paths::{create_private_dir, restrict_file};

pub use error::{StoreError, StoreResult};
pub use models::{NewSession, NewStatsSession, SessionOutcome, SessionRecord};
pub use stats::{
    DayDetail, DayPoint, DurationBuckets, EngineBreakdown, ModelPerformance, ReliabilityBreakdown,
    StatsDetails, StatsOverview, StatsRange, StatsRecords,
};

/// Version de schéma la plus récente connue de ce binaire. `PRAGMA
/// user_version` (0 sur une base neuve, ou sur toute base créée par une version
/// antérieure à l'introduction des statistiques) porte la version réellement
/// présente sur le disque ; chaque palier n'est appliqué qu'une fois, dans
/// [`migrate`].
const SCHEMA_VERSION: i64 = 3;

/// Marqueur d'`app_version` pour les lignes reconstituées par
/// [`migrate_to_v2_stats_sessions`] : distinct de tout numéro de version
/// réel, pour qu'on sache toujours lesquelles ont été reconstituées plutôt
/// qu'écrites en temps réel.
const BACKFILL_APP_VERSION: &str = "0.0.0+backfill";

/// Génère un identifiant de session unique (UUID v4).
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    recordings_dir: PathBuf,
}

impl Store {
    /// Ouvre (ou crée) la base SQLite en mode WAL, crée le schéma s'il
    /// n'existe pas encore, et s'assure que le répertoire des enregistrements
    /// existe.
    pub fn open(database_path: &Path, recordings_dir: PathBuf) -> StoreResult<Self> {
        if let Some(parent) = database_path.parent() {
            create_private_dir(parent).map_err(|source| StoreError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        create_private_dir(&recordings_dir).map_err(|source| StoreError::Io {
            path: recordings_dir.clone(),
            source,
        })?;

        let conn = Connection::open(database_path)?;
        // Après le premier accès (le fichier existe alors) et avant toute
        // écriture : SQLite donne aux fichiers `-wal` et `-shm` les droits de
        // la base.
        conn.pragma_query_value(None, "user_version", |_| Ok(()))?;
        restrict_file(database_path).map_err(|source| StoreError::Io {
            path: database_path.to_path_buf(),
            source,
        })?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        migrate(&conn)?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            recordings_dir,
        })
    }

    /// Répertoire où sont stockés les fichiers audio des sessions ; les
    /// `audio_path` de [`SessionRecord`]/[`NewSession`] lui sont relatifs.
    pub fn recordings_dir(&self) -> &Path {
        &self.recordings_dir
    }

    pub async fn insert_session(&self, session: NewSession) -> StoreResult<()> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            conn.execute(
                "INSERT INTO sessions (id, created_at, text, duration_ms, engine, language, audio_path)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    session.id,
                    session.created_at,
                    session.text,
                    session.duration_ms,
                    session.engine,
                    session.language,
                    session.audio_path,
                ],
            )?;
            Ok(())
        })
        .await
    }

    /// Enregistre une ligne de statistiques. Contrairement à
    /// [`Store::insert_session`], appelée dans les **trois** issues d'une
    /// session (succès, session vide, erreur moteur) — c'est ce qui rend
    /// les métriques de fiabilité honnêtes plutôt que biaisées vers les
    /// seuls succès. Ne touche jamais `sessions` : les deux tables n'ont
    /// aucune clé étrangère entre elles, par construction (voir
    /// [`NewStatsSession`]).
    pub async fn insert_stats_session(&self, stats: NewStatsSession) -> StoreResult<()> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            let (local_date, local_hour, local_dow, tz_offset_min) = local_parts(stats.created_at);
            conn.execute(
                "INSERT INTO stats_sessions (
                    session_id, created_at, local_date, local_hour, local_dow, tz_offset_min,
                    word_count, char_count, counter_ver, session_ms, speech_ms, compute_ms,
                    segments, engine, model, language, app_version, outcome, error_kind,
                    cost_micros, price_micros_per_min
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
                rusqlite::params![
                    stats.session_id,
                    stats.created_at,
                    local_date,
                    local_hour,
                    local_dow,
                    tz_offset_min,
                    stats.word_count,
                    stats.char_count,
                    wf_core::counting::COUNTER_VERSION,
                    stats.session_ms,
                    stats.speech_ms,
                    stats.compute_ms,
                    stats.segments,
                    stats.engine,
                    stats.model,
                    stats.language,
                    stats.app_version,
                    stats.outcome.as_str(),
                    stats.error_kind,
                    stats.cost_micros,
                    stats.price_micros_per_min,
                ],
            )?;
            Ok(())
        })
        .await
    }

    /// Vue d'ensemble : les quatre chiffres de tête sur `range`, calculée à
    /// partir de `now` (horodatage Unix, secondes) — passé par l'appelant
    /// plutôt que lu ici pour rester testable sans dépendre de l'horloge du
    /// poste qui exécute les tests.
    pub async fn stats_overview(&self, range: StatsRange, now: i64) -> StoreResult<StatsOverview> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            let (from, to, compare) = range.bounds(now);

            let (words_total, sessions_total, speech_ms_total): (i64, i64, i64) = conn.query_row(
                "SELECT COALESCE(SUM(word_count), 0), COUNT(*), COALESCE(SUM(speech_ms), 0)
                 FROM stats_sessions
                 WHERE outcome = 'ok' AND created_at >= ?1 AND created_at < ?2",
                rusqlite::params![from, to],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;

            let words_previous_period = match compare {
                Some((compare_from, compare_to)) => Some(conn.query_row(
                    "SELECT COALESCE(SUM(word_count), 0) FROM stats_sessions
                     WHERE outcome = 'ok' AND created_at >= ?1 AND created_at < ?2",
                    rusqlite::params![compare_from, compare_to],
                    |row| row.get(0),
                )?),
                None => None,
            };

            let (current_streak_days, longest_streak_days) = streaks(&conn, now)?;

            Ok(StatsOverview {
                words_total,
                words_previous_period,
                sessions_total,
                speech_ms_total,
                current_streak_days,
                longest_streak_days,
            })
        })
        .await
    }

    /// Calendrier d'activité entre `from` et `to` inclus (`'AAAA-MM-JJ'`) :
    /// un point par jour actif, jamais un pour chaque jour de la période
    /// (voir [`DayPoint`]).
    pub async fn stats_calendar(&self, from: String, to: String) -> StoreResult<Vec<DayPoint>> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            let mut stmt = conn.prepare(
                "SELECT local_date, COUNT(*), SUM(word_count), SUM(speech_ms)
                 FROM stats_sessions
                 WHERE outcome = 'ok' AND local_date >= ?1 AND local_date <= ?2
                 GROUP BY local_date
                 ORDER BY local_date",
            )?;
            let rows = stmt.query_map(rusqlite::params![from, to], |row| {
                Ok(DayPoint {
                    date: row.get(0)?,
                    count: row.get(1)?,
                    words: row.get(2)?,
                    speech_ms: row.get(3)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
        .await
    }

    /// Détail d'un jour (`'AAAA-MM-JJ'`) pour le tiroir du calendrier.
    /// `None` si aucune dictée n'a abouti ce jour-là.
    pub async fn stats_day(&self, date: String) -> StoreResult<Option<DayDetail>> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            let (count, words, speech_ms, first_created_at, last_created_at): (
                i64,
                i64,
                i64,
                i64,
                i64,
            ) = conn.query_row(
                "SELECT COUNT(*), COALESCE(SUM(word_count), 0), COALESCE(SUM(speech_ms), 0),
                        COALESCE(MIN(created_at), 0), COALESCE(MAX(created_at), 0)
                 FROM stats_sessions WHERE outcome = 'ok' AND local_date = ?1",
                rusqlite::params![date],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )?;
            if count == 0 {
                return Ok(None);
            }

            // Le coût du jour, lui, ne se restreint pas aux dictées abouties
            // (voir [`DayDetail::cost_micros`]) : une session vide a pu
            // coûter un appel cloud, et le tiroir doit l'avouer.
            let cost_micros: i64 = conn.query_row(
                "SELECT COALESCE(SUM(cost_micros), 0) FROM stats_sessions WHERE local_date = ?1",
                rusqlite::params![date],
                |row| row.get(0),
            )?;

            // Combien de ces dictées ont encore une ligne dans `sessions` :
            // sans ça, le tiroir proposerait un lien vers l'historique qui
            // pourrait ne mener nulle part (purge, suppression manuelle).
            let still_in_history: i64 = conn.query_row(
                "SELECT COUNT(*) FROM stats_sessions ss
                 WHERE ss.outcome = 'ok' AND ss.local_date = ?1
                   AND EXISTS (SELECT 1 FROM sessions s WHERE s.id = ss.session_id)",
                rusqlite::params![date],
                |row| row.get(0),
            )?;

            Ok(Some(DayDetail {
                date,
                count,
                words,
                speech_ms,
                first_created_at,
                last_created_at,
                cost_micros,
                still_in_history,
            }))
        })
        .await
    }

    /// Le reste du catalogue de métriques (rythme, fiabilité, moteurs) sur
    /// `range` — un seul aller-retour, comme [`Store::stats_overview`].
    pub async fn stats_details(&self, range: StatsRange, now: i64) -> StoreResult<StatsDetails> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            let (from, to, _) = range.bounds(now);

            let mut hourly_words = [0i64; 24];
            {
                let mut stmt = conn.prepare(
                    "SELECT local_hour, SUM(word_count) FROM stats_sessions
                     WHERE outcome = 'ok' AND created_at >= ?1 AND created_at < ?2
                     GROUP BY local_hour",
                )?;
                let rows = stmt.query_map(rusqlite::params![from, to], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                })?;
                for row in rows {
                    let (hour, words) = row?;
                    if let Some(slot) = usize::try_from(hour).ok().and_then(|h| hourly_words.get_mut(h)) {
                        *slot = words;
                    }
                }
            }

            let mut weekday_words = [0i64; 7];
            {
                let mut stmt = conn.prepare(
                    "SELECT local_dow, SUM(word_count) FROM stats_sessions
                     WHERE outcome = 'ok' AND created_at >= ?1 AND created_at < ?2
                     GROUP BY local_dow",
                )?;
                let rows = stmt.query_map(rusqlite::params![from, to], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                })?;
                for row in rows {
                    let (dow, words) = row?;
                    if let Some(slot) = usize::try_from(dow).ok().and_then(|d| weekday_words.get_mut(d)) {
                        *slot = words;
                    }
                }
            }

            let (under_10s, s10_30, s30_2m, over_2m): (i64, i64, i64, i64) = conn.query_row(
                "SELECT
                    COALESCE(SUM(CASE WHEN session_ms < 10000 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN session_ms >= 10000 AND session_ms < 30000 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN session_ms >= 30000 AND session_ms < 120000 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN session_ms >= 120000 THEN 1 ELSE 0 END), 0)
                 FROM stats_sessions
                 WHERE outcome = 'ok' AND created_at >= ?1 AND created_at < ?2",
                rusqlite::params![from, to],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;

            let (ok, empty, error): (i64, i64, i64) = conn.query_row(
                "SELECT
                    COALESCE(SUM(CASE WHEN outcome = 'ok' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN outcome = 'empty' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN outcome = 'error' THEN 1 ELSE 0 END), 0)
                 FROM stats_sessions WHERE created_at >= ?1 AND created_at < ?2",
                rusqlite::params![from, to],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;

            // Le préfixe `whisper-local:` est le seul émis par le backend
            // local (voir `wf_stt::local::engine_name`) : tout le reste est
            // forcément cloud, sans avoir besoin d'énumérer les backends
            // cloud possibles.
            let (local_words, local_sessions, cloud_words, cloud_sessions): (i64, i64, i64, i64) =
                conn.query_row(
                    "SELECT
                        COALESCE(SUM(CASE WHEN engine LIKE 'whisper-local:%' THEN word_count ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN engine LIKE 'whisper-local:%' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN engine NOT LIKE 'whisper-local:%' THEN word_count ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN engine NOT LIKE 'whisper-local:%' THEN 1 ELSE 0 END), 0)
                     FROM stats_sessions
                     WHERE outcome = 'ok' AND created_at >= ?1 AND created_at < ?2",
                    rusqlite::params![from, to],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?;

            // Le coût, lui, se compte sur toutes les issues et pas seulement
            // sur `outcome = 'ok'` : un appel cloud abouti suivi d'une
            // session jugée vide (moins de deux mots) a bel et bien été
            // facturé. Les dictées cloud sans tarif enregistré sont comptées
            // à part — leur coût est inconnu, pas nul.
            let (cloud_cost_micros, cloud_unpriced_sessions): (i64, i64) = conn.query_row(
                "SELECT
                    COALESCE(SUM(cost_micros), 0),
                    COALESCE(SUM(CASE WHEN price_micros_per_min IS NULL THEN 1 ELSE 0 END), 0)
                 FROM stats_sessions
                 WHERE engine NOT LIKE 'whisper-local:%'
                   AND created_at >= ?1 AND created_at < ?2",
                rusqlite::params![from, to],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;

            let model_performance = {
                let mut stmt = conn.prepare(
                    "SELECT model, SUM(speech_ms), SUM(compute_ms) FROM stats_sessions
                     WHERE outcome = 'ok' AND model IS NOT NULL AND compute_ms > 0
                       AND created_at >= ?1 AND created_at < ?2
                     GROUP BY model
                     ORDER BY SUM(speech_ms) DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![from, to], |row| {
                    Ok(ModelPerformance {
                        model: row.get(0)?,
                        speech_ms: row.get(1)?,
                        compute_ms: row.get(2)?,
                    })
                })?;
                rows.collect::<Result<Vec<_>, _>>()?
            };

            Ok(StatsDetails {
                hourly_words,
                weekday_words,
                duration_buckets: DurationBuckets {
                    under_10s,
                    s10_30,
                    s30_2m,
                    over_2m,
                },
                reliability: ReliabilityBreakdown { ok, empty, error },
                engine_breakdown: EngineBreakdown {
                    local_words,
                    local_sessions,
                    cloud_words,
                    cloud_sessions,
                    cloud_cost_micros,
                    cloud_unpriced_sessions,
                },
                model_performance,
            })
        })
        .await
    }

    /// Records absolus, jamais bornés à une période — voir [`StatsRecords`].
    pub async fn stats_records(&self) -> StoreResult<StatsRecords> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            let (total_words, longest_dictation_words, longest_dictation_ms): (i64, i64, i64) =
                conn.query_row(
                    "SELECT COALESCE(SUM(word_count), 0), COALESCE(MAX(word_count), 0),
                            COALESCE(MAX(session_ms), 0)
                     FROM stats_sessions WHERE outcome = 'ok'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?;
            // Même règle qu'ailleurs pour l'argent : toutes les issues, pas
            // seulement les succès (voir [`EngineBreakdown::cloud_cost_micros`]).
            let (total_cost_micros, unpriced_cloud_sessions): (i64, i64) = conn.query_row(
                "SELECT
                    COALESCE(SUM(cost_micros), 0),
                    COALESCE(SUM(CASE WHEN price_micros_per_min IS NULL THEN 1 ELSE 0 END), 0)
                 FROM stats_sessions WHERE engine NOT LIKE 'whisper-local:%'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            Ok(StatsRecords {
                total_words,
                longest_dictation_words,
                longest_dictation_ms,
                total_cost_micros,
                unpriced_cloud_sessions,
            })
        })
        .await
    }

    /// Réinitialise les statistiques : vide `stats_sessions`, sans toucher à
    /// `sessions`. Geste explicite et distinct d'« Effacer l'historique » —
    /// jamais déclenché par `delete_session`, `purge_older_than` ou
    /// `clear_all`.
    pub async fn reset_stats(&self) -> StoreResult<()> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            conn.execute("DELETE FROM stats_sessions", [])?;
            Ok(())
        })
        .await
    }

    /// Export CSV de toutes les lignes de statistiques, dans l'ordre
    /// chronologique — pour l'utilisateur qui veut ses propres chiffres hors
    /// de l'application.
    pub async fn export_stats_csv(&self) -> StoreResult<String> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            let mut stmt = conn.prepare(
                "SELECT session_id, created_at, local_date, local_hour, local_dow, tz_offset_min,
                        word_count, char_count, counter_ver, session_ms, speech_ms, compute_ms,
                        segments, engine, model, language, app_version, outcome, error_kind,
                        cost_micros, price_micros_per_min
                 FROM stats_sessions ORDER BY created_at",
            )?;
            let mut csv = String::from(
                "session_id,created_at,local_date,local_hour,local_dow,tz_offset_min,\
                 word_count,char_count,counter_ver,session_ms,speech_ms,compute_ms,\
                 segments,engine,model,language,app_version,outcome,error_kind,cost_micros,\
                 price_micros_per_min\n",
            );
            let rows = stmt.query_map([], |row| {
                let fields: [String; 21] = [
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?.to_string(),
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?.to_string(),
                    row.get::<_, i64>(4)?.to_string(),
                    row.get::<_, i64>(5)?.to_string(),
                    row.get::<_, i64>(6)?.to_string(),
                    row.get::<_, i64>(7)?.to_string(),
                    row.get::<_, i64>(8)?.to_string(),
                    row.get::<_, i64>(9)?.to_string(),
                    row.get::<_, i64>(10)?.to_string(),
                    row.get::<_, i64>(11)?.to_string(),
                    row.get::<_, i64>(12)?.to_string(),
                    row.get::<_, String>(13)?,
                    row.get::<_, Option<String>>(14)?.unwrap_or_default(),
                    row.get::<_, String>(15)?,
                    row.get::<_, String>(16)?,
                    row.get::<_, String>(17)?,
                    row.get::<_, Option<String>>(18)?.unwrap_or_default(),
                    row.get::<_, i64>(19)?.to_string(),
                    // Colonne vide, et non `0`, quand le tarif est inconnu :
                    // c'est toute la différence entre « rien à payer » et
                    // « on ne sait pas ».
                    row.get::<_, Option<i64>>(20)?
                        .map(|price| price.to_string())
                        .unwrap_or_default(),
                ];
                Ok(fields.map(|field| csv_field(&field)).join(","))
            })?;
            for line in rows {
                csv.push_str(&line?);
                csv.push('\n');
            }
            Ok(csv)
        })
        .await
    }

    /// Liste paginée, antéchronologique (date décroissante).
    pub async fn list_sessions(&self, limit: u32, offset: u32) -> StoreResult<Vec<SessionRecord>> {
        let conn = Arc::clone(&self.conn);
        run_blocking(move || {
            let conn = lock(&conn);
            let mut stmt = conn.prepare(
                "SELECT id, created_at, text, duration_ms, engine, language, audio_path
                 FROM sessions ORDER BY created_at DESC LIMIT ?1 OFFSET ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![limit, offset], row_to_record)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(StoreError::from)
        })
        .await
    }

    /// Contenu du fichier audio d'une session, `None` si la session est
    /// inconnue ou sans audio. Le chemin vient toujours de la base, jamais de
    /// l'appelant, et doit être un simple nom de fichier du répertoire des
    /// enregistrements.
    pub async fn read_session_audio(&self, id: &str) -> StoreResult<Option<Vec<u8>>> {
        let conn = Arc::clone(&self.conn);
        let recordings_dir = self.recordings_dir.clone();
        let id = id.to_string();
        run_blocking(move || {
            let audio_path: Option<String> = lock(&conn)
                .query_row(
                    "SELECT audio_path FROM sessions WHERE id = ?1",
                    rusqlite::params![id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            let Some(name) = audio_path else {
                return Ok(None);
            };
            if Path::new(&name).file_name() != Some(name.as_ref()) {
                return Err(StoreError::InvalidAudioPath(name));
            }
            let path = recordings_dir.join(name);
            std::fs::read(&path)
                .map(Some)
                .map_err(|source| StoreError::Io { path, source })
        })
        .await
    }

    /// Supprime une session : ligne en base et fichier audio associé s'il
    /// existe. Sans effet si `id` est inconnu.
    pub async fn delete_session(&self, id: &str) -> StoreResult<()> {
        let conn = Arc::clone(&self.conn);
        let recordings_dir = self.recordings_dir.clone();
        let id = id.to_string();
        run_blocking(move || {
            let conn = lock(&conn);
            let audio_path: Option<String> = conn
                .query_row(
                    "SELECT audio_path FROM sessions WHERE id = ?1",
                    rusqlite::params![id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            conn.execute("DELETE FROM sessions WHERE id = ?1", rusqlite::params![id])?;
            if let Some(rel_path) = audio_path {
                remove_if_exists(&recordings_dir.join(rel_path))?;
            }
            Ok(())
        })
        .await
    }

    /// Supprime les sessions antérieures à `cutoff` (horodatage Unix en
    /// secondes) et leurs fichiers audio. Rend le nombre de sessions
    /// supprimées, pour que l'appelant puisse ne journaliser qu'un ménage
    /// effectif.
    ///
    /// C'est l'application de `storage.retention_days` : les fichiers audio
    /// sont supprimés dans la même opération que les lignes, sans quoi le
    /// disque continuerait de grossir alors que l'historique, lui, s'allège.
    pub async fn purge_older_than(&self, cutoff: i64) -> StoreResult<usize> {
        let conn = Arc::clone(&self.conn);
        let recordings_dir = self.recordings_dir.clone();
        run_blocking(move || {
            let conn = lock(&conn);
            let audio_paths: Vec<String> = {
                let mut stmt =
                    conn.prepare("SELECT audio_path FROM sessions WHERE created_at < ?1")?;
                let rows = stmt.query_map(rusqlite::params![cutoff], |row| {
                    row.get::<_, Option<String>>(0)
                })?;
                rows.filter_map(Result::transpose)
                    .collect::<Result<_, _>>()?
            };
            let deleted = conn.execute(
                "DELETE FROM sessions WHERE created_at < ?1",
                rusqlite::params![cutoff],
            )?;
            for rel_path in audio_paths {
                remove_if_exists(&recordings_dir.join(rel_path))?;
            }
            Ok(deleted)
        })
        .await
    }

    /// Effacement total : toutes les lignes **et** tout le contenu du
    /// répertoire des enregistrements (pas seulement les fichiers référencés
    /// en base, pour ne jamais laisser de fichier orphelin même après un
    /// crash entre l'écriture d'un WAV et l'insertion de sa ligne).
    pub async fn clear_all(&self) -> StoreResult<()> {
        let conn = Arc::clone(&self.conn);
        let recordings_dir = self.recordings_dir.clone();
        run_blocking(move || {
            let conn = lock(&conn);
            conn.execute("DELETE FROM sessions", [])?;
            for entry in std::fs::read_dir(&recordings_dir).map_err(|source| StoreError::Io {
                path: recordings_dir.clone(),
                source,
            })? {
                let entry = entry.map_err(|source| StoreError::Io {
                    path: recordings_dir.clone(),
                    source,
                })?;
                let path = entry.path();
                if entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
                    std::fs::remove_file(&path)
                        .map_err(|source| StoreError::Io { path, source })?;
                }
            }
            Ok(())
        })
        .await
    }
}

/// Applique, dans l'ordre, les paliers de schéma manquants entre la
/// version présente sur le disque et [`SCHEMA_VERSION`]. Chaque palier est
/// idempotent (`CREATE TABLE IF NOT EXISTS`) : une base déjà à jour ne
/// coûte qu'une lecture de `PRAGMA user_version`.
fn migrate(conn: &Connection) -> StoreResult<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;

    if version < 1 {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                id           TEXT PRIMARY KEY,
                created_at   INTEGER NOT NULL,
                text         TEXT NOT NULL,
                duration_ms  INTEGER NOT NULL,
                engine       TEXT NOT NULL,
                language     TEXT NOT NULL,
                audio_path   TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_sessions_created_at
                ON sessions (created_at DESC);",
        )?;
        conn.pragma_update(None, "user_version", 1)?;
    }

    if version < 2 {
        migrate_to_v2_stats_sessions(conn)?;
        conn.pragma_update(None, "user_version", 2)?;
    }

    if version < 3 {
        // Le tarif qui a produit `cost_micros`, gardé ligne par ligne (voir
        // [`NewStatsSession::price_micros_per_min`]). `NULL` sur toutes les
        // lignes existantes : leur coût n'est pas nul, il est inconnu — et
        // rien ne le devinera après coup, le tarif d'alors n'ayant jamais
        // été enregistré nulle part.
        conn.execute_batch("ALTER TABLE stats_sessions ADD COLUMN price_micros_per_min INTEGER;")?;
        conn.pragma_update(None, "user_version", 3)?;
    }

    debug_assert_eq!(
        conn.query_row::<i64, _, _>("PRAGMA user_version", [], |row| row.get(0))?,
        SCHEMA_VERSION,
        "toutes les migrations ci-dessus doivent amener la base à SCHEMA_VERSION"
    );

    Ok(())
}

/// Ajoute `stats_sessions`, la mémoire longue de l'usage (voir
/// [`NewStatsSession`] pour le détail des colonnes et pourquoi elle ne
/// porte aucun contenu), et reconstitue une ligne par session déjà en
/// historique — sans quoi une base ouverte pour la première fois après
/// cette mise à jour perdrait tout son passé sur le calendrier d'activité.
/// `counter_ver = 0` marque les lignes reconstituées : elles n'ont pas
/// connu `speech_ms` (approximé ici par `duration_ms`, silences compris)
/// ni le détail d'un éventuel échec.
fn migrate_to_v2_stats_sessions(conn: &Connection) -> StoreResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS stats_sessions (
            session_id     TEXT PRIMARY KEY,
            created_at     INTEGER NOT NULL,
            local_date     TEXT    NOT NULL,
            local_hour     INTEGER NOT NULL,
            local_dow      INTEGER NOT NULL,
            tz_offset_min  INTEGER NOT NULL,
            word_count     INTEGER NOT NULL,
            char_count     INTEGER NOT NULL,
            counter_ver    INTEGER NOT NULL,
            session_ms     INTEGER NOT NULL,
            speech_ms      INTEGER NOT NULL,
            compute_ms     INTEGER NOT NULL,
            segments       INTEGER NOT NULL,
            engine         TEXT    NOT NULL,
            model          TEXT,
            language       TEXT    NOT NULL,
            app_version    TEXT    NOT NULL,
            outcome        TEXT    NOT NULL,
            error_kind     TEXT,
            cost_micros    INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS idx_stats_local_date
             ON stats_sessions (local_date);
         CREATE INDEX IF NOT EXISTS idx_stats_created_at
             ON stats_sessions (created_at);",
    )?;

    let backfill: Vec<(String, i64, String, i64, String, String)> = {
        let mut stmt = conn
            .prepare("SELECT id, created_at, text, duration_ms, engine, language FROM sessions")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })?;
        rows.collect::<Result<_, _>>()?
    };

    for (id, created_at, text, duration_ms, engine, language) in backfill {
        let (word_count, char_count) = wf_core::counting::count_words(&text);
        let (local_date, local_hour, local_dow, tz_offset_min) = local_parts(created_at);
        let outcome = if text.is_empty() {
            models::SessionOutcome::Empty
        } else {
            models::SessionOutcome::Ok
        };
        conn.execute(
            "INSERT OR IGNORE INTO stats_sessions (
                session_id, created_at, local_date, local_hour, local_dow, tz_offset_min,
                word_count, char_count, counter_ver, session_ms, speech_ms, compute_ms,
                segments, engine, model, language, app_version, outcome, error_kind,
                cost_micros
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,0,?9,?9,0,1,?10,NULL,?11,?12,?13,NULL,0)",
            rusqlite::params![
                id,
                created_at,
                local_date,
                local_hour,
                local_dow,
                tz_offset_min,
                word_count,
                char_count,
                duration_ms,
                engine,
                language,
                BACKFILL_APP_VERSION,
                outcome.as_str(),
            ],
        )?;
    }
    Ok(())
}

/// Décompose un horodatage Unix en ses coordonnées dans le calendrier local
/// **au moment de l'appel**, puis figées telles quelles en base : le fuseau et
/// l'heure d'été changent au fil du temps, la valeur qui était vraie ce jour-là
/// doit le rester (c'est la raison d'être de ces quatre colonnes plutôt qu'un
/// recalcul à la lecture).
fn local_parts(unix_secs: i64) -> (String, i32, i32, i32) {
    use chrono::{Datelike, TimeZone, Timelike};

    let local = chrono::Local
        .timestamp_opt(unix_secs, 0)
        .single()
        .unwrap_or_else(|| {
            chrono::Local
                .timestamp_opt(0, 0)
                .single()
                .expect("l'époque Unix se convertit toujours en heure locale")
        });
    let local_date = local.format("%Y-%m-%d").to_string();
    let local_hour = local.hour() as i32;
    // 0 = lundi, cohérent avec le reste du projet (semaine ISO).
    let local_dow = local.weekday().num_days_from_monday() as i32;
    let tz_offset_min = local.offset().local_minus_utc() / 60;
    (local_date, local_hour, local_dow, tz_offset_min)
}

/// Série en cours et record, à partir des jours distincts où au moins une
/// dictée a abouti. Calculé en un passage sur les dates plutôt qu'en SQL
/// récursif : le nombre de jours distincts reste petit (quelques milliers
/// même après des années d'usage quotidien), et la logique de calendrier
/// (mois de longueurs différentes, années bissextiles) est plus sûre laissée
/// à `chrono` qu'à de l'arithmétique de dates en SQL.
fn streaks(conn: &Connection, now: i64) -> rusqlite::Result<(i64, i64)> {
    use chrono::NaiveDate;

    let dates: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT local_date FROM stats_sessions
             WHERE outcome = 'ok' ORDER BY local_date",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let parsed: Vec<NaiveDate> = dates
        .iter()
        .filter_map(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .collect();

    let mut longest = 0i64;
    let mut running = 0i64;
    let mut previous: Option<NaiveDate> = None;
    for date in &parsed {
        running = match previous {
            Some(prev) if *date - prev == chrono::Duration::days(1) => running + 1,
            _ => 1,
        };
        longest = longest.max(running);
        previous = Some(*date);
    }

    // La série en cours n'est comptée que si aujourd'hui même est actif : sans
    // dictée aujourd'hui, la série d'hier est terminée, pas « encore en cours »
    // (un jour sans rompt la série, pas seulement l'affichage).
    let (today_date, ..) = local_parts(now);
    let current = match (
        parsed.last(),
        NaiveDate::parse_from_str(&today_date, "%Y-%m-%d").ok(),
    ) {
        (Some(last), Some(today)) if *last == today => running,
        _ => 0,
    };

    Ok((current, longest))
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRecord> {
    Ok(SessionRecord {
        id: row.get(0)?,
        created_at: row.get(1)?,
        text: row.get(2)?,
        duration_ms: row.get(3)?,
        engine: row.get(4)?,
        language: row.get(5)?,
        audio_path: row.get(6)?,
    })
}

fn lock(conn: &Arc<Mutex<Connection>>) -> std::sync::MutexGuard<'_, Connection> {
    conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Échappe un champ CSV : certains viennent de la configuration (modèle,
/// langue) et peuvent contenir n'importe quoi.
fn csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn remove_if_exists(path: &Path) -> StoreResult<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(StoreError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

async fn run_blocking<F, T>(f: F) -> StoreResult<T>
where
    F: FnOnce() -> StoreResult<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|err| StoreError::TaskJoin(err.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Répertoire temporaire unique par test, supprimé même si le test panique.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("wf-store-test-{}", new_id()));
            std::fs::create_dir_all(&path).expect("création du répertoire temporaire");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn open_test_store() -> (Store, TestDir) {
        let dir = TestDir::new();
        let store = Store::open(&dir.path().join("history.sqlite3"), dir.path().join("recordings"))
            .expect("ouverture de la base");
        (store, dir)
    }

    fn sample_session(id: &str, created_at: i64, audio_path: Option<String>) -> NewSession {
        NewSession {
            id: id.to_string(),
            created_at,
            text: format!("texte {id}"),
            duration_ms: 1234,
            engine: "whisper-local".to_string(),
            language: "fr".to_string(),
            audio_path,
        }
    }

    #[tokio::test]
    async fn database_and_recordings_are_closed_to_other_users() {
        use std::os::unix::fs::PermissionsExt;
        let (store, dir) = open_test_store();
        store
            .insert_session(sample_session("a", 100, None))
            .await
            .unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(dir.path()), 0o700);
        assert_eq!(mode(store.recordings_dir()), 0o700);
        for file in ["history.sqlite3", "history.sqlite3-wal", "history.sqlite3-shm"] {
            assert_eq!(mode(&dir.path().join(file)), 0o600, "{file}");
        }
    }

    #[tokio::test]
    async fn session_audio_is_read_by_id_and_never_outside_recordings() {
        let (store, dir) = open_test_store();
        std::fs::write(store.recordings_dir().join("a.wav"), b"RIFF").unwrap();
        std::fs::write(dir.path().join("secret"), b"secret").unwrap();
        let outside = dir.path().join("secret").display().to_string();
        for (id, path) in [("a", "a.wav"), ("up", "../secret"), ("abs", outside.as_str())] {
            store
                .insert_session(sample_session(id, 100, Some(path.to_string())))
                .await
                .unwrap();
        }
        let audio = store.read_session_audio("a").await.unwrap();
        assert_eq!(audio.as_deref(), Some(&b"RIFF"[..]));
        assert!(store.read_session_audio("inconnu").await.unwrap().is_none());
        for id in ["up", "abs"] {
            assert!(matches!(
                store.read_session_audio(id).await,
                Err(StoreError::InvalidAudioPath(_))
            ));
        }
    }

    #[test]
    fn csv_fields_are_quoted_when_they_contain_a_separator() {
        assert_eq!(csv_field("large-v3"), "large-v3");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
    }

    #[tokio::test]
    async fn insert_then_list_round_trips_in_descending_order() {
        let (store, _dir) = open_test_store();
        store
            .insert_session(sample_session("a", 100, None))
            .await
            .expect("insertion");
        store
            .insert_session(sample_session("b", 200, None))
            .await
            .expect("insertion");

        let sessions = store.list_sessions(10, 0).await.expect("liste");
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].id, "b");
        assert_eq!(sessions[1].id, "a");
    }

    #[tokio::test]
    async fn list_sessions_is_paginated() {
        let (store, _dir) = open_test_store();
        for i in 0..5 {
            store
                .insert_session(sample_session(&i.to_string(), i, None))
                .await
                .expect("insertion");
        }

        let page = store.list_sessions(2, 1).await.expect("liste paginée");
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].id, "3");
        assert_eq!(page[1].id, "2");
    }

    #[tokio::test]
    async fn delete_session_removes_row_and_audio_file() {
        let (store, _dir) = open_test_store();
        let audio_path = "a.wav".to_string();
        std::fs::write(store.recordings_dir().join(&audio_path), b"fake wav")
            .expect("écriture du faux WAV");
        store
            .insert_session(sample_session("a", 100, Some(audio_path.clone())))
            .await
            .expect("insertion");

        store.delete_session("a").await.expect("suppression");

        assert!(store.list_sessions(10, 0).await.expect("liste").is_empty());
        assert!(!store.recordings_dir().join(&audio_path).exists());
    }

    #[tokio::test]
    async fn delete_session_with_unknown_id_is_a_no_op() {
        let (store, _dir) = open_test_store();
        store
            .delete_session("does-not-exist")
            .await
            .expect("suppression d'un id inconnu ne doit pas échouer");
    }

    #[tokio::test]
    async fn clear_all_leaves_no_row_and_no_orphan_file() {
        let (store, _dir) = open_test_store();
        let audio_path = "a.wav".to_string();
        std::fs::write(store.recordings_dir().join(&audio_path), b"fake wav")
            .expect("écriture du faux WAV");
        store
            .insert_session(sample_session("a", 100, Some(audio_path)))
            .await
            .expect("insertion");
        // Fichier orphelin : jamais référencé en base (simule un crash entre
        // écriture du WAV et insertion de la ligne).
        std::fs::write(store.recordings_dir().join("orphan.wav"), b"orphan")
            .expect("écriture du fichier orphelin");

        store.clear_all().await.expect("effacement total");

        assert!(store.list_sessions(10, 0).await.expect("liste").is_empty());
        let remaining: Vec<_> = std::fs::read_dir(store.recordings_dir())
            .expect("lecture du répertoire")
            .collect();
        assert!(remaining.is_empty());
    }

    fn sample_stats(session_id: &str, created_at: i64, outcome: SessionOutcome) -> NewStatsSession {
        NewStatsSession {
            session_id: session_id.to_string(),
            created_at,
            word_count: 3,
            char_count: 20,
            session_ms: 4_000,
            speech_ms: 2_500,
            compute_ms: 900,
            segments: 2,
            engine: "whisper-local:large-v3-turbo-q5_0".to_string(),
            model: Some("large-v3-turbo-q5_0".to_string()),
            language: "fr".to_string(),
            app_version: "0.1.0".to_string(),
            outcome,
            error_kind: None,
            cost_micros: 0,
            price_micros_per_min: None,
        }
    }

    /// Pendant cloud de [`sample_stats`] : même dictée, moteur distant, coût
    /// figé et tarif appliqué.
    fn sample_cloud_stats(
        session_id: &str,
        created_at: i64,
        outcome: SessionOutcome,
        cost_micros: i64,
    ) -> NewStatsSession {
        NewStatsSession {
            engine: "cloud:whisper-large-v3-turbo".to_string(),
            model: Some("whisper-large-v3-turbo".to_string()),
            cost_micros,
            price_micros_per_min: Some(6_000),
            ..sample_stats(session_id, created_at, outcome)
        }
    }

    fn stats_row_count(database_path: &Path) -> i64 {
        let conn = Connection::open(database_path).expect("réouverture directe");
        conn.query_row("SELECT COUNT(*) FROM stats_sessions", [], |row| row.get(0))
            .expect("comptage des lignes de statistiques")
    }

    #[tokio::test]
    async fn insert_stats_session_round_trips() {
        let (store, dir) = open_test_store();
        store
            .insert_stats_session(sample_stats("a", 100, SessionOutcome::Ok))
            .await
            .expect("insertion stats");

        let conn =
            Connection::open(dir.path().join("history.sqlite3")).expect("réouverture directe");
        let (word_count, outcome, counter_ver): (i64, String, i64) = conn
            .query_row(
                "SELECT word_count, outcome, counter_ver FROM stats_sessions WHERE session_id = 'a'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("lecture de la ligne insérée");
        assert_eq!(word_count, 3);
        assert_eq!(outcome, "ok");
        assert_eq!(counter_ver, wf_core::counting::COUNTER_VERSION);
    }

    /// L'invariant central de la table : elle ne suit aucune des trois
    /// suppressions de l'historique (lignes ou fichiers). Sans lui, une
    /// rétention courte viderait le calendrier d'activité en même temps
    /// que le texte.
    #[tokio::test]
    async fn delete_session_leaves_the_stats_row_intact() {
        let (store, dir) = open_test_store();
        store
            .insert_session(sample_session("a", 100, None))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats("a", 100, SessionOutcome::Ok))
            .await
            .expect("insertion stats");

        store.delete_session("a").await.expect("suppression");

        assert!(store.list_sessions(10, 0).await.expect("liste").is_empty());
        assert_eq!(stats_row_count(&dir.path().join("history.sqlite3")), 1);
    }

    #[tokio::test]
    async fn purge_older_than_leaves_stats_sessions_intact() {
        let (store, dir) = open_test_store();
        store
            .insert_session(sample_session("a", 100, None))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats("a", 100, SessionOutcome::Ok))
            .await
            .expect("insertion stats");

        store.purge_older_than(1_000_000).await.expect("purge");

        assert!(store.list_sessions(10, 0).await.expect("liste").is_empty());
        assert_eq!(stats_row_count(&dir.path().join("history.sqlite3")), 1);
    }

    #[tokio::test]
    async fn clear_all_leaves_stats_sessions_intact() {
        let (store, dir) = open_test_store();
        store
            .insert_session(sample_session("a", 100, None))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats("a", 100, SessionOutcome::Ok))
            .await
            .expect("insertion stats");

        store.clear_all().await.expect("effacement total");

        assert!(store.list_sessions(10, 0).await.expect("liste").is_empty());
        assert_eq!(stats_row_count(&dir.path().join("history.sqlite3")), 1);
    }

    #[tokio::test]
    async fn opening_a_fresh_database_reaches_the_latest_schema_version() {
        let (_store, dir) = open_test_store();
        let conn =
            Connection::open(dir.path().join("history.sqlite3")).expect("réouverture directe");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("lecture de la version");
        assert_eq!(version, SCHEMA_VERSION);
    }

    /// Simule une base créée par une version antérieure à l'introduction des
    /// statistiques (table `sessions` seule, `user_version` resté à 0) :
    /// l'ouverture doit migrer et reconstituer une ligne de statistiques par
    /// session déjà présente, sans en perdre le passé.
    #[tokio::test]
    async fn opening_a_legacy_v1_database_backfills_stats_sessions() {
        let dir = TestDir::new();
        let database_path = dir.path().join("history.sqlite3");
        let recordings_dir = dir.path().join("recordings");
        std::fs::create_dir_all(&recordings_dir).expect("répertoire d'enregistrements");

        {
            let conn = Connection::open(&database_path).expect("création de la base legacy");
            conn.execute_batch(
                "CREATE TABLE sessions (
                    id           TEXT PRIMARY KEY,
                    created_at   INTEGER NOT NULL,
                    text         TEXT NOT NULL,
                    duration_ms  INTEGER NOT NULL,
                    engine       TEXT NOT NULL,
                    language     TEXT NOT NULL,
                    audio_path   TEXT
                );",
            )
            .expect("schéma legacy");
            conn.execute(
                "INSERT INTO sessions (id, created_at, text, duration_ms, engine, language, audio_path)
                 VALUES ('legacy', 100, 'bonjour le monde', 4000, 'whisper-local:tiny', 'fr', NULL)",
                [],
            )
            .expect("insertion legacy");
        }

        let store = Store::open(&database_path, recordings_dir).expect("migration à l'ouverture");

        // L'historique legacy reste lisible...
        let sessions = store.list_sessions(10, 0).await.expect("liste");
        assert_eq!(sessions.len(), 1);

        // ...et une ligne de statistiques a été reconstituée pour lui.
        let conn = Connection::open(&database_path).expect("réouverture directe");
        let (word_count, counter_ver, outcome): (i64, i64, String) = conn
            .query_row(
                "SELECT word_count, counter_ver, outcome FROM stats_sessions WHERE session_id = 'legacy'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("lecture de la ligne reconstituée");
        assert_eq!(word_count, 3);
        assert_eq!(
            counter_ver, 0,
            "les lignes reconstituées portent counter_ver = 0, jamais la version courante"
        );
        assert_eq!(outcome, "ok");
    }

    /// Une base restée en v2 (statistiques présentes, mais aucun tarif
    /// enregistré) doit gagner la colonne de tarif sans perdre ses lignes —
    /// et celles-ci doivent rester à `NULL` : leur coût est inconnu, il ne
    /// s'invente pas au tarif du jour de la mise à jour.
    #[tokio::test]
    async fn migrating_a_v2_database_leaves_past_rates_unknown() {
        let dir = TestDir::new();
        let database_path = dir.path().join("history.sqlite3");
        let recordings_dir = dir.path().join("recordings");

        {
            let store = Store::open(&database_path, recordings_dir.clone()).expect("ouverture");
            store
                .insert_stats_session(sample_cloud_stats("v2", 100, SessionOutcome::Ok, 0))
                .await
                .expect("insertion");
        }
        {
            // Retour forcé à la v2 : colonne retirée, version rembobinée.
            let conn = Connection::open(&database_path).expect("réouverture directe");
            conn.execute_batch("ALTER TABLE stats_sessions DROP COLUMN price_micros_per_min;")
                .expect("retrait de la colonne");
            conn.pragma_update(None, "user_version", 2)
                .expect("rembobinage de la version");
        }

        let store = Store::open(&database_path, recordings_dir).expect("migration à l'ouverture");
        let records = store.stats_records().await.expect("records");
        assert_eq!(
            records.unpriced_cloud_sessions, 1,
            "la ligne migrée n'a pas de tarif connu"
        );
        assert_eq!(records.total_cost_micros, 0);

        let conn = Connection::open(&database_path).expect("réouverture directe");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("lecture de la version");
        assert_eq!(version, SCHEMA_VERSION);
    }

    /// Point de départ fixe (14 novembre 2023, loin de tout changement
    /// d'heure) pour les tests d'agrégats : les jours de test sont dérivés
    /// de multiples exacts de 86 400 s à partir d'ici, jamais de dates
    /// écrites en dur — la conversion en calendrier local reste celle du
    /// code testé ([`local_parts`]), quel que soit le fuseau de la machine
    /// qui exécute les tests.
    const AGGREGATE_TEST_NOW: i64 = 1_700_000_000;
    const DAY: i64 = 86_400;

    #[tokio::test]
    async fn stats_overview_sums_only_the_range_and_only_ok_outcomes() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        // Dans les 7 derniers jours : compte.
        store
            .insert_stats_session(sample_stats("in-range", now - DAY, SessionOutcome::Ok))
            .await
            .expect("insertion");
        // Dans la fenêtre, mais sans texte : ne doit ajouter ni mot ni session.
        store
            .insert_stats_session(sample_stats(
                "in-range-empty",
                now - DAY,
                SessionOutcome::Empty,
            ))
            .await
            .expect("insertion");
        // Avant la fenêtre de 7 jours : exclu.
        store
            .insert_stats_session(sample_stats(
                "out-of-range",
                now - 10 * DAY,
                SessionOutcome::Ok,
            ))
            .await
            .expect("insertion");

        let overview = store
            .stats_overview(StatsRange::Last7Days, now)
            .await
            .expect("vue d'ensemble");
        assert_eq!(overview.words_total, 3, "seule la session aboutie compte");
        assert_eq!(overview.sessions_total, 1);
        assert_eq!(overview.speech_ms_total, 2_500);
    }

    #[tokio::test]
    async fn stats_overview_reports_the_previous_period_for_comparison() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_stats("this-week", now - DAY, SessionOutcome::Ok))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats(
                "last-week",
                now - 10 * DAY,
                SessionOutcome::Ok,
            ))
            .await
            .expect("insertion");

        let overview = store
            .stats_overview(StatsRange::Last7Days, now)
            .await
            .expect("vue d'ensemble");
        assert_eq!(overview.words_total, 3);
        assert_eq!(overview.words_previous_period, Some(3));
    }

    #[tokio::test]
    async fn stats_overview_all_range_has_no_comparison_period() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_stats("a", now - DAY, SessionOutcome::Ok))
            .await
            .expect("insertion");

        let overview = store
            .stats_overview(StatsRange::All, now)
            .await
            .expect("vue d'ensemble");
        assert_eq!(overview.words_previous_period, None);
    }

    #[tokio::test]
    async fn current_streak_counts_consecutive_active_days_ending_today() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        for offset in [0, 1, 2] {
            store
                .insert_stats_session(sample_stats(
                    &format!("d{offset}"),
                    now - offset * DAY,
                    SessionOutcome::Ok,
                ))
                .await
                .expect("insertion");
        }
        // Un jour isolé, loin en arrière : ne doit pas prolonger la série.
        store
            .insert_stats_session(sample_stats("isolated", now - 30 * DAY, SessionOutcome::Ok))
            .await
            .expect("insertion");

        let overview = store
            .stats_overview(StatsRange::All, now)
            .await
            .expect("vue d'ensemble");
        assert_eq!(overview.current_streak_days, 3);
        assert_eq!(overview.longest_streak_days, 3);
    }

    #[tokio::test]
    async fn streak_is_zero_when_today_has_no_dictation() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        // Actif hier et avant-hier, mais pas aujourd'hui : la série est
        // rompue, pas « encore en cours ».
        for offset in [1, 2] {
            store
                .insert_stats_session(sample_stats(
                    &format!("d{offset}"),
                    now - offset * DAY,
                    SessionOutcome::Ok,
                ))
                .await
                .expect("insertion");
        }

        let overview = store
            .stats_overview(StatsRange::All, now)
            .await
            .expect("vue d'ensemble");
        assert_eq!(overview.current_streak_days, 0);
        assert_eq!(
            overview.longest_streak_days, 2,
            "le record, lui, garde la trace de la série passée"
        );
    }

    #[tokio::test]
    async fn stats_calendar_returns_one_point_per_active_day_with_correct_sums() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        for id in ["a", "b"] {
            store
                .insert_stats_session(sample_stats(id, now - DAY, SessionOutcome::Ok))
                .await
                .expect("insertion");
        }
        store
            .insert_stats_session(sample_stats("far", now - 30 * DAY, SessionOutcome::Ok))
            .await
            .expect("insertion");

        let (today, ..) = local_parts(now);
        let (yesterday, ..) = local_parts(now - DAY);
        let points = store
            .stats_calendar(yesterday.clone(), today)
            .await
            .expect("calendrier");

        assert_eq!(points.len(), 1, "le jour lointain est hors bornes");
        assert_eq!(points[0].date, yesterday);
        assert_eq!(points[0].count, 2);
        assert_eq!(points[0].words, 6);
        assert_eq!(points[0].speech_ms, 5_000);
    }

    #[tokio::test]
    async fn stats_day_returns_none_when_no_activity() {
        let (store, _dir) = open_test_store();
        let detail = store
            .stats_day("2020-01-01".to_string())
            .await
            .expect("requête");
        assert!(detail.is_none());
    }

    /// L'honnêteté du tiroir de jour : une session supprimée de l'historique ne
    /// doit jamais faire croire que sa dictée est encore consultable.
    #[tokio::test]
    async fn stats_day_reports_how_many_are_still_in_history() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        let (day, ..) = local_parts(now);

        store
            .insert_session(sample_session("kept", now, None))
            .await
            .expect("insertion historique");
        store
            .insert_stats_session(sample_stats("kept", now, SessionOutcome::Ok))
            .await
            .expect("insertion stats");
        // Purgée de l'historique, mais sa ligne de statistiques demeure.
        store
            .insert_stats_session(sample_stats("purged", now, SessionOutcome::Ok))
            .await
            .expect("insertion stats");

        let detail = store
            .stats_day(day.clone())
            .await
            .expect("requête")
            .expect("le jour est actif");
        assert_eq!(detail.date, day);
        assert_eq!(detail.count, 2);
        assert_eq!(
            detail.still_in_history, 1,
            "une seule des deux dictées a encore sa ligne d'historique"
        );
    }

    #[tokio::test]
    async fn reset_stats_empties_stats_sessions_but_leaves_history_untouched() {
        let (store, dir) = open_test_store();
        store
            .insert_session(sample_session("a", 100, None))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats("a", 100, SessionOutcome::Ok))
            .await
            .expect("insertion stats");

        store.reset_stats().await.expect("réinitialisation");

        assert_eq!(stats_row_count(&dir.path().join("history.sqlite3")), 0);
        assert_eq!(store.list_sessions(10, 0).await.expect("liste").len(), 1);
    }

    #[tokio::test]
    async fn export_stats_csv_has_a_header_and_one_line_per_row() {
        let (store, _dir) = open_test_store();
        store
            .insert_stats_session(sample_stats("a", 100, SessionOutcome::Ok))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats("b", 200, SessionOutcome::Empty))
            .await
            .expect("insertion");

        let csv = store.export_stats_csv().await.expect("export");
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines.len(),
            3,
            "une ligne d'en-tête, deux lignes de données"
        );
        assert!(lines[0].starts_with("session_id,created_at,"));
        assert_eq!(
            lines[0].split(',').count(),
            21,
            "vingt-et-une colonnes annoncées"
        );
        assert!(lines[1].starts_with("a,100,"));
        assert!(lines[2].starts_with("b,200,"));
        // Tarif inconnu (moteur local) : colonne vide, jamais un `0` qui se
        // lirait comme « gratuit, mesuré ».
        assert!(lines[1].ends_with(",0,"), "ligne exportée : {}", lines[1]);
    }

    #[tokio::test]
    async fn stats_details_sums_words_into_the_right_hour_and_weekday_slot() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            // `stats_details` borne sur `created_at < now` : une insertion à
            // `now` pile serait exclue de sa propre requête.
            .insert_stats_session(sample_stats("a", now - 1, SessionOutcome::Ok))
            .await
            .expect("insertion");

        let (_, hour, dow, _) = local_parts(now - 1);
        let details = store
            .stats_details(StatsRange::All, now)
            .await
            .expect("détails");
        assert_eq!(details.hourly_words[hour as usize], 3);
        assert_eq!(details.hourly_words.iter().sum::<i64>(), 3);
        assert_eq!(details.weekday_words[dow as usize], 3);
        assert_eq!(details.weekday_words.iter().sum::<i64>(), 3);
    }

    #[tokio::test]
    async fn stats_details_buckets_durations_into_four_tranches() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        let durations = [
            ("short", 5_000),
            ("medium", 15_000),
            ("long", 60_000),
            ("very-long", 200_000),
        ];
        for (id, session_ms) in durations {
            store
                .insert_stats_session(NewStatsSession {
                    session_ms,
                    ..sample_stats(id, now - 1, SessionOutcome::Ok)
                })
                .await
                .expect("insertion");
        }

        let details = store
            .stats_details(StatsRange::All, now)
            .await
            .expect("détails");
        assert_eq!(
            details.duration_buckets,
            DurationBuckets {
                under_10s: 1,
                s10_30: 1,
                s30_2m: 1,
                over_2m: 1,
            }
        );
    }

    #[tokio::test]
    async fn stats_details_counts_each_outcome_separately() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_stats("a", now - 1, SessionOutcome::Ok))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats("b", now - 1, SessionOutcome::Empty))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats("c", now - 1, SessionOutcome::Error))
            .await
            .expect("insertion");

        let details = store
            .stats_details(StatsRange::All, now)
            .await
            .expect("détails");
        assert_eq!(
            details.reliability,
            ReliabilityBreakdown {
                ok: 1,
                empty: 1,
                error: 1
            }
        );
    }

    #[tokio::test]
    async fn stats_details_splits_local_and_cloud_engines() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_stats("local", now - 1, SessionOutcome::Ok))
            .await
            .expect("insertion");
        store
            .insert_stats_session(NewStatsSession {
                engine: "openai:whisper-1".to_string(),
                model: Some("whisper-1".to_string()),
                ..sample_stats("cloud", now - 1, SessionOutcome::Ok)
            })
            .await
            .expect("insertion");

        let details = store
            .stats_details(StatsRange::All, now)
            .await
            .expect("détails");
        assert_eq!(details.engine_breakdown.local_sessions, 1);
        assert_eq!(details.engine_breakdown.local_words, 3);
        assert_eq!(details.engine_breakdown.cloud_sessions, 1);
        assert_eq!(details.engine_breakdown.cloud_words, 3);
    }

    /// L'argent dépensé se compte sur **toutes** les issues, contrairement
    /// aux mots : un appel cloud abouti suivi d'une session jugée vide (moins
    /// de deux mots) a été facturé quand même, et l'omettre ferait mentir le
    /// total dans le sens le plus flatteur.
    #[tokio::test]
    async fn stats_details_sums_cloud_cost_across_every_outcome() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_cloud_stats("ok", now - 1, SessionOutcome::Ok, 3_000))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_cloud_stats(
                "empty",
                now - 1,
                SessionOutcome::Empty,
                500,
            ))
            .await
            .expect("insertion");
        // Le local ne coûte rien et ne doit pas peser sur le compte des
        // dictées cloud sans tarif connu.
        store
            .insert_stats_session(sample_stats("local", now - 1, SessionOutcome::Ok))
            .await
            .expect("insertion");

        let details = store
            .stats_details(StatsRange::All, now)
            .await
            .expect("détails");
        assert_eq!(details.engine_breakdown.cloud_cost_micros, 3_500);
        assert_eq!(details.engine_breakdown.cloud_unpriced_sessions, 0);
    }

    /// Une dictée cloud d'avant le suivi des coûts (aucun tarif enregistré)
    /// est signalée à part : son coût est inconnu, et le total affiché n'est
    /// alors qu'un minorant.
    #[tokio::test]
    async fn stats_details_counts_cloud_sessions_without_a_known_rate() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(NewStatsSession {
                price_micros_per_min: None,
                cost_micros: 0,
                ..sample_cloud_stats("legacy", now - 1, SessionOutcome::Ok, 0)
            })
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_cloud_stats(
                "priced",
                now - 1,
                SessionOutcome::Ok,
                900,
            ))
            .await
            .expect("insertion");

        let details = store
            .stats_details(StatsRange::All, now)
            .await
            .expect("détails");
        assert_eq!(details.engine_breakdown.cloud_cost_micros, 900);
        assert_eq!(details.engine_breakdown.cloud_unpriced_sessions, 1);
    }

    #[tokio::test]
    async fn stats_day_reports_the_cost_of_the_day() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_cloud_stats("a", now - 1, SessionOutcome::Ok, 1_200))
            .await
            .expect("insertion");
        let date = local_parts(now - 1).0;

        let detail = store
            .stats_day(date)
            .await
            .expect("détail du jour")
            .expect("jour actif");
        assert_eq!(detail.cost_micros, 1_200);
    }

    #[tokio::test]
    async fn stats_details_groups_model_performance_by_model() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        for id in ["a", "b"] {
            store
                .insert_stats_session(sample_stats(id, now - 1, SessionOutcome::Ok))
                .await
                .expect("insertion");
        }

        let details = store
            .stats_details(StatsRange::All, now)
            .await
            .expect("détails");
        assert_eq!(details.model_performance.len(), 1, "un seul modèle utilisé");
        let entry = &details.model_performance[0];
        assert_eq!(entry.model, "large-v3-turbo-q5_0");
        assert_eq!(entry.speech_ms, 5_000, "deux sessions à 2 500 ms chacune");
        assert_eq!(entry.compute_ms, 1_800);
    }

    #[tokio::test]
    async fn stats_details_respects_the_range() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_stats("in-range", now - DAY, SessionOutcome::Ok))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_stats(
                "out-of-range",
                now - 30 * DAY,
                SessionOutcome::Ok,
            ))
            .await
            .expect("insertion");

        let details = store
            .stats_details(StatsRange::Last7Days, now)
            .await
            .expect("détails");
        assert_eq!(details.reliability.ok, 1);
    }

    #[tokio::test]
    async fn stats_records_reports_all_time_totals_regardless_of_range() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_stats("recent", now, SessionOutcome::Ok))
            .await
            .expect("insertion");
        store
            .insert_stats_session(NewStatsSession {
                word_count: 500,
                session_ms: 90_000,
                ..sample_stats("old-and-long", now - 400 * DAY, SessionOutcome::Ok)
            })
            .await
            .expect("insertion");

        let records = store.stats_records().await.expect("records");
        assert_eq!(records.total_words, 503);
        assert_eq!(records.longest_dictation_words, 500);
        assert_eq!(records.longest_dictation_ms, 90_000);
    }

    /// Le total dépensé ne connaît pas de période : c'est « depuis le premier
    /// jour », y compris les dictées trop vieilles pour apparaître dans le
    /// moindre sélecteur.
    #[tokio::test]
    async fn stats_records_totals_cloud_cost_since_the_first_day() {
        let (store, _dir) = open_test_store();
        let now = AGGREGATE_TEST_NOW;
        store
            .insert_stats_session(sample_cloud_stats("recent", now, SessionOutcome::Ok, 2_000))
            .await
            .expect("insertion");
        store
            .insert_stats_session(sample_cloud_stats(
                "ancient",
                now - 400 * DAY,
                SessionOutcome::Ok,
                5_000,
            ))
            .await
            .expect("insertion");
        store
            .insert_stats_session(NewStatsSession {
                price_micros_per_min: None,
                ..sample_cloud_stats("legacy", now - 500 * DAY, SessionOutcome::Ok, 0)
            })
            .await
            .expect("insertion");

        let records = store.stats_records().await.expect("records");
        assert_eq!(records.total_cost_micros, 7_000);
        assert_eq!(records.unpriced_cloud_sessions, 1);
    }

    #[tokio::test]
    async fn reopening_the_database_preserves_history() {
        let dir = TestDir::new();
        let database_path = dir.path().join("history.sqlite3");
        let recordings_dir = dir.path().join("recordings");

        {
            let store = Store::open(&database_path, recordings_dir.clone()).expect("ouverture");
            store
                .insert_session(sample_session("a", 100, None))
                .await
                .expect("insertion");
        }

        let reopened = Store::open(&database_path, recordings_dir).expect("réouverture");
        let sessions = reopened.list_sessions(10, 0).await.expect("liste");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "a");
    }
}
