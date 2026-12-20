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
    /// Fournisseur choisi dans le catalogue (`wf_stt::providers`), ou
    /// `"custom"` pour une API quelconque décrite par [`Self::base_url`].
    ///
    /// `None` dans une configuration écrite avant l'existence du catalogue :
    /// le fournisseur est alors déduit de l'URL déjà présente
    /// (`wf_stt::providers::infer_from_base_url`), jamais imposé — une URL
    /// non reconnue reste une URL personnalisée plutôt que d'être redirigée
    /// en silence.
    pub provider: Option<String>,
    /// Base d'une API compatible OpenAI `/audio/transcriptions`. N'est
    /// consultée que pour les fournisseurs qui n'imposent pas la leur (le
    /// personnalisé, un serveur auto-hébergé) : ailleurs, c'est le catalogue
    /// qui décide, et ce champ n'est qu'un résidu sans effet.
    pub base_url: String,
    pub model: String,
    /// Tarif facturé par l'API, par minute d'audio envoyé, dans la devise
    /// ci-dessous. Le moteur local n'a pas d'équivalent : gratuit n'est pas
    /// un prix à zéro, c'est l'absence de facturation.
    ///
    /// Ce champ n'est **pas** rétroactif : chaque dictée fige le coût qu'il
    /// a produit dans `stats_sessions.cost_micros` (voir
    /// [`Self::price_micros_per_minute`]). Le corriger ne réécrit jamais le
    /// passé.
    pub price_per_minute: f64,
    /// Symbole de devise, pour l'affichage seul — aucune conversion n'est
    /// faite nulle part.
    pub currency: String,
}

impl Default for CloudSttConfig {
    fn default() -> Self {
        Self {
            provider: None,
            base_url: "https://api.groq.com/openai/v1".to_string(),
            model: "whisper-large-v3-turbo".to_string(),
            price_per_minute: 0.006,
            currency: "€".to_string(),
        }
    }
}

impl CloudSttConfig {
    /// Le tarif en micro-unités de devise (10⁻⁶ €) par minute — l'unité
    /// entière dans laquelle les coûts sont stockés et sommés, choisie pour
    /// que l'addition de milliers de dictées reste exacte, ce qu'une somme
    /// de `f64` ne garantit pas.
    ///
    /// Un tarif négatif ou non fini est ramené à 0 : le fichier TOML est
    /// éditable à la main, et une saisie absurde ne doit pas empoisonner les
    /// métriques par un coût négatif.
    pub fn price_micros_per_minute(&self) -> i64 {
        if !self.price_per_minute.is_finite() || self.price_per_minute <= 0.0 {
            return 0;
        }
        (self.price_per_minute * 1_000_000.0).round() as i64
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

/// Coin d'écran auquel la position de la barre est rapportée. Ce n'est plus
/// un réglage choisi dans une liste mais une conséquence du geste : le
/// glisser-déposer retient le coin le plus proche du bouton (voir
/// [`UiConfig::offset`]). Le rapporter à un coin plutôt qu'à l'origine de
/// l'écran est ce qui garde la barre « au même endroit » quand la résolution
/// change — posée en bas à droite, elle y reste.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayAnchor {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

impl OverlayAnchor {
    /// Le coin est-il sur le bord droit de l'écran ? Détermine aussi de quel
    /// côté du bouton le vumètre s'ouvre : toujours vers l'intérieur.
    pub fn is_right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }

    pub fn is_bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomRight)
    }

    pub fn from_sides(right: bool, bottom: bool) -> Self {
        match (right, bottom) {
            (false, false) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (true, true) => Self::BottomRight,
        }
    }
}

