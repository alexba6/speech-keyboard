//! Catalogue des fournisseurs d'API compatibles OpenAI
//! `/audio/transcriptions`, à l'image de [`crate::models`] pour les modèles
//! locaux : une table de constantes, aucun état.
//!
//! Ce catalogue existe pour une raison précise. Le seul réglage cloud était
//! une URL de base en texte libre, et coller le point d'entrée documenté par
//! son fournisseur (`…/v1/audio/transcriptions`) produisait un 404 dont le
//! message ne disait rien du réglage fautif. Choisir un fournisseur dans une
//! liste connue supprime la classe entière d'erreurs : l'URL n'est plus
//! saisie, elle est déduite.
//!
//! Le mode [`CUSTOM_ID`] reste la porte de sortie : toute API compatible
//! fait l'affaire, à condition d'en donner l'URL — c'est là, et là seulement,
//! que le champ texte survit.

/// Identifiant du fournisseur « personnalisé » : absent du catalogue, c'est
/// l'absence même d'entrée qui le définit. Sa configuration est celle que
/// l'utilisateur saisit ([`crate::config_base_url`]).
pub const CUSTOM_ID: &str = "custom";

/// Un modèle proposé par un fournisseur, avec son tarif public.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProviderModel {
    pub id: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    /// Tarif public **en dollars par minute d'audio**, tel qu'annoncé par le
    /// fournisseur à la dernière mise à jour de ce fichier.
    ///
    /// Ce n'est qu'une valeur de départ, proposée au moment où on choisit le
    /// modèle : c'est `stt.cloud.price_per_minute` qui fait foi ensuite, et
    /// lui seul entre dans le calcul des coûts. Un tarif qui change chez le
    /// fournisseur ne réécrit donc jamais rien — ni la configuration, ni a
    /// fortiori les dictées déjà facturées.
    pub price_per_minute: f64,
}

/// Un fournisseur du catalogue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Provider {
    pub id: &'static str,
    pub label: &'static str,
    /// Ce qui distingue ce fournisseur des autres, en une ligne.
    pub note: &'static str,
    /// URL de base **déduite**, jamais saisie — sauf si `editable_base_url`.
    pub base_url: &'static str,
    /// L'URL est-elle un simple point de départ modifiable ? Vrai pour un
    /// serveur auto-hébergé, dont le port et l'hôte n'appartiennent qu'à
    /// celui qui l'exécute.
    pub editable_base_url: bool,
    /// Une clé API est-elle nécessaire ? Faux pour un serveur local, qui
    /// n'en demande généralement aucune.
    pub needs_api_key: bool,
    /// Où obtenir une clé, à afficher tel quel — jamais ouvert
    /// automatiquement.
    pub console_url: Option<&'static str>,
    /// Modèles proposés. Vide = le fournisseur n'en publie pas de liste
    /// fermée (serveur auto-hébergé) : le champ redevient libre.
    pub models: &'static [ProviderModel],
}

impl Provider {
    /// Le modèle proposé par défaut : le premier de la liste, choisi comme
    /// le meilleur compromis vitesse/prix du fournisseur. `None` quand la
    /// liste est libre.
    pub fn default_model(&self) -> Option<&'static ProviderModel> {
        self.models.first()
    }

    pub fn find_model(&self, id: &str) -> Option<&'static ProviderModel> {
        self.models.iter().find(|model| model.id == id)
    }
}

/// Le catalogue, dans l'ordre d'affichage. Ajouter un fournisseur, c'est
/// ajouter une entrée ici — rien d'autre côté Rust, et rien du tout côté
/// interface.
pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "openai",
        label: "OpenAI",
        note: "La référence dont les autres API se disent « compatibles ».",
        base_url: "https://api.openai.com/v1",
        editable_base_url: false,
        needs_api_key: true,
        console_url: Some("https://platform.openai.com/api-keys"),
        models: &[
            ProviderModel {
                id: "gpt-4o-mini-transcribe",
                label: "gpt-4o-mini-transcribe",
                note: "Deux fois moins cher que whisper-1, pour une qualité comparable.",
                price_per_minute: 0.003,
            },
            ProviderModel {
                id: "gpt-4o-transcribe",
                label: "gpt-4o-transcribe",
                note: "Le plus précis du catalogue OpenAI.",
                price_per_minute: 0.006,
            },
            ProviderModel {
                id: "whisper-1",
                label: "whisper-1",
                note: "Le Whisper historique. Seul à accepter les formats de sortie détaillés.",
                price_per_minute: 0.006,
            },
        ],
    },
    Provider {
        id: "groq",
        label: "Groq",
        note: "De loin le moins cher, et le plus rapide.",
        base_url: "https://api.groq.com/openai/v1",
        editable_base_url: false,
        needs_api_key: true,
        console_url: Some("https://console.groq.com/keys"),
        models: &[
            ProviderModel {
                id: "whisper-large-v3-turbo",
                label: "whisper-large-v3-turbo",
                note: "Le bon compromis : large-v3 accéléré, multilingue.",
                price_per_minute: 0.000_667,
            },
            ProviderModel {
                id: "whisper-large-v3",
                label: "whisper-large-v3",
                note: "Le plus précis, pour l'audio difficile. Trois fois le prix du turbo.",
                price_per_minute: 0.001_85,
            },
            ProviderModel {
                id: "distil-whisper-large-v3-en",
                label: "distil-whisper-large-v3-en",
                note: "Anglais uniquement, et le moins cher de tous.",
                price_per_minute: 0.000_333,
            },
        ],
    },
    Provider {
        id: "self-hosted",
        label: "Serveur auto-hébergé",
        note: "Speaches, whisper.cpp --server, LM Studio… Rien ne sort de ton réseau, et rien n'est facturé.",
        base_url: "http://localhost:8000/v1",
        editable_base_url: true,
        needs_api_key: false,
        console_url: None,
        // Les noms de modèles d'un serveur auto-hébergé n'obéissent à aucune
        // convention commune : champ libre, comme pour le personnalisé.
        models: &[],
    },
];

