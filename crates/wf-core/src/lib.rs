//! `wf-core` : types partagés du projet (config, erreurs, chemins XDG,
//! événements, logging). Ne dépend d'aucune autre crate du projet — cette
//! contrainte est structurelle, ne pas l'introduire.

pub mod config;
pub mod error;
pub mod events;
pub mod keyring;
pub mod logging;
pub mod paths;
pub mod shortcut;

pub use config::Config;
pub use error::{WfError, WfResult};
pub use events::{DaemonState, Event};
