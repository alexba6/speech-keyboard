use std::io::Cursor;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use hound::{SampleFormat, WavSpec, WavWriter};
use reqwest::multipart::{Form, Part};
use reqwest::Client;
use serde::Deserialize;
use tracing::debug;

use wf_core::config::CloudSttConfig;
use wf_core::keyring;

use crate::engine::SttEngine;
use crate::error::{SttError, SttResult};

/// Fréquence d'échantillonnage attendue par le contrat `SttEngine`. Voir la
/// même constante dans `local.rs` : `wf-stt` ne dépend pas de `wf-audio`
/// (graphe acyclique).
const WHISPER_SAMPLE_RATE_HZ: u32 = 16_000;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct TranscriptionResponse {
    text: String,
}

/// Moteur de transcription distant : client HTTP vers une API compatible OpenAI
/// `/audio/transcriptions` (Groq `whisper-large-v3-turbo` par défaut). La clé
/// API est lue depuis le trousseau de l'OS à chaque appel (jamais mise en cache
/// ici) pour qu'un changement de clé via les réglages soit pris en compte sans
/// redémarrage du daemon.
pub struct CloudSttEngine {
    client: Client,
    base_url: String,
    model: String,
    name: String,
}

impl CloudSttEngine {
    pub fn new(config: &CloudSttConfig) -> SttResult<Self> {
        let client = Client::builder().timeout(REQUEST_TIMEOUT).build()?;
        Ok(Self {
            client,
            base_url: config.base_url.trim_end_matches('/').to_string(),
            model: config.model.clone(),
            name: engine_name(&config.model),
        })
    }
}

/// Format du nom de moteur cloud, partagé avec [`crate::engine_name`] qui
/// doit pouvoir l'annoncer avant que le moteur ne soit construit.
pub(crate) fn engine_name(model: &str) -> String {
    format!("cloud:{model}")
}

#[async_trait]
impl SttEngine for CloudSttEngine {
    fn name(&self) -> &str {
        &self.name
    }

    async fn transcribe(&self, pcm: &[f32], language: &str) -> SttResult<String> {
        // La clé n'est jamais dans le TOML, seulement dans le trousseau de
        // l'OS. Absence claire plutôt qu'une panique.
        let api_key = keyring::get_stt_cloud_api_key()?.ok_or(SttError::MissingApiKey)?;

        let wav_bytes = encode_wav(pcm)?;
        let audio_duration_s = pcm.len() as f64 / WHISPER_SAMPLE_RATE_HZ as f64;

        let part = Part::bytes(wav_bytes)
            .file_name("segment.wav")
            .mime_str("audio/wav")?;
        let form = Form::new()
            .part("file", part)
            .text("model", self.model.clone())
            .text("language", language.to_string());

        let url = format!("{}/audio/transcriptions", self.base_url);

        let started_at = Instant::now();
        let response = self
            .client
            .post(&url)
            .bearer_auth(&api_key)
            .multipart(form)
            .send()
            .await?;

        let status = response.status();
        if !status.is_success() {
            // Le corps de la réponse est celui du serveur, jamais la clé que
            // nous avons envoyée : sûr à journaliser.
            let body = response.text().await.unwrap_or_default();
            return Err(SttError::CloudApi {
                status: status.as_u16(),
                body,
            });
        }

        let parsed: TranscriptionResponse = response.json().await?;
        let text = parsed.text.trim().to_string();

        debug!(
            audio_duration_s,
            elapsed_s = started_at.elapsed().as_secs_f64(),
            backend = %self.name,
            "segment transcrit (cloud)"
        );

        Ok(text)
    }
}

/// Encode un flux PCM `f32` mono 16 kHz en WAV 16 bits, entièrement en
/// mémoire (pas de fichier temporaire sur disque).
fn encode_wav(pcm: &[f32]) -> SttResult<Vec<u8>> {
    let spec = WavSpec {
        channels: 1,
        sample_rate: WHISPER_SAMPLE_RATE_HZ,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };

    let mut cursor = Cursor::new(Vec::new());
    let mut writer = WavWriter::new(&mut cursor, spec)?;
    for &sample in pcm {
        let quantized = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(quantized)?;
    }
    writer.finalize()?;

    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_wav_produces_a_valid_riff_wave_header() {
        let pcm = vec![0.1f32, -0.2, 0.3];
        let bytes = encode_wav(&pcm).expect("encodage WAV");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
    }

    #[test]
    fn encode_wav_round_trips_through_hound() {
        let pcm = vec![0.5f32, -0.5, 0.0, 0.25];
        let bytes = encode_wav(&pcm).expect("encodage WAV");

        let mut reader = hound::WavReader::new(Cursor::new(bytes)).expect("lecture du WAV encodé");
        assert_eq!(reader.spec().sample_rate, WHISPER_SAMPLE_RATE_HZ);
        assert_eq!(reader.spec().channels, 1);

        let samples: Vec<i16> = reader
            .samples::<i16>()
            .collect::<Result<_, _>>()
            .expect("échantillons");
        assert_eq!(samples.len(), pcm.len());
    }
}
