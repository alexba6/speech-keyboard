//! Catalogue des modèles ggml de whisper.cpp : identifiants, tailles,
//! caractéristiques indicatives, et conventions de nommage sur disque.
//!
//! Cette table vit ici plutôt que dans l'interface graphique parce que trois
//! appelants ont besoin de la même vérité : le moteur local (chemin du
//! fichier à charger), la fenêtre de réglages (liste proposée, tailles
//! affichées avant téléchargement) et le téléchargeur (URL). Le catalogue
//! n'est pas une liste blanche : un identifiant absent d'ici reste utilisable
//! (config éditée à la main, nouveau modèle publié en amont), il n'aura
//! simplement pas de métadonnées à afficher.

use std::path::PathBuf;

use wf_core::paths;

use crate::error::{SttError, SttResult};

/// Dépôt HuggingFace officiel de whisper.cpp, source unique des modèles
/// (même que celle utilisée par `just fetch-model`).
const REPOSITORY_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

const MIB: u64 = 1024 * 1024;

/// Un modèle du catalogue, tel que présenté à l'utilisateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelInfo {
    /// Identifiant ggml, tel qu'il apparaît dans le nom de fichier
    /// (`ggml-<id>.bin`) et dans `stt.local.model`.
    pub id: &'static str,
    /// Empreinte SHA-256 du fichier, vérifiée après téléchargement.
    pub sha256: &'static str,
    /// Nom lisible, sans le détail de la quantification.
    pub label: &'static str,
    /// Taille approximative du fichier à télécharger. Indicative : dès que
    /// le modèle est sur le disque, c'est la taille réelle qui est affichée.
    pub download_bytes: u64,
    /// Vitesse relative, de 1 (le plus lent) à 5 (le plus rapide).
    pub speed: u8,
    /// Qualité de transcription relative, de 1 à 5.
    pub accuracy: u8,
    /// Une phrase pour aider à choisir, du point de vue de l'usage.
    pub note: &'static str,
    /// Modèle quantifié : plus petit et plus rapide que le modèle d'origine,
    /// pour une perte de qualité faible.
    pub quantized: bool,
}

/// Modèles multilingues proposés dans les réglages, du plus léger au plus
/// lourd. Les variantes `.en` (anglais seul) sont volontairement absentes :
/// elles n'ont d'intérêt que pour une dictée exclusivement anglophone et
/// doubleraient la longueur de la liste. Elles restent utilisables en
/// écrivant leur identifiant à la main dans la configuration.
///
/// Tailles reprises du tableau du dépôt whisper.cpp, vérifiées sur les
/// fichiers réellement téléchargés pour `large-v3-turbo-q5_0` (547 Mio) et
/// `small-q5_1` (181 Mio).
pub const CATALOG: &[ModelInfo] = &[
    ModelInfo {
        id: "tiny-q5_1",
        sha256: "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7",
        label: "Tiny",
        download_bytes: 31 * MIB,
        speed: 5,
        accuracy: 1,
        note: "Quasi instantané, mais fautes fréquentes sur les noms propres et la ponctuation. Utile sur une machine très modeste.",
        quantized: true,
    },
    ModelInfo {
        id: "base-q5_1",
        sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
        label: "Base",
        download_bytes: 57 * MIB,
        speed: 5,
        accuracy: 2,
        note: "Très rapide. Convient à des notes courtes qu'on relit de toute façon.",
        quantized: true,
    },
    ModelInfo {
        id: "small-q5_1",
        sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
        label: "Small",
        download_bytes: 181 * MIB,
        speed: 4,
        accuracy: 3,
        note: "Bon compromis sur un portable : transcription correcte en français, latence contenue.",
        quantized: true,
    },
    ModelInfo {
        id: "medium-q5_0",
        sha256: "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f",
        label: "Medium",
        download_bytes: 514 * MIB,
        speed: 2,
        accuracy: 4,
        note: "Nettement meilleur que Small sur les phrases longues, mais deux à trois fois plus lent.",
        quantized: true,
    },
    ModelInfo {
        id: "large-v3-turbo-q5_0",
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        label: "Large v3 Turbo",
        download_bytes: 547 * MIB,
        speed: 3,
        accuracy: 5,
        note: "Le meilleur rapport qualité/vitesse : qualité du grand modèle, décodeur allégé. Choix par défaut.",
        quantized: true,
    },
    ModelInfo {
        id: "large-v3-turbo",
        sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        label: "Large v3 Turbo (non quantifié)",
        download_bytes: 1620 * MIB,
        speed: 3,
        accuracy: 5,
        note: "Même modèle que ci-dessus sans quantification : trois fois plus de mémoire pour un gain à peine perceptible.",
        quantized: false,
    },
    ModelInfo {
        id: "large-v3-q5_0",
        sha256: "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1",
        label: "Large v3",
        download_bytes: 1080 * MIB,
        speed: 1,
        accuracy: 5,
        note: "La meilleure qualité disponible, au prix d'une attente sensible après chaque phrase sur un processeur de portable.",
        quantized: true,
    },
];

