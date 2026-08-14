use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum SttError {
    #[error(
        "modèle whisper « {model} » introuvable dans {path} : téléchargez-le depuis les réglages (Moteur → Modèle local)"
    )]
    ModelNotFound { model: String, path: PathBuf },

    #[error("identifiant de modèle invalide : « {id} »")]
    InvalidModelId { id: String },

    #[error("wf-core : {0}")]
    Core(#[from] wf_core::WfError),

    #[error("whisper.cpp : échec ({action}) : {source}")]
    Whisper {
        action: &'static str,
        #[source]
        source: whisper_rs::WhisperError,
    },

    #[error("tâche de transcription interrompue : {0}")]
    TaskJoin(String),

    #[error("encodage WAV en mémoire : {0}")]
    Wav(#[from] hound::Error),

    #[error("requête vers le backend STT cloud : {0}")]
    Http(#[from] reqwest::Error),

    #[error("backend STT cloud ({status}) : {body}")]
    CloudApi { status: u16, body: String },

    // La clé n'est jamais dans le TOML. Message actionnable plutôt qu'une
    // panique.
    #[error(
        "clé API du backend STT cloud absente : configurez-la dans les réglages (Réglages → STT → Cloud)"
    )]
    MissingApiKey,
}

impl SttError {
    /// Catégorie stable pour les métriques d'usage (colonne `error_kind` de
    /// `stats_sessions`) : le message complet varie à chaque appel (chemin,
    /// code HTTP, corps de réponse...), la catégorie non — c'est elle qui
    /// reste agrégable dans le temps.
    pub fn kind(&self) -> &'static str {
        match self {
            SttError::ModelNotFound { .. } => "model_not_found",
            SttError::InvalidModelId { .. } => "invalid_model_id",
            SttError::Core(_) => "core",
            SttError::Whisper { .. } => "whisper",
            SttError::TaskJoin(_) => "task_join",
            SttError::Wav(_) => "wav",
            SttError::Http(_) => "http",
            SttError::CloudApi { .. } => "cloud_api",
            SttError::MissingApiKey => "missing_api_key",
        }
    }
}

pub type SttResult<T> = Result<T, SttError>;
