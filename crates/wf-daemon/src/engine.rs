//! Emplacement du moteur de transcription : ce que le daemon a réellement
//! chargé en mémoire, et les mesures qui l'accompagnent.
//!
//! Le moteur n'est plus construit une fois pour toutes au démarrage. Changer
//! `stt.local.model` (ou basculer local/cloud) dans les réglages doit
//! reconstruire le moteur à chaud, sans redémarrer l'application — mais un
//! chargement de modèle prend plusieurs secondes et peut échouer (modèle
//! absent du disque, mémoire insuffisante). D'où cet emplacement à trois
//! états plutôt qu'un simple `Arc<dyn SttEngine>` :
//!
//! - le moteur précédent **reste chargé et utilisable** pendant que le
//!   suivant se construit, et le reste si la construction échoue ;
//! - l'état publié ([`wf_core::events::EngineStatus`]) est la seule source de
//!   vérité pour l'interface, qui ne doit jamais annoncer comme « utilisé »
//!   un modèle simplement écrit dans la configuration ;
//! - les mesures de débit sont attachées au moteur qui les a produites, donc
//!   remises à zéro à chaque changement.

use std::sync::{Arc, Mutex};

use wf_core::config::SttConfig;
use wf_core::events::{EngineState, EngineStatus};
use wf_stt::SttEngine;

/// Mesures cumulées du moteur actuellement chargé, alimentées par le worker
/// de transcription de chaque session.
///
/// Partagées derrière un `std::sync::Mutex` (et non celui de tokio) : la
/// section critique est de l'ordre de quelques instructions, à la fin d'une
/// transcription qui vient de durer des secondes — un verrou asynchrone n'y
/// apporterait qu'un `await` de plus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EngineStats {
    /// Segments transcrits avec succès depuis le chargement du moteur.
    pub segments: u64,
    /// Durée audio totale soumise au moteur.
    pub audio_ms: u64,
    /// Temps de calcul total passé dans le moteur.
    pub compute_ms: u64,
}

impl EngineStats {
    /// Facteur temps réel constaté : combien de secondes d'audio le moteur
    /// traite par seconde de calcul. 1,0 = transcription en temps réel ;
    /// au-dessus, le moteur rattrape son retard entre deux phrases.
    ///
    /// `None` tant qu'aucun segment n'a été transcrit : mieux vaut ne rien
    /// afficher qu'un chiffre inventé.
    pub fn realtime_factor(&self) -> Option<f64> {
        (self.segments > 0 && self.compute_ms > 0)
            .then(|| self.audio_ms as f64 / self.compute_ms as f64)
    }

    pub fn record(&mut self, audio_ms: u64, compute_ms: u64) {
        self.segments += 1;
        self.audio_ms += audio_ms;
        self.compute_ms += compute_ms;
    }
}

/// Compteur partagé entre le daemon et les sessions en cours. Une nouvelle
/// instance est créée à chaque chargement de moteur : une session démarrée
/// avant un changement de modèle continue d'alimenter les mesures du moteur
/// qu'elle utilise réellement, sans polluer celles du nouveau.
pub type SharedStats = Arc<Mutex<EngineStats>>;

pub fn record_segment(stats: &SharedStats, audio_ms: u64, compute_ms: u64) {
    stats
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .record(audio_ms, compute_ms);
}

/// Moteur chargé (ou pas encore) et son état publié.
pub struct EngineSlot {
    /// `None` uniquement avant le premier chargement réussi : ensuite, même
    /// après un échec, le moteur précédent est conservé.
    pub engine: Option<Arc<dyn SttEngine>>,
    pub stats: SharedStats,
    pub status: EngineStatus,
}

impl EngineSlot {
    /// Emplacement vide annonçant le chargement à venir de `config`.
    pub fn loading(config: &SttConfig) -> Self {
        Self {
            engine: None,
            stats: SharedStats::default(),
            status: status_for(config, EngineState::Loading),
        }
    }

    pub fn stats(&self) -> EngineStats {
        *self
            .stats
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// État publiable pour une configuration STT donnée, connu avant même d'avoir
/// construit le moteur — l'interface doit pouvoir annoncer *quel* modèle est
/// en cours de chargement pendant les secondes que ça prend.
pub fn status_for(config: &SttConfig, state: EngineState) -> EngineStatus {
    EngineStatus {
        state,
        backend: config.backend,
        model: wf_stt::configured_model(config).to_string(),
        engine: wf_stt::engine_name(config),
        load_ms: None,
        message: None,
    }
}

/// Vue complète pour l'interface : ce qui est chargé, et ce que ça donne.
#[derive(Debug, Clone)]
pub struct EngineReport {
    pub status: EngineStatus,
    pub stats: EngineStats,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn realtime_factor_is_none_before_the_first_segment() {
        assert_eq!(EngineStats::default().realtime_factor(), None);
    }

    #[test]
    fn realtime_factor_compares_audio_duration_to_compute_time() {
        let mut stats = EngineStats::default();
        stats.record(4_000, 2_000);
        stats.record(2_000, 1_000);
        // 6 s d'audio pour 3 s de calcul : deux fois plus rapide que le
        // temps réel.
        assert_eq!(stats.realtime_factor(), Some(2.0));
        assert_eq!(stats.segments, 2);
    }

    #[test]
    fn a_fresh_slot_advertises_the_model_it_is_about_to_load() {
        let config = SttConfig::default();
        let slot = EngineSlot::loading(&config);
        assert_eq!(slot.status.state, EngineState::Loading);
        assert_eq!(slot.status.model, config.local.model);
        assert!(slot.engine.is_none());
        assert_eq!(slot.stats(), EngineStats::default());
    }
}
