use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("base de données SQLite : {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("erreur d'entrée/sortie sur {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("tâche interrompue : {0}")]
    TaskJoin(String),
}

pub type StoreResult<T> = Result<T, StoreError>;
