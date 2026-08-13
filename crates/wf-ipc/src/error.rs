#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("impossible de contacter le daemon (est-il lancé ?) : {0}")]
    Connect(#[source] std::io::Error),

    #[error("erreur d'entrée/sortie sur le canal IPC : {0}")]
    Io(#[from] std::io::Error),

    #[error("message IPC mal formé : {0}")]
    Serde(#[from] serde_json::Error),

    #[error("connexion IPC fermée par l'autre partie avant la réponse")]
    ConnectionClosed,

    #[error("un daemon est déjà en cours d'exécution")]
    AlreadyRunning,

    #[error("wf-core : {0}")]
    Core(#[from] wf_core::WfError),
}

pub type IpcResult<T> = Result<T, IpcError>;
