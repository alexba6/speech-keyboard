use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use tokio::sync::Mutex;
use tracing::{debug, info};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use wf_core::config::{LocalSttConfig, MAX_STT_THREADS};
use wf_core::paths;

use crate::engine::SttEngine;
use crate::error::{SttError, SttResult};

/// Fréquence d'échantillonnage attendue par le contrat `SttEngine` (PCM mono 16
/// kHz). `wf-stt` ne dépend pas de `wf-audio` (graphe acyclique) : cette valeur
/// est donc dupliquée ici plutôt qu'importée.
const WHISPER_SAMPLE_RATE_HZ: usize = 16_000;

/// `best_of` en échantillonnage glouton plutôt qu'une recherche en faisceau :
/// nettement plus rapide pour un coût de qualité modeste, cohérent avec
/// l'objectif de latence (~2,5 s pour un segment de 4 s).
const GREEDY_BEST_OF: i32 = 1;

/// Seuil de probabilité « pas de parole » au-delà duquel un segment est écarté
/// plutôt que restitué (même valeur que le seuil interne par défaut de
/// whisper.cpp, en double vérification indépendante).
const NO_SPEECH_THRESHOLD: f32 = 0.6;

/// En dessous de ce niveau RMS, un segment est considéré comme du silence
/// numérique pur : whisper.cpp n'est même pas appelé.
///
/// Sur du silence pur, `no_speech_probability` ne suffit pas à détecter
/// l'hallucination — le modèle peut halluciner un texte (typiquement une
/// mention de sous-titrage) avec une confiance proche de 100 %
/// (`no_speech_probability` quasi nulle), car le silence numérique parfait est
/// hors distribution d'entraînement (le silence réel contient toujours un bruit
/// de fond). Constaté empiriquement sur ce modèle avec `large-v3-turbo-q5_0` :
/// "Sous-titrage Société Radio-Canada" en sortie pour une entrée à zéro, avec
/// `no_speech_probability` ≈ 2e-5.
const SILENCE_RMS_THRESHOLD: f32 = 1e-4;

/// Moteur de transcription local, basé sur whisper.cpp via `whisper-rs`.
pub struct LocalWhisperEngine {
    /// whisper.cpp n'est pas réentrant sur un même état : les appels sont
    /// sérialisés par ce mutex, verrouillé depuis un thread bloquant
    /// (`spawn_blocking`) pour ne pas geler l'exécuteur async.
    state: Arc<Mutex<WhisperState>>,
    threads: i32,
    name: String,
}

impl LocalWhisperEngine {
    pub fn load(config: &LocalSttConfig) -> SttResult<Self> {
        let model_path = model_path(&config.model)?;
        if !model_path.exists() {
            return Err(SttError::ModelNotFound {
                model: config.model.clone(),
                path: model_path,
            });
        }

        // Whisper.cpp/GGML impriment directement sur stdout/stderr par défaut ;
        // on les redirige vers `tracing`.
        whisper_rs::install_logging_hooks();

        info!(model = %config.model, path = %model_path.display(), "chargement du modèle whisper");
        let context_params = WhisperContextParameters {
            use_gpu: false, // CPU uniquement
            ..Default::default()
        };
        let context =
            WhisperContext::new_with_params(&model_path, context_params).map_err(|source| {
                SttError::Whisper {
                    action: "chargement du modèle",
                    source,
                }
            })?;
        let state = context.create_state().map_err(|source| SttError::Whisper {
            action: "création de l'état whisper",
            source,
        })?;

        // Plafonné à 8 threads, l'encodeur est memory-bound au-delà.
        let threads = (config.threads.min(MAX_STT_THREADS)) as i32;

        Ok(Self {
            state: Arc::new(Mutex::new(state)),
            threads,
            name: format!("whisper-local:{}", config.model),
        })
    }
}

#[async_trait]
impl SttEngine for LocalWhisperEngine {
    fn name(&self) -> &str {
        &self.name
    }

