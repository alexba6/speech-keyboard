//! Trait `SttEngine` et implémentations locale (whisper.cpp) et cloud (API
//! compatible OpenAI). [`build_engine`] lit la config et rend l'implémentation
//! adéquate.

pub(crate) mod cloud;
mod engine;
mod error;
mod local;
pub mod models;
pub mod providers;

pub use cloud::CloudSttEngine;
pub use engine::SttEngine;
pub use error::{SttError, SttResult};
pub use local::LocalWhisperEngine;
pub use models::ModelInfo;
pub use providers::{Provider, ProviderModel};

use wf_core::config::{CloudSttConfig, SttBackend, SttConfig};

/// Le fournisseur cloud effectif d'une configuration : celui qu'elle nomme,
/// ou celui que son URL trahit quand elle n'en nomme aucun (configuration
/// écrite avant le catalogue). Passe par ici plutôt que de lire
/// `config.provider` directement — sans quoi une configuration ancienne
/// n'aurait aucun fournisseur du tout.
pub fn cloud_provider_id(config: &CloudSttConfig) -> &str {
    match config.provider.as_deref() {
        Some(id) if !id.trim().is_empty() => id,
        _ => providers::infer_from_base_url(&config.base_url),
    }
}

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

/// Préfixe des noms de moteur exécutés sur la machine — le seul qu'émette
/// le backend local. Tout le reste est distant, donc facturé : c'est cette
/// règle-là, et pas une énumération des fournisseurs cloud possibles, qui
/// sépare les deux dans les métriques (voir `is_local_engine`, et la clause
/// `LIKE 'whisper-local:%'` côté `wf_store`, qui doit rester en phase).
pub const LOCAL_ENGINE_PREFIX: &str = "whisper-local:";

/// Ce moteur tourne-t-il sur la machine ? Prend le **nom du moteur
/// réellement chargé** plutôt que la configuration : les deux divergent le
/// temps qu'un changement de backend soit appliqué, et c'est le moteur qui a
/// transcrit — pas celui qui était coché — qui détermine s'il y a une
/// facture.
pub fn is_local_engine(engine_name: &str) -> bool {
    engine_name.starts_with(LOCAL_ENGINE_PREFIX)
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

    /// La frontière « facturé / gratuit » se lit sur le nom du moteur : elle
    /// doit reconnaître le local, et tout le reste comme distant — y compris
    /// un fournisseur cloud qui n'existe pas encore.
    #[test]
    fn only_the_local_backend_is_recognised_as_local() {
        assert!(is_local_engine(&engine_name(&SttConfig::default())));
        assert!(!is_local_engine(&engine_name(&SttConfig {
            backend: SttBackend::Cloud,
            ..SttConfig::default()
        })));
        assert!(!is_local_engine("un-futur-fournisseur:modèle"));
    }
}
