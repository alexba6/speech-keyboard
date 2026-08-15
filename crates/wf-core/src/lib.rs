//! `wf-core` : types partagés du projet (config, erreurs, chemins XDG,
//! événements, logging). Ne dépend d'aucune autre crate du projet — cette
//! contrainte est structurelle, ne pas l'introduire.

pub mod config;
pub mod counting;
pub mod error;
pub mod events;
pub mod keyring;
pub mod logging;
pub mod paths;
pub mod shortcut;

pub use config::Config;
pub use error::{WfError, WfResult};
pub use events::{DaemonState, Event};

/// Horodatage Unix en secondes, le format utilisé par la colonne
/// `created_at` de l'historique. Une horloge antérieure à l'époque Unix rend
/// 0 plutôt que de paniquer : un historique mal daté vaut mieux qu'un
/// enregistrement perdu.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
