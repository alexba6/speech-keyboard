use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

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

/// Crée un répertoire (et ses parents) réservé à l'utilisateur courant. Les
/// dictées et leur audio sont des données personnelles : les droits sont
/// resserrés même si le répertoire existait déjà avec l'umask par défaut.
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

/// Restreint un fichier existant à l'utilisateur courant.
pub fn restrict_file(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, Permissions::from_mode(0o600))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn private_paths_are_closed_to_other_users_even_if_they_already_existed() {
        let dir = std::env::temp_dir().join(format!("wf-core-paths-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);

        let file = dir.join("data");
        fs::write(&file, "x").unwrap();
        restrict_file(&file).unwrap();
        assert_eq!(mode(&file), 0o600);
        fs::remove_dir_all(&dir).ok();
    }
}
