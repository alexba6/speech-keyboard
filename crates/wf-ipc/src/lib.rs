//! Protocole IPC (une requête JSON par ligne, une réponse par ligne) : socket
//! Unix. [`client::send_request`] côté `wf-cli`, [`server::serve`] côté
//! `wf-daemon`.

mod address;
pub mod client;
mod error;
pub mod protocol;
pub mod server;
mod wire;

pub use error::{IpcError, IpcResult};
