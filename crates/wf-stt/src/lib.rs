//! Trait `SttEngine` et implémentations locale (whisper.cpp) et cloud (API
//! compatible OpenAI). [`build_engine`] lit la config et rend l'implémentation
//! adéquate.

mod cloud;
mod engine;
mod error;
mod local;
pub mod models;

pub use cloud::CloudSttEngine;
pub use engine::SttEngine;
pub use error::{SttError, SttResult};
pub use local::LocalWhisperEngine;
pub use models::ModelInfo;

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

/// Nom qu'aura le moteur construit pour cette configuration — connu **avant**
/// de le construire, ce que [`SttEngine::name`] ne permet pas : charger un
/// grand modèle prend plusieurs secondes, pendant lesquelles l'interface doit
/// pouvoir annoncer lequel est en train d'être chargé.
pub fn engine_name(config: &SttConfig) -> String {
    match config.backend {
        SttBackend::Local => local::engine_name(&config.local.model),
        SttBackend::Cloud => cloud::engine_name(&config.cloud.model),
    }
}

/// Identifiant du modèle configuré pour le backend actif : identifiant ggml
/// en local, nom de modèle de l'API en cloud.
pub fn configured_model(config: &SttConfig) -> &str {
    match config.backend {
        SttBackend::Local => &config.local.model,
        SttBackend::Cloud => &config.cloud.model,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le nom annoncé avant construction doit être exactement celui que le
    /// moteur portera ensuite : il sert d'identité du moteur dans
    /// l'historique et dans l'interface, les deux ne doivent pas divulguer
    /// deux noms différents pour un même moteur.
    #[test]
    fn announced_name_matches_the_name_of_the_built_engine() {
        let config = SttConfig {
            backend: SttBackend::Cloud,
            ..SttConfig::default()
        };
        let engine = CloudSttEngine::new(&config.cloud).expect("construction du moteur cloud");
        assert_eq!(engine_name(&config), engine.name());
        assert_eq!(configured_model(&config), config.cloud.model);

        // Le pendant local n'est pas vérifiable ici sans le fichier ggml sur
        // le disque (plusieurs centaines de Mo) ; `local::engine_name` est la
        // fonction utilisée par `LocalWhisperEngine::load` lui-même.
        let local_config = SttConfig::default();
        assert_eq!(
            engine_name(&local_config),
            format!("whisper-local:{}", local_config.local.model)
        );
    }
}