    async fn warmup(&self) -> SttResult<()> {
        // Un bruit de très faible amplitude plutôt qu'un silence pur : ce
        // dernier est désormais filtré avant même d'appeler whisper.cpp (cf.
        // `SILENCE_RMS_THRESHOLD`), ce qui viderait le warmup de son effet
        // (absorber le coût de démarrage avant la première dictée réelle).
        let warmup_signal: Vec<f32> = (0..WHISPER_SAMPLE_RATE_HZ)
            .map(|i| 0.01 * (i as f32 * 0.1).sin())
            .collect();
        self.transcribe(&warmup_signal, "fr").await.map(|_| ())
    }

    async fn transcribe(&self, pcm: &[f32], language: &str) -> SttResult<String> {
        if rms(pcm) < SILENCE_RMS_THRESHOLD {
            debug!("segment ignoré : silence numérique pur (sous le seuil RMS)");
            return Ok(String::new());
        }

        let state = Arc::clone(&self.state);
        let pcm = pcm.to_vec();
        let language = language.to_string();
        let threads = self.threads;
        let audio_duration_s = pcm.len() as f64 / WHISPER_SAMPLE_RATE_HZ as f64;

        let started_at = Instant::now();
        let text = tokio::task::spawn_blocking(move || -> SttResult<String> {
            let mut state = state.blocking_lock();

            let mut params = FullParams::new(SamplingStrategy::Greedy {
                best_of: GREEDY_BEST_OF,
            });
            params.set_n_threads(threads);
            params.set_language(Some(&language));
            params.set_translate(false);
            // Désactiver le contexte inter-segments, sinon l'hallucination d'un
            // segment quasi silencieux (ex: mention de sous-titres) se propage
            // à toute la session en VAD-chunking.
            params.set_no_context(true);
            params.set_print_progress(false);
            params.set_print_realtime(false);
            params.set_print_timestamps(false);
            params.set_print_special(false);

            state
                .full(params, &pcm)
                .map_err(|source| SttError::Whisper {
                    action: "transcription",
                    source,
                })?;

            let mut text = String::new();
            for segment in state.as_iter() {
                let no_speech_probability = segment.no_speech_probability();
                if no_speech_probability > NO_SPEECH_THRESHOLD {
                    // Un segment quasi silencieux peut faire halluciner
                    // whisper.cpp (mentions de sous-titres, de communauté de
                    // traduction...) malgré son propre seuil interne. Double
                    // vérification indépendante ici plutôt que de ne compter
                    // que sur `no_speech_thold`.
                    debug!(
                        no_speech_probability,
                        "segment ignoré (probablement du silence)"
                    );
                    continue;
                }
                let segment_text = segment.to_str_lossy().map_err(|source| SttError::Whisper {
                    action: "lecture du segment",
                    source,
                })?;
                text.push_str(&segment_text);
            }
            Ok(text.trim().to_string())
        })
        .await
        .map_err(|join_err| SttError::TaskJoin(join_err.to_string()))??;

        let elapsed = started_at.elapsed();
        debug!(
            audio_duration_s,
            elapsed_s = elapsed.as_secs_f64(),
            threads,
            "segment transcrit"
        );

        Ok(text)
    }
}

fn model_path(model: &str) -> SttResult<PathBuf> {
    Ok(paths::models_dir()?.join(format!("ggml-{model}.bin")))
}

fn rms(pcm: &[f32]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = pcm.iter().map(|&s| s * s).sum();
    (sum_sq / pcm.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Le reste de ce moteur (chargement du modèle, inférence whisper.cpp) est
    // validé manuellement via `cargo run --example transcribe` sur du matériel
    // réel ; ces fonctions pures le sont ici car elles ne nécessitent ni modèle
    // ni matériel audio.

    #[test]
    fn rms_of_silence_is_zero() {
        assert_eq!(rms(&[0.0; 480]), 0.0);
    }

    #[test]
    fn rms_of_empty_slice_is_zero() {
        assert_eq!(rms(&[]), 0.0);
    }

    #[test]
    fn rms_of_constant_signal_equals_its_amplitude() {
        let pcm = vec![0.5f32; 100];
        assert!((rms(&pcm) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn model_path_follows_the_ggml_naming_convention_used_by_fetch_model() {
        let path = model_path("large-v3-turbo-q5_0").expect("chemin du modèle");
        assert_eq!(path.file_name().unwrap(), "ggml-large-v3-turbo-q5_0.bin");
    }
}
