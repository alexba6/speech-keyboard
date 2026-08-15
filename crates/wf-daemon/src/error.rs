#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    #[error("wf-core : {0}")]
    Core(#[from] wf_core::WfError),

    #[error("IPC : {0}")]
    Ipc(#[from] wf_ipc::IpcError),

    #[error("moteur de transcription : {0}")]
    Stt(#[from] wf_stt::SttError),

    #[error("capture audio : {0}")]
    Audio(#[from] wf_audio::AudioError),

    #[error("presse-papier : {0}")]
    Clipboard(#[from] arboard::Error),

    #[error("historique : {0}")]
    Store(#[from] wf_store::StoreError),

    #[error("tâche interrompue : {0}")]
    TaskJoin(String),
}

pub type DaemonResult<T> = Result<T, DaemonError>;
