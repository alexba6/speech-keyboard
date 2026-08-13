use std::path::PathBuf;

use directories::ProjectDirs;

use crate::error::{WfError, WfResult};

const QUALIFIER: &str = "";
const ORGANIZATION: &str = "";
const APPLICATION: &str = "speech-keyboard";

fn project_dirs() -> WfResult<ProjectDirs> {
    ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION).ok_or(WfError::NoProjectDirs)
}

/// Répertoire de configuration (`XDG_CONFIG_HOME`).
pub fn config_dir() -> WfResult<PathBuf> {
    Ok(project_dirs()?.config_dir().to_path_buf())
}

/// Répertoire de données persistantes : base SQLite, fichiers audio, modèles.
pub fn data_dir() -> WfResult<PathBuf> {
    Ok(project_dirs()?.data_dir().to_path_buf())
}

/// Répertoire de cache, purgeable sans perte de données utilisateur.
pub fn cache_dir() -> WfResult<PathBuf> {
    Ok(project_dirs()?.cache_dir().to_path_buf())
}

/// Chemin du fichier de configuration TOML unique.
pub fn config_file() -> WfResult<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

/// Répertoire où sont stockés les modèles Whisper téléchargés (`just fetch-model`).
pub fn models_dir() -> WfResult<PathBuf> {
    Ok(data_dir()?.join("models"))
}

/// Répertoire où sont stockés les fichiers audio des sessions.
pub fn recordings_dir() -> WfResult<PathBuf> {
    Ok(data_dir()?.join("recordings"))
}

/// Chemin de la base SQLite de l'historique.
pub fn database_file() -> WfResult<PathBuf> {
    Ok(data_dir()?.join("history.sqlite3"))
}

/// Répertoire pour les fichiers transitoires de session (socket IPC) :
/// `XDG_RUNTIME_DIR`, avec repli sur le répertoire de données si indisponible
/// (ex: session sans `logind`/systemd). Volontairement plus court que
/// `data_dir` : un chemin de socket Unix est limité à ~108 octets par le noyau
/// (`SUN_LEN`), une contrainte que `XDG_RUNTIME_DIR` (typiquement
/// `/run/user/<uid>`) respecte par construction alors que `data_dir`
/// (`~/.local/share/...`) peut la dépasser.
pub fn runtime_dir() -> WfResult<PathBuf> {
    match project_dirs()?.runtime_dir() {
        Some(path) => Ok(path.to_path_buf()),
        None => data_dir(),
    }
}