/// Le fournisseur portant cet identifiant. `None` pour [`CUSTOM_ID`] comme
/// pour un identifiant inconnu — un catalogue plus ancien ayant pu écrire
/// dans la configuration un fournisseur que cette version ne connaît plus,
/// les deux cas se traitent pareil : l'URL saisie reprend la main.
pub fn find(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|provider| provider.id == id)
}

/// L'URL de base réellement appelée, pour un fournisseur et une URL saisie.
///
/// Un fournisseur du catalogue à l'URL fixe impose la sienne : c'est tout
/// l'intérêt de l'avoir choisi dans une liste. Partout ailleurs — le
/// personnalisé, le serveur auto-hébergé, un identifiant devenu inconnu —
/// c'est l'URL saisie qui vaut, avec repli sur celle du catalogue si elle
/// est vide.
pub fn resolve_base_url(provider_id: &str, configured: &str) -> String {
    match find(provider_id) {
        Some(provider) if !provider.editable_base_url => provider.base_url.to_string(),
        Some(provider) if configured.trim().is_empty() => provider.base_url.to_string(),
        _ => configured.to_string(),
    }
}

/// Devine le fournisseur d'une configuration qui n'en nomme aucun — celle
/// écrite avant l'existence de ce catalogue. Reconnaît l'URL, quelle que
/// soit la forme sous laquelle elle a été collée (le point d'entrée complet
/// est une faute courante, voir [`crate::cloud`]), et retombe sur
/// [`CUSTOM_ID`] plutôt que de rediriger en silence une URL qu'elle ne
/// reconnaît pas.
pub fn infer_from_base_url(configured: &str) -> &'static str {
    let normalized = crate::cloud::normalize_base_url(configured);
    PROVIDERS
        .iter()
        .find(|provider| !provider.editable_base_url && provider.base_url == normalized)
        .map(|provider| provider.id)
        .unwrap_or(CUSTOM_ID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_ids_are_unique_and_never_collide_with_custom() {
        let mut ids: Vec<&str> = PROVIDERS.iter().map(|provider| provider.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "identifiants de fournisseurs dupliqués");
        assert!(
            !ids.contains(&CUSTOM_ID),
            "« {CUSTOM_ID} » est réservé au mode personnalisé"
        );
    }

    /// Un fournisseur à l'URL fixe doit avoir au moins un modèle : sans lui,
    /// la carte proposerait un choix vide sans champ libre pour s'en sortir.
    #[test]
    fn a_fixed_provider_always_offers_at_least_one_model() {
        for provider in PROVIDERS.iter().filter(|p| !p.editable_base_url) {
            assert!(
                provider.default_model().is_some(),
                "{} n'a aucun modèle",
                provider.id
            );
        }
    }

    #[test]
    fn a_known_provider_imposes_its_own_url() {
        assert_eq!(
            resolve_base_url("groq", "https://n-importe-quoi.test"),
            "https://api.groq.com/openai/v1",
            "une URL résiduelle ne doit pas survivre au choix d'un fournisseur connu"
        );
    }

    #[test]
    fn a_custom_provider_keeps_the_url_it_was_given() {
        assert_eq!(
            resolve_base_url(CUSTOM_ID, "https://exemple.test/v1"),
            "https://exemple.test/v1"
        );
    }

    /// Le serveur auto-hébergé garde son URL modifiable, mais part de celle
    /// du catalogue tant qu'aucune n'a été saisie.
    #[test]
    fn a_self_hosted_server_starts_from_the_catalog_url() {
        assert_eq!(
            resolve_base_url("self-hosted", ""),
            "http://localhost:8000/v1"
        );
        assert_eq!(
            resolve_base_url("self-hosted", "http://192.168.1.10:9000/v1"),
            "http://192.168.1.10:9000/v1"
        );
    }

    #[test]
    fn an_old_config_is_recognised_from_its_url() {
        assert_eq!(
            infer_from_base_url("https://api.groq.com/openai/v1"),
            "groq"
        );
        // Y compris collée avec le point d'entrée complet — la faute même
        // qui a motivé ce catalogue.
        assert_eq!(
            infer_from_base_url("https://api.groq.com/openai/v1/audio/transcriptions"),
            "groq"
        );
        assert_eq!(infer_from_base_url("https://api.openai.com/v1/"), "openai");
    }

    #[test]
    fn an_unrecognised_url_stays_custom_rather_than_being_redirected() {
        assert_eq!(infer_from_base_url("https://exemple.test/v1"), CUSTOM_ID);
        assert_eq!(infer_from_base_url(""), CUSTOM_ID);
    }
}
