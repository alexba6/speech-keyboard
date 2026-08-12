//! Trait `SttEngine` et implémentations locale (whisper.cpp) et cloud (API
//! compatible OpenAI). [`build_engine`] lit la config et rend l'implémentation
//! adéquate.

mod cloud;
mod engine;
mod error;
mod local;

pub use cloud::CloudSttEngine;
pub use engine::SttEngine;
pub use error::{SttError, SttResult};
pub use local::LocalWhisperEngine;

use wf_core::config::{SttBackend, SttConfig};

/// Construit le moteur de reconnaissance vocale configuré (local ou cloud).
/// Fonction de construction unique : basculer `backend` dans le TOML ne doit
/// toucher aucun appelant.
pub fn build_engine(config: &SttConfig) -> SttResult<Box<dyn SttEngine>> {
    match config.backend {
        SttBackend::Local => Ok(Box::new(LocalWhisperEngine::load(&config.local)?)),
        SttBackend::Cloud => Ok(Box::new(CloudSttEngine::new(&config.cloud)?)),
    }
}
