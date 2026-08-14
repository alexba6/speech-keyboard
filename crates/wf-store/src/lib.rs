//! Persistance SQLite de l'historique des sessions et gestion des fichiers
//! audio associés. Schéma unique `sessions`, mode WAL. Toutes les opérations
//! sont async côté appelant (`tokio::task::spawn_blocking` interne) :
//! `rusqlite::Connection` n'est pas `Sync`, et ses appels sont bloquants.

mod error;
mod models;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension};

pub use error::{StoreError, StoreResult};
pub use models::{NewSession, SessionRecord};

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
            std::fs::create_dir_all(parent).map_err(|source| StoreError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        std::fs::create_dir_all(&recordings_dir).map_err(|source| StoreError::Io {
            path: recordings_dir.clone(),
            source,
        })?;

        let conn = Connection::open(database_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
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