/// Métadonnées d'un identifiant du catalogue, `None` pour un modèle inconnu
/// (configuré à la main) — qui reste parfaitement utilisable.
pub fn find(id: &str) -> Option<&'static ModelInfo> {
    CATALOG.iter().find(|model| model.id == id)
}

/// Identifiant du modèle par défaut, celui de [`wf_core::config::LocalSttConfig`].
pub const DEFAULT_MODEL: &str = "large-v3-turbo-q5_0";

/// Rejette un identifiant qui ne peut pas être un nom de modèle ggml.
///
/// Cet identifiant vient de la configuration ou de l'interface et sert à
/// construire un chemin de fichier **et** une URL : sans ce filtre, un
/// `../../` dans `stt.local.model` ferait écrire le téléchargement hors du
/// répertoire des modèles. Le jeu de caractères autorisé couvre tous les
/// noms publiés en amont (`large-v3-turbo-q5_0`, `tiny.en`…).
pub fn validate_id(id: &str) -> SttResult<()> {
    let plausible = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !id.starts_with('.')
        && !id.contains("..");
    if plausible {
        Ok(())
    } else {
        Err(SttError::InvalidModelId { id: id.to_string() })
    }
}

/// Chemin du fichier ggml d'un modèle dans le répertoire des modèles, qu'il
/// soit téléchargé ou pas.
pub fn model_path(id: &str) -> SttResult<PathBuf> {
    validate_id(id)?;
    Ok(paths::models_dir()?.join(file_name(id)))
}

/// Nom de fichier sous lequel un modèle est stocké — la convention de
/// `just fetch-model` et du dépôt amont.
pub fn file_name(id: &str) -> String {
    format!("ggml-{id}.bin")
}

/// URL de téléchargement d'un modèle dans le dépôt amont.
pub fn download_url(id: &str) -> SttResult<String> {
    validate_id(id)?;
    Ok(format!("{REPOSITORY_URL}/{}", file_name(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_path_follows_the_ggml_naming_convention_used_by_fetch_model() {
        let path = model_path("large-v3-turbo-q5_0").expect("chemin du modèle");
        assert_eq!(path.file_name().unwrap(), "ggml-large-v3-turbo-q5_0.bin");
    }

    #[test]
    fn the_default_model_of_the_config_is_in_the_catalog() {
        // Sinon les réglages afficheraient la configuration par défaut comme
        // un modèle « inconnu », sans taille ni description.
        assert_eq!(DEFAULT_MODEL, wf_core::config::LocalSttConfig::default().model);
        assert!(find(DEFAULT_MODEL).is_some());
    }

    #[test]
    fn catalog_ids_are_unique_and_valid() {
        for model in CATALOG {
            validate_id(model.id).expect("identifiant du catalogue valide");
            assert_eq!(
                CATALOG.iter().filter(|other| other.id == model.id).count(),
                1,
                "identifiant dupliqué : {}",
                model.id
            );
            assert_eq!(model.sha256.len(), 64);
            assert!((1..=5).contains(&model.speed));
            assert!((1..=5).contains(&model.accuracy));
        }
    }

    #[test]
    fn a_traversing_identifier_is_rejected_before_touching_the_filesystem() {
        // Le seul garde-fou entre `stt.local.model` (fichier TOML édité à la
        // main, champ d'interface) et une écriture hors du répertoire des
        // modèles.
        for hostile in ["../../evil", "..", ".ssh", "a/b", "with space", ""] {
            assert!(
                validate_id(hostile).is_err(),
                "identifiant accepté à tort : {hostile:?}"
            );
            assert!(model_path(hostile).is_err());
            assert!(download_url(hostile).is_err());
        }
    }

    #[test]
    fn an_unknown_but_plausible_identifier_stays_usable() {
        // Un modèle publié en amont après cette version doit pouvoir être
        // utilisé en écrivant son identifiant dans la configuration.
        validate_id("tiny.en").expect("identifiant plausible");
        assert!(find("tiny.en").is_none());
    }
}
