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
    /// Fournisseur dont la clé sera lue au trousseau : chacun a la sienne
    /// (voir [`wf_core::keyring`]).
    provider: String,
}

/// Chemin ajouté à la base pour atteindre le point d'entrée de
/// transcription.
const TRANSCRIPTIONS_PATH: &str = "/audio/transcriptions";

impl CloudSttEngine {
    pub fn new(config: &CloudSttConfig) -> SttResult<Self> {
        let client = Client::builder().timeout(REQUEST_TIMEOUT).build()?;
        let provider = crate::cloud_provider_id(config).to_string();
        // L'URL vient du catalogue dès que le fournisseur en impose une : le
        // champ de la configuration n'a plus voix au chapitre, même s'il
        // porte encore l'URL d'un fournisseur précédent.
        let base_url = crate::providers::resolve_base_url(&provider, &config.base_url);
        Ok(Self {
            client,
            base_url: normalize_base_url(&base_url),
            model: config.model.clone(),
            name: engine_name(&config.model),
            provider,
        })
    }
}

/// Ramène l'URL saisie à une **base**, sur laquelle
/// [`TRANSCRIPTIONS_PATH`] s'ajoutera.
///
/// Les fournisseurs documentent leur point d'entrée complet
/// (`…/openai/v1/audio/transcriptions`), et c'est celui-là qu'on colle dans
/// un champ de texte libre. Sans ce nettoyage, le chemin se retrouve en
/// double et l'API répond un 404 dont le message ne dit rien du réglage
/// fautif — constaté en passant d'OpenAI à Groq.
pub(crate) fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    trimmed
        .strip_suffix(TRANSCRIPTIONS_PATH)
        .unwrap_or(trimmed)
        .trim_end_matches('/')
        .to_string()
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
        // l'OS. Absence claire plutôt qu'une panique — sauf pour un fournisseur
        // qui n'en demande pas (serveur auto-hébergé), où l'absence est l'état
        // normal.
        let api_key = keyring::get_stt_cloud_api_key(&self.provider)?;
        let needs_key = crate::providers::find(&self.provider).is_none_or(|p| p.needs_api_key);
        if api_key.is_none() && needs_key {
            return Err(SttError::MissingApiKey);
        }

        let wav_bytes = encode_wav(pcm)?;
        let audio_duration_s = pcm.len() as f64 / WHISPER_SAMPLE_RATE_HZ as f64;

        let part = Part::bytes(wav_bytes)
            .file_name("segment.wav")
            .mime_str("audio/wav")?;
        let form = Form::new()
            .part("file", part)
            .text("model", self.model.clone())
            .text("language", language.to_string());

        let url = format!("{}{TRANSCRIPTIONS_PATH}", self.base_url);

        let started_at = Instant::now();
        let mut request = self.client.post(&url).multipart(form);
        // Un serveur local sans authentification refuse parfois un en-tête
        // `Authorization` vide : mieux vaut ne pas l'envoyer du tout.
        if let Some(api_key) = &api_key {
            request = request.bearer_auth(api_key);
        }
        let response = request.send().await?;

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

    /// Les trois formes qu'on colle réellement dans le champ « URL de
    /// base » doivent mener à la même requête : la base, la base avec un
    /// slash final, et le point d'entrée complet copié de la documentation
    /// du fournisseur.
    #[test]
    fn every_written_form_of_the_endpoint_leads_to_the_same_url() {
        let expected = "https://api.groq.com/openai/v1";
        for raw in [
            "https://api.groq.com/openai/v1",
            "https://api.groq.com/openai/v1/",
            "https://api.groq.com/openai/v1/audio/transcriptions",
            "  https://api.groq.com/openai/v1/audio/transcriptions/  ",
        ] {
            assert_eq!(normalize_base_url(raw), expected, "URL saisie : « {raw} »");
        }
    }

    /// Un chemin qui *contient* le mot sans en être le suffixe ne doit pas
    /// être amputé : seul le point d'entrée en fin d'URL est retiré.
    #[test]
    fn a_base_that_merely_mentions_the_path_is_left_alone() {
        assert_eq!(
            normalize_base_url("https://exemple.test/audio/transcriptions/v1"),
            "https://exemple.test/audio/transcriptions/v1"
        );
    }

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
