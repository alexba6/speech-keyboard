use async_trait::async_trait;

use crate::error::SttResult;

/// `SttEngine` — asynchrone. Prend du PCM `f32` mono 16 kHz et un code langue,
/// rend une `String`. [`crate::build_engine`] est la fonction de construction
/// unique qui lit la config et rend l'implémentation adéquate : basculer
/// local/cloud ne doit toucher aucun appelant.
#[async_trait]
pub trait SttEngine: Send + Sync {
    /// Nom du moteur, pour les logs et l'historique.
    fn name(&self) -> &str;

    /// Transcrit un segment audio PCM `f32` mono 16 kHz dans la langue
    /// donnée (code ISO 639-1, ex: "fr").
    async fn transcribe(&self, pcm: &[f32], language: &str) -> SttResult<String>;

    /// Amorce le moteur (ex: une première inférence sur un échantillon de
    /// silence) pour absorber le coût de démarrage avant la première dictée
    /// réelle (modèle chargé au démarrage, gardé en RAM). Sans effet par
    /// défaut.
    async fn warmup(&self) -> SttResult<()> {
        Ok(())
    }
}
