use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("aucun périphérique d'entrée disponible")]
    NoInputDevice,

    #[error("périphérique d'entrée introuvable: {0}")]
    DeviceNotFound(String),

    #[error("erreur cpal: {0}")]
    Cpal(#[from] cpal::Error),

    #[error("format d'échantillon non supporté par wf-audio: {0:?}")]
    UnsupportedSampleFormat(cpal::SampleFormat),

    #[error("erreur d'écriture WAV sur {path}: {source}")]
    Wav {
        path: PathBuf,
        #[source]
        source: hound::Error,
    },
}

pub type AudioResult<T> = Result<T, AudioError>;
