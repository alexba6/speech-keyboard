use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{WfError, WfResult};
use crate::paths;

/// Nombre maximal de threads whisper.cpp (l'encodeur est memory-bound, 16
/// threads n'apportent rien de plus).
pub const MAX_STT_THREADS: u8 = 8;

/// Configuration complète de l'application, persistée en TOML unique dans le
/// répertoire de configuration XDG. Tolérante aux champs absents (chaque
/// section a un `Default`), stricte sur les champs inconnus pour attraper
/// les fautes de frappe dans le fichier édité à la main.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Code langue ISO 639-1 utilisé pour la reconnaissance vocale (ex: "fr", "en").
    pub language: String,
    pub audio: AudioConfig,
    pub stt: SttConfig,
    pub output: OutputConfig,
    pub ui: UiConfig,
    pub storage: StorageConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: "fr".to_string(),
            audio: AudioConfig::default(),
            stt: SttConfig::default(),
            output: OutputConfig::default(),
            ui: UiConfig::default(),
            storage: StorageConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AudioConfig {
    /// Nom du périphérique d'entrée. `None` = périphérique par défaut du système.
    pub device: Option<String>,
    pub vad: VadConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct VadConfig {
    /// Durée de pré-tampon conservée avant le déclenchement de la parole (sans
    /// elle, la première syllabe est systématiquement perdue).
    pub pre_buffer_ms: u32,
    /// Silence continu nécessaire pour clore un segment.
    pub silence_ms: u32,
    /// Durée maximale d'un segment, plafonnée sous les 30 s (fenêtre de
    /// contexte de Whisper).
    pub max_segment_ms: u32,
    /// Segments plus courts que ce seuil rejetés (claquements, souffle).
    pub min_segment_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            pre_buffer_ms: 300,
            silence_ms: 700,
            max_segment_ms: 20_000,
            min_segment_ms: 250,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttBackend {
    #[default]
    Local,
    Cloud,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SttConfig {
    pub backend: SttBackend,
    pub local: LocalSttConfig,
    pub cloud: CloudSttConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LocalSttConfig {
    /// Identifiant du modèle ggml (large-v3-turbo quantifié Q5_0 par défaut).
    pub model: String,
    /// Threads whisper.cpp, plafonnés à [`MAX_STT_THREADS`].
    pub threads: u8,
}

impl Default for LocalSttConfig {
    fn default() -> Self {
        Self {
            model: "large-v3-turbo-q5_0".to_string(),
            threads: MAX_STT_THREADS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CloudSttConfig {
    /// Base d'une API compatible OpenAI `/audio/transcriptions`.
    pub base_url: String,
    pub model: String,
}

impl Default for CloudSttConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.groq.com/openai/v1".to_string(),
            model: "whisper-large-v3-turbo".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OutputConfig {
    /// Copie du texte final dans le presse-papier.
    pub clipboard: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            clipboard: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayAnchor {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct UiConfig {
    pub overlay_enabled: bool,
    pub anchor: OverlayAnchor,
    pub margin_px: u32,
    /// Bip de début et de fin de session.
    pub beep: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            overlay_enabled: true,
            anchor: OverlayAnchor::default(),
            margin_px: 24,
            beep: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StorageConfig {
    /// Conserver le WAV de chaque session (WAV 16 kHz).
    pub keep_audio: bool,
    /// Rétention en jours ; `None` = conservation indéfinie.
    pub retention_days: Option<u32>,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            keep_audio: true,
            retention_days: None,
        }
    }
}

impl Config {
    /// Charge la configuration depuis le disque, ou crée le fichier avec les
    /// valeurs par défaut s'il n'existe pas encore (premier lancement).
    pub fn load_or_init() -> WfResult<Config> {
        let path = paths::config_file()?;
        if path.exists() {
            Self::load(&path)
        } else {
            let config = Config::default();
            config.save(&path)?;
            Ok(config)
        }
    }

    pub fn load(path: &Path) -> WfResult<Config> {
        let raw = fs::read_to_string(path).map_err(|source| WfError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        toml::from_str(&raw).map_err(|source| WfError::ConfigParse {
            path: path.to_path_buf(),
            source: Box::new(source),
        })
    }

    pub fn save(&self, path: &Path) -> WfResult<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| WfError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let serialized = toml::to_string_pretty(self)?;
        fs::write(path, serialized).map_err(|source| WfError::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_round_trips_through_toml() {
        let config = Config::default();
        let serialized = toml::to_string_pretty(&config).expect("sérialisation TOML");
        let deserialized: Config = toml::from_str(&serialized).expect("désérialisation TOML");
        assert_eq!(config, deserialized);
    }

    #[test]
    fn unknown_field_is_rejected() {
        let toml_with_typo = r#"
            language = "fr"
            [audio]
            devcie = "bad field name"
        "#;
        assert!(toml::from_str::<Config>(toml_with_typo).is_err());
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let minimal = r#"language = "en""#;
        let config: Config = toml::from_str(minimal).expect("désérialisation TOML");
        assert_eq!(config.language, "en");
        assert_eq!(config.stt.local.threads, MAX_STT_THREADS);
    }

    #[test]
    fn save_then_load_round_trips_on_disk() {
        let dir = std::env::temp_dir().join(format!("wf-core-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("création du répertoire temporaire");
        let path = dir.join("config.toml");

        let config = Config::default();
        config.save(&path).expect("écriture de la configuration");
        let loaded = Config::load(&path).expect("lecture de la configuration");
        assert_eq!(config, loaded);

        std::fs::remove_dir_all(&dir).ok();
    }
}
