use serde::{Deserialize, Serialize};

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