/// Distance du bouton micro au coin d'ancrage, en pixels logiques, mesurée
/// vers l'intérieur de l'écran (toujours positive, quel que soit le coin).
///
/// C'est la position du **bouton**, pas celle de la fenêtre : la fenêtre fait
/// 340px de large alors que seul le bouton (34px) est visible au repos, et
/// c'est lui que l'utilisateur attrape et pose. La fenêtre s'en déduit selon
/// le côté d'ancrage.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlayOffset {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct UiConfig {
    pub overlay_enabled: bool,
    /// Coin de référence de la position, mis à jour par le glisser-déposer.
    pub anchor: OverlayAnchor,
    /// Marge par défaut depuis le bord, et marge d'aimantation : posée assez
    /// près d'un bord (`overlay::SNAP_PX` côté application), la barre s'y
    /// colle à cette distance exactement.
    pub margin_px: u32,
    /// Bip de début et de fin de session.
    pub beep: bool,
    /// Écran sur lequel la barre a été posée, par son nom de sortie (ex.
    /// « eDP-1 », « DP-3 »). Si cet écran n'est plus branché au démarrage, la
    /// barre se pose au même endroit relatif sur l'écran principal — et
    /// revient d'elle-même sur le sien dès qu'il réapparaît.
    pub monitor: Option<String>,
    // ⚠ Doit rester le dernier champ : sérialisé en table TOML (`[ui.offset]`),
    // et une table ne peut pas précéder des valeurs simples dans la même
    // section.
    /// Position posée à la souris. `None` tant que la barre n'a jamais été
    /// déplacée : elle se pose alors à `margin_px` des deux bords du coin
    /// d'ancrage.
    pub offset: Option<OverlayOffset>,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            overlay_enabled: true,
            anchor: OverlayAnchor::default(),
            margin_px: 24,
            beep: false,
            monitor: None,
            offset: None,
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
            paths::create_private_dir(parent).map_err(|source| WfError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let serialized = toml::to_string_pretty(self)?;
        fs::write(path, serialized)
            .and_then(|()| paths::restrict_file(path))
            .map_err(|source| WfError::Io {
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

    /// La position posée à la souris est une table TOML (`[ui.offset]`), qui
    /// ne peut pas précéder les valeurs simples de sa section : le test
    /// attrape l'inversion de l'ordre des champs de `UiConfig`, qui ferait
    /// échouer l'écriture du fichier au premier déplacement de la barre.
    #[test]
    fn a_dragged_overlay_position_round_trips_through_toml() {
        let mut config = Config::default();
        config.ui.anchor = OverlayAnchor::TopLeft;
        config.ui.monitor = Some("DP-3".to_string());
        config.ui.offset = Some(OverlayOffset { x: 412.0, y: 96.5 });

        let serialized = toml::to_string_pretty(&config).expect("sérialisation TOML");
        let deserialized: Config = toml::from_str(&serialized).expect("désérialisation TOML");
        assert_eq!(config, deserialized);
    }

    /// Une configuration écrite par une version antérieure ne connaît ni
    /// `monitor` ni `offset` : elle doit continuer à se charger (la barre
    /// retrouve son coin, à la marge configurée), `deny_unknown_fields`
    /// n'étant strict que dans l'autre sens.
    #[test]
    fn a_config_without_a_dragged_position_keeps_its_anchor() {
        let previous = r#"
            [ui]
            overlay_enabled = true
            anchor = "top_right"
            margin_px = 12
            beep = false
        "#;
        let config: Config = toml::from_str(previous).expect("désérialisation TOML");
        assert_eq!(config.ui.anchor, OverlayAnchor::TopRight);
        assert_eq!(config.ui.margin_px, 12);
        assert_eq!(config.ui.offset, None);
    }

    /// Une configuration écrite avant l'apparition du tarif cloud doit se
    /// charger avec le tarif par défaut, et non échouer : `default` couvre
    /// les champs absents, `deny_unknown_fields` n'est strict que dans
    /// l'autre sens.
    #[test]
    fn a_config_without_a_cloud_price_falls_back_to_the_default_rate() {
        let previous = r#"
            [stt.cloud]
            base_url = "https://api.groq.com/openai/v1"
            model = "whisper-large-v3-turbo"
        "#;
        let config: Config = toml::from_str(previous).expect("désérialisation TOML");
        assert_eq!(config.stt.cloud.price_per_minute, 0.006);
        assert_eq!(config.stt.cloud.price_micros_per_minute(), 6_000);
    }

    /// Le fichier TOML est éditable à la main : un tarif absurde doit donner
    /// un coût nul, jamais un coût négatif qui se propagerait dans toutes
    /// les sommes des métriques.
    #[test]
    fn an_absurd_cloud_price_yields_no_cost_at_all() {
        for price in [-1.0, f64::NAN, f64::INFINITY, 0.0] {
            let cloud = CloudSttConfig {
                price_per_minute: price,
                ..CloudSttConfig::default()
            };
            assert_eq!(cloud.price_micros_per_minute(), 0, "tarif {price}");
        }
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
