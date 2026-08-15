use serde::{Deserialize, Serialize};

use crate::config::SttBackend;

/// États de la machine à états du daemon : `Idle → Recording → Transcribing →
/// Idle`. `Transcribing` est transitoire : on retourne à `Recording` si la
/// session continue. Une seule session à la fois.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonState {
    Idle,
    Recording,
    Transcribing,
}

/// Où en est le moteur de transcription. Distinct de [`DaemonState`], qui
/// décrit la session en cours : le moteur peut être en cours de chargement
/// (plusieurs secondes pour un grand modèle) alors que le daemon est au
/// repos, et c'est précisément ce que l'interface doit pouvoir montrer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    /// Construction en cours (chargement du modèle en RAM puis warmup).
    Loading,
    /// Prêt à transcrire.
    Ready,
    /// Échec : modèle absent, fichier corrompu, mémoire insuffisante. Le
    /// moteur précédent, s'il y en avait un, reste chargé et utilisable.
    Failed,
}

/// Moteur de transcription tel qu'il est **réellement** chargé à cet instant.
///
/// Ce n'est pas la configuration : entre le moment où `stt.local.model`
/// change dans le fichier et celui où le nouveau modèle est en RAM, les deux
/// diffèrent — et si le chargement échoue, ils continuent de différer. Toute
/// interface qui affiche « modèle utilisé » doit lire ça, pas la config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatus {
    pub state: EngineState,
    pub backend: SttBackend,
    /// Identifiant du modèle : ggml en local, nom d'API en cloud.
    pub model: String,
    /// Nom complet du moteur, tel qu'enregistré en historique
    /// (ex. `whisper-local:small-q5_1`).
    pub engine: String,
    /// Durée du chargement, renseignée à l'état `Ready`.
    pub load_ms: Option<u64>,
    /// Cause de l'échec, renseignée à l'état `Failed`.
    pub message: Option<String>,
}

/// Événement diffusé sur le bus (`tokio::sync::broadcast`) vers la barre
/// flottante, le presse-papier et le stockage. Ajouter une fonctionnalité doit
/// se traduire par une nouvelle variante ici, jamais par une modification du
/// pipeline existant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    StateChanged { state: DaemonState },
    RmsLevel { rms: f32 },
    SegmentTranscribed { text: String },
    SessionEnded { text: String },
    TextCopied,
    Error { message: String },
    /// Le moteur change : bascule local/cloud ou changement de modèle
    /// appliqué à chaud, échec de chargement.
    EngineStatus { status: EngineStatus },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_serializes_with_type_tag() {
        let event = Event::RmsLevel { rms: 0.42 };
        let json = serde_json_like(&event);
        assert!(json.contains("rms_level"));
    }

    /// Sérialisation minimale de test : `wf-core` ne dépend pas de `serde_json`
    /// (réservé aux crates qui en ont réellement besoin, ex. `wf-ipc`), donc on
    /// vérifie ici via le format TOML, suffisant pour attester du tag `type`.
    fn serde_json_like(event: &Event) -> String {
        toml::to_string(event).expect("sérialisation de l'événement")
    }
}
