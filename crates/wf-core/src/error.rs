use std::path::PathBuf;

/// Erreur typée commune à toutes les crates du projet. Aucune donnée
/// d'origine externe (fichier, réseau, périphérique) ne doit être traitée
/// avec `unwrap`/`expect` : elle doit remonter via une variante de cette
/// énumération (ou d'une énumération spécifique à la crate qui l'englobe).
#[derive(Debug, thiserror::Error)]
pub enum WfError {
    #[error("impossible de déterminer les répertoires XDG de l'application")]
    NoProjectDirs,

    #[error("erreur d'entrée/sortie sur {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("configuration invalide dans {path}: {source}")]
    ConfigParse {
        path: PathBuf,
        #[source]
        source: Box<toml::de::Error>,
    },

    #[error("échec de sérialisation de la configuration: {0}")]
    ConfigSerialize(#[from] toml::ser::Error),

    #[error("trousseau de l'OS : {0}")]
    Keyring(#[from] keyring::Error),
}

pub type WfResult<T> = Result<T, WfError>;
