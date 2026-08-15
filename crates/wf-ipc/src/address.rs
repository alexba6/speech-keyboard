//! Résolution de l'adresse IPC : socket Unix.

use std::path::PathBuf;

use crate::error::IpcResult;

/// Chemin du socket Unix, dans `XDG_RUNTIME_DIR` (cf.
/// `wf_core::paths::runtime_dir`) : un chemin de socket est limité à
/// ~108 octets par le noyau (`SUN_LEN`), une contrainte que le répertoire
/// de données (`~/.local/share/...`) ne respecte pas forcément.
pub(crate) fn unix_socket_path() -> IpcResult<PathBuf> {
    Ok(wf_core::paths::runtime_dir()?.join("speech-keyboard.sock"))
}
